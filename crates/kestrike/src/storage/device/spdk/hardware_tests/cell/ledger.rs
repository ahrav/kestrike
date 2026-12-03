//! The ledger starts with a header line and records each acknowledgment in a synced line. `Ledger::parse` reads only newline-terminated lines.
//!
//! `Book::create` hard-links the synced staged header and writes its line feed after `state::sync_directory` succeeds. The line feed makes the header a complete row for `Ledger::parse`. `Book::append` requires each line to pass `admissible`, refuses a session below the last line's, and limits the resulting ledger to `MAX_LEDGER` bytes.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::ops::Op;
use super::owner::FORM;
use super::state;
use crate::storage::Session;

pub(crate) const LEDGER: &str = "ledger";
pub(crate) const MAX_LEDGER: u64 = 1 << 32;
const RUN: &str = "the ledger's header names a run outside 1 to 64 of A-Z a-z 0-9 . _ -";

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
    /// Parses the lines of `text` up to its last line feed and ignores the unterminated rest.
    ///
    /// # Errors
    ///
    /// `parse` reads newline-terminated rows. The header must satisfy `header.form == FORM` and `named(&header.run)` and match `expected` when supplied. Each `Line` must satisfy `admissible(&line, header.keys)`. The `seq` values count from zero, and `session` values are nondecreasing across lines.
    pub(crate) fn parse(text: &str, expected: Option<&Header>) -> Result<Self, String> {
        let whole = text.rfind('\n').map_or(0, |at| at + 1);
        let mut rows = text[..whole].lines();
        let first = rows.next().ok_or("the ledger holds no header line")?;
        let header: Header =
            object(first).map_err(|error| format!("the ledger's header: {error}"))?;
        if header.form != FORM || expected.is_some_and(|expected| *expected != header) {
            return Err("the ledger is of another form, run, cycle, seed or key count".to_owned());
        }
        if !named(&header.run) {
            return Err(RUN.to_owned());
        }
        let mut lines: Vec<Line> = Vec::new();
        for (at, row) in rows.enumerate() {
            let line: Line =
                object(row).map_err(|error| format!("the ledger's line {at}: {error}"))?;
            let fallen = (lines.last()).is_some_and(|last| line.session < last.session);
            if line.seq != at as u64 || !admissible(&line, header.keys) || fallen {
                return Err(format!(
                    "the ledger's line {at}: its seq, key, version or session"
                ));
            }
            lines.push(line);
        }
        Ok(Self { header, lines })
    }

    pub(crate) fn last(&self, key: u64) -> Option<&Line> {
        self.lines.iter().rev().find(|line| line.key == key)
    }
}

