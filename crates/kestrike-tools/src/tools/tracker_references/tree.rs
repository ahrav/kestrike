//! The files of one tree and their bytes, read from Git's object store.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::thread;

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
                Err(_) => None,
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

/// `frozen` returns the entries of `frozen_paths` in the project file that `listed` holds, and
/// none where the tree holds no project file.
pub fn frozen(start: Start<'_>, listed: &[Entry]) -> Result<Vec<Vec<u8>>, String> {
    let Some(project) = listed.iter().find(|entry| entry.path == PROJECT) else {
        return Ok(Vec::new());
    };
    let bytes = texts(start, &[project.id.as_str()])?;
    let source = Text::from_os(std::ffi::OsStr::from_bytes(&bytes[0]));
    Ok(yaml_list(&source, "frozen_paths", None)
        .iter()
        .filter_map(Text::to_os)
        .map(|entry| super::bytes_of(&entry).to_vec())
        .collect())
}

/// `texts` returns the bytes of each object of `ids`, in order, from one `git cat-file --batch`.
pub fn texts(start: Start<'_>, ids: &[&str]) -> Result<Vec<Vec<u8>>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let failed = |error: std::io::Error| format!("{BATCH}: {error}");
    let mut child = start(&["cat-file", "--batch"], true).map_err(failed)?;
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut input), Some(replies), Some(mut errors)) = pipes else {
        return Err(format!("{BATCH}: the child holds no pipe"));
    };
    let asked: Vec<u8> = ids
        .iter()
        .flat_map(|id| id.bytes().chain([b'\n']))
        .collect();
    let asking = thread::spawn(move || {
        let written = input.write_all(&asked);
        drop(input);
        written
    });
    let saying = thread::spawn(move || {
        let mut said = Vec::new();
        let _ = errors.read_to_end(&mut said);
        said
    });
    let mut replies = BufReader::new(replies);
    let mut read = || -> Result<Vec<Vec<u8>>, String> {
        let mut texts = Vec::with_capacity(ids.len());
        for id in ids {
            let mut header = Vec::new();
            replies.read_until(b'\n', &mut header).map_err(failed)?;
            let header = String::from_utf8_lossy(&header);
            let mut fields = header.trim_end().split(' ');
            let size = match (fields.next(), fields.next(), fields.next()) {
                (Some(named), Some("blob"), Some(size)) if named == *id => size.parse::<usize>(),
                _ => return Err(format!("{BATCH}: {id}: the reply {:?}", header.trim_end())),
            };
            let size = size.map_err(|error| format!("{BATCH}: {id}: {error}"))?;
            let mut bytes = vec![0; size + 1];
            replies.read_exact(&mut bytes).map_err(failed)?;
            if bytes.pop() != Some(b'\n') {
                return Err(format!("{BATCH}: {id}: no line end follows the object"));
            }
            texts.push(bytes);
        }
        Ok(texts)
    };
    let texts = read();
    drop(replies);
    if texts.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(failed)?;
    let written = asking
        .join()
        .map_err(|_| format!("{BATCH}: the writer panicked"))?;
    let said = saying.join().unwrap_or_default();
    let texts = texts?;
    written.map_err(failed)?;
    if !status.success() {
        let said = String::from_utf8_lossy(&said);
        return Err(format!("{BATCH}: {status}: {}", said.trim()));
    }
    Ok(texts)
}
