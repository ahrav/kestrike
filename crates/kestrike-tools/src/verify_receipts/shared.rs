//! The verifier's readers of a file and its rules for single JSON values. A value [`read_json`]
//! returns nests at most [`READ_DEPTH`] levels, and [`same_json`] and the shape rules take values
//! within that bound.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::fs::{File, Metadata};
use std::io::{self, Read, Seek};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use crate::fixtures::close;
use crate::json::{self, Object, Text, Value};
use crate::text::{is_line_break, is_space, no_memory, strip_str, text};
use crate::{paths, python};

pub const READ_LIMIT: u64 = 1 << 30;

/// The nesting bound of [`read_json`]: the most arrays and objects open at once in the file's
/// text, a value that a repeated name replaces included.
pub const READ_DEPTH: usize = 256;

pub const QUOTED: usize = 8192;

/// `cut` returns the first `most` code points of `text` and the count of the code points
/// behind them, or `None` for a text of at most `most` code points.
pub fn cut(text: &Text, most: usize) -> Option<(Text, usize)> {
    let more = text.code_points().skip(most).count();
    (more > 0).then(|| (text.try_prefix(most).unwrap_or_else(no_memory), more))
}

pub fn cut_note(more: usize) -> String {
    format!(" (cut behind {QUOTED} characters, {more} more)")
}

/// [`text_pieces`] escapes at most `PIECE` code points of a text at a time.
#[cfg(any(test, target_os = "linux"))]
const PIECE: usize = 1024;

/// The pieces of `text_pieces`, joined, are the quoted text [`json::line`] writes for `text`.
#[cfg(any(test, target_os = "linux"))]
fn text_pieces(text: &Text, piece: &mut dyn FnMut(&str)) {
    piece("\"");
    let mut codes = text.code_points().peekable();
    while codes.peek().is_some() {
        let part =
            Text::from_code_points(codes.by_ref().take(PIECE)).expect("the code points of a text");
        let line = json::line(&Value::String(part));
        piece(&line[1..line.len() - 1]);
    }
    piece("\"");
}

/// The pieces of `line_pieces`, joined, are the line [`json::line`] writes for `value`.
#[cfg(any(test, target_os = "linux"))]
fn line_pieces(value: &Value, piece: &mut dyn FnMut(&str)) {
    match value {
        Value::Array(items) => {
            piece("[");
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    piece(", ");
                }
                line_pieces(item, piece);
            }
            piece("]");
        }
        Value::Object(members) => {
            piece("{");
            for (at, (name, member)) in members.iter().enumerate() {
                if at > 0 {
                    piece(", ");
                }
                text_pieces(name, piece);
                piece(": ");
                line_pieces(member, piece);
            }
            piece("}");
        }
        Value::String(text) => text_pieces(text, piece),
        scalar => piece(&json::line(scalar)),
    }
}

/// `line_cut` returns the first `most` code points of the line [`json::line`] writes for
/// `value` and the count of the code points behind them, or `None` for a line of at most `most`
/// code points.
#[cfg(any(test, target_os = "linux"))]
pub(super) fn line_cut(value: &Value, most: usize) -> Option<(Text, usize)> {
    let mut first = String::new();
    let (mut room, mut more) = (most, 0_usize);
    line_pieces(value, &mut |piece| {
        let kept = piece
            .char_indices()
            .nth(room)
            .map_or(piece.len(), |(at, _)| at);
        first.push_str(&piece[..kept]);
        room = room.saturating_sub(piece[..kept].chars().count());
        more = more.saturating_add(piece[kept..].chars().count());
    });
    (more > 0).then(|| (Text::from(first), more))
}

/// `pin_lines` accepts inputs of at most `PINS_LINES` lines.
pub const PINS_LINES: usize = 4096;

/// `pin_lines` accepts inputs of at most `PINS_BYTES` bytes.
pub const PINS_BYTES: usize = 1 << 20;

/// `lines_past` holds where [`Text::splitlines`] gives `text` more than `most` lines.
pub(super) fn lines_past(text: &str, most: usize) -> bool {
    let (mut lines, mut after_cr) = (0_usize, false);
    for code in text.chars().map(u32::from) {
        let joined = after_cr && code == 0xa;
        after_cr = code == 0xd;
        if joined {
            continue;
        }
        let ends = is_line_break(code);
        lines = lines.saturating_add(usize::from(ends));
        if lines.saturating_add(usize::from(!ends)) > most {
            return true;
        }
    }
    false
}

