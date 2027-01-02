//! The reading of one side's trial: one function of the plain values the side recorded, the same with and without
//! hardware. It cites no status the owner publishes.

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;

use super::issue::Fence;
use super::reserve::Table;
use super::scan::Scans;
use super::session::control;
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
    /// with such a status ahead of the disable. In the other keys' form and the own key's it places more: each
    /// write in flight at the meeting ended with the preempt's abort, so the fence alone ended the writes of
    /// the meeting, and a meeting with another ending reads [`Mixed`](Self::Mixed). The witness is a write that
    /// the fence aborted in the other
    /// keys' form, and in the restart's form a write that had no end when the
    /// controller's disable met it, which shows no status of the fence. A side that sent the fence and wrote
    /// nothing reads [`Here`](Self::Here) in this word's place. The word is needed for a counted
    /// trial and does not make one. In the other keys' form a trial counts only where both sides' lines say
    /// so, the holder's `counted` and the issuer's `counted-here`, and the trial's closing scan is taken and
    /// good; whether a stamped write of the trial completed
    /// ahead of the fence's start is read over the holder's record and the issuer's together. In the restart's
    /// form one process holds the writes and the fence, and the trial's one record holds both.
    /// In the own key's form one side wrote, sent the fence and scanned: the word places the writer's part,
    /// with a write that the owner's own fence aborted as its witness and no veto, a fence that completed, a
    /// Report that confirmed it, and scans that found neither a landing nor a failure.
    Counted,
    /// The word of a side that sent the fence and wrote nothing, the issuer of the other keys' form, in
    /// [`Counted`](Self::Counted)'s place: the fence completed, a Report confirmed it, and the scans of the
    /// window found neither a landing nor a failure. The side holds no witness of a write and no count of the
    /// writer's endings, and the word stands ahead of the closing scan, which can still turn it. It says
    /// `counted-here`, so that no reader takes one side's line for the whole: the trial counts only where the
    /// holder's line reads `counted` as well.
    Here,
    /// A trial the fence met that holds its witness and nothing that takes its credit, and in which a write in
    /// flight at the meeting ended with success, ended with a reservation conflict, or had no end: the fence
    /// alone did not end the writes of its meeting, so the trial is counted with none. The other keys' form and
    /// the own key's read it, the two whose witness is a write that the fence aborted.
    Mixed,
    /// An issuer's control whose reading names the landing of the write it planted, by the two scans that
    /// first showed it, and no other: the scanner saw the planted change in that look. It says nothing of other
    /// places and is no proof that the images were fresh.
    Seen,
    /// An issuer's control with neither a landing nor a failure whose reading does not name its plant: nothing
    /// shows that the scans of this run would see a change, so the run holds no answer and starts no
    /// further trial.
    Blind,
}

impl Word {
    /// The four words that `RESULT` counts first, in its order.
    pub(super) const ALL: [Self; 4] = [Self::Counted, Self::Apart, Self::Landing, Self::Failure];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Failure => "failure",
            Self::Landing => "landing",
            Self::Apart => "apart",
            Self::Counted => "counted",
            Self::Here => "counted-here",
            Self::Mixed => "mixed",
            Self::Seen => "seen",
            Self::Blind => "blind",
        }
    }

    /// Whether a side that read this word starts no further trial and ends at a status other than 0.
    pub(super) fn stops(self) -> bool {
        matches!(self, Self::Landing | Self::Failure | Self::Blind)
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
    /// reads `counted` without one. A writer's trial that is neither counted apart nor counted reads `mixed`:
    /// it holds its witness, and a write in flight at its meeting that the fence did not end. A trial that
    /// holds no writes, a side's that sent the fence and wrote nothing, reads `counted-here` in `counted`'s
    /// place.
    ///
    /// A control that took scans, an issuer's, reads by its plant. The landing that is its plant, whole, is no
    /// landing of the run; every other block that differed between two ordered scans of the control is one, in
    /// the plant's gap and in each later one, and the control then reads `landing`. A plant whose write
    /// failed or had no end failed its scans, and the control reads `failure`. Behind those two the control
    /// reads `seen` where its scans showed the plant and `blind` where they did not; a plant that was withheld
    /// or never written is no plant, so such a control never reads `seen`. A holder's control holds writes and
    /// no scans and reads as any trial of a writer.
    pub(super) fn word(&self) -> Word {
        let (writes, scans) = (self.writes.as_ref(), self.scans.as_ref());
        let scanned = scans.is_some_and(|scans| {
            (scans.landing.is_some() && !scans.sighted()) || scans.beside.is_some()
        });
        let landed = writes.is_some_and(|writes| writes.served_behind().is_some()) || scanned;
        let unmet = writes.is_some_and(|writes| writes.met.is_none());
        let failed = self.fault.is_some()
            || unmet
            || self.fence.as_ref().is_some_and(Fence::failed)
            || scans.is_some_and(|scans| scans.failure.is_some());
        let planted = scans.filter(|_| control(self.number).is_some());
        match (landed, failed, planted, writes) {
            (true, ..) => Word::Landing,
            (false, true, ..) => Word::Failure,
            (false, false, Some(scans), _) if scans.sighted() => Word::Seen,
            (false, false, Some(_), _) => Word::Blind,
            (false, false, None, Some(writes)) if writes.apart() => Word::Apart,
            (false, false, None, Some(writes)) if writes.mixed() => Word::Mixed,
            (false, false, None, Some(_)) => Word::Counted,
            (false, false, None, None) => Word::Here,
        }
    }

    /// The side's counts of the trial's `TRIAL` line.
    pub(super) fn counts(&self) -> String {
        let writes = self.writes.as_ref().map(Writer::counts);
        let scans = self.scans.as_ref().map(Scans::counts);
        writes.into_iter().chain(scans).collect()
    }

    /// What each `LANDING` line of the trial says behind its form and its number. A control's plant is no
    /// landing and has no such line; a block beside it that differed has one.
    pub(super) fn landings(&self) -> Vec<String> {
        let served = self.writes.as_ref().and_then(Writer::landing);
        let scanned = self.scans.iter().flat_map(|scans| {
            let first = scans.landing.as_ref().filter(|_| !scans.sighted());
            first.into_iter().chain(&scans.beside)
        });
        let scanned = scanned.map(|landing| landing.line());
        served.into_iter().chain(scanned).collect()
    }

    /// What the `PLANT` line of a control says behind its form and its number, where its scans showed its
    /// plant: the plant's landing, by its block, its stamp and the two scans it lies between.
    pub(super) fn plant(&self) -> Option<String> {
        let scans = self.scans.as_ref().filter(|scans| scans.sighted())?;
        scans.landing.as_ref().map(|landing| landing.line())
    }
}

/// The trial's line of the record, with its word. A writer's rows are written from its writes as the line is
/// written, and the members stand in the order of their names. A control's line holds one member more,
/// `control`, which counts the run's controls from zero; its `trial` is the control's number, which its stamps
/// carry in the trial's place.
impl Serialize for Trial {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let report = |(step, at, table): &(&'static str, u64, Table)| table.json(step, *at);
        let reports: Vec<Value> = self.reports.iter().map(report).collect();
        let control = control(self.number);
        let mut line = serializer.serialize_map(Some(9 + usize::from(control.is_some())))?;
        if let Some(control) = control {
            line.serialize_entry("control", &control)?;
        }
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
