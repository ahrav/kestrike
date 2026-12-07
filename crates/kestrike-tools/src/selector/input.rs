//! [`read`] gives the text of a regular file of at most [`READ_BYTES`] bytes, or a refusal with
//! [`TOOL_FAILURE`] whose reason starts with `unreadable input <path>: `.
//!
//! [`read`] opens the path it is given once, read-only, with `O_NOFOLLOW`, `O_NONBLOCK` and `O_CLOEXEC`.
//! A symlink at the last component fails the open. A FIFO opens without a writer, and [`read`] refuses it
//! before reading. Path resolution follows symlinks in directory components, so [`read`] trusts those
//! directories. On the open descriptor, [`read`] takes its status, refuses `not a regular file`, refuses
//! `over <bound> bytes` before reading, reads through [`in_blocks`], and refuses `it grew while it was
//! read` if more than `size` bytes arrive. If the file ends early, [`read`] keeps the bytes it received.
//! [`read`] then closes the descriptor, and a close error takes precedence over the result of the checks
//! and the read. On success, [`read`] decodes the bytes as UTF-8, replaces `\r\n` and then `\r` with `\n`,
//! and removes the terminal control sequences of [`without_ansi`] in one pass.

use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::summaries::{Error, Refusal, TOOL_FAILURE};
use crate::fixtures::close;
use crate::text::{self, Text, text};

/// The size in bytes of the largest file that [`read`] returns.
pub const READ_BYTES: u64 = 256 << 20;

/// The block size of [`in_blocks`] for a file whose status gives a block size of 1 byte or less.
const DEFAULT_BLOCK: usize = 8192;

type Reader<'a> = Box<dyn Read + 'a>;

/// # Errors
///
/// [`Error::Refused`] with [`TOOL_FAILURE`]: `unreadable input <path>: ` and the error of the open, the
/// status, the read, the close or the decoding, or `not a regular file`, `over 268435456 bytes` or `it grew
/// while it was read`.
pub fn read(path: &Path) -> Result<Text, Error> {
    read_within(path, READ_BYTES)
}

/// `read_within` applies `bound` where [`read`] applies [`READ_BYTES`].
fn read_within(path: &Path, bound: u64) -> Result<Text, Error> {
    read_through(path, bound, |file| Box::new(file), close)
}

/// `read_through` reads the open file through the reader that `through` makes of it and closes the file
/// through `closing`. [`read_within`] supplies the file itself as the reader and `close` as `closing`.
fn read_through(
    path: &Path,
    bound: u64,
    through: impl for<'a> FnOnce(&'a File) -> Reader<'a>,
    closing: impl FnOnce(File) -> io::Result<()>,
) -> Result<Text, Error> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| unreadable(path, error))?;
    let outcome = bytes_of(path, &file, bound, through);
    let bytes = closed(path, outcome, closing(file))?;
    let decoded = String::from_utf8(bytes).map_err(|error| unreadable(path, error.utf8_error()))?;
    Ok(Text::from(without_ansi(text::newlines(decoded))))
}

/// `without_ansi` removes, left to right, each match of the pattern `\x1b\[[0-9;?]*[ -/]*[@-~]`: a
/// terminal control sequence, the form of Cargo's colors. The pattern's three classes are disjoint, so the
/// greedy scan of [`ansi_length`] finds the match a backtracking search finds, and every match starts at
/// an `ESC`.
fn without_ansi(text: String) -> String {
    let Some(first) = text.find('\x1b') else {
        return text;
    };
    let mut out = String::with_capacity(text.len());
    let (mut kept, mut from) = (0, first);
    while let Some(found) = text[from..].find('\x1b') {
        let start = from + found;
        match ansi_length(&text.as_bytes()[start..]) {
            Some(length) => {
                out.push_str(&text[kept..start]);
                kept = start + length;
                from = kept;
            }
            None => from = start + 1,
        }
    }
    out.push_str(&text[kept..]);
    out
}

/// `ansi_length` returns the length of the control sequence at the start of `bytes`, whose first byte is
/// `ESC`. Each byte of a sequence is ASCII, so its end falls on a character boundary.
fn ansi_length(bytes: &[u8]) -> Option<usize> {
    if bytes.get(1) != Some(&b'[') {
        return None;
    }
    let mut end = 2;
    while matches!(bytes.get(end), Some(b'0'..=b'9' | b';' | b'?')) {
        end += 1;
    }
    while matches!(bytes.get(end), Some(b' '..=b'/')) {
        end += 1;
    }
    matches!(bytes.get(end), Some(b'@'..=b'~')).then_some(end + 1)
}

