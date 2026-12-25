//! `Resident` stores a payload whose record is one device unit in a fixed slot.
//!
//! [`Resident::put`] copies the payload into a slot and [`Resident::get`]
//! returns those bytes. Both calls operate entirely in memory. A payload is
//! stored only when its record is one unit, and a new key only in a free slot.

use super::layout::IO_UNIT;
use super::record::{RecordConfig, RecordConfigError, ValidRecordConfig, header_bytes};

struct Stored {
    key: [u8; 32],
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResidentError {
    /// `Resident::new` requires `chunk_len` to be a positive multiple of the device unit.
    Chunk(RecordConfigError),
    /// The caller asked for zero slots.
    NoSlots,
    /// `len` is above `limit`, the most payload bytes that fit in one unit.
    TooLarge { len: usize, limit: u64 },
    /// Every slot holds a payload and the key is new.
    Full,
}

/// `Resident` stores payloads in fixed slots when their records fit in one device unit.
pub(crate) struct Resident {
    record: ValidRecordConfig,
    max_payload: u64,
    slots: Vec<Option<Stored>>,
}

impl Resident {
    /// `new` creates `slots` empty slots and uses `chunk_len` to compute the per-slot payload limit.
    ///
    /// # Errors
    ///
    /// `NoSlots` when `slots` is zero, then `Chunk` when `chunk_len` fails
    /// [`RecordConfig::validate`].
    pub(crate) fn new(slots: usize, chunk_len: u32) -> Result<Self, ResidentError> {
        if slots == 0 {
            return Err(ResidentError::NoSlots);
        }
        let record = RecordConfig { chunk_len }
            .validate()
            .map_err(ResidentError::Chunk)?;
        let max_payload = max_payload(u64::from(record.chunk_len()));
        let slots = (0..slots).map(|_| None).collect();
        Ok(Self {
            record,
            max_payload,
            slots,
        })
    }

    /// `put` copies `body` under `key`, replacing the stored bytes if the key already occupies a slot.
    ///
    /// # Errors
    ///
    /// `TooLarge` when the header plus the payload is longer than one unit,
    /// before any slot changes. `Full` when `key` is new and every slot is occupied.
    pub(crate) fn put(&mut self, key: [u8; 32], body: &[u8]) -> Result<(), ResidentError> {
        if u64::try_from(body.len()).is_err() || !fits(body.len() as u64, self.record.chunk_len()) {
            return Err(ResidentError::TooLarge {
                len: body.len(),
                limit: self.max_payload,
            });
        }
        if let Some(stored) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|stored| stored.key == key)
        {
            stored.bytes.clear();
            stored.bytes.extend_from_slice(body);
            return Ok(());
        }
        let Some(place) = self.slots.iter_mut().find(|slot| slot.is_none()) else {
            return Err(ResidentError::Full);
        };
        *place = Some(Stored {
            key,
            bytes: body.to_vec(),
        });
        Ok(())
    }

    pub(crate) fn get(&self, key: &[u8; 32]) -> Option<&[u8]> {
        self.slots.iter().find_map(|slot| {
            let stored = slot.as_ref()?;
            (stored.key == *key).then_some(stored.bytes.as_slice())
        })
    }
}

/// A payload of `len` bytes has a one-unit record under `chunk` when the header and the payload fit in [`IO_UNIT`].
fn fits(len: u64, chunk: u32) -> bool {
    let chunk = u64::from(chunk);
    let Some(record) = header_bytes(len, chunk).checked_add(len) else {
        return false;
    };
    record.div_ceil(IO_UNIT as u64) == 1
}

/// The most payload bytes whose header still fits with them in one unit.
fn max_payload(chunk: u64) -> u64 {
    let unit = IO_UNIT as u64;
    let mut limit = unit.saturating_sub(header_bytes(1, chunk));
    while limit > 0 && header_bytes(limit, chunk).saturating_add(limit) > unit {
        limit -= 1;
    }
    limit
}
