//! `merge-entries BASE OURS THEIRS [SIZE [BASE-LABEL OURS-LABEL THEIRS-LABEL]]` is a Git merge driver for a
//! file whose lines are entries that each change adds at the end of a section, as `docs/DECISIONS.md`
//! holds its decisions. `.gitattributes` names the driver `entries` for that file, and a clone that
//! defines `merge.entries.driver` starts this tool with the three versions Git wrote to files
//! (`%O %A %B`), the marker length (`%L`) and the three conflict labels (`%S %X %Y`).
//!
//! The tool merges the three files as `git merge-file --diff3` does and judges each conflict that run
//! leaves. Where the base holds no line at the conflict's place, both sides only added lines there, and
//! the tool joins them: the lines THEIRS added, then each line OURS added that THEIRS did not add as
//! well. The file's rule adds a new entry at the end, and the side merged in holds the entries that
//! landed, so a branch that takes the landing branch keeps its own entries last. Every other conflict
//! stays, written with markers of SIZE bytes (7 where none is given), its three parts and the labels.
//!
//! Invariants owned by this module:
//!
//! - A joined conflict loses no line: the result holds each line either side added, a line both sides
//!   added once.
//! - A conflict whose base part holds a line is never joined: there a side changed or removed a line
//!   that the other side changed or removed too, and the two versions are left for a reader to settle.
//! - Exit 0 means OURS holds a merge with no conflict left and exit 1 one with a marked conflict. Exit 2
//!   is a command line of another form and exit 129 any other failure, and the tool writes OURS only
//!   once it holds the whole merge. Git reads a status above 128 as a failed merge of the path and any
//!   lower one as a conflict.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::git::{caller_environ, output};
use crate::stream::emit;

pub const NAME: &str = "merge-entries";

#[cfg(test)]
mod tests;

const USAGE: &str =
    "usage: merge-entries BASE OURS THEIRS [SIZE [BASE-LABEL OURS-LABEL THEIRS-LABEL]]";

/// Marker length of the inner `git merge-file` run, longer than the opening run of `<`, `|`, `=` or `>`
/// of any line an entry file is written with, so the tool tells that run's markers from the files' lines.
const INNER: usize = 47;

/// Marker length of the conflicts the tool leaves where the command line names none, Git's default.
const SIZE: usize = 7;

/// A status above 128, which Git reads as a failed merge of the path.
const FAILED: u8 = 129;

/// One conflict of the inner run: the lines each side holds at its place, line ends included.
#[derive(Default)]
struct Hunk<'m> {
    ours: Vec<&'m [u8]>,
    base: Vec<&'m [u8]>,
    theirs: Vec<&'m [u8]>,
}

/// A stretch of the inner run's output: lines outside every conflict, or one conflict.
enum Piece<'m> {
    Text(&'m [u8]),
    Conflict(Hunk<'m>),
}

/// Whether `line` is a marker of the inner run: `INNER` bytes of `byte`, then a space, a line end or
/// nothing.
fn marks(line: &[u8], byte: u8) -> bool {
    line.len() >= INNER
        && line[..INNER].iter().all(|&found| found == byte)
        && matches!(line.get(INNER), None | Some(b' ' | b'\n' | b'\r'))
}

/// The inner run's output as its pieces in order, or `None` where a conflict's four markers do not
/// follow one another to its end.
fn pieces(merged: &[u8]) -> Option<Vec<Piece<'_>>> {
    let mut found = Vec::new();
    let mut open: Option<(Hunk<'_>, u8)> = None;
    let (mut text, mut at) = (0, 0);
    for line in merged.split_inclusive(|&byte| byte == b'\n') {
        let start = at;
        at += line.len();
        match &mut open {
            None if marks(line, b'<') => {
                if text < start {
                    found.push(Piece::Text(&merged[text..start]));
                }
                open = Some((Hunk::default(), b'<'));
            }
            None => {}
            Some((_, part @ b'<')) if marks(line, b'|') => *part = b'|',
            Some((_, part @ b'|')) if marks(line, b'=') => *part = b'=',
            Some((_, b'=')) if marks(line, b'>') => {
                found.push(Piece::Conflict(open.take()?.0));
                text = at;
            }
            Some((hunk, b'<')) => hunk.ours.push(line),
            Some((hunk, b'|')) => hunk.base.push(line),
            Some((hunk, _)) => hunk.theirs.push(line),
        }
    }
    if open.is_some() {
        return None;
    }
    if text < merged.len() {
        found.push(Piece::Text(&merged[text..]));
    }
    Some(found)
}

/// `line` without its line feed.
fn entry(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").unwrap_or(line)
}

/// The lines that stand for `hunk` where both sides only added lines: THEIRS' lines, then each of OURS'
/// that THEIRS lacks. `None` where the base holds a line at the conflict's place.
fn joined<'m>(hunk: &Hunk<'m>) -> Option<Vec<&'m [u8]>> {
    if !hunk.base.is_empty() {
        return None;
    }
    let added: Vec<&[u8]> = hunk.theirs.iter().map(|line| entry(line)).collect();
    let own = (hunk.ours.iter()).filter(|ours| !added.contains(&entry(ours)));
    Some(hunk.theirs.iter().chain(own).copied().collect())
}