/// `pin_lines` returns the lines of `pins`, the text of a lane's `pins.txt`, less the white
/// space at the text's ends where `strip` holds.
///
/// # Errors
///
/// `pin_lines` returns `refuse` of `more than <PINS_BYTES> bytes` when `pins` exceeds
/// `PINS_BYTES` bytes, and of `more than <PINS_LINES> lines` when `pins` exceeds `PINS_LINES`
/// lines after optional trimming.
pub fn pin_lines<E>(
    pins: &str,
    strip: bool,
    refuse: impl FnOnce(String) -> E,
) -> Result<Vec<Text>, E> {
    if pins.len() > PINS_BYTES {
        return Err(refuse(format!("more than {PINS_BYTES} bytes")));
    }
    let pins = if strip { strip_str(pins) } else { pins };
    if lines_past(pins, PINS_LINES) {
        return Err(refuse(format!("more than {PINS_LINES} lines")));
    }
    Ok(Text::from(pins).splitlines())
}

/// `Crash` holds the sentence the verifier reports for a failure: a [`Fault`] of the class
/// `Crash`, whose reason is the sentence. It carries the fault's mark of a refused reservation
/// unchanged into the fault it converts to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crash(Fault);

impl Crash {
    pub(super) fn new(sentence: Text) -> Self {
        Self(Fault::new("Crash", sentence))
    }

    /// `no_room` is the crash of a reservation that the allocator refused, whose `sentence`
    /// names the reservation: a fault of [`Fault::no_room`] under the class `Crash`.
    pub(super) fn no_room(sentence: Text) -> Self {
        Self(Fault::no_room("Crash", sentence))
    }

    pub fn sentence(&self) -> &Text {
        self.0.reason()
    }

    /// `found_no_room` is [`Fault::found_no_room`] of the fault this crash converts to.
    pub fn found_no_room(&self) -> bool {
        self.0.found_no_room()
    }

    /// `into_fault` hands over the fault this crash holds, whole, with its mark of a refused
    /// reservation. The conversion of a crash into a [`Fault`] is its one caller.
    pub(super) fn into_fault(self) -> Fault {
        self.0
    }
}

impl fmt::Display for Crash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.sentence().fmt(f)
    }
}

impl std::error::Error for Crash {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    Refused(String),
    System(String),
    /// A reservation of the read buffer that the allocator refused, as `<n> more bytes do not
    /// fit in memory`: the read ended before it told what the file holds.
    NoRoom(String),
}

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Self::Refused(text) | Self::System(text) | Self::NoRoom(text)) = self;
        f.write_str(text)
    }
}

impl std::error::Error for Unread {}

/// `system` writes an error that carries an OS code as `[Errno N] <text>`, with the standard
/// library's ` (os error N)` suffix removed, and any other error as its own text. A `name` follows
/// as `: <name>`.
pub(super) fn system(error: &io::Error, name: Option<&str>) -> String {
    let shown = error.to_string();
    let mut text = match error.raw_os_error() {
        Some(code) => format!(
            "[Errno {code}] {}",
            shown
                .strip_suffix(&format!(" (os error {code})"))
                .unwrap_or(&shown)
        ),
        None => shown,
    };
    if let Some(name) = name {
        text.push_str(": ");
        text.push_str(name);
    }
    text
}

pub(super) fn read_at_most(mut file: &File, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut input = Read::take(&mut file, limit.saturating_add(1));
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let count = match input.read(&mut chunk) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            return Ok(Some(data));
        }
        if data.len() as u64 + count as u64 > limit {
            return Ok(None);
        }
        data.try_reserve(count).map_err(|_| refused_room(count))?;
        data.extend_from_slice(&chunk[..count]);
    }
}

/// `sized_read` is [`read_at_most`] behind a judgment of the size: `None`, with no byte read and
/// no buffer, for a regular file that by `status`, the status of `file`, holds more than `limit`
/// bytes behind the file's position. The read still bounds a file that grows behind the judgment,
/// and one that tells no position, as a file that does not seek: the position is asked of a file
/// of more than `limit` bytes alone.
pub(super) fn sized_read(
    mut file: &File,
    status: &Metadata,
    limit: u64,
) -> io::Result<Option<Vec<u8>>> {
    let over = |position| status.len().saturating_sub(position) > limit;
    if status.is_file() && over(0) && file.stream_position().is_ok_and(over) {
        return Ok(None);
    }
    read_at_most(file, limit)
}

