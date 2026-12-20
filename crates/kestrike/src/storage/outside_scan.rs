//! The scan counts valid records in a device image and classifies them against the storage's resident slots.
//!
//! [`scan`] runs the record module's `inspect` over the payload bytes of an image and reads each resident slot's
//! incarnation from the pool's lifetime words. A valid record is a resident's when its allocation names a slot in
//! state `Resident` at that slot's incarnation, and surplus otherwise. [`counted`] then applies two rules in order.
//! For each slot, the slot rule keeps records with the highest session and, within that session, the highest
//! incarnation. For each key, the key rule keeps the remaining records with the highest version.

use std::collections::{HashMap, HashSet};

use super::os::Platform;
use super::owner::Storage;
use super::policy::PolicySlot;
use super::word::{self, SlotState};
use super::{Crc32c, IO_UNIT, RecordConfig, RecordIdentity, Verdict, Window, inspect};

/// Each payload unit spans [`IO_UNIT`] bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    /// Unit offsets the scan examined.
    pub examined: u64,
    /// Examined offsets that start with the record magic.
    pub candidates: u64,
    /// Candidates whose header and every chunk verified.
    pub valid: u64,
    pub header: u64,
    /// Candidates that passed header verification and failed chunk verification.
    pub chunk: u64,
    /// Candidates whose record ends past the image.
    pub truncated: u64,
    /// Slots in state `Resident`.
    pub residents: u64,
    /// Resident slots that a valid record names at the slot's incarnation.
    pub found: u64,
    pub valid_units: u64,
    pub surplus_units: u64,
    /// Surplus records of a key that a resident holds at a higher version.
    pub older: u64,
    /// Surplus records of a key that a resident holds at the same version.
    pub level: u64,
    /// Surplus records of a key that a resident holds at a lower version.
    pub newer: u64,
    /// Surplus records of a key that no resident holds.
    pub absent: u64,
    /// Valid records the slot rule drops.
    pub by_slot: u64,
    /// Valid records the key rule drops.
    pub by_key: u64,
    /// Residents that both rules keep.
    pub kept: u64,
    /// Residents that a rule drops.
    pub missed: u64,
    /// Surplus records that both rules keep.
    pub extra: u64,
    /// Keys with two or more records kept.
    pub open: u64,
    /// Kept surplus records whose version is below the last version the caller stated for the key.
    pub stale: u64,
}

impl Scan {
    /// Valid records that name no resident.
    pub(crate) fn surplus(&self) -> u64 {
        self.older + self.level + self.newer + self.absent
    }
}

#[derive(Debug, Clone, Copy)]
struct Valid {
    identity: RecordIdentity,
    units: u64,
    resident: bool,
}

impl Valid {
    fn slot(&self) -> u64 {
        self.identity.allocation >> 32
    }

    fn rank(&self) -> (u64, u64) {
        (
            self.identity.session,
            self.identity.allocation & u64::from(u32::MAX),
        )
    }
}

pub(crate) fn scan<P: Platform>(
    storage: &Storage<P>,
    image: &[u8],
    start: u64,
    chunk_len: u32,
    last: &HashMap<[u8; 32], u64>,
) -> Scan {
    let residents: HashSet<u64> = storage.live_pool().map_or_else(HashSet::new, |live| {
        (live.records().iter().enumerate())
            .filter_map(|(slot, record)| {
                let current = record.word();
                (word::state(current) == SlotState::Resident)
                    .then(|| (slot as u64) << 32 | u64::from(word::incarnation(current)))
            })
            .collect()
    });
    counted(&residents, image, start, chunk_len, last)
}

