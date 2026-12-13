//! The files of one tree and their bytes, read from Git's object store.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::thread;

use super::rule::SNIFFED;
use crate::chaos_contract::project::yaml_list;
use crate::text::Text;
use crate::tools::no_python::{Start, is_object_id, output};

/// The chaos contract's project file, whose `frozen_paths` the rule leaves unread.
const PROJECT: &[u8] = b"chaos/project.yaml";

const BATCH: &str = "git cat-file --batch";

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

/// `regular` holds for the two modes of a regular file. A symbolic link and a submodule hold no
/// text of the tree.
fn regular(mode: &[u8]) -> bool {
    matches!(mode, b"100644" | b"100755")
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

/// `entries` lists the regular files of `mode`'s tree in Git's order. A path of the index with a
/// conflict is listed once, at the lowest stage it holds.
pub fn entries(start: Start<'_>, mode: &Mode) -> Result<Vec<Entry>, String> {
    match mode {
        Mode::Commit(id) => {
            let args = ["ls-tree", "-r", "-z", "--full-tree", id.as_str()];
            let mut listed = Vec::new();
            for line in output(start, &args)?.split(|&byte| byte == 0) {
                if line.is_empty() {
                    continue;
                }
                let fields = line.iter().position(|&byte| byte == b'\t');
                let (head, path) = fields
                    .map(|at| (&line[..at], &line[at + 1..]))
                    .ok_or_else(|| record(&args, line))?;
                let mut head = head.split(|&byte| byte == b' ');
                let (Some(mode), Some(kind), Some(id), None) =
                    (head.next(), head.next(), head.next(), head.next())
                else {
                    return Err(record(&args, line));
                };
                if kind == b"blob" && regular(mode) {
                    let id = id_of(id).ok_or_else(|| record(&args, line))?;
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
                    Some(
                        names
                            .split(|&byte| byte == 0)
                            .filter(|name| !name.is_empty())
                            .map(<[u8]>::to_vec)
                            .collect(),
                    )
                }
                Err(_) if unborn(start) => None,
                Err(sentence) => return Err(sentence),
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
            let mut listed: Vec<Entry> = Vec::new();
            for line in output(start, &args)?.split(|&byte| byte == 0) {
                if line.is_empty() {
                    continue;
                }
                let fields = line.iter().position(|&byte| byte == b'\t');
                let (head, path) = fields
                    .map(|at| (&line[..at], &line[at + 1..]))
                    .ok_or_else(|| record(&args, line))?;
                let mut head = head.split(|&byte| byte == b' ');
                let (Some(mode), Some(id), Some(_stage), None) =
                    (head.next(), head.next(), head.next(), head.next())
                else {
                    return Err(record(&args, line));
                };
                if !regular(mode) || listed.last().is_some_and(|last| last.path == path) {
                    continue;
                }
                let judged = changed
                    .as_ref()
                    .is_none_or(|changed| changed.contains(path));
                if judged || path == PROJECT {
                    let id = id_of(id).ok_or_else(|| record(&args, line))?;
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
/// before its first commit.
fn unborn(start: Start<'_>) -> bool {
    let named = output(start, &["symbolic-ref", "-q", "HEAD"]);
    named.is_ok_and(|name| {
        let name = String::from_utf8_lossy(&name);
        output(start, &["show-ref", "--verify", "--quiet", name.trim_end()]).is_err()
    })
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
    replies.read_until(b'\n', &mut header).map_err(failed)?;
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

/// `texts` asks one `git cat-file --batch` for each object of `ids` and calls `each` with an
/// object's index and bytes as its reply arrives, in order, so the tool holds one object at a
/// time. An object that [`reply`] reads as binary gets no call.
///
/// # Errors
///
/// `texts` returns one sentence where the child fails to start or exits with a failure, where a
/// reply has another form than `<id> blob <size>`, the bytes and a line feed, where bytes follow
/// the last reply, and where Git writes a line that starts with `error:` or `fatal:`.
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
    let saying = thread::spawn(move || {
        let mut said = Vec::new();
        errors.read_to_end(&mut said).map(|_| said)
    });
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
        return Err(match said.as_deref().map(words) {
            Ok(said) if !said.is_empty() => format!("{sentence}; {BATCH}: {said}"),
            _ => sentence,
        });
    }
    let said = said?;
    written.map_err(failed)?;
    let told = String::from_utf8_lossy(&said)
        .lines()
        .any(|line| line.starts_with("error:") || line.starts_with("fatal:"));
    if !status.success() || told {
        return Err(format!("{BATCH}: {status}: {}", words(&said)));
    }
    Ok(())
}
