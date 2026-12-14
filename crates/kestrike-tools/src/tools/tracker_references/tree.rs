//! The files of one tree and their bytes, read from Git's object store.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::thread;

pub(super) use super::rule::SNIFFED;
use crate::chaos_contract::project::yaml_list;
use crate::text::Text;
use crate::tools::no_python::{Start, is_object_id, output};

/// The chaos contract's project file, whose `frozen_paths` the rule leaves unread.
const PROJECT: &[u8] = b"chaos/project.yaml";

const BATCH: &str = "git cat-file --batch";

/// The most bytes of a reply's header: an object ID of 64 digits, ` blob `, a size and the line
/// feed fit in them.
const HEADER: u64 = 128;

/// The bytes of Git's standard error that [`said`] keeps for a sentence.
const SAID: usize = 1 << 16;

/// The tree an entry judges.
pub enum Mode {
    /// The files of the index that differ from `HEAD`: added, copied, modified, renamed to, or of
    /// another type. With no `HEAD`, every file of the index.
    Staged,
    /// Every file of the commit whose full object ID this is.
    Commit(String),
}

/// One regular file of a tree.
pub struct Entry {
    /// The path from the tree's top, as Git stores it.
    pub path: Vec<u8>,
    /// The full object ID of the file's bytes.
    pub id: String,
    /// The mode judges this file; the project file of a staged tree is listed with it unset where
    /// the index does not change it.
    pub judged: bool,
}

/// `records` splits a listing written under `-z` into its records. An empty listing holds none.
///
/// # Errors
///
/// `records` returns an error for a listing whose last record lacks its NUL and for an empty
/// record, so a listing that Git or a pipe cut short has no verdict.
fn records<'l>(args: &[&str], listing: &'l [u8]) -> Result<Vec<&'l [u8]>, String> {
    let Some(whole) = listing.strip_suffix(b"\0") else {
        return match listing {
            [] => Ok(Vec::new()),
            _ => Err(record(args, listing)),
        };
    };
    let records: Vec<&[u8]> = whole.split(|&byte| byte == 0).collect();
    match records.iter().find(|record| record.is_empty()) {
        Some(_) => Err(record(args, b"")),
        None => Ok(records),
    }
}

/// `regular` holds for a regular file, by the mode and the type or stage field beside it, and
/// fails for a symbolic link and a submodule, which hold no text of the tree.
///
/// # Errors
///
/// `regular` returns an error for each other pair of mode and type.
fn regular(mode: &[u8], kind: Option<&[u8]>) -> Option<bool> {
    match (mode, kind) {
        (b"100644" | b"100755", None | Some(b"blob")) => Some(true),
        (b"120000", None | Some(b"blob")) | (b"160000", None | Some(b"commit")) => Some(false),
        _ => None,
    }
}

fn record(args: &[&str], record: &[u8]) -> String {
    format!(
        "git {}: a record of another form: {:?}",
        args.join(" "),
        String::from_utf8_lossy(&record[..record.len().min(120)])
    )
}

fn id_of(field: &[u8]) -> Option<String> {
    is_object_id(field)
        .then(|| String::from_utf8(field.to_vec()).ok())
        .flatten()
}

/// `fields` cuts one record at its tab into the fields in front of it and the path behind it.
fn fields(record: &[u8]) -> Option<([&[u8]; 3], &[u8])> {
    let at = record.iter().position(|&byte| byte == b'\t')?;
    let mut head = record[..at].split(|&byte| byte == b' ');
    let fields = [head.next()?, head.next()?, head.next()?];
    (head.next().is_none() && at + 1 < record.len()).then_some((fields, &record[at + 1..]))
}

