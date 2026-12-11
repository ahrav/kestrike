//! [`judged`] reads one tree out of Git and returns its faults by the rule.
//!
//! A tree is the index of a checkout or the tree of one commit. One Git child lists its entries
//! and one `git cat-file --batch` gives each regular file's bytes. The rule reads a file whole
//! where it reads its lines, and its first two bytes where it reads only whether the file is a
//! script. The port list is read from the tree being judged, the file at [`LEFT_PATH`], so a
//! tree is held to its own list whatever checkout built the caller. Every record of a listing
//! and every reply of the batch has the one form Git writes, and a child that fails, a record
//! of another form or a reply for another object is an error with no verdict. The module names
//! only the standard library, so the build script of the package `no-python` compiles this
//! file as the tool does.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin};

use super::rule::{Finding, faults, findings, listed, scanned};

/// The port list's path from the top of a tree.
pub const LEFT_PATH: &str = "crates/kestrike-tools/src/tools/no_python/left.rs";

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

fn shown(args: &[&str]) -> String {
    format!("git {}", args.join(" "))
}

/// `output` returns the standard output of `git args`.
///
/// # Errors
///
/// `output` returns the command and the system's error where Git does not start or its streams
/// cannot be read, and the command and Git's standard error where Git exits with a failure.
pub fn output(start: Start<'_>, args: &[&str]) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("{}: {error}", shown(args));
    let done = start(args, false)
        .and_then(Child::wait_with_output)
        .map_err(failed)?;
    if done.status.success() {
        return Ok(done.stdout);
    }
    let said = String::from_utf8_lossy(&done.stderr);
    Err(format!("{}: {}: {}", shown(args), done.status, said.trim()))
}

/// One entry of a listing: its path, and its object id where it is a regular file.
type Entry = (Vec<u8>, Option<Vec<u8>>);

/// `entries` reads a listing written under `-z`. A record is `<mode> <id> <stage>`, a tab and
/// the path for the index, and `<mode> <type> <id>`, a tab and the path for a commit. The mode
/// is 100644 or 100755 for a regular file, 120000 for a link and 160000 for a submodule. Of an
/// unmerged path of the index, `entries` keeps one record: stage 2, else stage 3, else stage 1.
fn entries(listing: &[u8], tree: Tree<'_>) -> Option<Vec<Entry>> {
    let Some(whole) = listing.strip_suffix(b"\0") else {
        return listing.is_empty().then(Vec::new);
    };
    let mut found: Vec<(Entry, u8)> = Vec::new();
    for record in whole.split(|&byte| byte == 0) {
        let tab = record.iter().position(|&byte| byte == b'\t')?;
        let (fields, path) = (&record[..tab], &record[tab + 1..]);
        let fields: Vec<&[u8]> = fields.split(|&byte| byte == b' ').collect();
        let (mode, kind, id, stage) = match (tree, fields.as_slice()) {
            (Tree::Staged, [mode, id, [stage @ b'0'..=b'3']]) => (mode, None, id, *stage),
            (Tree::Commit(_), [mode, kind, id]) => (mode, Some(*kind), id, b'0'),
            _ => return None,
        };
        // A submodule's entry names a commit and every other entry a blob.
        let regular = match (*mode, kind) {
            (b"100644" | b"100755", None | Some(b"blob")) => true,
            (b"120000", None | Some(b"blob")) | (b"160000", None | Some(b"commit")) => false,
            _ => return None,
        };
        if !is_object_id(id) || path.is_empty() {
            return None;
        }
        let entry = (path.to_vec(), regular.then(|| id.to_vec()));
        // The stages of an unmerged path stand together in ascending order. The path is read
        // once: at stage 2 where it has one, else at stage 3, else at stage 1.
        match (stage, found.last_mut()) {
            (b'2' | b'3', Some((last, taken))) if last.0 == path => {
                if stage == b'2' || *taken != b'2' {
                    (*last, *taken) = (entry, stage);
                }
            }
            _ => found.push((entry, stage)),
        }
    }
    Some(found.into_iter().map(|(entry, _)| entry).collect())
}

