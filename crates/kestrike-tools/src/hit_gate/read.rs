//! The reader accepts only regular files. It opens the path once and checks the opened file's status,
//! kind and size before it reads. It keeps at most one byte past the reported size and rejects the file
//! as grown when it keeps that byte. `O_NONBLOCK` lets the reader open a named pipe without waiting for
//! a writer. After a successful open, the reader rejects named pipes and devices by kind.
//!
//! The reader requests whole blocks directly into the result, at most 8 MiB per
//! request, then fills one block-sized buffer until it holds the rest or the file ends, so it can
//! consume up to one block more than it keeps and leaves the file's offset there. When the file reports
//! a size of 0, the reader requests one block, since such a file can refuse a request shorter than its
//! own record. The block is the reported block size, at most 8 MiB, or 8192 bytes where the file reports
//! a block size that is at most 1 as a signed 64-bit value; the reader faults before it reads when the
//! reported block size is from 2³¹ to 2³² − 1. Each request is at most 8 MiB. When a file refuses a
//! request because the request is shorter than the file's record, the reader gives that refusal as the
//! read's fault.
//! A request for whole blocks zero-fills its space in the result beyond the bytes already zeroed, so
//! each byte of the result is zeroed once at most, and at most one request ahead of the bytes read. If
//! a subsequent read would block, the reader returns the bytes already read.
//!
//! The opened file is closed once on every path, and a failed close stands in place of every outcome
//! after the open, a refusal included. Each sentence names the file as `<what> <path>`, with the path
//! written in the [`Form`] the caller names.
//!
//! A reservation for the file's bytes that the allocator refuses is a fault that names the file,
//! `<what> <path> cannot be read: the bytes do not fit in memory`. The reader builds that sentence
//! with fallible reservations alone, and where the allocator refuses those as well the fault is
//! [`Refusal::unfit`], the marked fault, which holds no sentence: behind the refused reservation the
//! reader makes no request that can end the process, up to the file's close.
//!
//! A [`Watch`] records the reads reported to [`noted`] for places below its directory: the path
//! below the directory with Git's blob ID of the returned bytes, or with no ID for a read that
//! found no file. [`placed`] gives a read's place while the reader holds the file open. The reader
//! spells a path for its place only while a watch lives, so a read that no watch asks about asks
//! nothing for its path behind its bytes.

use std::borrow::Cow;
use std::collections::{BTreeMap, TryReserveError};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::ops::RangeInclusive;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use sha1::Sha1;

use super::constants::READ_LIMIT;
use super::refusal::Refusal;
use crate::fixtures::close;
use crate::paths::{pure_bytes, root};
use crate::plants::files::strerror;
use crate::red_green::tree::blob_id;
use crate::text::{Text, no_memory, text, try_text, try_written};

/// The reader uses `DEFAULT_BLOCK` when the reported block size is at most 1.
const DEFAULT_BLOCK: usize = 8192;

/// The largest block the reader requests, whatever block size the file reports.
const MAX_BLOCK: usize = 8 << 20;

/// The reader rejects these reported block sizes because each represents a negative count when
/// interpreted as a signed 32-bit integer.
const REFUSED_BLOCKS: RangeInclusive<i64> = 1 << 31..=(1 << 32) - 1;

/// The form of the path a caller names: a string, or a path object, whose text is its pure POSIX form.
///
/// [`read_file`] opens the path's bytes, and each refusal names the file by the text [`Text::from_os`]
/// decodes from those bytes, each undecodable byte standing as a surrogate. A caller holding a decoded
/// string converts it with [`Text::to_os`]. Where that gives no bytes (a surrogate outside U+DC80 to
/// U+DCFF), the caller refuses the string itself with [`Refusal::refused`]
/// `<what> <repr> is unreadable: <reason>`, `<repr>` being the string's [`Text::repr`]. A string whose
/// surrogates in U+DC80 to U+DCFF spell valid UTF-8, as `"\udcc3\udca9"` does, opens the same bytes as
/// the string those bytes decode to, and a refusal names the file by that decoded string (`'é'`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// The path stands as given and is written by [`Text::repr`] of its text: `'scripts//x.json'`.
    Text,
    /// The path stands in its pure POSIX form, with empty and `.` components dropped, a root of exactly
    /// two slashes kept and an empty path read as `.`; it is written as `PosixPath(<repr>)`, `<repr>`
    /// being [`Text::repr`] of that form's text: `PosixPath('scripts/x.json')`.
    Path,
}

