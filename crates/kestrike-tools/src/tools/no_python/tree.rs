//! [`judged`] reads one tree out of Git and returns its faults by the rule.
//!
//! A tree is the index of a checkout or the tree of one commit. One Git child lists its entries
//! and one `git cat-file --batch` gives the bytes of each regular file, which the rule reads as
//! they arrive. Every record of a listing and every reply of the batch has the one form Git
//! writes, and a child that fails, a record of another form or a reply for another object is an
//! error with no verdict. The module names only the standard library, so the build script of
//! the package `no-python` compiles this file as the tool does.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin};

use super::left::LEFT;
use super::rule::{Finding, faults, findings};

/// `Start` starts `git` with the arguments it is given in the entry's environment and working
/// directory, with pipes as standard output and standard error. Standard input is a pipe where
/// the flag is set and the null device otherwise.
pub type Start<'a> = &'a dyn Fn(&[&str], bool) -> io::Result<Child>;

/// The tree an entry judges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tree<'a> {
    /// The index of the repository `Start` runs Git in, every stage of an unmerged path included.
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
/// the path for the index, and `<mode> <type> <id>`, a tab and the path for a commit. An entry
/// of mode 100644 or 100755 is a regular file.
fn entries(listing: &[u8], tree: Tree<'_>) -> Option<Vec<Entry>> {
    let Some(whole) = listing.strip_suffix(b"\0") else {
        return listing.is_empty().then(Vec::new);
    };
    let mut found = Vec::new();
    for record in whole.split(|&byte| byte == 0) {
        let tab = record.iter().position(|&byte| byte == b'\t')?;
        let (fields, path) = (&record[..tab], &record[tab + 1..]);
        let fields: Vec<&[u8]> = fields.split(|&byte| byte == b' ').collect();
        let (mode, id) = match (tree, fields.as_slice()) {
            (Tree::Staged, [mode, id, [b'0'..=b'3']]) => (mode, id),
            (Tree::Commit(_), [mode, kind, id]) if matches!(*kind, b"blob" | b"commit") => {
                (mode, id)
            }
            _ => return None,
        };
        let digits = mode.len() == 6 && mode.iter().all(u8::is_ascii_digit);
        if !digits || !is_object_id(id) || path.is_empty() {
            return None;
        }
        let regular = matches!(*mode, b"100644" | b"100755");
        found.push((path.to_vec(), regular.then(|| id.to_vec())));
    }
    Some(found)
}

/// `reply` reads one reply of `git cat-file --batch` for the blob `id`: the line `<id> blob
/// <size>`, that many bytes and one line feed.
fn reply(batch: &mut impl BufRead, id: &[u8]) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("git cat-file --batch: {error}");
    let mut header = Vec::new();
    batch.read_until(b'\n', &mut header).map_err(failed)?;
    let other = || {
        format!(
            "git cat-file --batch: the reply for the object {} is {:?}, which is not that \
             blob's header",
            String::from_utf8_lossy(id),
            String::from_utf8_lossy(&header)
        )
    };
    let size = header
        .strip_suffix(b"\n")
        .and_then(|line| line.strip_prefix(id))
        .and_then(|rest| rest.strip_prefix(b" blob "))
        .and_then(|size| std::str::from_utf8(size).ok())
        .filter(|size| size.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|size| size.parse::<usize>().ok())
        .ok_or_else(other)?;
    let ended = size.checked_add(1).ok_or_else(other)?;
    let mut held = vec![0; ended];
    batch.read_exact(&mut held).map_err(failed)?;
    if held.pop() != Some(b'\n') {
        return Err(other());
    }
    Ok(held)
}

/// `asked` writes each id and a line feed to the batch's standard input and closes it. A closed
/// pipe ends the writing with no error: the reader then meets the end of the replies early and
/// reports it.
fn asked(mut input: ChildStdin, ids: &[&[u8]]) -> io::Result<()> {
    for id in ids {
        let written = input.write_all(id).and_then(|()| input.write_all(b"\n"));
        match written {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            other => other?,
        }
    }
    Ok(())
}

/// `read` returns the findings of every entry of `tree`, in the listing's order.
///
/// # Errors
///
/// `read` returns one sentence where a Git child does not start, fails or cannot be read, where
/// `tree` names a commit by anything but a full object id, where a record of the listing has
/// another form than Git writes, and where the batch answers an id with anything but that blob
/// or writes a byte behind its last reply.
pub fn read(start: Start<'_>, tree: Tree<'_>) -> Result<Vec<Finding>, String> {
    let args: Vec<&str> = match tree {
        Tree::Staged => vec!["ls-files", "--stage", "-z"],
        Tree::Commit(id) if is_object_id(id.as_bytes()) => {
            vec!["ls-tree", "-r", "-z", "--full-tree", id]
        }
        Tree::Commit(id) => return Err(format!("{id:?} is no full object id")),
    };
    let listing = output(start, &args)?;
    let listed = entries(&listing, tree)
        .ok_or_else(|| format!("{}: a record has another form", shown(&args)))?;
    let ids: Vec<&[u8]> = listed.iter().filter_map(|(_, id)| id.as_deref()).collect();
    let failed = |error: io::Error| format!("git cat-file --batch: {error}");
    let mut child = start(&["cat-file", "--batch"], true).map_err(failed)?;
    let (input, replies) = (child.stdin.take(), child.stdout.take());
    let (Some(input), Some(replies)) = (input, replies) else {
        return Err("git cat-file --batch: the child holds no pipe".to_owned());
    };
    let mut replies = BufReader::new(replies);
    let mut found = Vec::new();
    let (written, answered) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| asked(input, &ids));
        let answered = (|| {
            for (path, id) in &listed {
                match id {
                    Some(id) => found.extend(findings(path, Some(&reply(&mut replies, id)?))),
                    None => found.extend(findings(path, None)),
                }
            }
            let mut rest = [0];
            match replies.read(&mut rest).map_err(failed)? {
                0 => Ok(()),
                _ => Err("git cat-file --batch: bytes follow the last reply".to_owned()),
            }
        })();
        // Dropping the reader closes the replies, so a writer that still holds ids meets a
        // closed pipe once Git exits and the join returns.
        drop(replies);
        (writer.join(), answered)
    });
    let done = child.wait_with_output().map_err(failed)?;
    let said = String::from_utf8_lossy(&done.stderr);
    // Git's own words stand behind a reply the reader refused, since a batch that fails ends its
    // replies early.
    answered.map_err(|sentence| match said.trim() {
        "" => sentence,
        said => format!("{sentence}; git cat-file --batch: {said}"),
    })?;
    match written {
        Ok(written) => written.map_err(failed)?,
        Err(_) => return Err("git cat-file --batch: the writing thread panicked".to_owned()),
    }
    if !done.status.success() {
        return Err(format!(
            "git cat-file --batch: {}: {}",
            done.status,
            said.trim()
        ));
    }
    Ok(found)
}

/// `judged` returns the faults of `tree` by the rule and the port list, one line each, and no
/// line for a tree that passes. Its errors are those of [`read`].
pub fn judged(start: Start<'_>, tree: Tree<'_>) -> Result<Vec<String>, String> {
    Ok(faults(&read(start, tree)?, LEFT))
}