/// `entries` lists the regular files of `mode`'s tree in Git's order. A path of the index with a
/// conflict is listed once, at the lowest stage it holds.
///
/// # Errors
///
/// `entries` returns the errors of Git's commands, and one sentence for a listing that [`records`]
/// refuses or that holds a record of another form than Git writes.
pub fn entries(start: Start<'_>, mode: &Mode) -> Result<Vec<Entry>, String> {
    match mode {
        Mode::Commit(id) => {
            let args = ["ls-tree", "-r", "-z", "--full-tree", id.as_str()];
            let listing = output(start, &args)?;
            let mut listed = Vec::new();
            for line in records(&args, &listing)? {
                let form = || record(&args, line);
                let ([mode, kind, id], path) = fields(line).ok_or_else(form)?;
                let id = id_of(id).ok_or_else(form)?;
                if regular(mode, Some(kind)).ok_or_else(form)? {
                    listed.push(Entry {
                        path: path.to_vec(),
                        id,
                        judged: true,
                    });
                }
            }
            Ok(listed)
        }
        Mode::Staged => {
            let based = output(
                start,
                &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
            );
            let changed: Option<HashSet<Vec<u8>>> = match based {
                Ok(_) => {
                    let args = [
                        "diff",
                        "--cached",
                        "--no-renames",
                        "--no-relative",
                        "--no-ext-diff",
                        "--name-only",
                        "-z",
                        "--diff-filter=ACMRT",
                        "HEAD",
                        "--",
                    ];
                    let names = output(start, &args)?;
                    let names = records(&args, &names)?;
                    Some(names.into_iter().map(<[u8]>::to_vec).collect())
                }
                Err(sentence) => match unborn(start) {
                    Ok(true) => None,
                    Ok(false) => return Err(sentence),
                    Err(probe) => return Err(format!("{sentence}; {probe}")),
                },
            };
            let args = [
                "--no-literal-pathspecs",
                "ls-files",
                "--stage",
                "-z",
                "--full-name",
                "--",
                ":/",
            ];
            let listing = output(start, &args)?;
            let mut listed: Vec<Entry> = Vec::new();
            for line in records(&args, &listing)? {
                let form = || record(&args, line);
                let ([mode, id, stage], path) = fields(line).ok_or_else(form)?;
                let id = id_of(id).ok_or_else(form)?;
                let staged = matches!(stage, [b'0'..=b'3']);
                let regular = regular(mode, None).filter(|_| staged).ok_or_else(form)?;
                if !regular || listed.last().is_some_and(|last| last.path == path) {
                    continue;
                }
                let judged = changed
                    .as_ref()
                    .is_none_or(|changed| changed.contains(path));
                if judged || path == PROJECT {
                    listed.push(Entry {
                        path: path.to_vec(),
                        id,
                        judged,
                    });
                }
            }
            Ok(listed)
        }
    }
}

/// `unborn` holds where `HEAD` names a branch that no ref holds yet, the state of a repository
/// before its first commit. It reads the branch's name and asks Git to resolve that name alone,
/// which opens no object: Git ends that read with status 1 and no word for a name no ref holds.
///
/// # Errors
///
/// `unborn` returns the error of a read that fails otherwise, so a branch whose commit is
/// missing, a detached `HEAD` and a Git that does not start are no unborn branch.
fn unborn(start: Start<'_>) -> Result<bool, String> {
    let named = output(start, &["symbolic-ref", "-q", "HEAD"])?;
    let name = named.strip_suffix(b"\n").unwrap_or(&named);
    let name = std::str::from_utf8(name).map_err(|_| "HEAD names a branch outside UTF-8")?;
    let args = ["rev-parse", "--verify", "--quiet", "--end-of-options", name];
    match output(start, &args) {
        Ok(_) => Ok(false),
        Err(sentence) if sentence.ends_with(": exit status: 1: ") => Ok(true),
        Err(sentence) => Err(sentence),
    }
}

/// `frozen` returns the entries of `frozen_paths` in the project file that `listed` holds, and
/// none where the tree holds no project file.
///
/// # Errors
///
/// `frozen` returns the errors of [`texts`], and one sentence where the project file is binary.
pub fn frozen(start: Start<'_>, listed: &[Entry]) -> Result<Vec<Text>, String> {
    let Some(project) = listed.iter().find(|entry| entry.path == PROJECT) else {
        return Ok(Vec::new());
    };
    let mut entries = None;
    texts(start, &[project.id.as_str()], &mut |_, bytes| {
        let source = Text::from_os(OsStr::from_bytes(bytes));
        entries = Some(yaml_list(&source, "frozen_paths", None));
    })?;
    entries.ok_or_else(|| format!("{} is no text", String::from_utf8_lossy(PROJECT)))
}