/// `reply` reads one reply of `git cat-file --batch` for the blob `id`: the line `<id> blob
/// <size>`, that many bytes and one line feed. It returns the blob's bytes where `whole` is set
/// or the blob opens with `#!`, and its first two bytes otherwise, the rest read and dropped.
fn reply(batch: &mut impl BufRead, id: &[u8], whole: bool) -> Result<Vec<u8>, String> {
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
    let mut held = Vec::new();
    batch
        .by_ref()
        .take(size.min(2))
        .read_to_end(&mut held)
        .map_err(failed)?;
    let peeked = u64::try_from(held.len()).map_err(|_| other())?;
    let rest = size.saturating_sub(peeked);
    let taken = if whole || held == b"#!" {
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

/// `asked` writes each id and a line feed to the batch's standard input, the ids as one run of
/// bytes, and closes it. A closed pipe ends the writing with no error: the reader then meets the
/// end of the replies early and reports it.
fn asked(mut input: ChildStdin, ids: &[&[u8]]) -> io::Result<()> {
    let lines: Vec<u8> = ids
        .iter()
        .flat_map(|id| id.iter().chain(b"\n"))
        .copied()
        .collect();
    match input.write_all(&lines) {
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

/// `listing` returns the arguments that list `tree` from its top. For the index it asks Git
/// for the way from the working directory up to the work tree's top and lists from there, so a
/// caller below the top reads the whole index.
fn listing(start: Start<'_>, tree: Tree<'_>) -> Result<Vec<String>, String> {
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    match tree {
        Tree::Commit(id) if is_object_id(id.as_bytes()) => {
            Ok(words(&["ls-tree", "-r", "-z", "--full-tree", id]))
        }
        Tree::Commit(id) => Err(format!("{id:?} is no full object id")),
        Tree::Staged => {
            let reply = output(start, &["rev-parse", "--show-cdup"])?;
            let up = reply
                .strip_suffix(b"\n")
                .and_then(|up| std::str::from_utf8(up).ok())
                .ok_or("git rev-parse --show-cdup: the reply is no line of UTF-8")?;
            Ok(match up {
                "" => words(&["ls-files", "--stage", "-z"]),
                up => words(&["-C", up, "ls-files", "--stage", "-z"]),
            })
        }
    }
}

/// `read` returns the findings of every entry of `tree` and the bytes of its port list.
///
/// # Errors
///
/// `read` returns one sentence where a Git child does not start, fails or cannot be read, where
/// `tree` names a commit by anything but a full object id, where a record of the listing has
/// another form than Git writes, where the entry at [`LEFT_PATH`] is no regular file, where a
/// file the rule reads whole does not fit in memory, and where the batch answers an id with
/// anything but that blob or writes a byte behind its last reply.
pub fn read(start: Start<'_>, tree: Tree<'_>) -> Result<Held, String> {
    let args = listing(start, tree)?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let listing = output(start, &args)?;
    let listed = entries(&listing, tree)
        .ok_or_else(|| format!("{}: a record has another form", shown(&args)))?;
    let ids: Vec<&[u8]> = listed.iter().filter_map(|(_, id)| id.as_deref()).collect();
    let failed = |error: io::Error| format!("git cat-file --batch: {error}");
    let mut child = start(&["cat-file", "--batch"], true).map_err(failed)?;
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(input), Some(replies), Some(mut errors)) = pipes else {
        return Err("git cat-file --batch: the child holds no pipe".to_owned());
    };
    let mut replies = BufReader::new(replies);
    let mut held = Held {
        found: Vec::new(),
        list: None,
    };
    let threads = std::thread::Builder::new;
    let joined = std::thread::scope(|scope| {
        let writer = threads().spawn_scoped(scope, || asked(input, &ids))?;
        // Git's standard error is read while the replies are, so a Git that writes more than a
        // pipe holds there goes on to its exit.
        let reader = threads().spawn_scoped(scope, move || {
            let mut said = Vec::new();
            errors.read_to_end(&mut said).map(|_| said)
        });
        let reader = match reader {
            Ok(reader) => reader,
            Err(error) => {
                // With the replies closed Git exits, and the writer ends at its closed pipe.
                drop(replies);
                return Err(error);
            }
        };
        let answered = (|| {
            for (path, id) in &listed {
                let list = path == LEFT_PATH.as_bytes();
                let bytes = match id {
                    Some(id) => Some(reply(&mut replies, id, list || scanned(path, b""))?),
                    None if list => return Err(format!("{LEFT_PATH} is no regular file")),
                    None => None,
                };
                held.found.extend(findings(path, bytes.as_deref()));
                if list {
                    held.list = bytes;
                }
            }
            let mut rest = [0];
            match replies.read(&mut rest).map_err(failed)? {
                0 => Ok(()),
                _ => Err("git cat-file --batch: bytes follow the last reply".to_owned()),
            }
        })();
        // Dropping the reader closes the replies, so a writer that still holds ids meets a
        // closed pipe once Git exits and the joins return.
        drop(replies);
        Ok((writer.join(), reader.join(), answered))
    });
    // A thread that does not start leaves the batch unread: the child is stopped and reaped.
    let (written, said, answered) = match joined {
        Ok(joined) => joined,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed(error));
        }
    };
    let status = child.wait().map_err(failed)?;
    let said = match said {
        Ok(said) => String::from_utf8_lossy(&said.map_err(failed)?)
            .trim()
            .to_owned(),
        Err(_) => return Err("git cat-file --batch: a reading thread panicked".to_owned()),
    };
    // Git's own words stand behind a reply the reader refused, since a batch that fails ends its
    // replies early.
    answered.map_err(|sentence| match said.as_str() {
        "" => sentence,
        said => format!("{sentence}; git cat-file --batch: {said}"),
    })?;
    match written {
        Ok(written) => written.map_err(failed)?,
        Err(_) => return Err("git cat-file --batch: the writing thread panicked".to_owned()),
    }
    if !status.success() {
        return Err(format!("git cat-file --batch: {status}: {said}"));
    }
    Ok(held)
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
