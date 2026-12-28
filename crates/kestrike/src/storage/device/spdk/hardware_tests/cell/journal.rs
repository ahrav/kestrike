use super::inputs::Reader;
use super::owner::Cut;
use crate::failover::records::Layout;
use crate::storage::CaptureConfig;
use crate::storage::checkpoint::SuffixBounds;

pub(crate) type Clock<'c> = &'c mut dyn FnMut() -> Option<u64>;
pub(crate) type Admit<'c> = &'c mut dyn FnMut() -> Result<(), Cut>;
pub(crate) type Planned = (Layout, SuffixBounds, CaptureConfig);

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the cell's cases alone end a pass")
)]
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
    Region,
    Room,
}

impl Cause {
    pub(crate) fn ends(self) -> Option<&'static str> {
        match self {
            Self::Region => Some("journal-full: region"),
            Self::Room => Some("journal-full: room"),
            Self::Queue | Self::Certificate | Self::Capacity => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    By(Cause),
    Closed,
    Unread,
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
            Refused::By(Cause::Capacity) => &mut self.capacity,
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
    pub(crate) passes: u64,
    pub(crate) publications: u64,
    pub(crate) quarantined: u64,
    pub(crate) steps: u64,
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
