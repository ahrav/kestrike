//! [`read`] gives the text of a regular file of at most [`READ_BYTES`] bytes, or a refusal with
//! [`TOOL_FAILURE`] whose reason starts with `unreadable input <path>: `.
//!
//! [`read`] opens the path it is given once, read-only, with `O_NOFOLLOW`, `O_NONBLOCK` and `O_CLOEXEC`.
//! A symlink at the last component fails the open. A FIFO opens without a writer, and [`read`] refuses it
//! before reading. The open of a terminal device can make it the controlling terminal of a session leader
//! that has none, and [`read`] then refuses the device as `not a regular file`. Path resolution follows
//! symlinks in directory components, so [`read`] trusts those directories. [`read_walked`] uses the root
//! from [`anchored`]: [`walk::open`] refuses a symlink at every component below that root and opens the
//! file with `O_NOCTTY`. On the open descriptor,
//! [`read`] takes its status, refuses `not a regular file`, refuses `over <bound> bytes` before reading,
//! faults on a status block size in [`REFUSED_BLOCKS`] before it asks for a buffer,
//! reads through [`in_blocks`], and refuses `it grew while it was read` if more than `size` bytes arrive.
//! If the file ends early, [`read`] keeps the bytes it received. [`read`] then closes the descriptor, and a
//! close error takes precedence over the result of the checks and the read. On success, [`read`] decodes
//! the bytes as UTF-8, replaces `\r\n` and then `\r` with `\n`, and removes the terminal control sequences
//! of [`without_ansi`] in one pass. [`read_raw_walked`] walks as [`read_walked`] does and returns the
//! decoded bytes with neither change.
//!
//! The read holds a buffer of `size` and one byte and, where the file's bytes end short of a whole block,
//! a buffer of one block of at most [`READ_BYTES`]. A read that keeps fewer than half of its buffer's bytes
//! copies them into a buffer of their own length.

use std::alloc::{self, Layout};
use std::borrow::Cow;
use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::ops::RangeInclusive;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::summaries::{Error, Refusal, TOOL_FAILURE};
use crate::fixtures::close;
use crate::text::{self, Piece, Text, text};
use crate::verify_receipts::walk::{self, Unopened};

/// The size in bytes of the largest file that [`read`] returns.
pub const READ_BYTES: u64 = 256 << 20;

/// `Inputs` gives a judgment the text of the input at a path, owned or lent for `'a`.
pub type Inputs<'a> = dyn Fn(&Path) -> Result<Cow<'a, Text>, Error> + 'a;

/// The block size of [`in_blocks`] for a file whose status gives a block size of 1 byte or less.
const DEFAULT_BLOCK: usize = 8192;

/// The status block sizes that [`read`] refuses, each negative as a 32-bit signed count; `REFUSED_BLOCKS`
/// of `hit_gate::read` holds the same range.
const REFUSED_BLOCKS: RangeInclusive<i64> = 1 << 31..=(1 << 32) - 1;

/// # Errors
///
/// [`Error::Refused`] with [`TOOL_FAILURE`]: `unreadable input <path>: ` and the error of the open, the
/// status, the read, the close or the decoding, or `not a regular file`, `over 268435456 bytes` or `it grew
/// while it was read`. For a path that holds a NUL byte, the error of the open is the standard library's.
/// [`Error::Fault`]: `unreadable input <path>: a buffer of <bytes> bytes does not fit in memory` where the
/// allocator refuses one of the two buffers, and `unreadable input <path>: a block size of <block> bytes is
/// no length of a buffer` for a status block size from 2147483648 to 4294967295.
pub fn read(path: &Path) -> Result<Text, Error> {
    read_within(path, READ_BYTES)
}

/// `read_within` applies `bound` where [`read`] applies [`READ_BYTES`].
pub(crate) fn read_within(path: &Path, bound: u64) -> Result<Text, Error> {
    let reading = |mut file: &File, buffer: &mut [u8]| file.read(buffer);
    read_through(path, bound, true, reading, close)
}

/// `read_walked` reads `path` as [`read`] does and opens it with [`walk::open`] from the root that
/// [`anchored`] gives for `top` and `path`.
///
/// # Errors
///
/// `read_walked` shares the errors of [`read`]. After `unreadable input <path>: `, an open failure
/// reports `<link> is a symbolic link` with the path of the first linked component, `it names no
/// file below <root>` for a name with a `..` component or with no normal component, or the system's
/// error.
pub(super) fn read_walked(top: &Path, path: &Path) -> Result<Text, Error> {
    walked(top, path, true)
}

/// `read_plain_walked` reads as [`read_walked`] does and keeps every terminal control sequence of the
/// text.
pub(super) fn read_plain_walked(top: &Path, path: &Path) -> Result<Text, Error> {
    walked(top, path, false)
}

