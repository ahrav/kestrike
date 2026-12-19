//! Reconciler store actor IDs start at `members` and follow roster order.

use super::{Config, Plant, Shape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) zone: u16,
    pub(crate) cap: u16,
}

/// The reconcilers a run starts, by index; the reconciler at `index` runs under the store actor `members + index`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Roster {
    members: u32,
    entries: Vec<Entry>,
}

impl Roster {
    pub(crate) fn shaped(shape: &Shape) -> Self {
        let per_zone = usize::from(shape.reconcilers);
        let entries = (1..=shape.zones)
            .flat_map(|zone| {
                std::iter::repeat_n(
                    Entry {
                        zone,
                        cap: shape.cap,
                    },
                    per_zone,
                )
            })
            .collect();
        Self {
            members: shape.members(),
            entries,
        }
    }

    /// When `config.scenario.repairs()` and `config.planted(Plant::WideCap)` both hold, `of` preserves shaped roster
    /// indices by appending the zone 1 entry. Its cap saturates at `u16::MAX`.
    pub(crate) fn of(config: &Config) -> Self {
        let mut roster = Self::shaped(&config.shape);
        if config.scenario.repairs() && config.planted(Plant::WideCap) {
            let cap = config.shape.cap.saturating_add(1);
            roster.entries.push(Entry { zone: 1, cap });
        }
        roster
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn actor(&self, index: usize) -> Option<u32> {
        let index = u32::try_from(index)
            .ok()
            .filter(|_| index < self.entries.len())?;
        self.members.checked_add(index)
    }

    pub(crate) fn zone(&self, actor: u32) -> Option<u16> {
        let index = usize::try_from(actor.checked_sub(self.members)?).ok()?;
        self.entries.get(index).map(|entry| entry.zone)
    }
}
