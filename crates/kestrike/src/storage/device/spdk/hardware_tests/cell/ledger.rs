//! The ledger starts with a header line and records each acknowledgment in a synced line. `Ledger::parse` reads only newline-terminated lines.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::ops::Op;
use super::owner::FORM;
use super::state;

pub(crate) const LEDGER: &str = "ledger";
const MAX_LEDGER: u64 = 1 << 32;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    seq: u64,
    op: String,
    key: u64,
    version: u64,
    session: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) seq: u64,
    pub(crate) op: Op,
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) session: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ledger {
    pub(crate) header: Header,
    pub(crate) lines: Vec<Line>,
    whole: usize,
}

impl Ledger {
    pub(crate) fn parse(text: &str, expected: Option<&Header>) -> Result<Self, String> {
        let whole = text.rfind('\n').map_or(0, |at| at + 1);
        let mut rows = text[..whole].lines();
        let first = rows.next().ok_or("the ledger holds no header line")?;
        let header: Header =
            serde_json::from_str(first).map_err(|error| format!("the ledger's header: {error}"))?;
        if header.form != FORM || expected.is_some_and(|expected| *expected != header) {
            return Err("the ledger is of another form, run, cycle, seed or key count".to_owned());
        }
        let mut lines = Vec::new();
        for (at, row) in rows.enumerate() {
            let wire: Wire = serde_json::from_str(row)
                .map_err(|error| format!("the ledger's line {at}: {error}"))?;
            let op = match wire.op.as_str() {
                "fill" => Op::Fill,
                "invalidate" => Op::Invalidate,
                _ => return Err(format!("the ledger's line {at}: the op {:?}", wire.op)),
            };
            if wire.seq != at as u64 || wire.key >= header.keys || wire.version == 0 {
                return Err(format!("the ledger's line {at}: its seq, key or version"));
            }
            lines.push(Line {
                seq: wire.seq,
                op,
                key: wire.key,
                version: wire.version,
                session: wire.session,
            });
        }
        Ok(Self {
            header,
            lines,
            whole,
        })
    }

    pub(crate) fn last(&self, key: u64) -> Option<&Line> {
        self.lines.iter().rev().find(|line| line.key == key)
    }
}

pub(crate) struct Book {
    file: File,
    next: u64,
    keys: u64,
    failed: bool,
}

impl Book {
    pub(crate) fn over(file: File, keys: u64) -> Self {
        Self {
            file,
            next: 0,
            keys,
            failed: false,
        }
    }

    fn locked(file: &File) -> Result<(), String> {
        file.try_lock()
            .map_err(|error| format!("the ledger has another writer: {error:?}"))
    }

    pub(crate) fn create(dir: &Path, header: &Header) -> Result<Self, String> {
        let failed = |error: std::io::Error| format!("the ledger: {:?}", error.kind());
        if header.form != FORM {
            return Err("the ledger's header is of another form".to_owned());
        }
        let mut file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(LEDGER))
            .map_err(failed)?;
        Self::locked(&file)?;
        if file.metadata().map_err(failed)?.len() != 0 {
            return Err("the ledger gained a writer during its creation".to_owned());
        }
        let line = serde_json::to_string(header).map_err(|error| error.to_string())?;
        file.write_all(format!("{line}\n").as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| state::sync_directory(dir))
            .map_err(failed)?;
        Ok(Self::over(file, header.keys))
    }

    /// Opens a standing ledger once, reads it through that descriptor and truncates the file at its last line feed. Returns `None` for an absent ledger.
    pub(crate) fn open(dir: &Path, expected: &Header) -> Result<Option<(Ledger, Self)>, String> {
        let failed = |error: std::io::Error| format!("the ledger: {:?}", error.kind());
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join(LEDGER));
        let mut file = match opened {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        Self::locked(&file)?;
        let meta = file.metadata().map_err(failed)?;
        if !meta.file_type().is_file() || meta.len() > MAX_LEDGER {
            return Err("the ledger is no regular file of a ledger's size".to_owned());
        }
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(failed)?;
        if !text.contains('\n') {
            let line = serde_json::to_string(expected).map_err(|error| error.to_string())?;
            let line = format!("{line}\n");
            if !line.starts_with(&text) {
                return Err("the ledger holds no header line of this exercise".to_owned());
            }
            text = line;
            file.set_len(0)
                .and_then(|()| file.seek(SeekFrom::Start(0)))
                .and_then(|_| file.write_all(text.as_bytes()))
                .and_then(|()| file.sync_all())
                .map_err(failed)?;
        }
        let ledger = Ledger::parse(&text, Some(expected))?;
        if ledger.whole != text.len() {
            file.set_len(ledger.whole as u64)
                .and_then(|()| file.sync_all())
                .map_err(failed)?;
        }
        file.seek(SeekFrom::End(0)).map_err(failed)?;
        file.sync_all().map_err(failed)?;
        state::sync_directory(dir).map_err(failed)?;
        let mut book = Self::over(file, ledger.header.keys);
        book.next = ledger.lines.len() as u64;
        Ok(Some((ledger, book)))
    }

    pub(crate) fn append(
        &mut self,
        op: Op,
        key: u64,
        version: u64,
        session: u64,
    ) -> Result<Line, String> {
        if self.failed {
            return Err("the ledger's earlier write or sync failed".to_owned());
        }
        if key >= self.keys || version == 0 {
            return Err("the ledger holds no line of that key or version".to_owned());
        }
        let wire = Wire {
            seq: self.next,
            op: match op {
                Op::Fill => "fill",
                Op::Invalidate => "invalidate",
                Op::Get => return Err("the ledger holds no line for a read".to_owned()),
            }
            .to_owned(),
            key,
            version,
            session,
        };
        let line = serde_json::to_string(&wire).map_err(|error| error.to_string())?;
        let written = (self.file.write_all(format!("{line}\n").as_bytes()))
            .and_then(|()| self.file.sync_data());
        if let Err(error) = written {
            self.failed = true;
            return Err(format!("the ledger: {:?}", error.kind()));
        }
        self.next += 1;
        Ok(Line {
            seq: wire.seq,
            op,
            key,
            version,
            session,
        })
    }
}