/// `read_raw_walked` opens `path` as [`read_walked`] does, holds the file to the same status and the
/// same bound, and returns its bytes as the UTF-8 they are: every line ending and every terminal
/// control sequence stays as the file holds it.
///
/// # Errors
///
/// `read_raw_walked` shares the errors of [`read_walked`].
pub(super) fn read_raw_walked(top: &Path, path: &Path) -> Result<String, Error> {
    let file = opened(top, path, &mut |_| {})?;
    let reading = |mut file: &File, buffer: &mut [u8]| file.read(buffer);
    decoded(file, path, READ_BYTES, reading, close)
}

/// `anchored` returns the root a walk of `path` starts at and the name it walks below that root. The
/// root is `top` for a `path` whose leading components are those of `top`, the root directory for
/// any other absolute path, and the working directory for any other relative path. An empty `top`
/// stands for the working directory.
fn anchored<'a>(top: &'a Path, path: &'a Path) -> (&'a Path, &'a Path) {
    if !top.as_os_str().is_empty()
        && let Ok(name) = path.strip_prefix(top)
    {
        return (top, name);
    }
    match path.strip_prefix("/") {
        Ok(name) => (Path::new("/"), name),
        Err(_) => (Path::new("."), path),
    }
}

fn walked(top: &Path, path: &Path, strip: bool) -> Result<Text, Error> {
    walked_with(top, path, strip, &mut |_| {})
}

fn walked_with(
    top: &Path,
    path: &Path,
    strip: bool,
    step: &mut dyn FnMut(&Path),
) -> Result<Text, Error> {
    let file = opened(top, path, step)?;
    let reading = |mut file: &File, buffer: &mut [u8]| file.read(buffer);
    read_open(file, path, READ_BYTES, strip, reading, close)
}

/// `opened` opens `path` through [`walk::open`] from the root that [`anchored`] gives for `top` and
/// `path`. It preserves path resolution semantics: a `path` ending in `/` or `/.` must resolve to a
/// directory.
fn opened(top: &Path, path: &Path, step: &mut dyn FnMut(&Path)) -> Result<File, Error> {
    let spelled = path.as_os_str().as_bytes();
    let directory = spelled.ends_with(b"/") || spelled.ends_with(b"/.");
    let (root, name) = anchored(top, path);
    let opened = walk::open(root, name, directory, step);
    opened.map_err(|unopened| match unopened {
        Unopened::Linked(link) => refused(path, text!(root.join(link), " is a symbolic link")),
        Unopened::Unnamed => refused(path, text!("it names no file below ", root)),
        Unopened::System(error) | Unopened::Status(error) | Unopened::Reopened(error) => {
            unreadable(path, error)
        }
    })
}

/// The fields of a file's status that [`bytes_of`] judges: whether the file is regular, its size and its
/// block size as [`MetadataExt::blksize`] gives it.
struct Status {
    regular: bool,
    size: u64,
    block: u64,
}

fn status_of(file: &File) -> io::Result<Status> {
    let status = file.metadata()?;
    Ok(Status {
        regular: status.is_file(),
        size: status.len(),
        block: status.blksize(),
    })
}

fn read_through(
    path: &Path,
    bound: u64,
    strip: bool,
    reading: impl FnMut(&File, &mut [u8]) -> io::Result<usize>,
    closing: impl FnOnce(File) -> io::Result<()>,
) -> Result<Text, Error> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| unreadable(path, error))?;
    read_open(file, path, bound, strip, reading, closing)
}

/// `read_open` gives the text of [`decoded`] with `\r\n` and `\r` read as `\n`. `strip` applies
/// [`without_ansi`].
fn read_open(
    file: File,
    path: &Path,
    bound: u64,
    strip: bool,
    reading: impl FnMut(&File, &mut [u8]) -> io::Result<usize>,
    closing: impl FnOnce(File) -> io::Result<()>,
) -> Result<Text, Error> {
    let lines = text::newlines(decoded(file, path, bound, reading, closing)?);
    Ok(Text::from(if strip { without_ansi(lines) } else { lines }))
}

/// `decoded` hands the open `file` and each buffer of [`in_blocks`] to `reading`, closes the file
/// through `closing` once [`bytes_of`] returns, whatever it returns, and decodes the bytes it kept
/// as UTF-8, with no change to one of them. `path` names the file in each error.
fn decoded(
    file: File,
    path: &Path,
    bound: u64,
    mut reading: impl FnMut(&File, &mut [u8]) -> io::Result<usize>,
    closing: impl FnOnce(File) -> io::Result<()>,
) -> Result<String, Error> {
    let outcome = status_of(&file)
        .map_err(|error| unreadable(path, error))
        .and_then(|status| bytes_of(path, &status, bound, |buffer| reading(&file, buffer)));
    if let Err(error) = closing(file) {
        return Err(unreadable(path, error));
    }
    String::from_utf8(outcome?).map_err(|error| unreadable(path, error.utf8_error()))
}