/// `path` as `form` holds it: as given, or in its pure POSIX form.
pub(super) fn spelled(path: &Path, form: Form) -> PathBuf {
    match form {
        Form::Text => path.to_path_buf(),
        Form::Path => PathBuf::from(OsString::from_vec(pure_bytes(path.as_os_str().as_bytes()))),
    }
}

/// `path` as [`spelled`] gives it for `form`, with no request that can end the process: the text
/// form borrows `path`, and the pure POSIX form is written into one fallible reservation of that
/// form's own length, counted ahead of it: the root, each name that stays, one slash between two
/// names, and one byte for the `.` of a path that has no root and keeps no name.
fn try_spelled(path: &Path, form: Form) -> Result<Cow<'_, Path>, TryReserveError> {
    let Form::Path = form else {
        return Ok(Cow::Borrowed(path));
    };
    let given = path.as_os_str().as_bytes();
    let root = root(given).as_bytes();
    let names = || {
        let names = given.split(|&byte| byte == b'/');
        names.filter(|name| !name.is_empty() && *name != b".")
    };
    let (count, bytes) = names().fold((0_usize, 0_usize), |(count, bytes), name| {
        (count + 1, bytes + name.len())
    });
    let mut pure = Vec::new();
    pure.try_reserve_exact((root.len() + bytes + count.saturating_sub(1)).max(1))?;
    pure.extend_from_slice(root);
    for (at, name) in names().enumerate() {
        if at > 0 {
            pure.push(b'/');
        }
        pure.extend_from_slice(name);
    }
    if pure.is_empty() {
        pure.push(b'.');
    }
    Ok(Cow::Owned(PathBuf::from(OsString::from_vec(pure))))
}

/// `<what> <path>`, the path written in `form`.
fn named(path: &Path, form: Form, what: &Text) -> Text {
    try_named(&spelled(path, form), form, what).unwrap_or_else(no_memory)
}

/// `<what> <path>` for `at`, a path as [`spelled`] gives it for `form`, built with fallible
/// reservations alone.
fn try_named(at: &Path, form: Form, what: &Text) -> Result<Text, TryReserveError> {
    let at = try_text!(at)?;
    let repr = try_written(|out| at.write_repr(out, |_| false))?;
    match form {
        Form::Text => try_text!(what, " ", repr),
        Form::Path => try_text!(what, " PosixPath(", repr, ")"),
    }
}

/// `read_file` opens `path` as `form` holds it, read-only with `O_NONBLOCK` and `O_NOCTTY`, and reads the
/// opened file with [`read_open`]. With `O_NOCTTY`, the open of a terminal device leaves the process's
/// controlling terminal as it was. `limit` is [`READ_LIMIT`] where the caller names none.
///
/// # Errors
///
/// A [`Refusal::refused`] `<what> <path> is unreadable: <reason>` when the open fails, the reason being
/// the system's text, or the standard library's for a path that holds a NUL byte; then each refusal of
/// [`read_open`].
pub fn read_file(
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
) -> Result<Vec<u8>, Refusal> {
    read_open(open_file(path, form, what)?, path, form, what, limit)
}

/// Callers can inspect the returned file's metadata before passing the same handle to [`read_open`].
///
/// # Errors
///
/// A failed open returns [`read_file`]'s refusal `<what> <path> is unreadable: <reason>`.
pub fn open_file(path: &Path, form: Form, what: &Text) -> Result<File, Refusal> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(spelled(path, form))
        .map_err(|error| {
            Refusal::refused(text!(
                named(path, form, what),
                " is unreadable: ",
                strerror(&error)
            ))
        })
}