/// `refused_room` is the error of a reservation of `count` more bytes that the allocator
/// refused: an error of kind `OutOfMemory` that carries no system number, with the text
/// `<count> more bytes do not fit in memory`.
pub(super) fn refused_room(count: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::OutOfMemory,
        format!("{count} more bytes do not fit in memory"),
    )
}

/// `unreserved` holds for the error of [`refused_room`] and for no error of a system call: a
/// call that fails for want of memory has the kind and carries its number.
pub(super) fn unreserved(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none()
}

pub(super) enum Unclosed {
    Directory(io::Error),
    Failed(io::Error),
}

pub(super) fn settled<T>(read: io::Result<T>, closed: io::Result<()>) -> Result<T, Unclosed> {
    match (read, closed) {
        (Err(error), _) if error.raw_os_error() == Some(libc::EISDIR) => {
            Err(Unclosed::Directory(error))
        }
        (_, Err(error)) => Err(Unclosed::Failed(error)),
        (read, Ok(())) => read.map_err(Unclosed::Failed),
    }
}

pub(super) fn closed_over<T>(
    outcome: Result<T, Unread>,
    closed: io::Result<()>,
) -> Result<T, Unread> {
    closed.map_err(|error| Unread::System(system(&error, None)))?;
    outcome
}

/// `depth` is the most arrays and objects open at once in `text`, counted over its brackets
/// outside strings. A value that a repeated name replaces counts, since its brackets stand in the
/// text.
pub(super) fn depth(text: &str) -> usize {
    let (mut open, mut deepest, mut string, mut escape) = (0usize, 0usize, false, false);
    for byte in text.bytes() {
        match byte {
            _ if escape => escape = false,
            b'\\' if string => escape = true,
            b'"' => string = !string,
            b'[' | b'{' if !string => {
                open += 1;
                deepest = deepest.max(open);
            }
            b']' | b'}' if !string => open = open.saturating_sub(1),
            _ => (),
        }
    }
    deepest
}

pub(super) const NUMBER_BYTES: usize = 999_999_000;

/// `longest_number` is the length of the longest run of the bytes a JSON number holds, outside
/// strings.
pub(super) fn longest_number(text: &str) -> usize {
    let (mut run, mut longest, mut string, mut escape) = (0usize, 0usize, false, false);
    for byte in text.bytes() {
        let numeric = !string && matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E');
        run = if numeric { run + 1 } else { 0 };
        longest = longest.max(run);
        match byte {
            _ if escape => escape = false,
            b'\\' if string => escape = true,
            b'"' => string = !string,
            _ => (),
        }
    }
    longest
}

/// `spelled` is `path` in the form of [`paths::pure_bytes`], the form in which Python's `pathlib`
/// opens a path.
pub(super) fn spelled(path: &Path) -> PathBuf {
    PathBuf::from(OsString::from_vec(paths::pure_bytes(
        path.as_os_str().as_bytes(),
    )))
}

/// `Link` selects whether [`open_nowait`] follows a symbolic link at the last component of its
/// path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// [`open_nowait`] opens the link's target.
    Followed,
    /// [`open_nowait`] fails with `ELOOP`.
    Refused,
}

