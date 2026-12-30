//! The record of a cleared checkpoint: the entry [`DROP_RECORD_NAME`] of an owner's state directory. It holds
//! the refusal and the cause of a warm load whose checkpoint the cold fallback clears, and the tenure
//! `(g, owner, E)` that clears it. The owner writes it ahead of the write that clears the checkpoint, and the
//! next owner process of the directory reads it into the recovery status its incarnation starts from, so the
//! cold open behind the clear reports the refusal and the cause across the end of the process that cleared.
//!
//! Invariants:
//!
//! - ONE-FORM: the record is [`DROP_RECORD_BYTES`] bytes, little-endian: at 0 the version 1 (`u32`); at 4 the
//!   refusal's code, 1 to 12 in the order in which `LoadRefusal` declares its variants; at 5 the cause's
//!   code, 1 for `Saved` and 2 for `Limit`; at 6 two zero bytes; at 8 the generation (`u64`); at 16 the owner
//!   (`u64`); at 24 `E` (`u32`); at 28 the crc32c of the first 28 bytes. [`DropRecord::encode`] writes no other
//!   form and refuses a cause the fallback does not drop behind and an `E` that no clearing tenure holds, and
//!   [`DropRecord::decode`] reads no other: it checks the length, then the version, then the checksum, then
//!   each field, and refuses a code outside its table, a padding byte that is not zero, a generation or an
//!   owner that the records' types do not hold, zero among them, and an `E` of zero or above the largest one a
//!   shard record holds ([`ATTEMPTS_MAX`]). No activated tenure holds `E` = 0, so no owner writes such a
//!   record, and one that read would be reported at each cold open of its generation and owner.
//! - KEPT-AHEAD: [`OwnerLock::keep_drop`] answers `Ok` only behind the sync of the record's file, the rename
//!   over the record's name and the sync of the state directory, in a directory that passed the check of the
//!   host-local record's directory, so a caller that sends its clear behind an `Ok` sends it behind a record
//!   that a process end leaves standing. A write replaces the record of an earlier clear, and it removes
//!   first an entry at the record's own staging name, which a process that ended between the staging link and
//!   the rename leaves and which the owner lock's sweep does not know.
//! - READ-OR-NONE: [`OwnerLock::kept_status`] notes a cleared checkpoint only from a record that passed every
//!   check of the decoder, read as a private regular file of the state directory's user. A name that links
//!   nothing gives the status of no attempt. A record that does not read or does not decode gives the same
//!   status beside one line that names the record and the check that refused it: it holds no start back and
//!   reports no value.
//!
//! The module judges no record stale. The status it returns keeps the record's tenure, and the status's own
//! rule reports the record only on a cold open of the same generation and owner at a higher `E`
//! ([`RecoveryStatus::fallen_back_behind`]), so a record stands until the next clear replaces it or a reset
//! of the state directory removes it.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::fs::MetadataExt;

use super::lock::OwnerLock;
use super::mappings::{Mappings, STAGING_SUFFIX};
use super::record_step::{RecordStep, step};
use crate::failover::assignment::{Reader, is_zero};
use crate::failover::record::RecordError;
use crate::failover::records::{ATTEMPTS_MAX, Host};
use crate::failover::report::{FellBack, RecoveryStatus};
use crate::failover::retire::Target;
use crate::net::ownership::ShardGeneration;
use crate::storage::{LoadCause, LoadRefusal};

/// The record's name in the state directory.
pub const DROP_RECORD_NAME: &str = "checkpoint-drop";

/// The record's length (ONE-FORM).
const DROP_RECORD_BYTES: usize = 32;

const VERSION: u32 = 1;
const CRC_AT: usize = DROP_RECORD_BYTES - 4;

/// The refusals in the order `LoadRefusal` declares them: a refusal's code is one past its place here
/// (ONE-FORM). The match holds the table to every variant, so a further refusal takes a code here before
/// the crate builds.
const REFUSALS: [LoadRefusal; 12] = [
    LoadRefusal::Limits,
    LoadRefusal::Memory,
    LoadRefusal::Bounds,
    LoadRefusal::Key,
    LoadRefusal::Slot,
    LoadRefusal::Overlap,
    LoadRefusal::Units,
    LoadRefusal::Entries,
    LoadRefusal::StaleWrite,
    LoadRefusal::Unreadable,
    LoadRefusal::Unrestorable,
    LoadRefusal::OtherEncoding,
];
const _: fn(LoadRefusal) = |refusal| match refusal {
    LoadRefusal::Limits
    | LoadRefusal::Memory
    | LoadRefusal::Bounds
    | LoadRefusal::Key
    | LoadRefusal::Slot
    | LoadRefusal::Overlap
    | LoadRefusal::Units
    | LoadRefusal::Entries
    | LoadRefusal::StaleWrite
    | LoadRefusal::Unreadable
    | LoadRefusal::Unrestorable
    | LoadRefusal::OtherEncoding => {}
};

