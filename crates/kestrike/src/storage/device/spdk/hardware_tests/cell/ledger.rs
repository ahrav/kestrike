//! The ledger starts with a header line and records each acknowledgment in a synced line. `Book::open` and `commands::peer_rows` use `streamed`, which buffers one row of at most `Bounds::row` bytes including its line feed, consumes at most `Bounds::cap` bytes, stops at the first refused row, and drops an unterminated tail after a valid header. `Ledger::parse` reads an input string through `streamed` under `BOUNDS`.
//!
//! `Book::create` syncs the serialized header in an unnamed `O_TMPFILE`, links that inode at the ledger's name, and writes the header's line feed after `state::sync_directory` succeeds. The line feed makes the header a whole row. `Book::append` requires each line to pass `admissible`, refuses a session below the last line's, and limits the resulting ledger to `MAX_LEDGER` bytes.
//!
//! `single` requires the descriptor's inode to have exactly one link at the time of the check. `standing` looks up the entry at the ledger's name, `dir.join(LEDGER)`, without following a link, then requires `single`, that entry to be the descriptor's inode, and that entry's link count to be one. On every open, `Book::open` calls `standing` after row validation and again after its rereads, before the cut, the last whole row's rewrite, and both syncs. `Book::create` calls `single` and `state::installed` before writing the header's line feed. `Book::room` and `Book::append` call `standing` before a row write and require the length in the metadata it returns to equal the offset behind the book's last synced row; failure of either check leaves the book usable.

use std::ffi::CString;
use std::fs::{File, OpenOptions, TryLockError};
use std::hash::Hasher;
use std::io::{self, BufRead};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::ops::Op;
use super::owner::FORM;
use super::state;
use crate::storage::Session;

pub(crate) const LEDGER: &str = "ledger";
pub(crate) const MAX_LEDGER: u64 = 1 << 32;
const RUN: &str = "the ledger's header names a run outside 1 to 64 of A-Z a-z 0-9 . _ -";
const NO_HEADER: &str = "the ledger holds no header line";
pub(crate) const HEADER_BOUND: &str = "the ledger's header row is past a row's bound";
pub(crate) const MEMORY: &str = "the ledger's rows take more memory than its reader can reserve";
pub(crate) const LINKED: &str = "the ledger's file has a name besides the ledger's own, or none";
pub(crate) const RENAMED: &str =
    "the ledger's name holds another entry than the ledger's file, or none";
pub(crate) const CHANGED: &str =
    "the ledger's last whole row changed between its read and its rewrite";
pub(crate) const MOVED: &str =
    "the ledger's length or tail changed between its read and its rewrite";
pub(crate) const RESIZED: &str =
    "the ledger's file is of another length than the book's rows left it";
pub(crate) const LEFT: &str =
    "the ledger's name was left, and create wrote no line feed behind the created file's header";
pub(crate) const TAKEN: &str =
    "the ledger's name holds another file than the created one, or is unread";
pub(crate) const BARE: &str = "the ledger holds a byte behind its header line";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Header {
    pub(crate) form: u64,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) seed: u64,
    pub(crate) keys: u64,
}

impl Header {
    pub(crate) fn new(run: &str, cycle: u64, seed: u64, keys: u64) -> Self {
        Self {
            form: FORM,
            run: run.to_owned(),
            cycle,
            seed,
            keys,
        }
    }
}

pub(crate) fn named(run: &str) -> bool {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
    (1..=64).contains(&run.len()) && run.bytes().all(word)
}

/// Each `Line` records one acknowledged fill or invalidation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Line {
    pub(crate) seq: u64,
    #[serde(with = "word")]
    pub(crate) op: Op,
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) session: u64,
}

mod word {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::Op;