/// `open_nowait` opens a FIFO for reading whether or not a writer holds it, and the open of a
/// terminal leaves the process's controlling terminal unchanged. A caller reads the opened
/// file's type before its bytes, as [`bounded_read`] does.
///
/// # Errors
///
/// `open_nowait` returns the open's error: `ELOOP` for a symbolic link at the last component
/// under [`Link::Refused`].
pub fn open_nowait(path: &Path, link: Link) -> io::Result<File> {
    let unfollowed = match link {
        Link::Followed => 0,
        Link::Refused => libc::O_NOFOLLOW,
    };
    File::options()
        .read(true)
        .custom_flags(unfollowed | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// `read_json` opens the path [`spelled`] returns for `path` through [`open_nowait`], links
/// followed, reads
/// it once and decodes the bytes as UTF-8 and then with [`json::try_parse`].
///
/// # Errors
///
/// `read_json` returns the crash `unreadable <path>: <reason>` when the open, the read or the close
/// fails, the file holds more than [`READ_LIMIT`] bytes, the UTF-8 decoding or the JSON parse fails,
/// or the text nests deeper than [`READ_DEPTH`] levels. A reservation of the read buffer or of the
/// parse that the allocator refuses is the same crash, with the reason `<n> more bytes do not fit
/// in memory`, when the crash's own sentence still finds room; it is a crash of
/// [`Crash::no_room`], so a caller that turns a crash into a refusal passes this one on. The reason
/// ends in `: <repr of the opened path>` when the open fails or the read returns `EISDIR`.
/// When the opened file's status names a FIFO or a device, `read_json` returns the crash with
/// the reason `it is no regular file` and reads no byte of it. A regular file that its status gives
/// more than [`READ_LIMIT`] bytes behind its position is refused with no byte read either. One that
/// tells no position, as a file that does not seek, is read up to the limit before its refusal, so
/// a reservation that the allocator refuses ahead of the limit ends it by that reason.
/// A failed close replaces a failed read other than `EISDIR`. The sentence's head writes `path`
/// as given, and the opened path is its form by `paths::pure_bytes`.
pub fn read_json(path: &Path) -> Result<Value, Crash> {
    read_json_within(path, Link::Followed, READ_LIMIT, NUMBER_BYTES)
}

/// `read_json_within` uses [`read_json`]'s rules with `link` as the open's rule and two byte
/// limits: `limit` caps the file size,
/// and `number` caps the longest run of `0`-`9`, `+`, `-`, `.`, `e` or `E` outside strings.
pub(super) fn read_json_within(
    path: &Path,
    link: Link,
    limit: u64,
    number: usize,
) -> Result<Value, Crash> {
    let file = open_nowait(&spelled(path), link).map_err(|error| unopened(path, &error))?;
    read_opened(file, path, limit, number, json::try_parse)
}

/// `unreadable` is the crash `unreadable <path>: <reason>`, with `path` as given.
pub(super) fn unreadable(path: &Path, reason: &str) -> Crash {
    Crash::new(unread_sentence(path, reason))
}

/// `unroomed` is the crash `unreadable <path>: <room>` for a reservation of the read of `path`
/// that the allocator refused, with `room` as `<n> more bytes do not fit in memory`: a crash
/// of [`Crash::no_room`].
fn unroomed(path: &Path, room: &str) -> Crash {
    Crash::no_room(unread_sentence(path, room))
}

fn unread_sentence(path: &Path, reason: &str) -> Text {
    let shown = Text::from_os(path.as_os_str());
    text!("unreadable ", shown, ": ", *reason)
}

/// `unopened` is the crash of [`read_json`] for an open of `path` that failed with `error`, and
/// for a read that returned `EISDIR`: the reason ends in `: <repr of the opened path>`, the
/// form of `path` by `paths::pure_bytes`.
pub(super) fn unopened(path: &Path, error: &io::Error) -> Crash {
    let opened = spelled(path);
    let name = python::repr_3_9(&Value::String(Text::from_os(opened.as_os_str())));
    unreadable(path, &system(error, Some(&name)))
}

/// `read_opened` reads `file` once, closes it and decodes the bytes as UTF-8 and then with
/// `parse`, under the byte limits of [`read_json_within`]. Its caller opened `file` at the form
/// of `path` by `paths::pure_bytes`, the form the crash of a read that returns `EISDIR` names.
/// The read starts at the file's position, and `limit` counts the bytes from there, so the
/// limits are the whole file's only where the caller has neither read from `file` nor moved
/// its position, and no other handle that shares the position moves it ahead of the read or
/// during it. `parse` returns the value, its refusal of the text, or a reservation that its
/// allocator refused.
///
/// # Errors
///
/// `read_opened` returns each crash of [`read_json`] but that of a failed open, with `limit`
/// in the place of [`READ_LIMIT`], and the crash `unreadable <path>: it holds a number of more
/// than <number> bytes`. The text of the refusal of `parse` is the reason for a text it
/// refuses.
pub(super) fn read_opened<E: fmt::Display>(
    file: File,
    path: &Path,
    limit: u64,
    number: usize,
    parse: impl FnOnce(&str) -> Result<Result<Value, E>, json::Unfit>,
) -> Result<Value, Crash> {
    let crash = |reason: &str| unreadable(path, reason);
    let read = match file.metadata() {
        Err(error) => Err(error),
        Ok(status) if !status.is_file() && !status.is_dir() => {
            return Err(crash("it is no regular file"));
        }
        Ok(status) => sized_read(&file, &status, limit),
    };
    let bytes = match settled(read, close(file)) {
        Err(Unclosed::Directory(error)) => return Err(unopened(path, &error)),
        Err(Unclosed::Failed(error)) if unreserved(&error) => {
            return Err(unroomed(path, &error.to_string()));
        }
        Err(Unclosed::Failed(error)) => return Err(crash(&system(&error, None))),
        Ok(bytes) => bytes,
    };
    let bytes = bytes.ok_or_else(|| crash(&format!("it holds more than {limit} bytes")))?;
    json_of(path, &bytes, number, parse)
}

/// `json_of` decodes UTF-8 JSON and names `path` in each crash. `number` caps the longest run of
/// `0`-`9`, `+`, `-`, `.`, `e` or `E` outside strings. A reservation that `parse` is refused is
/// a crash of [`Crash::no_room`].
pub(super) fn json_of<E: fmt::Display>(
    path: &Path,
    bytes: &[u8],
    number: usize,
    parse: impl FnOnce(&str) -> Result<Result<Value, E>, json::Unfit>,
) -> Result<Value, Crash> {
    let crash = |reason: &str| unreadable(path, reason);
    let text = str::from_utf8(bytes).map_err(|error| crash(&error.to_string()))?;
    if longest_number(text) > number {
        return Err(crash(&format!(
            "it holds a number of more than {number} bytes"
        )));
    }
    let value = parse(text)
        .map_err(|unfit| unroomed(path, &unfit.to_string()))?
        .map_err(|refused| crash(&refused.to_string()))?;
    if depth(text) > READ_DEPTH {
        return Err(crash(&format!("it nests deeper than {READ_DEPTH} levels")));
    }
    Ok(value)
}

/// `bounded_read` reads at most `limit + 1` bytes of `file` and closes it.
///
/// # Errors
///
/// `Unread::System` holds `[Errno 21] Is a directory` for a directory, and the text of a failed
/// status call, read or close. `Unread::Refused` holds `it is no regular file` for any other file
/// that is not regular, and `it holds more than <limit> bytes` when more than `limit` bytes remain
/// from the regular file's current position, ahead of any read where the file's status and its position
/// show them.
/// `Unread::NoRoom` holds `<n> more bytes do not fit in
/// memory` where the allocator refuses a reservation of the read buffer, the error of
/// [`refused_room`]. A failed close replaces every other outcome.
pub fn bounded_read(file: File, limit: u64) -> Result<Vec<u8>, Unread> {
    let outcome = match file.metadata() {
        Err(error) => Err(Unread::System(system(&error, None))),
        Ok(info) if info.is_dir() => Err(Unread::System(system(
            &io::Error::from_raw_os_error(libc::EISDIR),
            None,
        ))),
        Ok(info) if !info.is_file() => Err(Unread::Refused("it is no regular file".into())),
        Ok(info) => match sized_read(&file, &info, limit) {
            Err(error) if unreserved(&error) => Err(Unread::NoRoom(error.to_string())),
            Err(error) => Err(Unread::System(system(&error, None))),
            Ok(None) => Err(Unread::Refused(format!("it holds more than {limit} bytes"))),
            Ok(Some(data)) => Ok(data),
        },
    };
    let closed = close(file);
    closed_over(outcome, closed)
}

/// `nonblank` holds for a string that keeps a code point when [`Text::strip`] removes Python's
/// whitespace from both ends.
pub fn nonblank(value: &Value) -> bool {
    matches!(value, Value::String(text) if text.code_points().any(|code| !is_space(code)))
}

pub fn positive(value: &Value) -> bool {
    matches!(value, Value::Integer(count) if *count > json::Integer::from(0u64))
}

pub fn dict_of(value: &Value) -> Cow<'_, Object> {
    match value {
        Value::Object(members) => Cow::Borrowed(members),
        _ => Cow::Owned(Object::new()),
    }
}

/// `same_json` holds where `left` and `right` are of one JSON type at every level and equal: two
/// objects hold the same set of names and the same value under each name, two arrays the same
/// values in order, and two scalars compare by [`python::equal`], so `NaN` differs from itself.
/// An object holds each name once, as [`json::try_parse`] reads it, so equal counts and every left
/// name found on the right give equal sets. Its recursion stops at the first mismatch and goes no
/// deeper than the shallower value; [`read_json`] returns values of at most [`READ_DEPTH`] levels.
pub fn same_json(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            if left.len() != right.len() {
                return false;
            }
            let names: HashMap<&Text, &Value> =
                right.iter().map(|(name, member)| (name, member)).collect();
            left.iter().all(|(name, member)| {
                names
                    .get(name)
                    .is_some_and(|other| same_json(member, other))
            })
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(a, b)| same_json(a, b))
        }
        _ => left == right,
    }
}