/// `read_open` returns the bytes of `file` when it is a regular file of at most `limit` bytes
/// ([`READ_LIMIT`] where the caller names none). The caller opened `file` read-only from `path` as `form`
/// holds it. The caller must keep the shared file offset at 0 until the call and give `read_open`
/// exclusive use of that offset during the call; `path` names the file in a
/// refusal. The read takes the size from the opened file's status, asks for one byte past it, and returns
/// a shorter read as it stands. It closes `file`.
///
/// # Errors
///
/// In order: a [`Refusal::fault`] when the status cannot be read; a [`Refusal::refused`]
/// `<what> <path> is not a regular file`, then `<what> <path> exceeds <limit> bytes` when the size passes
/// `limit`, neither reading a byte; a fault when the file reports a block size from 2³¹ to 2³² − 1, when
/// the read fails or when its bytes do not fit in memory, the last being [`Refusal::unfit`] where the
/// fault's own sentence finds no room either; and
/// `<what> <path> grew while it was read` when the read returns more bytes than the size. A fault for a
/// failed close replaces each of these. While a [`Watch`] lives, a read that returned its bytes is
/// [`Refusal::unfit`] where the allocator refuses the room for the path's spelling, which the read's
/// place takes.
pub fn read_open(
    file: File,
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
) -> Result<Vec<u8>, Refusal> {
    let steps = Steps {
        status: &status_of,
        read: &|file, most, block| read_at_most(file, most, block),
        close: &close,
    };
    read_open_with(file, path, form, what, limit, &steps)
}

type ReadStep<'s> = &'s dyn Fn(&File, u64, usize) -> io::Result<Vec<u8>>;

#[derive(Clone, Copy, Debug)]
struct Status {
    regular: bool,
    size: u64,
    /// `block` is the reported block size as [`MetadataExt::blksize`] returns it. [`block_of`] maps it
    /// to the block the read step receives.
    block: u64,
}

fn status_of(file: &File) -> io::Result<Status> {
    let info = file.metadata()?;
    Ok(Status {
        regular: info.file_type().is_file(),
        size: info.len(),
        block: info.blksize(),
    })
}

/// `Steps` lets callers of `read_open_with` supply the status, read, and close operations.
struct Steps<'s> {
    status: &'s dyn Fn(&File) -> io::Result<Status>,
    read: ReadStep<'s>,
    close: &'s dyn Fn(File) -> io::Result<()>,
}

/// `read_at_most` returns at most `most` bytes of `source` and reserves room for all of them first. It
/// requests multiples of `block` directly into the result, each the whole blocks still wanted or the
/// largest multiple of `block` within [`MAX_BLOCK`], whichever is less; `source` may return a short
/// read. A request zero-fills its space beyond the bytes already zeroed, so the result is zeroed at most
/// one request ahead of the bytes read. For a partial final block, `read_at_most` requests the unused
/// space in a `block`-byte buffer, so it can consume more bytes from `source` than it returns. It caps
/// `block` at [`MAX_BLOCK`], so the block, the final buffer and every request are at most 8 MiB. When
/// `source` refuses a request because the request is shorter than its record, `read_at_most` returns
/// that refusal as its error. When a read would block, it returns the bytes already read, or the
/// error when it has none. It retries an interrupted read. For a `block` of 0 it returns an error of
/// kind [`io::ErrorKind::InvalidInput`] and makes no request.
fn read_at_most(source: impl Read, most: u64, block: usize) -> io::Result<Vec<u8>> {
    read_in_blocks(source, most, block, &zeroed)
}

/// `zeroed` returns a buffer of exactly `length` zero bytes, or the error of [`no_room`] when
/// reserving `length` bytes fails.
fn zeroed(length: usize) -> io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(length).map_err(no_room)?;
    buffer.resize(length, 0);
    Ok(buffer)
}