/// `cap` limits the returned buffer; `read_capped` reads at most one extra byte to detect overflow.
///
/// # Errors
///
/// `read_capped` propagates read errors and returns `FileTooLarge` if `reader` yields a byte past `cap`.
pub(crate) fn read_capped(reader: impl Read, cap: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(cap.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

/// `lock_refusal` reports `WouldBlock` as writer contention and identifies other lock errors by `ErrorKind`.
pub(crate) fn lock_refusal(error: TryLockError) -> String {
    match error {
        TryLockError::WouldBlock => "the ledger has another writer".to_owned(),
        TryLockError::Error(error) => format!("the ledger's lock: {:?}", error.kind()),
    }
}

/// A `Book` from `create` or `open` holds an exclusive lock on the ledger's descriptor for its lifetime, so one writer assigns sequence numbers.
pub(crate) struct Book {
    file: File,
    next: u64,
    /// `last` is the session of the ledger's last row, which bounds the next row's session from below.
    last: Option<u64>,
    keys: u64,
    len: u64,
    failed: bool,
}

impl Book {
    fn over(file: File, keys: u64, len: u64) -> Self {
        Self {
            file,
            next: 0,
            last: None,
            keys,
            len,
            failed: false,
        }
    }

    /// `unlocked` lets tests exercise append error handling with a `File` of `len` bytes that rejects writes.
    #[cfg(test)]
    pub(crate) fn unlocked(file: File, keys: u64, len: u64) -> Self {
        Self::over(file, keys, len)
    }

    /// The hard link makes the synced bytes of `header` visible at `dir.join(LEDGER)` in one step, under the lock the returned book holds; `create` writes the header's line feed after the directory sync succeeds.
    ///
    /// # Errors
    ///
    /// `create` returns `Err` on `header.form != FORM`, a run that fails `named`, serialization failure, or file operation failure. If `dir.join(LEDGER)` exists, the hard link preserves its contents. After publication, failure to remove the staged name leaves the header unterminated. If syncing `dir` fails, `create` calls `state::remove` on the ledger name. An unlink error leaves the unterminated header in place; a subsequent directory sync error leaves unlink durability uncertain. Writing or syncing the terminating line feed can also fail after publication. `open` rejects an unterminated header.
    pub(crate) fn create(dir: &Path, header: &Header) -> Result<Self, String> {
        let failed = |error: io::Error| format!("the ledger: {:?}", error.kind());
        if header.form != FORM {
            return Err("the ledger's header is of another form".to_owned());
        }
        if !named(&header.run) {
            return Err(RUN.to_owned());
        }
        let line = serde_json::to_string(header).map_err(|error| error.to_string())?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let staged = dir.join(format!("{LEDGER}.{}.{nanos}.staged", std::process::id()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&staged)
            .map_err(failed)?;
        let published = file.try_lock().map_err(lock_refusal).and_then(|()| {
            (file.write_all_at(line.as_bytes(), 0))
                .and_then(|()| file.sync_all())
                .and_then(|()| std::fs::hard_link(&staged, dir.join(LEDGER)))
                .map_err(failed)
        });
        let removed = std::fs::remove_file(&staged).map_err(failed);
        published?;
        removed?;
        if let Err(error) = state::sync_directory(dir) {
            return Err(match state::remove(dir, LEDGER) {
                Ok(()) => failed(error),
                Err(kept) => format!(
                    "{}; its removal is unproven ({:?}), so the ledger's name may stand unsynced",
                    failed(error),
                    kept.kind()
                ),
            });
        }
        let len = line.len() as u64;
        (file.write_all_at(b"\n", len))
            .and_then(|()| file.sync_data())
            .map_err(|error| format!("the ledger's header line feed: {:?}", error.kind()))?;
        Ok(Self::over(file, header.keys, len + 1))
    }

    /// `open` returns `Ok(None)` if `dir.join(LEDGER)` is missing. On success, the returned book holds the lock on the file it validated. Recovery discards only the bytes after the last line feed and syncs the file and `dir`.
    ///
    /// # Errors
    ///
    /// `open` requires `expected.form == FORM`, an exclusive lock, and a regular file of at most `MAX_LEDGER` bytes. Before truncation, `open` validates the complete-line prefix as UTF-8 and parses it against `expected`. The prefix must contain a line-feed-terminated header. If any check fails, `open` preserves the file contents. A sync error can follow successful truncation.
    pub(crate) fn open(dir: &Path, expected: &Header) -> Result<Option<(Ledger, Self)>, String> {
        let failed = |error: io::Error| format!("the ledger: {:?}", error.kind());
        if expected.form != FORM {
            return Err("the ledger's header is of another form".to_owned());
        }
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join(LEDGER));
        let mut file = match opened {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        file.try_lock().map_err(lock_refusal)?;
        let meta = file.metadata().map_err(failed)?;
        if !meta.file_type().is_file() || meta.len() > MAX_LEDGER {
            return Err("the ledger is no regular file of a ledger's size".to_owned());
        }
        let bytes = read_capped(&mut file, MAX_LEDGER).map_err(failed)?;
        let whole = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |at| at + 1);
        let text = std::str::from_utf8(&bytes[..whole])
            .map_err(|_| "the ledger's lines are no UTF-8 text".to_owned())?;
        let ledger = Ledger::parse(text, Some(expected))?;
        if whole != bytes.len() {
            file.set_len(whole as u64).map_err(failed)?;
        }
        rewritten(&file, &bytes[..whole]).map_err(failed)?;
        file.sync_all().map_err(failed)?;
        state::sync_directory(dir).map_err(failed)?;
        let mut book = Self::over(file, ledger.header.keys, whole as u64);
        book.next = ledger.lines.len() as u64;
        book.last = ledger.lines.last().map(|line| line.session);
        Ok(Some((ledger, book)))
    }

    /// `append` advances the sequence number only after `sync_data` succeeds.
    ///
    /// # Errors
    ///
    /// `append` rejects `Op::Get`, lines that fail `admissible`, a session below the last row's, and rows that would exceed `MAX_LEDGER` before writing. A write or sync failure cuts the file back to its last synced length, syncs it, and returns the I/O error kind; where the cut or its sync fails, the error says that the unsynced line may stand. Every later `append` on the same book fails before writing.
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
}

#[cfg(test)]
thread_local! {
    pub(crate) static FAULT: std::cell::Cell<Option<Fault>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn faulted(fault: Fault) -> bool {
    let planted = FAULT.get() == Some(fault);
    if planted {
        FAULT.set(None);
    }
    planted
}

fn rewritten(file: &File, rows: &[u8]) -> io::Result<()> {
    let last = (rows[..rows.len().saturating_sub(1)].iter())
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    file.write_all_at(&rows[last..], last as u64)
}

fn cut(file: &File, len: u64) -> io::Result<()> {
    #[cfg(test)]
    if faulted(Fault::Cut) {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    file.set_len(len)
}

fn synced(file: &File) -> io::Result<()> {
    #[cfg(test)]
    if FAILED_SYNCS.get() > 0 {
        FAILED_SYNCS.set(FAILED_SYNCS.get() - 1);
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    file.sync_data()
}
