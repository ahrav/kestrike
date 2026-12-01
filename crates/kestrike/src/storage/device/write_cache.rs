//! The simulated disk journals each uncovered write with its preimage and runs flush steps on device turns.
//!
//! A write is covered once a flush step that began after the write executed has ended; until then it is uncovered, posted or not.
//! The cache numbers writes in execution order. A step covers every write numbered below the write count at the step's start.
//! Writes leave the journal oldest first. A completed step removes the writes it covers. If an incoming preimage exceeds the remaining space, the cache writes back every record of the oldest write, making that write durable.
//! Every write numbered below the durable mark is covered or written back; every later one stands in the journal.
//! The journal's records and preimage bytes are reserved when the cache is built and stay within the setting's capacity.

use std::collections::VecDeque;

use super::config::SECTOR;
use super::disk::CommandToken;

/// `Delivery` controls cache reporting and when the device can deliver successful write completions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// The facts report the cache; the step that covers a write opens its success completion's delivery gate.
    Covered,
    /// The device reports the cache and can deliver successful write completions immediately.
    Early,
    /// The device reports the cache as absent and can deliver successful write completions immediately. Flush steps are no-ops.
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CacheSetting {
    pub delivery: Delivery,
    pub journal_bytes: usize,
    /// `cost` measures a step's duration in device clock units.
    pub cost: u64,
}

/// A device uses `REPORTED` when its facts report a cache.
pub(crate) const REPORTED: CacheSetting = CacheSetting {
    delivery: Delivery::Covered,
    journal_bytes: 1 << 20,
    cost: 0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Uncovered {
    pub token: CommandToken,
    pub ordinal: u64,
    pub start: usize,
    pub len: usize,
    pub first: usize,
    pub qualified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Step {
    began: u64,
    covers: u64,
}

#[derive(Debug, Clone, Copy)]
struct Record {
    number: u64,
    /// `Record::write` identifies a write by its first record's execution number.
    write: u64,
    range: Uncovered,
}

#[derive(Debug)]
pub(super) struct Cache {
    setting: CacheSetting,
    journal: VecDeque<Record>,
    preimages: VecDeque<u8>,
    kept: VecDeque<bool>,
    taken: u64,
    durable: u64,
    covered: u64,
    step: Option<Step>,
}

impl Cache {
    pub(super) fn new(setting: CacheSetting) -> Self {
        Self {
            setting,
            journal: VecDeque::with_capacity(setting.journal_bytes / SECTOR),
            preimages: VecDeque::with_capacity(setting.journal_bytes),
            kept: VecDeque::with_capacity(setting.journal_bytes),
            taken: 0,
            durable: 0,
            covered: 0,
            step: None,
        }
    }

    pub(super) fn setting(&self) -> CacheSetting {
        self.setting
    }

    pub(super) fn is_idle(&self) -> bool {
        self.journal.is_empty() && self.step.is_none() && !self.owes_step()
    }

    pub(super) fn is_durable(&self, number: u64) -> bool {
        number < self.durable
    }

    pub(super) fn is_covered(&self, number: u64) -> bool {
        number < self.covered
    }

    /// Writes back every record of the oldest write when `len` more preimage bytes exceed the journal's space, and returns that write's token.
    pub(super) fn write_back_for(&mut self, len: usize) -> Option<CommandToken> {
        if self.preimages.len() + len <= self.setting.journal_bytes {
            return None;
        }
        let oldest = *self.journal.front()?;
        while let Some(&record) = self.journal.front() {
            if record.write != oldest.write {
                break;
            }
            self.journal.pop_front();
            self.preimages.drain(..record.range.len);
            self.kept.drain(..record.range.len);
            self.durable = self.durable.max(record.number + 1);
        }
        Some(oldest.range.token)
    }

    /// `of` names the write's first record by its execution number; `None` starts a new write.
    pub(super) fn take(&mut self, write: Uncovered, preimage: &[u8], of: Option<u64>) -> u64 {
        let number = self.taken;
        self.taken += 1;
        if preimage.is_empty() {
            return number;
        }
        if preimage.len() > self.setting.journal_bytes {
            debug_assert!(self.journal.is_empty());
            self.durable = number + 1;
            return number;
        }
        debug_assert!(self.preimages.len() + preimage.len() <= self.setting.journal_bytes);
        self.journal.push_back(Record {
            number,
            write: of.unwrap_or(number),
            range: write,
        });
        self.preimages.extend(preimage);
        self.kept.extend(std::iter::repeat_n(false, preimage.len()));
        number
    }

    /// A later media change outside the journal takes precedence over each journaled write at overlapping offsets in `start..start + len`.
    pub(super) fn overwrite(&mut self, start: usize, len: usize) {
        let mut at = 0;
        for record in &self.journal {
            let write = record.range;
            let first = start.max(write.start);
            let end = (start + len).min(write.start + write.len);
            for index in first..end {
                self.kept[at + index - write.start] = true;
            }
            at += write.len;
        }
    }

    pub(super) fn end_step(&mut self, now: u64) -> bool {
        let (Some(step), Some(due)) = (self.step, self.step_due()) else {
            return false;
        };
        if now < due {
            return false;
        }
        self.step = None;
        self.covered = self.covered.max(step.covers);
        self.durable = self.durable.max(step.covers);
        while let Some(&oldest) = self.journal.front() {
            if oldest.number >= self.durable {
                break;
            }
            self.journal.pop_front();
            self.preimages.drain(..oldest.range.len);
            self.kept.drain(..oldest.range.len);
        }
        true
    }

    pub(super) fn step_due(&self) -> Option<u64> {
        let step = self.step?;
        step.began.checked_add(self.setting.cost)
    }

    pub(super) fn owes_step(&self) -> bool {
        self.setting.delivery != Delivery::Hidden
            && self.step.is_none()
            && self.covered < self.taken
    }

    pub(super) fn begin_step(&mut self, now: u64) -> bool {
        if self.setting.delivery == Delivery::Hidden
            || self.step.is_some()
            || self.covered >= self.taken
        {
            return false;
        }
        self.step = Some(Step {
            began: now,
            covers: self.taken,
        });
        true
    }

    pub(super) fn write_back_all(&mut self) -> Vec<CommandToken> {
        self.step = None;
        self.durable = self.taken;
        self.covered = self.taken;
        self.preimages.clear();
        self.kept.clear();
        let mut last = None;
        self.journal
            .drain(..)
            .filter(|record| last.replace(record.write) != Some(record.write))
            .map(|record| record.range.token)
            .collect()
    }

    pub(super) fn lose(&mut self) -> Vec<(Uncovered, Vec<u8>, Vec<bool>)> {
        self.step = None;
        self.durable = self.taken;
        self.covered = self.taken;
        let mut lost = Vec::with_capacity(self.journal.len());
        while let Some(record) = self.journal.pop_back() {
            let newest = record.range;
            let at = self.preimages.len() - newest.len;
            let preimage = self.preimages.drain(at..).collect();
            lost.push((newest, preimage, self.kept.drain(at..).collect()));
        }
        lost
    }
}