    pub(super) fn serialize<S: Serializer>(op: &Op, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(op.word())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Op, D::Error> {
        match <&str>::deserialize(deserializer)? {
            "fill" => Ok(Op::Fill),
            "invalidate" => Ok(Op::Invalidate),
            other => Err(D::Error::custom(format!("the op {other:?}"))),
        }
    }
}

fn admissible(line: &Line, keys: u64) -> bool {
    line.key < keys && line.version != 0 && Session::is_activated(line.session)
}

fn object<'a, T: Deserialize<'a>>(row: &'a str) -> Result<T, String> {
    if !row.starts_with('{') {
        return Err("it is no JSON object".to_owned());
    }
    serde_json::from_str(row).map_err(|error| error.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ledger {
    pub(crate) header: Header,
    pub(crate) lines: Vec<Line>,
}

impl Ledger {
    /// `Ledger::parse` and `Book::open` enforce the same input limits (`BOUNDS`).
    #[cfg(test)]
    pub(crate) fn parse(text: &str, expected: Option<&Header>) -> Result<Self, String> {
        (streamed(text.as_bytes(), expected, BOUNDS, &mut Vec::new()))
            .map(|read| read.ledger)
            .map_err(refusal)
    }

    #[cfg(test)]
    pub(crate) fn last(&self, key: u64) -> Option<&Line> {
        self.lines.iter().rev().find(|line| line.key == key)
    }
}

fn header_of(row: &str, expected: Option<&Header>) -> Result<Header, String> {
    let header: Header = object(row).map_err(|error| format!("the ledger's header: {error}"))?;
    if header.form != FORM || expected.is_some_and(|expected| *expected != header) {
        return Err("the ledger is of another form, run, cycle, seed or key count".to_owned());
    }
    if !named(&header.run) {
        return Err(RUN.to_owned());
    }
    Ok(header)
}

fn line_of(at: usize, row: &str, header: &Header, last: Option<&Line>) -> Result<Line, String> {
    let line: Line = object(row).map_err(|error| format!("the ledger's line {at}: {error}"))?;
    let fallen = last.is_some_and(|last| line.session < last.session);
    if line.seq != at as u64 || !admissible(&line, header.keys) || fallen {
        return Err(format!(
            "the ledger's line {at}: its seq, key, version or session"
        ));
    }
    Ok(line)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bounds {
    /// `streamed` holds a row of at most `row` bytes, its line feed included, and grows the row buffer up to `row` bytes of capacity; a caller's buffer keeps the capacity it brings.
    pub(crate) row: usize,
    /// `streamed` consumes at most `cap` bytes, an unterminated tail included.
    pub(crate) cap: u64,
    /// `streamed` keeps at most `lines` decoded data rows and refuses the next parsed row with `MEMORY`.
    pub(crate) lines: usize,
}

pub(crate) const BOUNDS: Bounds = Bounds {
    row: state::TEXT_LIMIT,
    cap: MAX_LEDGER,
    lines: usize::MAX,
};

#[derive(Debug)]
pub(crate) enum Unread {
    /// `streamed` retries `io::ErrorKind::Interrupted` and returns other `fill_buf` errors as `Unread::Io`.
    Io(io::Error),
    /// The input holds a byte past `Bounds::cap`.
    Cap,
    /// The first row, its line feed included, passed `Bounds::row` bytes. `streamed` refuses it at the block that crosses the bound, before it reads any later block.
    Header,
    /// A whole row holds bytes of no UTF-8.
    Text,
    /// `Row` carries refusal text from `header_of` or `line_of`, the data-row bound refusal, `NO_HEADER`, or `MEMORY`.
    Row(String),
}

#[derive(Debug)]
pub(crate) struct Streamed {
    pub(crate) ledger: Ledger,
    /// `taken` counts the consumed bytes, a dropped tail included.
    pub(crate) taken: u64,
    /// `whole` is the offset behind the last whole row.
    pub(crate) whole: u64,
    /// `last` is the offset at which the last whole row starts.
    pub(crate) last: u64,
    /// `digest` is `hashed` over the bytes of `last..whole` as `streamed` read them.
    pub(crate) digest: u64,
}

/// `streamed` parses a ledger one row at a time and holds at most `Bounds::row` bytes of a row in `row`.
///
/// `header_of` and `line_of` parse the text before the row's line feed. `serde_json` treats a trailing carriage return as JSON whitespace. Both the carriage return and the line feed count toward `Bounds::row` and `Bounds::cap`. `Vec::try_reserve` can reserve capacity beyond the decoded row count.
///
/// # Errors
///
/// `streamed` returns `Unread::Cap` before consuming a chunk that would exceed `Bounds::cap`, even in an unterminated tail. Within the cap, it returns `Unread::Header` after consuming the chunk that takes the header past `Bounds::row`, and `Unread::Row` after the line feed that ends an oversized data row. For complete rows within both bounds, invalid UTF-8 yields `Unread::Text`; `Unread::Row` carries the error text from `header_of` or `line_of`. The header must satisfy `header.form == FORM` and `named(&header.run)` and match `expected` when supplied. Each `Line` must satisfy `admissible(&line, header.keys)`. The `seq` values count from zero, and `session` values are nondecreasing across lines. An input that ends before a whole header row yields `Unread::Row` with `NO_HEADER`. After a valid header, `streamed` discards an unterminated tail. A reservation failure or a successfully parsed data row beyond `Bounds::lines` yields `Unread::Row` with `MEMORY`.
pub(crate) fn streamed(
    mut reader: impl BufRead,
    expected: Option<&Header>,
    bounds: Bounds,
    row: &mut Vec<u8>,
) -> Result<Streamed, Unread> {
    let mut header: Option<Header> = None;
    let mut lines: Vec<Line> = Vec::new();
    let (mut taken, mut whole, mut last, mut digest) = (0_u64, 0_u64, 0_u64, hashed(&[]));
    loop {
        row.clear();
        let mut past = false;
        let ended = loop {
            let block = match reader.fill_buf() {
                Ok(block) => block,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Unread::Io(error)),
            };
            if block.is_empty() {
                break false;
            }
            let feed = memchr::memchr(b'\n', block);
            let take = feed.map_or(block.len(), |at| at + 1);
            taken = (taken.checked_add(take as u64))
                .filter(|taken| *taken <= bounds.cap)
                .ok_or(Unread::Cap)?;
            past = past || row.len().saturating_add(take) > bounds.row;
            if !past {
                held(row, &block[..take], bounds.row)?;
            }
            reader.consume(take);
            if past && header.is_none() {
                return Err(Unread::Header);
            }
            if feed.is_some() {
                break true;
            }
        };
        if !ended {
            let header = header.ok_or_else(|| Unread::Row(NO_HEADER.to_owned()))?;
            let ledger = Ledger { header, lines };
            return Ok(Streamed {
                ledger,
                taken,
                whole,
                last,
                digest,
            });
        }
        if past {
            let at = lines.len();
            return Err(Unread::Row(format!(
                "the ledger's line {at} is past a row's bound"
            )));
        }
        let text = &row[..row.len() - 1];
        let text = std::str::from_utf8(text).map_err(|_| Unread::Text)?;
        if let Some(header) = &header {
            let line = line_of(lines.len(), text, header, lines.last()).map_err(Unread::Row)?;
            let more = if lines.len() < bounds.lines {
                1
            } else {
                usize::MAX
            };
            if lines.try_reserve(more).is_err() {
                return Err(Unread::Row(MEMORY.to_owned()));
            }
            lines.push(line);
        } else {
            header = Some(header_of(text, expected).map_err(Unread::Row)?);
        }
        (last, whole, digest) = (whole, taken, hashed(row));
    }
}

fn hashed(row: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(row);
    hasher.finish()
}

/// `refusal` gives `Book::open`'s text for each `Unread`.
pub(crate) fn refusal(unread: Unread) -> String {
    match unread {
        Unread::Io(error) => format!("the ledger: {:?}", error.kind()),
        Unread::Cap => format!("the ledger: {:?}", io::ErrorKind::FileTooLarge),
        Unread::Text => "the ledger's lines are no UTF-8 text".to_owned(),
        Unread::Header => NO_HEADER.to_owned(),
        Unread::Row(why) => why,
    }
}

fn held(row: &mut Vec<u8>, bytes: &[u8], bound: usize) -> Result<(), Unread> {
    let len = row.len().saturating_add(bytes.len());
    if len > row.capacity() {
        let grown = len.max(row.capacity().saturating_mul(2)).min(bound);
        (row.try_reserve_exact(grown.saturating_sub(row.len())))
            .map_err(|_| Unread::Row(MEMORY.to_owned()))?;
    }
    row.extend_from_slice(bytes);
    Ok(())
}

/// `lock_refusal` reports `WouldBlock` as writer contention and identifies other lock errors by `ErrorKind`.
pub(crate) fn lock_refusal(error: TryLockError) -> String {
    match error {
        TryLockError::WouldBlock => "the ledger has another writer".to_owned(),
        TryLockError::Error(error) => format!("the ledger's lock: {:?}", error.kind()),
    }
}

/// `Link` places a failure of [`Book::created`] against its link of the ledger's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    /// The failure stands ahead of the link or is the link's own, and the call added no entry.
    Ahead,
    /// The name was linked, so the call's file can stand there.
    Behind,
}

/// A `Book` from `create` or `open` holds an exclusive lock on the ledger's descriptor for its lifetime, so one writer assigns sequence numbers.
pub(crate) struct Book {
    file: File,
    /// `name` is the path expected to identify `file`.
    name: PathBuf,
    next: u64,
    /// `last` is the session of the ledger's last row, which bounds the next row's session from below.
    last: Option<u64>,
    keys: u64,
    len: u64,
    failed: bool,
}

impl Book {
    fn over(file: File, name: PathBuf, keys: u64, len: u64) -> Self {
        Self {
            file,
            name,
            next: 0,
            last: None,
            keys,
            len,
            failed: false,
        }
    }

    /// To test append error handling, pass a `File` that rejects writes, its path as `name`, and its byte length as `len`. `room` and `append` refuse with `RESIZED` a `len` other than the file's length.
    #[cfg(test)]
    pub(crate) fn unlocked(file: File, name: &Path, keys: u64, len: u64) -> Self {
        Self::over(file, name.to_owned(), keys, len)
    }

    /// `create` locks an unnamed `O_TMPFILE` in `dir` and syncs the serialized header before `linked` publishes the inode at `dir.join(LEDGER)`. The returned book retains the lock. `create` terminates the header only after `state::sync_directory` succeeds and `single` accepts the descriptor.
    ///
    /// # Errors
    ///
    /// `create` returns `Err` if `header.form != FORM`, `named` rejects `header.run`, serialization fails, or a file operation fails. If opening the `O_TMPFILE` fails, the error string reports the I/O error kind. An existing entry at `dir.join(LEDGER)` survives a failed `linked` call unchanged. If `state::sync_directory` fails, `create` appends `LEFT` to the formatted error, writes no line feed and unlinks no name. While the created file holds `dir.join(LEDGER)` with its header unterminated, `open` reports `NO_HEADER` and `create` reports `AlreadyExists`; a file that took `dir.join(LEDGER)` ahead of the failed sync stands there unchanged. A subsequent `single` failure also leaves the header unterminated. So does `TAKEN`, which `create` returns when `state::installed` refuses the entry at `dir.join(LEDGER)`. Writing or syncing the terminating line feed can fail after publication.
    pub(crate) fn create(dir: &Path, header: &Header) -> Result<Self, String> {
        Self::created(dir, header).map_err(|(_, reason)| reason)
    }

    /// `created` makes the book as [`Book::create`] does and returns each error with its place against the link, so
    /// a caller can tell a call that added nothing from one whose ledger may stand.
    pub(crate) fn created(dir: &Path, header: &Header) -> Result<Self, (Link, String)> {
        let failed = |error: io::Error| format!("the ledger: {:?}", error.kind());
        let ahead = |reason: String| (Link::Ahead, reason);
        let behind = |reason: String| (Link::Behind, reason);
        if header.form != FORM {
            return Err(ahead("the ledger's header is of another form".to_owned()));
        }
        if !named(&header.run) {
            return Err(ahead(RUN.to_owned()));
        }
        let line = serde_json::to_string(header).map_err(|error| ahead(error.to_string()))?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_TMPFILE)
            .open(dir)
            .map_err(|error| ahead(failed(error)))?;
        file.try_lock()
            .map_err(|error| ahead(lock_refusal(error)))?;
        (file.write_all_at(line.as_bytes(), 0))
            .and_then(|()| settled(&file))
            .map_err(|error| ahead(failed(error)))?;
        #[cfg(test)]
        if let Some(written) = WRITTEN.take() {
            written();
        }
        let name = dir.join(LEDGER);
        linked(&file, &name).map_err(|error| ahead(failed(error)))?;
        if let Err(error) = state::sync_directory(dir) {
            return Err(behind(format!("{}; {LEFT}", failed(error))));
        }
        let len = line.len() as u64;
        single(&file).map_err(behind)?;
        if state::installed(&name, &file).is_err() {
            return Err(behind(TAKEN.to_owned()));
        }
        (file.write_all_at(b"\n", len))
            .and_then(|()| file.sync_data())
            .map_err(|error| {
                behind(format!("the ledger's header line feed: {:?}", error.kind()))
            })?;
        Ok(Self::over(file, name, header.keys, len + 1))
    }

    /// `open` returns `Ok(None)` if `dir.join(LEDGER)` is missing. On success, the returned book holds the lock on the file it validated. Recovery discards only the bytes after the last line feed, writes the last whole row over itself and syncs the file and `dir`. The write dirties the row's pages for the `sync_all` that follows on the same descriptor, so a whole row whose own sync failed is synced again.
    ///
    /// # Errors
    ///
    /// `open` requires `expected.form == FORM`, an exclusive lock, and a regular file of at most `MAX_LEDGER` bytes. Under `BOUNDS`, `streamed` validates complete UTF-8 rows against `expected` and requires a line-feed-terminated header. If the first row exceeds the row bound, `open` reports `NO_HEADER` at the block that crosses the bound. After validation, `open` calls `standing` on the locked descriptor and `dir.join(LEDGER)`, compares the file length in the metadata `standing` returns with `Streamed::taken`, rereads the last whole row, rereads the bytes behind it, and calls `standing` and compares the length again. A file length other than `Streamed::taken` at either comparison yields `MOVED`. So does a reread of the bytes behind the last whole row that reaches the end of the file before `Streamed::taken` or finds a line feed. A digest mismatch against `Streamed::digest` yields `CHANGED`. Errors through these checks leave the file's bytes intact. A write or sync error can follow a successful cut.
    pub(crate) fn open(dir: &Path, expected: &Header) -> Result<Option<(Ledger, Self)>, String> {
        let failed = |error: io::Error| format!("the ledger: {:?}", error.kind());
        if expected.form != FORM {
            return Err("the ledger's header is of another form".to_owned());
        }
        let Some((file, name)) = Self::locked(dir)? else {
            return Ok(None);
        };
        let mut row = Vec::new();
        let read = streamed(io::BufReader::new(&file), Some(expected), BOUNDS, &mut row);
        let read = read.map_err(refusal)?;
        #[cfg(test)]
        if let Some(scanned) = SCANNED.take() {
            scanned();
        }
        let Streamed {
            ledger,
            taken,
            whole,
            last,
            digest,
        } = read;
        if standing(&file, &name)?.len() != taken {
            return Err(MOVED.to_owned());
        }
        reread(&file, last, whole, &mut row).map_err(failed)?;
        if hashed(&row) != digest {
            return Err(CHANGED.to_owned());
        }
        if !torn(&file, whole, taken).map_err(failed)? {
            return Err(MOVED.to_owned());
        }
        #[cfg(test)]
        if let Some(reread) = REREAD.take() {
            reread();
        }
        if standing(&file, &name)?.len() != taken {
            return Err(MOVED.to_owned());
        }
        if whole != taken {
            cut(&file, whole).map_err(failed)?;
        }
        file.write_all_at(&row, last).map_err(failed)?;
        settled(&file).map_err(failed)?;
        state::sync_directory(dir).map_err(failed)?;
        let mut book = Self::over(file, name, ledger.header.keys, whole);
        book.next = ledger.lines.len() as u64;
        book.last = ledger.lines.last().map(|line| line.session);
        Ok(Some((ledger, book)))
    }

    /// `locked` opens the entry at `dir.join(LEDGER)` with no link followed and no wait on a pipe, takes the ledger's lock on the descriptor and holds the file to a regular file of at most `MAX_LEDGER` bytes. It returns `Ok(None)` where no entry stands at the name, and else the descriptor with that name.
    fn locked(dir: &Path) -> Result<Option<(File, PathBuf)>, String> {
        let failed = |error: io::Error| format!("the ledger: {:?}", error.kind());
        let name = dir.join(LEDGER);
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&name);
        let file = match opened {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        file.try_lock().map_err(lock_refusal)?;
        let meta = file.metadata().map_err(failed)?;
        if !meta.file_type().is_file() || meta.len() > MAX_LEDGER {
            return Err("the ledger is no regular file of a ledger's size".to_owned());
        }
        Ok(Some((file, name)))
    }

    /// `bare` is the look at the ledger of a cycle none of whose acts was sent. It returns `Ok(None)` where no entry stands at `dir.join(LEDGER)`, and the ledger with its book where the file is one whole header line of `expected`, ended by its line feed, and no byte behind it. The book holds the lock from the look on, as a book of `open` does, so the caller judges with the file it looked at. `bare` writes no byte: where `open` cuts a torn tail and writes the last whole row again, `bare` refuses and the file stands as it stood.
    ///
    /// # Errors
    ///
    /// `bare` returns the refusals of `open` for the header's form, the lock, the file's type and size and a header that `streamed` refuses, a header with no line feed among them as `NO_HEADER`. It returns `BARE` for a file that holds a row or an unterminated tail behind its header line and for a file whose length is another than the bytes it read, and the refusals of `standing` for an entry at the ledger's name that is not the descriptor's file.
    pub(crate) fn bare(dir: &Path, expected: &Header) -> Result<Option<(Ledger, Self)>, String> {
        if expected.form != FORM {
            return Err("the ledger's header is of another form".to_owned());
        }
        let Some((file, name)) = Self::locked(dir)? else {
            return Ok(None);
        };
        let read = streamed(
            io::BufReader::new(&file),
            Some(expected),
            BOUNDS,
            &mut Vec::new(),
        );
        let Streamed {
            ledger,
            taken,
            whole,
            ..
        } = read.map_err(refusal)?;
        let headed = ledger.lines.is_empty() && whole == taken;
        if !headed || standing(&file, &name)?.len() != taken {
            return Err(BARE.to_owned());
        }
        Ok(Some((ledger, Self::over(file, name, expected.keys, whole))))
    }

    /// `append` advances the sequence number only after `sync_data` succeeds.
    ///
    /// # Errors
    ///
    /// Before writing, `append` rejects `Op::Get`, lines that fail `admissible`, sessions below the last row's session, and rows that would exceed `MAX_LEDGER`. It returns `LINKED` if the descriptor's inode has a link count other than one. Otherwise it returns `RENAMED` if the entry at the ledger's name is another inode or none, and then `LINKED` if the lookup of the ledger's name read that inode with a link count other than one. It returns `the ledger: <kind>` if a metadata read fails. It returns `RESIZED` if the length in the metadata `standing` returns is another than the offset behind the book's last synced row, at which the row's write starts. Each refusal leaves the book usable. After a write or sync failure, `append` attempts to truncate the file to its last synced length and sync it. If both operations succeed, `append` returns the original I/O error kind. If either fails, the error reports that the unsynced line may stand. After either recovery outcome, every later `append` on the same book fails before writing.
    pub(crate) fn append(
        &mut self,
        op: Op,
        key: u64,
        version: u64,
        session: u64,
    ) -> Result<Line, String> {
        let (line, row, len) = self.row(op, key, version, session)?;
        let written =
            (self.file.write_all_at(row.as_bytes(), self.len)).and_then(|()| synced(&self.file));
        if let Err(error) = written {
            self.failed = true;
            #[cfg(test)]
            if faulted(Fault::End) {
                std::panic::resume_unwind(Box::new("the appender ends at its failed sync"));
            }
            let cut = cut(&self.file, self.len).and_then(|()| self.file.sync_all());
            return Err(match cut {
                Ok(()) => format!("the ledger: {:?}", error.kind()),
                Err(uncut) => format!(
                    "the ledger: {:?}; the cut back failed ({:?}), so the unsynced line may stand",
                    error.kind(),
                    uncut.kind()
                ),
            });
        }
        self.next += 1;
        self.last = Some(session);
        self.len = len;
        Ok(line)
    }

    /// # Errors
    ///
    /// `room` preserves the ledger and returns the same pre-write error as `append` for the same row.
    pub(crate) fn room(&self, op: Op, key: u64, version: u64, session: u64) -> Result<(), String> {
        self.row(op, key, version, session).map(drop)
    }

    fn row(
        &self,
        op: Op,
        key: u64,
        version: u64,
        session: u64,
    ) -> Result<(Line, String, u64), String> {
        if self.failed {
            return Err("the ledger's earlier write or sync failed".to_owned());
        }
        if op == Op::Get {
            return Err("the ledger holds no line for a read".to_owned());
        }
        let line = Line {
            seq: self.next,
            op,
            key,
            version,
            session,
        };
        if !admissible(&line, self.keys) {
            return Err("the ledger holds no line of that key, version or session".to_owned());
        }
        if self.last.is_some_and(|last| session < last) {
            return Err(
                "the ledger holds no line under a session below its last line's".to_owned(),
            );
        }
        let row = serde_json::to_string(&line).map_err(|error| error.to_string())? + "\n";
        let len = (self.len.checked_add(row.len() as u64))
            .filter(|len| *len <= MAX_LEDGER)
            .ok_or("the line would take the ledger past its size")?;
        if standing(&self.file, &self.name)?.len() != self.len {
            return Err(RESIZED.to_owned());
        }
        Ok((line, row, len))
    }
}

#[cfg(test)]
thread_local! {
    /// `FAILED_SYNCS` counts the remaining `append` data syncs that return an injected error before the sync call.
    pub(crate) static FAILED_SYNCS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Tests select a ledger fault through `FAULT`.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    Cut,
    End,
    Reread,
    Settle,
    Tail,
}

#[cfg(test)]
thread_local! {
    pub(crate) static FAULT: std::cell::Cell<Option<Fault>> = const { std::cell::Cell::new(None) };
    /// `Book::open` takes and runs a callback stored in `SCANNED` once `streamed` has returned `Ok`, before `standing` reads the link count and the ledger's name.
    pub(crate) static SCANNED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// `Book::open` takes and runs a callback stored in `REREAD` once `torn` has returned `Ok(true)`, before its second `standing` call.
    pub(crate) static REREAD: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// `standing` takes and runs a callback stored in `LOOKED` after it looks the name up and before it reads the descriptor.
    pub(crate) static LOOKED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static WRITTEN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// `REPAIR_SYNCS` counts `settled` calls, including calls that `Fault::Settle` interrupts before `sync_all`.
    pub(crate) static REPAIR_SYNCS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn faulted(fault: Fault) -> bool {
    let planted = FAULT.get() == Some(fault);
    if planted {
        FAULT.set(None);
    }
    planted
}

/// `reread` fills `row` with the bytes of `last..whole`, which must span the last complete row.
fn reread(file: &File, last: u64, whole: u64, row: &mut Vec<u8>) -> io::Result<()> {
    #[cfg(test)]
    if faulted(Fault::Reread) {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    let len = (whole.checked_sub(last))
        .and_then(|len| usize::try_from(len).ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    row.resize(len, 0);
    file.read_exact_at(row, last)
}

/// `torn` returns `Ok(true)` when its reads cover `whole..taken` and encounter zero line feeds.
fn torn(file: &File, whole: u64, taken: u64) -> io::Result<bool> {
    #[cfg(test)]
    if faulted(Fault::Tail) {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    let mut block = [0_u8; 4096];
    let mut at = whole;
    while at < taken {
        let left = usize::try_from(taken.saturating_sub(at)).unwrap_or(usize::MAX);
        let read = match file.read_at(&mut block[..left.min(4096)], at) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if read == 0 || memchr::memchr(b'\n', &block[..read]).is_some() {
            return Ok(false);
        }
        at = at.saturating_add(read as u64);
    }
    Ok(true)
}

fn single(file: &File) -> Result<std::fs::Metadata, String> {
    let meta = (file.metadata()).map_err(|error| format!("the ledger: {:?}", error.kind()))?;
    if meta.nlink() == 1 {
        Ok(meta)
    } else {
        Err(LINKED.to_owned())
    }
}

/// `standing` returns the metadata that `single` samples from `file` after the `name` lookup. It returns `LINKED` if that sample, or the lookup's entry for the same inode, has a link count other than one.
fn standing(file: &File, name: &Path) -> Result<std::fs::Metadata, String> {
    let entry = std::fs::symlink_metadata(name);
    #[cfg(test)]
    if let Some(looked) = LOOKED.take() {
        looked();
    }
    let held = single(file)?;
    match entry {
        Ok(entry) if (entry.dev(), entry.ino()) != (held.dev(), held.ino()) => {
            Err(RENAMED.to_owned())
        }
        Ok(entry) if entry.nlink() != 1 => Err(LINKED.to_owned()),
        Ok(_) => Ok(held),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(RENAMED.to_owned()),
        Err(error) => Err(format!("the ledger: {:?}", error.kind())),
    }
}

/// `linked` calls `linkat` with `AT_SYMLINK_FOLLOW` on `/proc/thread-self/fd/<descriptor>`, which resolves to the inode open on `file`, and creates the hard link `path` to that inode. An existing entry at `path` fails the call with `AlreadyExists`.
pub(crate) fn linked(file: &File, path: &Path) -> io::Result<()> {
    let open = CString::new(format!("/proc/thread-self/fd/{}", file.as_raw_fd()))?;
    let path = CString::new(path.as_os_str().as_bytes())?;
    let (cwd, follow) = (libc::AT_FDCWD, libc::AT_SYMLINK_FOLLOW);
    // SAFETY: `open` and `path` are NUL-terminated strings that outlive the call.
    let status = unsafe { libc::linkat(cwd, open.as_ptr(), cwd, path.as_ptr(), follow) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn cut(file: &File, len: u64) -> io::Result<()> {
    #[cfg(test)]
    if faulted(Fault::Cut) {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    file.set_len(len)
}

/// `settled` syncs the ledger after `Book::create` writes the header and after `Book::open` repairs the ledger.
fn settled(file: &File) -> io::Result<()> {
    #[cfg(test)]
    {
        REPAIR_SYNCS.set(REPAIR_SYNCS.get() + 1);
        if faulted(Fault::Settle) {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
    }
    file.sync_all()
}

fn synced(file: &File) -> io::Result<()> {
    #[cfg(test)]
    if FAILED_SYNCS.get() > 0 {
        FAILED_SYNCS.set(FAILED_SYNCS.get() - 1);
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    file.sync_data()
}