/// The causes the fallback drops behind ([`LoadCause::droppable`]): a cause's code is one past its place
/// here (ONE-FORM).
const CAUSES: [LoadCause; 2] = [LoadCause::Saved, LoadCause::Limit];

/// The code of `value`, one past its place in `table`, or `None` for a value the table lacks.
fn code<T: PartialEq>(table: &[T], value: T) -> Option<u8> {
    let at = table.iter().position(|listed| *listed == value)?;
    u8::try_from(at + 1).ok()
}

/// The value of `code` in `table`, or `None` for the code 0 and for a code past the table.
fn coded<T: Copy>(table: &[T], code: u8) -> Option<T> {
    table.get(usize::from(code).checked_sub(1)?).copied()
}

/// `attempts` where a clearing tenure can hold it as its `E`, and `None` for zero and for a value above
/// [`ATTEMPTS_MAX`] (ONE-FORM).
fn clearing(attempts: u32) -> Option<u32> {
    (1..=ATTEMPTS_MAX).contains(&attempts).then_some(attempts)
}

/// One record of a cleared checkpoint: the refusal and the cause of the warm load, and the tenure
/// `(g, owner, E)` whose fallback clears the checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropRecord {
    pub fell_back: FellBack,
    pub tenure: Target,
}

impl DropRecord {
    /// The record's bytes (ONE-FORM).
    ///
    /// # Errors
    ///
    /// `Field` for a cause the fallback does not drop behind, which the form holds no code for, and for an `E`
    /// of zero or above [`ATTEMPTS_MAX`], which no clearing tenure holds.
    pub fn encode(&self) -> Result<[u8; DROP_RECORD_BYTES], RecordError> {
        let refusal = code(&REFUSALS, self.fell_back.refusal).ok_or(RecordError::Field)?;
        let cause = code(&CAUSES, self.fell_back.cause).ok_or(RecordError::Field)?;
        let attempts = clearing(self.tenure.attempts).ok_or(RecordError::Field)?;
        let mut out = [0; DROP_RECORD_BYTES];
        out[..4].copy_from_slice(&VERSION.to_le_bytes());
        out[4] = refusal;
        out[5] = cause;
        out[8..16].copy_from_slice(&self.tenure.generation.get().to_le_bytes());
        out[16..24].copy_from_slice(&self.tenure.owner.get().to_le_bytes());
        out[24..CRC_AT].copy_from_slice(&attempts.to_le_bytes());
        let crc = crate::storage::Crc32c::detect().checksum(&out[..CRC_AT]);
        out[CRC_AT..].copy_from_slice(&crc.to_le_bytes());
        Ok(out)
    }

    /// Decodes a record, checking its length, then its version, then its crc32c, then its fields (ONE-FORM).
    ///
    /// # Errors
    ///
    /// `Length`, `Version`, `Torn` and `Field` name the first failed check; `Field` includes a refusal's or a
    /// cause's code outside its table, a padding byte that is not zero, a generation or an owner that its
    /// type does not hold, zero among them, and an `E` of zero or above [`ATTEMPTS_MAX`].
    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        if bytes.len() != DROP_RECORD_BYTES {
            return Err(RecordError::Length);
        }
        if bytes[..4] != VERSION.to_le_bytes() {
            return Err(RecordError::Version);
        }
        let stored = u32::from_le_bytes(bytes[CRC_AT..].try_into().expect("four crc bytes"));
        if crate::storage::Crc32c::detect().checksum(&bytes[..CRC_AT]) != stored {
            return Err(RecordError::Torn);
        }
        let mut r = Reader(&bytes[4..CRC_AT]);
        let [refusal, cause, padding @ ..]: [u8; 4] = r.take()?;
        let refusal = coded(&REFUSALS, refusal).ok_or(RecordError::Field)?;
        let cause = coded(&CAUSES, cause).ok_or(RecordError::Field)?;
        let generation = ShardGeneration::new(r.u64()?).ok_or(RecordError::Field)?;
        let owner = Host::new(r.u64()?).ok_or(RecordError::Field)?;
        let attempts = clearing(r.u32()?).ok_or(RecordError::Field)?;
        if !is_zero(&padding) {
            return Err(RecordError::Field);
        }
        Ok(Self {
            fell_back: FellBack { refusal, cause },
            tenure: Target {
                generation,
                owner,
                attempts,
            },
        })
    }
}