/// The words of a read whose bytes the allocator refuses room for.
const NO_ROOM: &str = "the bytes do not fit in memory";

/// The error of a reservation the allocator refused: the kind [`io::ErrorKind::OutOfMemory`] alone,
/// with no words and no system code, so making it asks nothing of the allocator. [`read_sized`]
/// words it as [`NO_ROOM`].
fn no_room(_: TryReserveError) -> io::Error {
    io::ErrorKind::OutOfMemory.into()
}

/// Whether `error` is [`no_room`]'s: its kind with no system code. A read that the system fails for
/// want of memory carries the system's code and is a fault of the read in the system's words.
fn found_no_room(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none()
}

/// `read_in_blocks` is [`read_at_most`] with the final buffer taken from `tail`. It calls `tail` with
/// the block's length once the whole-block requests leave bytes wanted, so a read that whole blocks
/// complete reserves no final buffer. `tail(n)` returns a buffer of exactly `n` bytes.
fn read_in_blocks(
    mut source: impl Read,
    most: u64,
    block: usize,
    tail: &dyn Fn(usize) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    if block == 0 {
        return Err(no_length(0));
    }
    let block = block.min(MAX_BLOCK);
    let most_at_once = MAX_BLOCK - MAX_BLOCK % block;
    let mut remaining = usize::try_from(most).unwrap_or(usize::MAX);
    let mut data = Vec::new();
    data.try_reserve_exact(remaining).map_err(no_room)?;
    let mut filled = 0;
    loop {
        let whole = (remaining - remaining % block).min(most_at_once);
        if whole == 0 {
            break;
        }
        if data.len() < filled + whole {
            data.resize(filled + whole, 0);
        }
        match request(&mut source, &mut data[filled..filled + whole]) {
            Ok(0) => {
                data.truncate(filled);
                return Ok(data);
            }
            Ok(got) => {
                filled += got;
                remaining -= got;
            }
            Err(error) => {
                data.truncate(filled);
                return partial(data, error);
            }
        }
    }
    data.truncate(filled);
    if remaining == 0 {
        return Ok(data);
    }
    let mut buffer = tail(block)?;
    debug_assert_eq!(buffer.len(), block, "the final buffer holds one block");
    let mut end = 0;
    while remaining > 0 && end < block {
        match request(&mut source, &mut buffer[end..]) {
            Ok(0) => break,
            Ok(got) => {
                let taken = got.min(remaining);
                data.extend_from_slice(&buffer[end..end + taken]);
                end += got;
                remaining -= taken;
            }
            Err(error) => return partial(data, error),
        }
    }
    Ok(data)
}

fn request(source: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match source.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            outcome => return outcome,
        }
    }
}

fn partial(data: Vec<u8>, error: io::Error) -> io::Result<Vec<u8>> {
    if error.kind() == io::ErrorKind::WouldBlock && !data.is_empty() {
        Ok(data)
    } else {
        Err(error)
    }
}

/// The block the reader requests for a file that reports `reported` as its block size, before
/// [`read_at_most`] bounds it by [`MAX_BLOCK`]. `block_of` interprets the bits of `reported` as an `i64`
/// and returns [`DEFAULT_BLOCK`] when that value is at most 1, and for other accepted values returns the
/// smaller of the value and `usize::MAX`. A negative block size reaches `reported` from
/// [`MetadataExt::blksize`] with its sign extended to 64 bits, so the signed reading gives it the
/// default block, and [`REFUSED_BLOCKS`] covers positive reports alone.
///
/// # Errors
///
/// `block_of` returns an error of kind [`io::ErrorKind::InvalidInput`] when the signed value falls
/// within [`REFUSED_BLOCKS`].
fn block_of(reported: u64) -> io::Result<usize> {
    match reported.cast_signed() {
        ..=1 => Ok(DEFAULT_BLOCK),
        size if REFUSED_BLOCKS.contains(&size) => Err(no_length(size)),
        size => Ok(usize::try_from(size).unwrap_or(usize::MAX)),
    }
}