/// Appends `lines` to `text`, behind a line feed where `text` ends inside a line.
fn extend(text: &mut Vec<u8>, lines: &[u8]) {
    if !lines.is_empty() && !text.is_empty() && !text.ends_with(b"\n") {
        text.push(b'\n');
    }
    text.extend_from_slice(lines);
}

/// The output of `git merge-file -p --diff3` over the three files, with markers of [`INNER`] bytes, and
/// the conflicts its status counts, which Git caps at 127.
///
/// # Errors
///
/// The text of the failure where Git did not start or exited outside 0 to 127.
fn merged(base: &OsStr, ours: &OsStr, theirs: &OsStr) -> Result<(Vec<u8>, usize), String> {
    let size = format!("--marker-size={INNER}");
    let args = ["merge-file", "-p", "--diff3", &size].map(OsString::from);
    let args: Vec<&OsStr> = (args.iter().map(OsString::as_os_str))
        .chain([ours, base, theirs])
        .collect();
    let child = output(&caller_environ(), &args).map_err(|error| error.to_string())?;
    match child.status.code().map(usize::try_from) {
        Some(Ok(conflicts @ 0..=127)) => Ok((child.stdout, conflicts)),
        _ => {
            let said = String::from_utf8_lossy(&child.stderr);
            Err(format!("git merge-file: {}", said.trim()))
        }
    }
}

/// The merge of `pieces` and whether a conflict is left in it: each conflict that [`joined`] takes by
/// its lines, each other by its three parts between markers of `size` bytes with `labels` behind them.
fn written(pieces: &[Piece<'_>], size: usize, labels: [&[u8]; 3]) -> (Vec<u8>, bool) {
    let [base, ours, theirs] = labels;
    let mut text = Vec::new();
    let mut left = false;
    let mark = |text: &mut Vec<u8>, byte: u8, label: &[u8]| {
        let mut line = vec![byte; size];
        if !label.is_empty() {
            line.push(b' ');
            line.extend_from_slice(label);
        }
        line.push(b'\n');
        extend(text, &line);
    };
    for piece in pieces {
        match piece {
            Piece::Text(lines) => extend(&mut text, lines),
            Piece::Conflict(hunk) => match joined(hunk) {
                Some(lines) => lines.iter().for_each(|line| extend(&mut text, line)),
                None => {
                    left = true;
                    mark(&mut text, b'<', ours);
                    hunk.ours.iter().for_each(|line| extend(&mut text, line));
                    mark(&mut text, b'|', base);
                    hunk.base.iter().for_each(|line| extend(&mut text, line));
                    mark(&mut text, b'=', b"");
                    hunk.theirs.iter().for_each(|line| extend(&mut text, line));
                    mark(&mut text, b'>', theirs);
                }
            },
        }
    }
    (text, left)
}

/// `run` merges the files `args` names as the module's text states, writes the merge over OURS and
/// returns the status that text gives it.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let said = |line: &str, code: u8| {
        let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {line}\n"));
        code
    };
    let (base, ours, theirs, rest) = match args {
        [base, ours, theirs, rest @ ..] if matches!(rest.len(), 0 | 1 | 4) => {
            (base, ours, theirs, rest)
        }
        _ => return said(USAGE, 2),
    };
    let size = match rest.first().map(|size| size.to_str().map(str::parse)) {
        None => SIZE,
        Some(Some(Ok(size @ 1..=4096))) => size,
        Some(_) => return said(USAGE, 2),
    };
    let labels = match rest {
        [_, base, ours, theirs] => [base, ours, theirs].map(|label| label.as_bytes()),
        _ => [b"".as_slice(); 3],
    };
    let (inner, conflicts) = match merged(base, ours, theirs) {
        Ok(run) => run,
        Err(error) => return said(&error, FAILED),
    };
    // The status counts every conflict below its cap, so a count that differs from the markers' is a
    // line of a version that reads as a marker of the inner run.
    let pieces = pieces(&inner).filter(|pieces| {
        let marked = (pieces.iter())
            .filter(|piece| matches!(piece, Piece::Conflict(_)))
            .count();
        marked == conflicts || (conflicts == 127 && marked > conflicts)
    });
    let Some(pieces) = pieces else {
        return said(
            "git merge-file: the markers do not make the conflicts its status counts",
            FAILED,
        );
    };
    let (text, left) = written(&pieces, size, labels);
    match std::fs::write(ours, text) {
        Ok(()) => u8::from(left),
        Err(error) => said(&format!("{}: {error}", Path::new(ours).display()), FAILED),
    }
}