fn name() -> &'static OsStr {
    OsStr::new(DROP_RECORD_NAME)
}

/// The record's staging name, at which the record writer links its synced file ahead of the rename.
fn staging() -> OsString {
    format!("{DROP_RECORD_NAME}{STAGING_SUFFIX}").into()
}

/// The line of a record that stands and is not read (READ-OR-NONE): the record's name and `check`, the check
/// that refused it.
fn unread(check: impl std::fmt::Display) -> String {
    format!(
        "the record {DROP_RECORD_NAME} is not read, and this start reports no cleared checkpoint from it: {check}"
    )
}

impl OwnerLock {
    /// Writes `record` as the state directory's record of a cleared checkpoint (KEPT-AHEAD). Its caller sends
    /// the clear only behind an `Ok`.
    ///
    /// # Errors
    ///
    /// With nothing written: `InvalidInput` for a record the form does not hold ([`DropRecord::encode`]), the
    /// refusal of the state directory's check, and the error of the removal of an entry at the record's staging
    /// name, other than for a name that links nothing. Then the errors of the record write, behind which the
    /// record's name links what it linked or the written file.
    pub fn keep_drop(&self, record: &DropRecord) -> io::Result<()> {
        let bytes = record.encode().map_err(|refused| {
            let text = format!("the record of a cleared checkpoint is not encoded: {refused:?}");
            io::Error::new(io::ErrorKind::InvalidInput, text)
        })?;
        self.check_authority_directory().map_err(|refused| {
            io::Error::other(format!("the state directory is refused: {refused:?}"))
        })?;
        let directory = self.directory();
        match step(RecordStep::Unlink, || directory.unlink(&staging())) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        Mappings::write_private_in(directory, name(), &bytes)
    }

    /// The recovery status an incarnation of this directory's owner starts from, and the line of a record that
    /// stands and is not read (READ-OR-NONE). The status is `RecoveryStatus::NO_ATTEMPT`, with the record's
    /// refusal, cause and tenure noted as a cold fallback where the record reads and decodes
    /// ([`RecoveryStatus::fell_back`]).
    pub fn kept_status(&self) -> (RecoveryStatus, Option<String>) {
        let mut status = RecoveryStatus::NO_ATTEMPT;
        match self.kept_drop() {
            Ok(Some(DropRecord { fell_back, tenure })) => {
                status.fell_back(fell_back.refusal, fell_back.cause, tenure);
                (status, None)
            }
            Ok(None) => (status, None),
            Err(line) => (status, Some(line)),
        }
    }

    /// The record that stands, or `None` for a name that links nothing.
    ///
    /// # Errors
    ///
    /// The line of a record that stands and is not read: one whose name does not look up, one in a state
    /// directory the check refuses, one that is not read as a private regular file of the directory's user of
    /// the record's length at most, and one the decoder refuses.
    fn kept_drop(&self) -> Result<Option<DropRecord>, String> {
        let directory = self.directory();
        match directory.link_metadata(name()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(unread(format_args!("the look at its name: {error}"))),
            Ok(_) => {}
        }
        let owner = self
            .check_authority_directory()
            .map_err(|refused| unread(format_args!("the state directory's check: {refused:?}")))?;
        let private =
            |meta: &std::fs::Metadata| meta.mode() & 0o777 == 0o600 && meta.uid() == owner;
        let bytes = Mappings::read_bytes_in(directory, name(), DROP_RECORD_BYTES as u64, private)
            .map_err(|error| {
                unread(format_args!(
                    "its read as a private file of the directory's user of at most {DROP_RECORD_BYTES} bytes: {error}"
                ))
            })?;
        let decoded = DropRecord::decode(&bytes);
        decoded.map(Some).map_err(|refused| {
            unread(match refused {
                RecordError::Length => "its length check",
                RecordError::Version => "its version check",
                RecordError::Torn => "its checksum",
                RecordError::Field => "a field's check",
            })
        })
    }
}