/// `reply` reads one reply of the batch for `id`: the header `<id> blob <size>`, the object's
/// bytes and the line feed behind them. It returns the bytes, or `None` for an object with a NUL
/// byte among its first [`SNIFFED`] bytes, whose remaining bytes it reads and drops.
fn reply(replies: &mut impl BufRead, id: &str) -> Result<Option<Vec<u8>>, String> {
    let failed = |error: io::Error| format!("{BATCH}: {id}: {error}");
    let cut = || format!("{BATCH}: {id}: the reply ends inside the object");
    let mut header = Vec::new();
    let mut line = replies.by_ref().take(HEADER);
    line.read_until(b'\n', &mut header).map_err(failed)?;
    let size = header
        .strip_suffix(b"\n")
        .and_then(|header| header.strip_prefix(id.as_bytes()))
        .and_then(|rest| rest.strip_prefix(b" blob "))
        .filter(|size| !size.is_empty() && size.iter().all(u8::is_ascii_digit))
        .and_then(|size| std::str::from_utf8(size).ok()?.parse::<u64>().ok())
        .ok_or_else(|| {
            let shown = String::from_utf8_lossy(&header[..header.len().min(120)]).into_owned();
            format!("{BATCH}: {id}: the reply {:?}", shown.trim_end())
        })?;
    let sniffed = size.min(SNIFFED as u64);
    let mut bytes = Vec::new();
    let mut prefix = replies.by_ref().take(sniffed);
    prefix.read_to_end(&mut bytes).map_err(failed)?;
    if bytes.len() as u64 != sniffed {
        return Err(cut());
    }
    let rest = size - sniffed;
    let text = if bytes.contains(&0) {
        let mut body = replies.by_ref().take(rest);
        let dropped = io::copy(&mut body, &mut io::sink()).map_err(failed)?;
        (dropped == rest).then_some(None)
    } else {
        let room = usize::try_from(rest).ok();
        let Some(room) = room.filter(|&room| bytes.try_reserve_exact(room).is_ok()) else {
            return Err(format!(
                "{BATCH}: {id}: no memory holds the object's {size} bytes"
            ));
        };
        let mut body = replies.by_ref().take(rest);
        let read = body.read_to_end(&mut bytes).map_err(failed)?;
        (read == room).then_some(Some(bytes))
    };
    let mut end = [0];
    match (text, replies.read_exact(&mut end)) {
        (Some(text), Ok(())) if end == *b"\n" => Ok(text),
        _ => Err(cut()),
    }
}

/// `said` reads Git's standard error to its end. It returns the first [`SAID`] bytes and whether
/// a line starts with `error:` or `fatal:`, also behind those bytes.
fn said(errors: &mut impl Read) -> io::Result<(Vec<u8>, bool)> {
    let mut errors = BufReader::new(errors);
    let (mut kept, mut told, mut starts) = (Vec::new(), false, true);
    let mut piece = Vec::new();
    loop {
        piece.clear();
        let mut line = errors.by_ref().take(4096);
        if line.read_until(b'\n', &mut piece)? == 0 {
            return Ok((kept, told));
        }
        told |= starts && (piece.starts_with(b"error:") || piece.starts_with(b"fatal:"));
        starts = piece.ends_with(b"\n");
        let room = SAID.saturating_sub(kept.len()).min(piece.len());
        kept.extend_from_slice(&piece[..room]);
    }
}

/// `texts` asks one `git cat-file --batch` for each object of `ids` and calls `each` with an
/// object's index and bytes as its reply arrives, in order, so the tool holds one object at a
/// time. An object that [`reply`] reads as binary gets no call.
///
/// # Errors
///
/// `texts` returns one sentence where the child fails to start or exits with a failure, where a
/// reply has another form than `<id> blob <size>`, the bytes and a line feed, where bytes follow
/// the last reply, and where Git writes a line that starts with `error:` or `fatal:`.
/// `texts` waits for Git with no limit of its own: the workflow's job limit and the caller's
/// interrupt end a Git that stalls.
pub fn texts(
    start: Start<'_>,
    ids: &[&str],
    each: &mut dyn FnMut(usize, &[u8]),
) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let failed = |error: io::Error| format!("{BATCH}: {error}");
    let mut child = start(&["cat-file", "--batch"], true).map_err(failed)?;
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut input), Some(replies), Some(mut errors)) = pipes else {
        return Err(format!("{BATCH}: the child holds no pipe"));
    };
    let asked: Vec<u8> = ids.iter().flat_map(|id| id.bytes().chain(*b"\n")).collect();
    let asking = thread::spawn(move || {
        let written = input.write_all(&asked);
        drop(input);
        written
    });
    let saying = thread::spawn(move || said(&mut errors));
    let mut replies = BufReader::new(replies);
    let mut read = || -> Result<(), String> {
        for (at, id) in ids.iter().enumerate() {
            if let Some(bytes) = reply(&mut replies, id)? {
                each(at, &bytes);
            }
        }
        let mut more = [0];
        match replies.read(&mut more) {
            Ok(0) => Ok(()),
            Ok(_) => Err(format!("{BATCH}: bytes follow the last reply")),
            Err(error) => Err(failed(error)),
        }
    };
    let read = read();
    drop(replies);
    if read.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(failed)?;
    let written = asking
        .join()
        .map_err(|_| format!("{BATCH}: the writer panicked"))?;
    let said = saying
        .join()
        .map_err(|_| format!("{BATCH}: the reader of standard error panicked"))?;
    let said = said.map_err(failed);
    let words = |said: &[u8]| String::from_utf8_lossy(said).trim().to_owned();
    if let Err(sentence) = read {
        return Err(match said.as_ref().map(|(kept, _)| words(kept)) {
            Ok(said) if !said.is_empty() => format!("{sentence}; {BATCH}: {said}"),
            _ => sentence,
        });
    }
    let (kept, told) = said?;
    written.map_err(failed)?;
    if !status.success() || told {
        return Err(format!("{BATCH}: {status}: {}", words(&kept)));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
