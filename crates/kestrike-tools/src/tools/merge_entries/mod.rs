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
//! stays, written with markers of SIZE bytes (7 where the command line names none), its three parts and
//! the labels the command line names.
//!
//! Invariants owned by this module:
//!
//! - A joined conflict holds each line either side added, a line both sides added once.
//! - A conflict whose base part holds a line stays a conflict: there a side changed or removed a line
//!   that the other side changed or removed too, and the two versions are for a reader to settle.
//! - The markers the tool reads are the inner run's own: that run writes markers one byte longer than
//!   the longest run of a marker byte that opens a line of a version.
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

/// The marker length of the inner run over `versions`: one byte more than the longest run of `<`, `|`,
/// `=` or `>` that opens one of their lines, and [`SIZE`] at least.
fn inner(versions: [&[u8]; 3]) -> usize {
    let mut longest = SIZE - 1;
    for text in versions {
        for line in text.split(|&byte| byte == b'\n') {
            if let Some(&byte @ (b'<' | b'|' | b'=' | b'>')) = line.first() {
                longest = longest.max(line.iter().take_while(|&&next| next == byte).count());
            }
        }
    }
    longest + 1
}

/// Whether `line` is a marker of the inner run: `size` bytes of `byte`, then a space, a line end or
/// nothing.
fn marks(line: &[u8], byte: u8, size: usize) -> bool {
    line.len() >= size
        && line[..size].iter().all(|&found| found == byte)
        && matches!(line.get(size), None | Some(b' ' | b'\n' | b'\r'))
}

/// The inner run's output as its pieces in order, read by markers of `size` bytes. `None` for an output
/// whose last conflict lacks one of its four markers.
fn pieces(merged: &[u8], size: usize) -> Option<Vec<Piece<'_>>> {
    let mut found = Vec::new();
    let mut open: Option<(Hunk<'_>, u8)> = None;
    let (mut text, mut at) = (0, 0);
    for line in merged.split_inclusive(|&byte| byte == b'\n') {
        let start = at;
        at += line.len();
        match &mut open {
            None if marks(line, b'<', size) => {
                if text < start {
                    found.push(Piece::Text(&merged[text..start]));
                }
                open = Some((Hunk::default(), b'<'));
            }
            None => {}
            Some((_, part @ b'<')) if marks(line, b'|', size) => *part = b'|',
            Some((_, part @ b'|')) if marks(line, b'=', size) => *part = b'=',
            Some((_, b'=')) if marks(line, b'>', size) => {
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

/// The output of `git merge-file -p --diff3` over the three files, with markers of `size` bytes.
///
/// # Errors
///
/// The text of the failure where Git did not start or exited outside 0 to 127, the statuses with which
/// it counts the conflicts of a merge it made.
fn merged(files: [&OsStr; 3], size: usize) -> Result<Vec<u8>, String> {
    let [base, ours, theirs] = files;
    let size = format!("--marker-size={size}");
    let args = ["merge-file", "-p", "--diff3", &size].map(OsString::from);
    let args: Vec<&OsStr> = (args.iter().map(OsString::as_os_str))
        .chain([ours, base, theirs])
        .collect();
    let child = output(&caller_environ(), &args).map_err(|error| error.to_string())?;
    if matches!(child.status.code(), Some(0..=127)) {
        return Ok(child.stdout);
    }
    let said = String::from_utf8_lossy(&child.stderr);
    Err(format!("git merge-file: {}", said.trim()))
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
    let (files, rest) = match args {
        [base, ours, theirs, rest @ ..] if matches!(rest.len(), 0 | 1 | 4) => {
            ([base, ours, theirs].map(OsString::as_os_str), rest)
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
    let mut versions = [const { Vec::new() }; 3];
    for (version, file) in versions.iter_mut().zip(files) {
        match std::fs::read(file) {
            Ok(text) => *version = text,
            Err(error) => {
                return said(&format!("{}: {error}", Path::new(file).display()), FAILED);
            }
        }
    }
    let markers = inner(versions.each_ref().map(Vec::as_slice));
    let run = match merged(files, markers) {
        Ok(run) => run,
        Err(error) => return said(&error, FAILED),
    };
    let Some(pieces) = pieces(&run, markers) else {
        return said("git merge-file: a conflict's markers do not close", FAILED);
    };
    let (text, left) = written(&pieces, size, labels);
    match std::fs::write(files[1], text) {
        Ok(()) => u8::from(left),
        Err(error) => said(
            &format!("{}: {error}", Path::new(files[1]).display()),
            FAILED,
        ),
    }
}