pub(crate) fn counted(
    residents: &HashSet<u64>,
    image: &[u8],
    start: u64,
    chunk_len: u32,
    last: &HashMap<[u8; 32], u64>,
) -> Scan {
    let config = (RecordConfig { chunk_len })
        .validate()
        .expect("a chunk length");
    let window = Window::new(start, image.len() as u64, image.len() as u64).expect("a window");
    let mut out = Scan {
        residents: residents.len() as u64,
        ..Scan::default()
    };
    let mut valid = Vec::new();
    let report = inspect(image, window, Crc32c::detect(), &config, |finding| {
        match finding.verdict {
            Verdict::Valid => {
                let identity = finding.identity.expect("a valid record's identity");
                let len = finding.record_len.expect("a valid record's length");
                valid.push(Valid {
                    identity,
                    units: len.div_ceil(IO_UNIT as u64),
                    resident: residents.contains(&identity.allocation),
                });
            }
            Verdict::Header(_) => out.header += 1,
            Verdict::Chunk { .. } => out.chunk += 1,
            Verdict::Truncated { .. } => out.truncated += 1,
        }
        Ok(())
    })
    .expect("a scan of a slice");
    (out.examined, out.candidates, out.valid) = (report.units, report.candidates, report.valid);
    let mut held: HashMap<[u8; 32], u64> = HashMap::new();
    let mut seen = HashSet::new();
    for record in valid.iter().filter(|record| record.resident) {
        seen.insert(record.identity.allocation);
        held.insert(record.identity.key, record.identity.version);
    }
    out.found = seen.len() as u64;
    for record in &valid {
        out.valid_units += record.units;
        if record.resident {
            continue;
        }
        out.surplus_units += record.units;
        match held.get(&record.identity.key) {
            Some(&version) if version > record.identity.version => out.older += 1,
            Some(&version) if version == record.identity.version => out.level += 1,
            Some(_) => out.newer += 1,
            None => out.absent += 1,
        }
    }
    let mut slots: HashMap<u64, (u64, u64)> = HashMap::new();
    for record in &valid {
        let best = slots.entry(record.slot()).or_insert(record.rank());
        *best = (*best).max(record.rank());
    }
    let first: Vec<&Valid> = (valid.iter())
        .filter(|record| slots[&record.slot()] == record.rank())
        .collect();
    out.by_slot = (valid.len() - first.len()) as u64;
    let mut versions: HashMap<[u8; 32], u64> = HashMap::new();
    for record in &first {
        let best = (versions.entry(record.identity.key)).or_insert(record.identity.version);
        *best = (*best).max(record.identity.version);
    }
    let second: Vec<&Valid> = (first.into_iter())
        .filter(|record| versions[&record.identity.key] == record.identity.version)
        .collect();
    out.by_key = valid.len() as u64 - out.by_slot - second.len() as u64;
    let mut claims: HashMap<[u8; 32], u64> = HashMap::new();
    let mut kept = HashSet::new();
    for record in &second {
        *claims.entry(record.identity.key).or_insert(0) += 1;
        if record.resident {
            kept.insert(record.identity.allocation);
        } else {
            out.extra += 1;
            let stated = last.get(&record.identity.key).copied().unwrap_or(0);
            out.stale += u64::from(record.identity.version < stated);
        }
    }
    out.kept = kept.len() as u64;
    out.missed = out.residents - out.kept;
    out.open = claims.values().filter(|&&count| count > 1).count() as u64;
    out
}

/// A valid record of an image and its payload bytes, metadata first.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub identity: RecordIdentity,
    pub payload: Vec<u8>,
}

/// The valid records of one scan and its counts of failed candidates.
#[derive(Debug, Clone, Default)]
pub(crate) struct Read {
    pub found: Vec<Found>,
    pub examined: u64,
    pub header: u64,
    pub chunk: u64,
    pub truncated: u64,
}

pub(crate) fn read(image: &[u8], start: u64, chunk_len: u32) -> Read {
    let config = (RecordConfig { chunk_len })
        .validate()
        .expect("a chunk length");
    let window = Window::new(start, image.len() as u64, image.len() as u64).expect("a window");
    let mut out = Read::default();
    let report = inspect(image, window, Crc32c::detect(), &config, |finding| {
        match finding.verdict {
            Verdict::Valid => {
                let identity = finding.identity.expect("a valid record's identity");
                let end = finding.offset + finding.record_len.expect("a valid record's length");
                let (metadata, body) = finding.lengths.expect("a valid record's lengths");
                let first = end - u64::from(metadata) - u64::from(body);
                out.found.push(Found {
                    identity,
                    payload: image[first as usize..end as usize].to_vec(),
                });
            }
            Verdict::Header(_) => out.header += 1,
            Verdict::Chunk { .. } => out.chunk += 1,
            Verdict::Truncated { .. } => out.truncated += 1,
        }
        Ok(())
    })
    .expect("a scan of a slice");
    out.examined = report.units;
    out
}