/// `bytes_of` refuses the file if the read yields more bytes than the size its status reports.
fn bytes_of<'a>(
    path: &Path,
    file: &'a File,
    bound: u64,
    through: impl FnOnce(&'a File) -> Reader<'a>,
) -> Result<Vec<u8>, Error> {
    let status = file.metadata().map_err(|error| unreadable(path, error))?;
    if !status.is_file() {
        return Err(refused(path, "not a regular file"));
    }
    let size = status.len();
    if size > bound {
        return Err(refused(path, &format!("over {bound} bytes")));
    }
    let block = block_of(path, status.blksize())?;
    let mut bytes = Vec::new();
    let wanted =
        usize::try_from(size.saturating_add(1)).map_err(|error| unreadable(path, error))?;
    bytes
        .try_reserve_exact(wanted)
        .map_err(|error| unreadable(path, error))?;
    in_blocks(&mut through(file), wanted, block, &mut bytes)
        .map_err(|error| unreadable(path, error))?;
    if u64::try_from(bytes.len()).map_or(true, |read| read > size) {
        return Err(refused(path, "it grew while it was read"));
    }
    Ok(bytes)
}

/// `block_of` gives the block size of [`in_blocks`] for the `reported` block size of a file's status, and
/// refuses a block size past [`READ_BYTES`] before [`in_blocks`] zeroes a buffer of that size.
fn block_of(path: &Path, reported: u64) -> Result<usize, Error> {
    if reported > READ_BYTES {
        let words = format!("a block of {reported} bytes, over {READ_BYTES} bytes");
        return Err(refused(path, &words));
    }
    Ok(usize::try_from(reported)
        .ok()
        .filter(|&block| block > 1)
        .unwrap_or(DEFAULT_BLOCK))
}

/// `in_blocks` appends at most `wanted` bytes of `reader` to `bytes`, whose capacity holds them. While
/// `wanted` leaves at least `block` bytes to read, each request asks for the largest multiple of `block`
/// that the bytes left hold. The rest goes through a buffer of `block` bytes, each request asking for the
/// buffer's unfilled part. `in_blocks` stops on a zero-byte read and retries reads that return
/// `io::ErrorKind::Interrupted`.
fn in_blocks(
    reader: &mut impl Read,
    wanted: usize,
    block: usize,
    bytes: &mut Vec<u8>,
) -> io::Result<()> {
    let mut filled = bytes.len();
    bytes.resize(wanted, 0);
    let mut ended = false;
    while !ended && wanted - filled >= block {
        let left = wanted - filled;
        let got = retried(|| reader.read(&mut bytes[filled..filled + left - left % block]));
        match got {
            Ok(0) => ended = true,
            Ok(got) => filled += got,
            Err(error) => {
                bytes.truncate(filled);
                return Err(error);
            }
        }
    }
    bytes.truncate(filled);
    if ended {
        return Ok(());
    }
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(block)
        .map_err(|error| io::Error::new(io::ErrorKind::OutOfMemory, error))?;
    buffer.resize(block, 0);
    let mut filled = 0;
    while bytes.len() < wanted && filled < block {
        let got = retried(|| reader.read(&mut buffer[filled..]))?;
        if got == 0 {
            break;
        }
        let kept = got.min(wanted - bytes.len());
        bytes.extend_from_slice(&buffer[filled..filled + kept]);
        filled += got;
    }
    Ok(())
}

fn retried(mut read: impl FnMut() -> io::Result<usize>) -> io::Result<usize> {
    loop {
        match read() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

fn closed(
    path: &Path,
    outcome: Result<Vec<u8>, Error>,
    close: io::Result<()>,
) -> Result<Vec<u8>, Error> {
    match close {
        Ok(()) => outcome,
        Err(error) => Err(unreadable(path, error)),
    }
}

fn unreadable(path: &Path, error: impl Display) -> Error {
    refused(path, &error.to_string())
}

fn refused(path: &Path, words: &str) -> Error {
    Error::Refused(Refusal::new(
        TOOL_FAILURE,
        text!("unreadable input ", path, ": ", words),
    ))
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