/// `normalized` gives a decoded text as [`read`] and [`read_bytes`] give it.
pub(super) fn normalized(decoded: String) -> Text {
    Text::from(without_ansi(text::newlines(decoded)))
}

/// `without_ansi` removes, left to right, each match of the pattern `\x1b\[[0-9;?]*[ -/]*[@-~]`: a
/// terminal control sequence, the form of Cargo's colors. The pattern's three classes are disjoint, so the
/// greedy scan of [`ansi_length`] finds the match a backtracking search finds, and every match starts at
/// an `ESC`. A text with no match comes back as it is; `kept` stays 0 until the first match, whose length
/// is at least 3.
fn without_ansi(text: String) -> String {
    let mut out = String::new();
    let (mut kept, mut from) = (0, 0);
    while let Some(found) = text[from..].find('\x1b') {
        let start = from + found;
        match ansi_length(&text.as_bytes()[start..]) {
            Some(length) => {
                if kept == 0 {
                    out.reserve(text.len());
                }
                out.push_str(&text[kept..start]);
                kept = start + length;
                from = kept;
            }
            None => from = start + 1,
        }
    }
    if kept == 0 {
        return text;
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

/// `bytes_of` keeps at most `status.size + 1` bytes from `reading` and refuses the file if it keeps more
/// than `status.size`. On `Failure::Memory`, `bytes_of` drops `bytes` before calling `unfit`.
fn bytes_of(
    path: &Path,
    status: &Status,
    bound: u64,
    mut reading: impl FnMut(&mut [u8]) -> io::Result<usize>,
) -> Result<Vec<u8>, Error> {
    if !status.regular {
        return Err(refused(path, "not a regular file"));
    }
    if status.size > bound {
        return Err(refused(path, format!("over {bound} bytes")));
    }
    let block = block_of(path, status.block)?;
    let wanted =
        usize::try_from(status.size.saturating_add(1)).map_err(|error| unreadable(path, error))?;
    let mut bytes = zeroed(wanted).ok_or_else(|| unfit(path, wanted))?;
    let filled = match in_blocks(&mut reading, &mut bytes, block) {
        Ok(filled) => filled,
        Err(Failure::Read(error)) => return Err(unreadable(path, error)),
        Err(Failure::Memory) => {
            drop(bytes);
            return Err(unfit(path, block));
        }
    };
    if u64::try_from(filled).map_or(true, |read| read > status.size) {
        return Err(refused(path, "it grew while it was read"));
    }
    bytes.truncate(filled);
    Ok(compacted(bytes))
}

/// `compacted` copies `bytes` into a new buffer of `bytes.len()` bytes when `bytes.len()` is under
/// `bytes.capacity() / 2` and the allocator grants the new buffer, and returns `bytes` itself otherwise.
fn compacted(bytes: Vec<u8>) -> Vec<u8> {
    if bytes.len() >= bytes.capacity() / 2 {
        return bytes;
    }
    let mut fitted = Vec::new();
    if fitted.try_reserve_exact(bytes.len()).is_err() {
        return bytes;
    }
    fitted.extend_from_slice(&bytes);
    fitted
}

/// `block_of` gives the block size of [`in_blocks`] for the `reported` block size of a file's status, a
/// signed count that reaches it with its sign extended: [`DEFAULT_BLOCK`] for a count of 1 or less, a
/// fault for a count in [`REFUSED_BLOCKS`], and otherwise the count, at most [`READ_BYTES`].
fn block_of(path: &Path, reported: u64) -> Result<usize, Error> {
    match reported.cast_signed() {
        ..=1 => Ok(DEFAULT_BLOCK),
        block if REFUSED_BLOCKS.contains(&block) => Err(Error::Fault(text!(
            "unreadable input ",
            path,
            ": ",
            format!("a block size of {reported} bytes is no length of a buffer").as_str(),
        ))),
        _ => Ok(usize::try_from(reported.min(READ_BYTES)).unwrap_or(DEFAULT_BLOCK)),
    }
}

/// [`in_blocks`] returns `Failure` for a failed read or for a refused allocation of the buffer of one
/// block.
enum Failure {
    Read(io::Error),
    Memory,
}

/// `in_blocks` fills `bytes` through `reading` and returns the count of bytes filled, which falls short of
/// `bytes.len()` where a read returns 0. While the unfilled part holds at least `block` bytes, each request
/// asks for the largest multiple of `block` that the unfilled part holds. The rest goes through a buffer of
/// `block` bytes, each request asking for the buffer's unfilled part, and `in_blocks` keeps at most the
/// unfilled part of `bytes`. `in_blocks` makes that buffer only where whole blocks leave bytes unfilled, and
/// retries reads that return `io::ErrorKind::Interrupted`.
fn in_blocks(
    reading: &mut impl FnMut(&mut [u8]) -> io::Result<usize>,
    bytes: &mut [u8],
    block: usize,
) -> Result<usize, Failure> {
    let wanted = bytes.len();
    let mut filled = 0;
    while wanted - filled >= block {
        let whole = (wanted - filled) / block * block;
        match retried(|| reading(&mut bytes[filled..filled + whole])).map_err(Failure::Read)? {
            0 => return Ok(filled),
            got => filled += got,
        }
    }
    if filled == wanted {
        return Ok(filled);
    }
    let mut buffer = zeroed(block).ok_or(Failure::Memory)?;
    let mut held = 0;
    while filled < wanted && held < block {
        let got = retried(|| reading(&mut buffer[held..])).map_err(Failure::Read)?;
        if got == 0 {
            break;
        }
        let kept = got.min(wanted - filled);
        bytes[filled..filled + kept].copy_from_slice(&buffer[held..held + kept]);
        filled += kept;
        held += got;
    }
    Ok(filled)
}

/// `zeroed` returns `length` zero bytes from one zeroed request of the global allocator, or `None` where the
/// layout of `length` bytes cannot be built or the allocator refuses it. A `length` of 0 gives an empty
/// vector with no request.
fn zeroed(length: usize) -> Option<Vec<u8>> {
    if length == 0 {
        return Some(Vec::new());
    }
    let layout = Layout::array::<u8>(length).ok()?;
    // SAFETY: a `length` of 0 returns above, so `layout` has a nonzero size. A non-null `block` comes from
    // the global allocator under `layout`, `length` bytes of alignment 1, and `alloc_zeroed` initializes
    // every byte of it to zero. The vector's capacity is `length`, the size `layout` was made with, so its
    // drop frees `block` under `layout`.
    unsafe {
        let block = alloc::alloc_zeroed(layout);
        (!block.is_null()).then(|| Vec::from_raw_parts(block, length, length))
    }
}

fn retried(mut read: impl FnMut() -> io::Result<usize>) -> io::Result<usize> {
    loop {
        match read() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

fn unreadable(path: &Path, error: impl Display) -> Error {
    refused(path, error.to_string())
}

/// `read_stream` gives the text of `stream`, naming the stream `source` in its refusals: it reads at
/// most [`READ_BYTES`] bytes and one more, and gives them the text [`read_bytes`] gives.
///
/// # Errors
///
/// [`Error::Refused`] with [`TOOL_FAILURE`]: `unreadable input <source>: ` and the read's error, and
/// the refusals of [`read_bytes`].
pub fn read_stream(source: impl AsRef<Path>, stream: impl Read) -> Result<Text, Error> {
    let path = source.as_ref();
    let mut bytes = Vec::new();
    stream
        .take(READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unreadable(path, error))?;
    read_bytes(path, bytes)
}

/// `read_bytes` gives the text of `bytes`, the whole of an input the caller holds, naming the input
/// `source` in its refusals. It refuses more than [`READ_BYTES`] bytes before it decodes one, and
/// decodes the buffer it is given as UTF-8, so the text of bytes with no `\r` and no ANSI sequence
/// stands in that buffer; `text::newlines` normalizes line endings before `without_ansi` strips
/// ANSI sequences, as in [`read`].
///
/// # Errors
///
/// [`Error::Refused`] with [`TOOL_FAILURE`]: `unreadable input <source>: ` and `over 268435456
/// bytes` or the decoding's error.
pub fn read_bytes(source: impl AsRef<Path>, bytes: Vec<u8>) -> Result<Text, Error> {
    let path = source.as_ref();
    if bytes.len() as u64 > READ_BYTES {
        return Err(refused(path, format!("over {READ_BYTES} bytes")));
    }
    let decoded = String::from_utf8(bytes).map_err(|error| unreadable(path, error.utf8_error()))?;
    Ok(normalized(decoded))
}

fn unfit(path: &Path, bytes: usize) -> Error {
    Error::Fault(text!(
        "unreadable input ",
        path,
        ": a buffer of ",
        bytes,
        " bytes does not fit in memory"
    ))
}

fn refused(path: &Path, words: impl Piece) -> Error {
    Error::Refused(Refusal::new(
        TOOL_FAILURE,
        text!("unreadable input ", path, ": ", words),
    ))
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
