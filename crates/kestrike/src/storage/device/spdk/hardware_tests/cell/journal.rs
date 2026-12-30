use super::inputs::Reader;
use super::owner::Cut;
use crate::failover::records::{CoveragePage, Layout, ShardRecord};
use crate::storage::CaptureConfig;
use crate::storage::cache::coverage::Coverage;
use crate::storage::checkpoint::SuffixBounds;

pub(crate) type Clock<'c> = &'c mut dyn FnMut() -> Option<u64>;
pub(crate) type Admit<'c> = &'c mut dyn FnMut() -> Result<(), Cut>;
pub(crate) type Planned = (Layout, SuffixBounds, CaptureConfig);

/// Each tenure passes the shard record and coverage pages, in page order, to the next tenure in the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stored {
    pub(crate) record: ShardRecord,
    pub(crate) pages: Vec<CoveragePage>,
}

impl Stored {
    pub(crate) fn coverage(&self) -> Coverage {
        Coverage::of_pages(self.record.pages, &self.pages)
    }

    /// The most checkpoint entries that these pages exclude: one for each stored interval, and every entry where a page is saturated.
    pub(crate) fn excluded(&self) -> u64 {
        use crate::storage::cache::coverage::ENTRY_LEN;
        let saturated = self.pages.iter().any(|page| page.saturated);
        let intervals = self.pages.iter().map(|page| page.entries.len() / ENTRY_LEN);
        match saturated {
            true => u64::MAX,
            false => intervals.sum::<usize>() as u64,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ended {
    Published {
        members: usize,
    },
    /// The pass ended before its first unit write: the slot stays free.
    Unwritten(String),
    /// The pass ended unpublished after a staged unit write: the slot is quarantined.
    Quarantined(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    Queue,
    Certificate,
    Capacity,
    /// The capacity is spent and a capture pass can free it.
    Awaited,
    Region,
    Room,
}

impl Cause {
    pub(crate) fn ends(self) -> Option<&'static str> {
        match self {
            Self::Region => Some("journal-full: region"),
            Self::Room => Some("journal-full: room"),
            Self::Capacity => Some("journal-full: capacity"),
            Self::Queue | Self::Certificate | Self::Awaited => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    By(Cause),
    Closed,
    Unread,
}

#[cfg(test)]
impl Refused {
    /// The cause under which the composed measure counts a refused operation.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::By(Cause::Queue) => "journal queue",
            Self::By(Cause::Certificate) => "journal certificate",
            Self::By(Cause::Capacity | Cause::Awaited) => "journal capacity",
            Self::By(Cause::Region | Cause::Room) => "journal full",
            Self::Closed => "journal closed",
            Self::Unread => "journal unread",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Refusals {
    pub(crate) queue: u64,
    pub(crate) certificate: u64,
    pub(crate) capacity: u64,
    pub(crate) full: u64,
    pub(crate) closed: u64,
    pub(crate) unread: u64,
}

impl Refusals {
    pub(crate) fn count(&mut self, refused: Refused) {
        let count = match refused {
            Refused::By(Cause::Queue) => &mut self.queue,
            Refused::By(Cause::Certificate) => &mut self.certificate,
            Refused::By(Cause::Capacity | Cause::Awaited) => &mut self.capacity,
            Refused::By(Cause::Region | Cause::Room) => &mut self.full,
            Refused::Closed => &mut self.closed,
            Refused::Unread => &mut self.unread,
        };
        *count = count.saturating_add(1);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) records: u64,
    pub(crate) staged_bytes: u64,
    pub(crate) acked_bytes: u64,
    pub(crate) passes: u64,
    pub(crate) publications: u64,
    pub(crate) quarantined: u64,
    pub(crate) steps: u64,
    pub(crate) page_commits: u64,
    pub(crate) pass_ns: u64,
    pub(crate) pass_written_bytes: u64,
    pub(crate) pass_read_bytes: u64,
    pub(crate) step_ns: u64,
    pub(crate) step_unread: u64,
    pub(crate) refusals: Refusals,
}

pub(crate) const WORDS: &str = "plan or closed";
pub(crate) const SCRIPTED: &str = "a journal that opens beside KESTRIKE_CELL_CLOCK=segment: under the scripted clock no block ages and the recovery share never refills";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Closed,
    Plan,
}

impl Word {
    pub(crate) const VARIABLE: &'static str = "JOURNAL";

    pub(crate) fn named(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Self, String> {
        match Reader(var).set(Self::VARIABLE)?.as_deref() {
            None | Some("closed") => Ok(Self::Closed),
            Some("plan") => Ok(Self::Plan),
            Some(word) => Err(Reader::refused(Self::VARIABLE, word, WORDS)),
        }
    }

    pub(crate) fn beside(self, shipped: bool) -> Result<Self, String> {
        match (self, shipped) {
            (Self::Plan, false) => Err(Reader::refused(Self::VARIABLE, "plan", SCRIPTED)),
            _ => Ok(self),
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Plan => "open",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Reading {
    pub(crate) blocks: Option<u64>,
    pub(crate) counts: Counts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Opening {
    pub(crate) region: u64,
    pub(crate) share_bytes: u64,
    pub(crate) share_interval: u64,
    pub(crate) pass_unit_ns: u64,
    pub(crate) pass_run_units: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Drain {
    /// `Some(us)` gives a whole drain's duration in microseconds; `None` marks a partial drain.
    pub(crate) us: Option<u64>,
    pub(crate) reading: Reading,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Journaled {
    pub(crate) opening: Option<Opening>,
    pub(crate) phases: Vec<(&'static str, Reading)>,
    pub(crate) drains: Vec<(&'static str, Drain)>,
}

pub(crate) const OPENED: &str = "open";
pub(crate) const DRAINS: [&str; 3] = ["whole", "partial", "none"];
pub(crate) const DRAINED: [&str; 9] = [
    "blocks",
    "store_steps",
    "store_step_ns",
    "publications",
    "passes",
    "quarantined",
    "pass_ns",
    "pass_bytes_written",
    "pass_bytes_read",
];

impl Journaled {
    pub(crate) fn phased(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut last = Reading::default();
        let mut phases = serde_json::Map::new();
        for &(phase, reading) in &self.phases {
            if phase == OPENED {
                last = reading;
                continue;
            }
            let drain = self.drains.iter().find(|(name, _)| *name == phase);
            let drain = drain.map(|&(_, drain)| drain);
            let tail = drain.map_or(reading, |drain| drain.reading);
            let state = match drain {
                Some(Drain { us: Some(_), .. }) => DRAINS[0],
                Some(Drain { us: None, .. }) => DRAINS[1],
                None => DRAINS[2],
            };
            let mut read = reading.since(&last);
            read["drain"] = state.into();
            read["drain_us"] = drain.and_then(|drain| drain.us).into();
            let drained = tail.since(&reading);
            for key in DRAINED {
                read[format!("drain_{key}")] = drained[key].clone();
            }
            phases.insert(phase.to_owned(), read);
            last = tail;
        }
        phases
    }
}

impl Reading {
    pub(crate) fn since(&self, last: &Self) -> serde_json::Value {
        let (now, then) = (self.counts, last.counts);
        let blocks = self.blocks.zip(last.blocks);
        let (refused, before) = (now.refusals, then.refusals);
        serde_json::json!({
            "blocks": blocks.map(|(now, then)| now.saturating_sub(then)),
            "records": now.records.saturating_sub(then.records),
            "fill_bytes_staged": now.staged_bytes.saturating_sub(then.staged_bytes),
            "fill_bytes_acknowledged": now.acked_bytes.saturating_sub(then.acked_bytes),
            "publications": now.publications.saturating_sub(then.publications),
            "passes": now.passes.saturating_sub(then.passes),
            "quarantined": now.quarantined.saturating_sub(then.quarantined),
            "store_steps": now.steps.saturating_sub(then.steps),
            "page_commits": now.page_commits.saturating_sub(then.page_commits),
            "pass_ns": now.pass_ns.saturating_sub(then.pass_ns),
            "pass_bytes_written": now.pass_written_bytes.saturating_sub(then.pass_written_bytes),
            "pass_bytes_read": now.pass_read_bytes.saturating_sub(then.pass_read_bytes),
            "store_step_ns": (now.step_unread == then.step_unread)
                .then(|| now.step_ns.saturating_sub(then.step_ns)),
            "refusals": {
                "queue": refused.queue.saturating_sub(before.queue),
                "certificate": refused.certificate.saturating_sub(before.certificate),
                "capacity": refused.capacity.saturating_sub(before.capacity),
                "full": refused.full.saturating_sub(before.full),
                "closed": refused.closed.saturating_sub(before.closed),
                "unread": refused.unread.saturating_sub(before.unread),
            },
        })
    }
}

pub(crate) fn restart_floor_s(objects: u64, (bytes, interval_us): (u64, u64)) -> Option<u64> {
    let units = objects.div_ceil(crate::failover::records::UNIT_ENTRIES);
    let checkpoint = u128::from(units) * crate::storage::IO_UNIT as u128;
    let share = u128::from(bytes) * 1_000_000;
    let floor = (2 * checkpoint * u128::from(interval_us)).checked_div(share)?;
    let whole =
        floor + u128::from(!(2 * checkpoint * u128::from(interval_us)).is_multiple_of(share));
    u64::try_from(whole.max(1)).ok()
}
