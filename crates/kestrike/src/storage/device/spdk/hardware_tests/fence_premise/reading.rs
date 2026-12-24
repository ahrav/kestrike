//! The reading of one side's trial: one function of the plain values the side recorded, the same with and without
//! hardware. It cites no status the owner publishes.

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;

use super::issue::Fence;
use super::reserve::Table;
use super::scan::Scans;
use super::writer::Writer;

/// What a trial reads as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Word {
    /// Neither a pass nor a landing: a step did not end as the trial needs it.
    Failure,
    /// A block differed between two ordered scans behind a completed fence, or the device served a write set up
    /// behind the writer's first refused completion.
    Landing,
    /// No landing and no failure, which are read first, and no write that ended with success ahead of the
    /// fence's meeting, no witness among the writes in flight at the meeting, a write among them that
    /// something beside the fence ended, or a veto, a write that the restart's stop returned so in its first
    /// poll, ahead of the disable, which the meeting's counts do not hold: the trial is counted apart. The
    /// witness is a write that the fence
    /// aborted in the other keys' form, and a write with no end at the controller's disable in the restart's
    /// form. Its meeting's counts say what the writes in flight ended with: conflicts alone, a success with
    /// no abort, no end, none in flight, or a status other than success, the preempt's abort and a
    /// reservation conflict, which takes the trial's credit also beside a witness and which the meeting
    /// counts under `event` or under `other`.
    /// In the own key's form the witness is the other keys', and a veto there is a write in flight at the
    /// owner's own fence whose success was taken no sooner than the fence's end, which the meeting counts
    /// under `success`: a trial with one is counted apart, also beside a witness.
    Apart,
    /// One side's word alone, by what that side recorded. For a side that wrote, it places a success ahead of
    /// the round that met the fence, a witness among the writes in flight at the meeting, and no write in
    /// flight there that ended with a status other than success, the preempt's abort or a reservation
    /// conflict; in the restart's form it also places no veto, a write that the stop's first poll returned
    /// with such a status ahead of the disable. The witness is a write that the fence aborted in the other
    /// keys' form, and in the restart's form a write that had no end when the
    /// controller's disable met it, which shows no status of the fence. For a side that sent the fence and wrote
    /// nothing, the issuer of the other keys' form, it says that the fence completed, that a Report confirmed
    /// it, and that the scans of the window found neither a landing nor a failure: it holds no witness of a
    /// write, and it stands ahead of the closing scan, which can still turn it. The word is needed for a counted
    /// trial and does not make one. In the other keys' form, whether a stamped write of the trial completed
    /// ahead of the fence's start is read over the holder's record and the issuer's together. In the restart's
    /// form one process holds the writes and the fence, and the trial's one record holds both.
    /// In the own key's form one side wrote, sent the fence and scanned: the word places the writer's part,
    /// with a write that the owner's own fence aborted as its witness and no veto, a fence that completed, a
    /// Report that confirmed it, and scans that found neither a landing nor a failure.
    Counted,
}

impl Word {
    pub(super) const ALL: [Self; 4] = [Self::Counted, Self::Apart, Self::Landing, Self::Failure];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Failure => "failure",
            Self::Landing => "landing",
            Self::Apart => "apart",
            Self::Counted => "counted",
        }
    }

    /// Whether a side that read this word starts no further trial and ends at a status other than 0.
    pub(super) fn stops(self) -> bool {
        matches!(self, Self::Landing | Self::Failure)
    }

    /// The word behind the trial's closing scan: a landing it found replaces the word, and a closing scan that
    /// failed replaces any word but a landing.
    pub(super) fn closed(self, closing: &Scans) -> Self {
        match (&closing.landing, &closing.failure) {
            (Some(_), _) => Self::Landing,
            (None, Some(_)) if self != Self::Landing => Self::Failure,
            _ => self,
        }
    }
}

/// One trial as one side recorded it. A side that wrote holds `writes`; a side that sent the fence holds `fence`
/// and, behind a completed fence, `scans`.
#[derive(Debug)]
pub(super) struct Trial {
    pub(super) number: u32,
    /// The first byte of the trial's region.
    pub(super) region: u64,
    /// Each Report the side took, whole, with the step that took it and the time of its return.
    pub(super) reports: Vec<(&'static str, u64, Table)>,
    /// What else the side noted of its steps, each with its time.
    pub(super) notes: Vec<(u64, String)>,
    pub(super) writes: Option<Writer>,
    pub(super) fence: Option<Fence>,
    pub(super) scans: Option<Scans>,
    /// The step that failed, or met another table or its deadline, in words.
    pub(super) fault: Option<String>,
}

impl Trial {
    pub(super) fn new(number: u32, region: u64) -> Self {
        Self {
            number,
            region,
            reports: Vec::new(),
            notes: Vec::new(),
            writes: None,
            fence: None,
            scans: None,
            fault: None,
        }
    }

    /// The trial's word. A landing stands whatever failed behind it. A failure is a faulted step, a writer the
    /// fence never met, a fence that did not end with success, a confirming Report that does not show the issuer
    /// as the one holder, or a failed scan: a writer's trial counts by the meeting its record holds, and none
    /// reads `counted` without one.
    pub(super) fn word(&self) -> Word {
        let (writes, scans) = (self.writes.as_ref(), self.scans.as_ref());
        let landed = writes.is_some_and(|writes| writes.served_behind().is_some())
            || scans.is_some_and(|scans| scans.landing.is_some());
        let unmet = writes.is_some_and(|writes| writes.met.is_none());
        let failed = self.fault.is_some()
            || unmet
            || self.fence.as_ref().is_some_and(Fence::failed)
            || scans.is_some_and(|scans| scans.failure.is_some());
        let apart = writes.is_some_and(Writer::apart);
        match (landed, failed, apart) {
            (true, ..) => Word::Landing,
            (false, true, _) => Word::Failure,
            (false, false, true) => Word::Apart,
            (false, false, false) => Word::Counted,
        }
    }

    /// The side's counts of the trial's `TRIAL` line.
    pub(super) fn counts(&self) -> String {
        let writes = self.writes.as_ref().map(Writer::counts);
        let scans = self.scans.as_ref().map(Scans::counts);
        writes.into_iter().chain(scans).collect()
    }

    /// What each `LANDING` line of the trial says behind its form and its number.
    pub(super) fn landings(&self) -> Vec<String> {
        let served = self.writes.as_ref().and_then(Writer::landing);
        let scanned = self.scans.as_ref().and_then(|scans| scans.landing.as_ref());
        let scanned = scanned.map(|landing| landing.line());
        served.into_iter().chain(scanned).collect()
    }
}

/// The trial's line of the record, with its word. A writer's rows are written from its writes as the line is
/// written, and the members stand in the order of their names.
impl Serialize for Trial {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let report = |(step, at, table): &(&'static str, u64, Table)| table.json(step, *at);
        let reports: Vec<Value> = self.reports.iter().map(report).collect();
        let mut line = serializer.serialize_map(Some(9))?;
        line.serialize_entry("fault", &self.fault)?;
        line.serialize_entry("fence", &self.fence.as_ref().map(Fence::json))?;
        line.serialize_entry("notes", &self.notes)?;
        line.serialize_entry("region", &self.region)?;
        line.serialize_entry("reports", &reports)?;
        line.serialize_entry("scans", &self.scans.as_ref().map(Scans::json))?;
        line.serialize_entry("trial", &self.number)?;
        line.serialize_entry("word", self.word().name())?;
        line.serialize_entry("writes", &self.writes)?;
        line.end()
    }
}