fn no_length(size: i64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("a block size of {size} bytes is no length of a buffer"),
    )
}

/// `read_open_with` reports a close failure even when `read_sized` also fails, and passes the
/// bytes it returns to [`noted`] under the place that [`place_of`] gave ahead of the close. It
/// holds no spelling of the path across the read, so the read keeps live what the bytes and the
/// last block's scratch take and no more: a sentence spells the path when it is written, by
/// [`try_spelled`], and the place is asked for behind a read that returned its bytes, and only
/// while a [`Watch`] lives. A refused read notes nothing, and a place would ask the allocator
/// behind a reservation that it may have just refused.
///
/// While a watch lives, a read whose place finds no room for the path's spelling is
/// [`Refusal::unfit`] in the place of its bytes and notes nothing: the request the allocator
/// refused is the first that a sentence naming the file would make, and a watch's record holds
/// each read below its directory that gave bytes.
fn read_open_with(
    file: File,
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
    steps: &Steps<'_>,
) -> Result<Vec<u8>, Refusal> {
    let name = || try_spelled(path, form).and_then(|at| try_named(&at, form, what));
    let outcome = read_sized(&file, &name, limit.unwrap_or(READ_LIMIT), steps);
    let place = match outcome {
        Ok(_) => place_of(path, form, &file),
        Err(_) => Ok(None),
    };
    (steps.close)(file).map_err(|error| {
        let name = name().unwrap_or_else(no_memory);
        Refusal::fault(text!(name, " cannot be closed: ", strerror(&error)))
    })?;
    let data = outcome?;
    let place = place.map_err(|_| Refusal::unfit())?;
    noted(place.as_deref(), Some(&data));
    Ok(data)
}

/// One recorded read: the file's path below the watched directory, and Git's blob ID of the
/// bytes the read returned, SHA-1 in 40 hexadecimal digits, or `None` for a read that found no
/// file at the path.
pub(crate) type Seen = (PathBuf, Option<String>);

/// `WATCHED` maps each live [`Watch`]'s number to its directory and its own read record.
static WATCHED: Mutex<BTreeMap<u64, (PathBuf, Vec<Seen>)>> = Mutex::new(BTreeMap::new());

fn watched() -> MutexGuard<'static, BTreeMap<u64, (PathBuf, Vec<Seen>)>> {
    WATCHED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A `Watch` names a directory whose reads [`noted`] records, from any thread.
#[derive(Debug)]
pub(crate) struct Watch(u64);

impl Watch {
    /// `over` registers `top`, an absolute path with its links resolved, as a watched
    /// directory.
    pub(crate) fn over(top: &Path) -> Self {
        let mut watched = watched();
        let number = watched.keys().next_back().map_or(0, |last| {
            last.checked_add(1)
                .expect("a watch's number is below u64::MAX")
        });
        watched.insert(number, (top.to_path_buf(), Vec::new()));
        Self(number)
    }

    /// `seen` returns the recorded reads in the order [`noted`] recorded them.
    pub(crate) fn seen(&self) -> Vec<Seen> {
        let watched = watched();
        let (_, reads) = watched.get(&self.0).expect("a live watch has its record");
        reads.clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        watched().remove(&self.0);
    }
}

/// `placed` returns the place of a read of `path` while a [`Watch`] lives, and `None` while none
/// does. The place is `path` made absolute with [`std::path::absolute`], with the directory of its
/// last name resolved by [`fs::canonicalize`] and the last name as `path` spells it: a file read
/// through a link to its directory stands under the directory's own name, and a link that is the
/// last name stands under the link's name. Where the directory does not resolve by its name, the
/// place is the name the kernel gives the open `file`, the link `/proc/self/fd/<descriptor>`; and
/// where the reader holds no file or that link does not read, as for a path with no last name,
/// the absolute path as spelled. A reader that returns bytes asks while it holds the file open, so
/// a name that goes behind the read still gives the file's place.
pub(crate) fn placed(path: &Path, file: Option<&File>) -> Option<PathBuf> {
    if watched().is_empty() {
        return None;
    }
    let place = std::path::absolute(path).ok()?;
    let named = place.parent().zip(place.file_name());
    let resolved =
        named.and_then(|(directory, name)| Some(fs::canonicalize(directory).ok()?.join(name)));
    let held = || fs::read_link(format!("/proc/self/fd/{}", file?.as_raw_fd())).ok();
    resolved.or_else(held).or(Some(place))
}

