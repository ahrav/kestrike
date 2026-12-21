//! The two record files of a supervised volume, in its state directory: the supervisor's record, to which the
//! shell appends one line for each start, each end, each status that is a child's first or changes its phase
//! and each line of its child's standard output that is no open line, and the open file, which holds the
//! newest open line the child printed.
//!
//! A line of the record is its kind, then `volume=`, `incarnation=` and `at_us=`, the reading of the host's
//! boot clock in microseconds at which the shell wrote it, then the kind's own fields:
//!
//! - `start`: `pid=`, the child's process ID; `started=`, the clock tick since boot its process started in,
//!   or `none` where the process table did not show it; `command=`, its command line to the line's end.
//! - `status`: `phase=`, the phase of a status the child published, and for the phase `Withdrawn`
//!   `withdrawal=`, the withdrawal label of the status's volume entry where it holds one; each is the name
//!   of the label's variant in the report's label table, which holds no other text for it.
//! - `end`: `exit=` with the exit code or `signal=` with the signal number, as the wait through the child's
//!   descriptor returned it, and `label=`, the exit label by its word of [`LABELS`].
//! - `line`: `text=`, a line of the child's standard output that does not begin with the open line's tag, to
//!   the line's end, as the child wrote it.
//!
//! Invariants owned by this module:
//!
//! - ONE-SUPERVISOR: [`Record::open`] takes an exclusive lock on the record's file and holds it for the
//!   record's life, so a second supervisor of the same state directory is refused there, ahead of its first
//!   child, and the record has one writer.
//! - LINES-WHOLE: each line goes to the record in one write to a file opened for appending, with its line
//!   feed. Behind a write that took a part of a line, the next one opens with a line feed, so the part
//!   stands on a line of its own.
//! - OPEN-WHOLE: the open file is replaced through the record writer's staged rename
//!   (`Mappings::write_private`), so a reader finds the earlier line or the new one, whole.
//! - ONE-SPELLING: [`LABELS`] is the one table of the exit labels' words. The record's `label=`, the word a
//!   starter gives a child for the volume's last end and a reader of the record all take a label's word
//!   from it.
//!
//! The record is written with no sync and holds times of one boot's clock: it is what an operator and a
//! starter read of a running supervisor, and nothing of it is read back into a start. It grows by its lines
//! until a reset of the state directory empties it ([`reset_files`], [`emptied_in_place`]).

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::super::{HeldDirectory, Mappings, STAGING_SUFFIX};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase, Withdrawal};
use crate::host::link::Incarnation;

/// The name of the supervisor's record in the state directory.
pub const RECORD_NAME: &str = "supervisor";
/// The name of the open file in the state directory.
pub const OPEN_NAME: &str = "open";

/// The words of the exit labels, each with the label it names: `none` for a volume with no last end and for
/// an end that names no label, and the eight labels of the closed set (ONE-SPELLING).
pub const LABELS: [(&str, Option<Ended>); 9] = [
    ("none", None),
    ("stopped", Some(Ended::Stopped)),
    ("rerun", Some(Ended::Rerun)),
    ("held", Some(Ended::Held)),
    ("deposed", Some(Ended::Deposed)),
    ("retire", Some(Ended::Retire)),
    ("refused", Some(Ended::Refused)),
    ("retired", Some(Ended::Retired)),
    ("fault", Some(Ended::Fault)),
];

/// The word of [`LABELS`] that names `label`.
pub fn word(label: Option<Ended>) -> &'static str {
    let listed = LABELS.iter().find(|(_, named)| *named == label);
    listed.map_or("none", |(word, _)| word)
}

/// How a wait through a child's descriptor read its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// The child exited with this code.
    Exit(i32),
    /// A signal of this number ended the child.
    Signal(i32),
}

/// The supervisor's record and the open file of one state directory (ONE-SUPERVISOR).
#[derive(Debug)]
pub(super) struct Record {
    /// The record's file, open for appending, with the supervisor's lock on it.
    file: File,
    state: PathBuf,
    volume: VolumeId,
    /// Whether the last write took a part of its line (LINES-WHOLE).
    torn: bool,
}