/// `absent` records a read that found no file at `path`, under the place [`placed`] gives.
pub(crate) fn absent(path: &Path) {
    noted(placed(path, None).as_deref(), None);
}

/// The place of a read of the open `file`, which the caller opened from `path` as `form` holds
/// it: `None` while no [`Watch`] lives, with nothing asked for the path, and otherwise what
/// [`placed`] gives the path as [`try_spelled`] spells it, so a path that no watch asks for is
/// not spelled.
///
/// # Errors
///
/// The allocator's refusal of the one reservation that the pure POSIX form's spelling takes.
fn place_of(path: &Path, form: Form, file: &File) -> Result<Option<PathBuf>, TryReserveError> {
    if watched().is_empty() {
        return Ok(None);
    }
    Ok(placed(&try_spelled(path, form)?, Some(file)))
}

/// For each watched directory that `place` is below, `noted` records the path below that
/// directory with Git's blob ID of `data`, the bytes a read returned, or with `None` for a read
/// that found no file. `place` is an answer of [`placed`], and `None` records nothing. `noted`
/// computes the ID once, with the record unlocked.
pub(crate) fn noted(place: Option<&Path>, data: Option<&[u8]>) {
    let below = |place: &Path| watched().values().any(|(top, _)| place.starts_with(top));
    let Some(place) = place.filter(|place| below(place)) else {
        return;
    };
    let blob = data.map(blob_id::<Sha1>);
    for (top, reads) in watched().values_mut() {
        if let Ok(name) = place.strip_prefix(&*top) {
            reads.push((name.to_path_buf(), blob.clone()));
        }
    }
}

/// The bytes `steps` read for the open file when it is a regular file of at most `limit` bytes that
/// reads no longer than its size. `try_name` gives the file's `<what> <path>` with fallible
/// reservations alone. The fault of a read whose bytes the allocator refuses room for takes its
/// sentence through it and is [`Refusal::unfit`] where that sentence finds no room either; every other
/// sentence ends the process where its name finds none.
fn read_sized(
    file: &File,
    try_name: &dyn Fn() -> Result<Text, TryReserveError>,
    limit: u64,
    steps: &Steps<'_>,
) -> Result<Vec<u8>, Refusal> {
    let name = || try_name().unwrap_or_else(no_memory);
    let status = (steps.status)(file).map_err(|error| {
        Refusal::fault(text!(name(), " has no status to read: ", strerror(&error)))
    })?;
    if !status.regular {
        return Err(Refusal::refused(text!(name(), " is not a regular file")));
    }
    let size = status.size;
    if size > limit {
        return Err(Refusal::refused(text!(
            name(),
            " exceeds ",
            limit.to_string(),
            " bytes"
        )));
    }
    let data = block_of(status.block)
        .and_then(|block| (steps.read)(file, size.saturating_add(1), block))
        .map_err(|error| {
            if found_no_room(&error) {
                let sentence =
                    try_name().and_then(|name| try_text!(name, " cannot be read: ", NO_ROOM));
                Refusal::unreserved(sentence)
            } else {
                Refusal::fault(text!(name(), " cannot be read: ", strerror(&error)))
            }
        })?;
    if u64::try_from(data.len()).expect("a length fits a u64") > size {
        return Err(Refusal::refused(text!(name(), " grew while it was read")));
    }
    Ok(data)
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