impl Record {
    /// The record of `state` for the supervisor of `volume`: the record's file, created where it is absent,
    /// under an exclusive lock that this value holds for its life.
    ///
    /// # Errors
    ///
    /// The error of the open, which follows no link at the record's name; `InvalidInput` for an entry there
    /// that is no regular file; and `WouldBlock` where another process holds the lock, a supervisor of the
    /// same state directory.
    pub(super) fn open(state: &Path, volume: VolumeId) -> io::Result<Self> {
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(state.join(RECORD_NAME))?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the supervisor's record is no regular file",
            ));
        }
        file.try_lock().map_err(|refused| match refused {
            std::fs::TryLockError::WouldBlock => io::ErrorKind::WouldBlock.into(),
            std::fs::TryLockError::Error(error) => error,
        })?;
        Ok(Self {
            file,
            state: state.to_owned(),
            volume,
            torn: false,
        })
    }

    /// Appends one line of `kind` for `incarnation` at `at_us`, with `fields` behind the three every line
    /// carries (LINES-WHOLE). Each line feed and carriage return of `fields` is written as a space, so a
    /// line holds one line.
    ///
    /// # Errors
    ///
    /// The error of the write, or `WriteZero` for a write that took a part of the line.
    fn append(
        &mut self,
        kind: &str,
        incarnation: Incarnation,
        at_us: u64,
        fields: &[u8],
    ) -> io::Result<()> {
        let (volume, incarnation) = (self.volume.as_str(), incarnation.get());
        let mut line = Vec::with_capacity(96 + fields.len());
        if self.torn {
            line.push(b'\n');
        }
        write!(
            line,
            "{kind} volume={volume} incarnation={incarnation} at_us={at_us} "
        )?;
        line.extend(fields.iter().map(|byte| match byte {
            b'\n' | b'\r' => b' ',
            byte => *byte,
        }));
        line.push(b'\n');
        let written = self.file.write(&line);
        self.torn = !matches!(written, Ok(taken) if taken == line.len());
        match written {
            Ok(_) if self.torn => Err(io::ErrorKind::WriteZero.into()),
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// The `start` line of the child `pid` the shell started as `incarnation` with `command`, whose process
    /// started in the clock tick `started`.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn started(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        (pid, started): (u32, Option<u64>),
        command: &[OsString],
    ) -> io::Result<()> {
        let started = started.map_or_else(|| "none".to_owned(), |tick| tick.to_string());
        let mut fields = format!("pid={pid} started={started} command=").into_bytes();
        for (at, word) in command.iter().enumerate() {
            if at > 0 {
                fields.push(b' ');
            }
            fields.extend_from_slice(word.as_bytes());
        }
        self.append("start", incarnation, at_us, &fields)
    }

    /// The `status` line of a status of the child of `incarnation` in `phase`, with the withdrawal label
    /// `withdrawal` of its volume entry, which the line carries for the phase `Withdrawn` alone.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn status(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        phase: Phase,
        withdrawal: Option<Withdrawal>,
    ) -> io::Result<()> {
        let fields = match withdrawal {
            Some(label) if phase == Phase::Withdrawn => {
                format!("phase={phase:?} withdrawal={label:?}")
            }
            _ => format!("phase={phase:?}"),
        };
        self.append("status", incarnation, at_us, fields.as_bytes())
    }

    /// The `end` line of the child of `incarnation`, whose wait returned `waited` at `at_us`, under `label`.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn ended(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        waited: Waited,
        label: Option<Ended>,
    ) -> io::Result<()> {
        let waited = match waited {
            Waited::Exit(code) => format!("exit={code}"),
            Waited::Signal(signal) => format!("signal={signal}"),
        };
        let fields = format!("{waited} label={}", word(label));
        self.append("end", incarnation, at_us, fields.as_bytes())
    }

    /// The `line` line of `text`, a line of the standard output of the child of `incarnation` that is no open
    /// line, without its line feed.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn line(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        text: &[u8],
    ) -> io::Result<()> {
        let mut fields = b"text=".to_vec();
        fields.extend_from_slice(text);
        self.append("line", incarnation, at_us, &fields)
    }

    /// Replaces the open file with `line`, an open line of the child without its line feed (OPEN-WHOLE). An
    /// entry at the open file's staging name is one an earlier replacement of this record's one writer left
    /// ahead of its rename, and is removed first.
    ///
    /// # Errors
    ///
    /// The error of that removal, other than for a name that links nothing, and of the record write.
    pub(super) fn opened(&mut self, line: &[u8]) -> io::Result<()> {
        let path = self.state.join(OPEN_NAME);
        let mut staging = path.clone().into_os_string();
        staging.push(STAGING_SUFFIX);
        match std::fs::remove_file(&staging) {
            Ok(()) => {}
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let mut whole = line.to_vec();
        whole.push(b'\n');
        Mappings::write_private(&path, &whole).map(drop)
    }
}

/// The two record files of the state directory `state` that stand, each opened for writing, for a reset to
/// empty behind its removals: the supervisor's record and the open file. Each name is read through the held
/// directory with no link followed, and `kept` names the files a reset keeps, by device and inode.
///
/// # Errors
///
/// As text for the caller's operator, with nothing emptied: an entry under one of the two names that cannot
/// be read or opened, that is no regular file, or that is a file of `kept` under another name.
pub(crate) fn reset_files(
    state: &HeldDirectory,
    kept: &[((u64, u64), &str)],
) -> Result<Vec<(&'static str, File)>, String> {
    use std::os::unix::fs::MetadataExt;
    let mut records = Vec::new();
    for name in [RECORD_NAME, OPEN_NAME] {
        let entry = match state.link_metadata(name.as_ref()) {
            Ok(entry) => entry,
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!(
                    "supervisor's records: the entry {name:?} cannot be read, and nothing is removed: {error}"
                ));
            }
        };
        if !entry.file_type().is_file() {
            return Err(format!(
                "supervisor's records: the entry {name:?} of the state directory is no regular file, and a \
                 reset empties records alone; nothing is removed"
            ));
        }
        let numbers = (entry.dev(), entry.ino());
        if let Some((_, what)) = kept.iter().find(|(file, _)| *file == numbers) {
            return Err(format!(
                "supervisor's records: the entry {name:?} of the state directory is {what} under another name, \
                 which a reset keeps; nothing is removed"
            ));
        }
        let file = state.regular(name.as_ref(), true).map_err(|error| {
            format!(
                "supervisor's records: the entry {name:?} does not open, and nothing is removed: {error}"
            )
        })?;
        records.push((name, file));
    }
    Ok(records)
}

/// Empties each file of `records`, which [`reset_files`] opened, in place: the file keeps its name, its inode
/// and a supervisor's lock on it, and a supervisor that still appends to it writes on from its new end.
///
/// # Errors
///
/// As text for the caller's operator: the first file that did not empty, with the files behind it as they
/// stood, which a further reset empties.
pub(crate) fn emptied_in_place(records: Vec<(&'static str, File)>) -> Result<(), String> {
    for (name, file) in records {
        file.set_len(0).map_err(|error| {
            format!("supervisor's records: the entry {name:?} was not emptied: {error}")
        })?;
    }
    Ok(())
}
