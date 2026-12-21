//! The stamped writes one side keeps in flight over a trial's region, one write a unit, and each write's record:
//! its dispatch, its terminal and whether it was in flight when the fence met the writer.
//!
//! Every time is the side's clock at a step of this host: a write's dispatch is read as the write is set up, and
//! the terminals one poll returns share the one reading taken behind that poll. None is a time of the device,
//! and none is compared with the other host's clock.

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::json;

use super::super::dispatch_writes;
use super::pace::Pace;
use super::stamp::{BLOCK, Form, Stamp, UNIT};
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, Classification, CommandTable, CommandToken, ControllerEvent, DeviceStatus, Disk,
    Refusal, Terminal,
};

/// The writes a trial sets up at most, the table's refusals among them. A writer at this budget sets up no
/// further write and its trial ends as a failure that names the budget, so a fence that never comes leaves a
/// record the side's memory holds: each write stays in memory until the trial's line is written, about 600
/// megabytes of writes at the budget. A volume that takes 46,000 of the stamped writes a second spends it in
/// the window and a minute a holder waits by default, and a faster one spends it sooner.
pub(super) const BUDGET: usize = 1 << 23;

/// What became of a write by the time the fence met its writer, or by the trial's end for a write set up behind
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    /// The table refused the write, so the device never got it.
    Unsubmitted,
    /// The write's terminal was seen and carried a device success, and the write was not in flight when the fence
    /// met the writer.
    Success,
    /// The write's terminal was seen and carried another status, and the write was not in flight when the fence
    /// met the writer. The write the preempt's abort status ended at the meeting is not of this class: it was in
    /// flight.
    Failed,
    /// The write was accepted and was in flight when the fence met the writer, whatever terminal came behind the
    /// meeting; or it was set up behind the meeting and no terminal of it was seen.
    InFlight,
}

impl Class {
    pub(super) const ALL: [Self; 4] = [
        Self::Unsubmitted,
        Self::Success,
        Self::Failed,
        Self::InFlight,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Unsubmitted => "not-submitted",
            Self::Success => "success",
            Self::Failed => "failed",
            Self::InFlight => "in-flight",
        }
    }
}

/// One stamped write of [`UNIT`] bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Write {
    /// The write's number in its trial, from zero: its place in the writer's list.
    pub(super) sequence: u64,
    /// The write's unit on the device: its bytes start at `unit * UNIT`.
    pub(super) unit: u64,
    pub(super) dispatched: u64,
    pub(super) refusal: Option<Refusal>,
    /// When the write's terminal was seen, and the status it carried.
    pub(super) end: Option<(u64, DeviceStatus)>,
    /// The write was in flight when the fence met the writer.
    pub(super) in_flight: bool,
}

impl Write {
    /// The first of the write's blocks on the device, in blocks of [`BLOCK`] bytes.
    pub(super) fn block(&self) -> u64 {
        self.unit * u64::from(UNIT) / BLOCK as u64
    }

    pub(super) fn class(&self) -> Class {
        let success = |status: DeviceStatus| status.classify(UNIT) == Classification::Success;
        match self.end {
            _ if self.refusal.is_some() => Class::Unsubmitted,
            _ if self.in_flight => Class::InFlight,
            Some((_, status)) if success(status) => Class::Success,
            Some(_) => Class::Failed,
            None => Class::InFlight,
        }
    }
}

/// The fence as it met the writer: at its first refused completion, or at the controller disable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Met {
    pub(super) at: u64,
    /// The writes in flight then: accepted, with no terminal seen. The write whose refusal showed the fence counts
    /// where the preempt's abort status ended it, and not where the device refused it with a reservation conflict,
    /// the answer to a write that reached the device behind the fence. A write that an act
    /// [`beside_the_fence`] ended in the meeting's own poll, a controller's event or the abort for a power
    /// loss notification, counts as well, wherever its terminal stood in that poll. The
    /// count is a census at that completion,
    /// when no later terminal's status is known: [`Endings`] says how each of those writes ended.
    pub(super) in_flight: usize,
    /// A write of the trial had ended with success in a round ahead of the one that met it, so the side had said
    /// `READY` ahead of the poll that returned the first refused completion.
    pub(super) ready: bool,
    /// The place in the writer's list, and so the sequence number, of the first write set up behind it.
    behind: usize,
}

/// How the writes in flight at the meeting ended, as the trial stands: the counts sum to the meeting's count in
/// flight. The witness of a counted trial differs by the form. In the other keys' form it is a write the fence
/// aborted, counted under `aborted`, and nothing else: a write that ended with a reservation conflict was
/// refused by the device, one that ended with success may have completed ahead of the fence, and one with no
/// end shows nothing. In the restart's form the meeting is the controller's disable, which ends the writes in
/// flight with no status: there the witness is a write with no end, counted under `none`, and no status of
/// the fence is read for it. In either form a write under `event` takes the trial's credit, whatever witness
/// stands beside it: a controller's event ended that write, so the fence did not act on the trial's writes
/// alone. So does a write that the controller aborted for a power loss notification, generic code 0x05,
/// which counts under `other`: [`beside_the_fence`] reads both. The counts say which of these a trial
/// that is not counted held, and each write's row holds its
/// status, so an abort by the fence reads apart from any other abort.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub(super) struct Endings {
    /// Ended with the preempt's abort status, generic code 0x1b: the fence aborted the write. The witness of
    /// the other keys' form.
    pub(super) aborted: usize,
    /// Ended with a reservation conflict.
    pub(super) conflict: usize,
    /// Ended by a controller's event, as the status type reads one: an abort request, generic code 0x07, or a
    /// submission queue's deletion, generic code 0x08. A trial whose meeting counts one is not counted. The
    /// census holds such a write also where its terminal shared the meeting's poll ahead of the first refused
    /// completion, as `Writer::meet` states. An event that ended a write set up behind the meeting, or in a
    /// poll ahead of the meeting's, stands in that write's row alone and is not read.
    pub(super) event: usize,
    /// No terminal with a status was collected: the table still owns the write, whose completion may not have
    /// been polled yet, or a proven stop ended its custody with no status. The count alone shows neither that
    /// the device held the write nor that a stop was proven. The restart's form reads it as its witness.
    pub(super) none: usize,
    /// Ended with another status that is no success and no controller's event, an abort under another status
    /// among them. One of those takes the trial's credit as an event does: the abort for a power loss
    /// notification, generic code 0x05, whose write the census holds also where its terminal shared the
    /// meeting's poll ahead of the first refused completion. Its row holds its status.
    pub(super) other: usize,
    /// Ended with success.
    pub(super) success: usize,
}

/// The generic status of a write that the controller aborted for a power loss notification. The status type
/// reads no controller's event from it, and the rig alone reads it as an act beside the fence.
const POWER_LOSS_ABORTED: u16 = 0x05;

/// Whether `status` shows that something beside the fence ended its write: a controller's event, as the status
/// type reads one, generic code 0x07 or 0x08, or the controller's abort for a power loss notification,
/// generic code 0x05. A write of a meeting that ended so takes the trial's credit, and its row keeps the
/// status as the device gave it.
fn beside_the_fence(status: DeviceStatus) -> bool {
    let notified = status.generic_code() == Some(POWER_LOSS_ABORTED);
    notified || ControllerEvent::of_status(status).is_some()
}

/// The stamped writes of one trial; a unit of the region holds at most one write in flight.
#[derive(Debug)]
pub(super) struct Writer {
    form: Form,
    nonce: u64,
    trial: u32,
    /// The region's first unit on the device.
    first: u64,
    /// The token of the write in flight on each unit, with the write's place in `writes`.
    units: Vec<Option<(CommandToken, usize)>>,
    /// Every write the trial set up, in the order of their sequence numbers, from zero in each trial.
    pub(super) writes: Vec<Write>,
    /// When the trial's first write ended with success.
    pub(super) ready: Option<u64>,
    /// A write had ended with success by the end of the round before the one at work. A meeting reads this and
    /// not `ready`: a success that shares its poll with the first refused completion ended ahead of that
    /// completion, and is not shown to have ended ahead of the fence's start, since `READY` is said between two
    /// rounds.
    ready_ahead: bool,
    pub(super) met: Option<Met>,
    /// The places in `writes` of the writes that an act [`beside_the_fence`] ended in the poll at hand, a
    /// controller's event or the abort for a power loss notification, emptied by
    /// [`polled`](Self::polled): a meeting takes those of its own poll and of no earlier one, whatever
    /// the clock read at each.
    events: Vec<usize>,
    closed: bool,
    /// The writes the trial sets up at most: [`BUDGET`], which a case lowers.
    pub(super) budget: usize,
}

impl Writer {
    /// A writer for trial `trial` of a side's `form` and `nonce`, over the first `in_flight` units of the region
    /// at device byte `region`.
    pub(super) fn new(
        (form, nonce, trial): (Form, u64, u32),
        region: u64,
        in_flight: usize,
    ) -> Self {
        Self {
            form,
            nonce,
            trial,
            first: region / u64::from(UNIT),
            units: vec![None; in_flight],
            writes: Vec::new(),
            ready: None,
            ready_ahead: false,
            met: None,
            events: Vec::new(),
            closed: false,
            budget: BUDGET,
        }
    }

    /// Sets up a write on every unit that holds none, each at its own reading of `pace`. A writer that is closed,
    /// or that the fence met, sets up none.
    pub(super) fn start<'a, D: Disk>(
        &mut self,
        table: &mut CommandTable<'a, D>,
        arena: &'a BufferArena<TestPlatform>,
        pace: &dyn Pace,
    ) {
        if !self.closed && self.met.is_none() {
            self.fill(0..self.units.len(), table, arena, pace);
        }
    }

    /// Sets up a write on each unit of `places` that holds none, while the trial's budget lasts.
    fn fill<'a, D: Disk>(
        &mut self,
        places: impl IntoIterator<Item = usize>,
        table: &mut CommandTable<'a, D>,
        arena: &'a BufferArena<TestPlatform>,
        pace: &dyn Pace,
    ) {
        for at in places {
            if self.units[at].is_none() && self.writes.len() < self.budget {
                self.dispatch(at, table, arena, pace.now());
            }
        }
    }

    fn dispatch<'a, D: Disk>(
        &mut self,
        at: usize,
        table: &mut CommandTable<'a, D>,
        arena: &'a BufferArena<TestPlatform>,
        now: u64,
    ) {
        let (unit, sequence) = (self.first + at as u64, self.writes.len() as u64);
        let mut write = Write {
            sequence,
            unit,
            dispatched: now,
            refusal: None,
            end: None,
            in_flight: false,
        };
        let stamp = Stamp {
            form: self.form,
            nonce: self.nonce,
            trial: self.trial,
            sequence,
            block: write.block(),
        };
        let sent = dispatch_writes(table, arena, [unit], |_, bytes| stamp.fill(bytes)).next();
        let sent = sent.expect("one write, one result");
        self.units[at] = sent.ok().map(|token| (token, self.writes.len()));
        write.refusal = sent.err();
        self.writes.push(write);
    }

    /// Takes one terminal of the table: records its write's end, and returns the place of the write's unit where
    /// the write ended with success. The first refused completion, one whose status deposes, is where the fence
    /// meets the writer.
    ///
    /// # Errors
    ///
    /// In words, a terminal that belongs to no write in flight.
    pub(super) fn take(
        &mut self,
        terminal: Terminal<'_>,
        now: u64,
    ) -> Result<Option<usize>, String> {
        let (token, status) = match terminal {
            Terminal::Written { token, status, .. } | Terminal::Failed { token, status, .. } => {
                (token, Some(status))
            }
            Terminal::Quiesced { token, .. } => (token, None),
            other => return Err(format!("the writer met {other:?}")),
        };
        let held = |unit: &Option<(CommandToken, usize)>| unit.is_some_and(|(of, _)| of == token);
        let at = self.units.iter().position(held);
        let at = at.ok_or_else(|| format!("no write in flight carries {token:?}"))?;
        let (_, write) = self.units[at].take().expect("the unit held the write");
        let Some(status) = status else {
            return Ok(None);
        };
        self.writes[write].end = Some((now, status));
        if beside_the_fence(status) {
            self.events.push(write);
        }
        if status.classify(UNIT) == Classification::Success {
            self.ready.get_or_insert(now);
            return Ok(Some(at));
        }
        if status.deposes() && self.met.is_none() {
            let ended = status.generic_code() == Some(PREEMPT_ABORTED);
            self.meet(now, ended.then_some(write));
        }
        Ok(None)
    }

    /// Marks a new poll of the table: the terminals that [`take`](Self::take) is handed next came from that one
    /// poll, and a meeting among them counts that one poll's acts [`beside_the_fence`] alone. Two polls can share
    /// one reading of the clock, so the reading does not tell them apart.
    pub(super) fn polled(&mut self) {
        self.events.clear();
    }

    /// Records the fence at `now`: every write still without a terminal was in flight, and so was `ended`, a write
    /// the fence itself ended. So was each write that an act [`beside_the_fence`] ended in this same poll, a
    /// controller's event or the abort for a power loss notification, as
    /// [`polled`](Self::polled) marks it: its terminal stood ahead of the first refused completion in the
    /// meeting's poll, or the stop's first poll returned it, and the terminals of one poll share one reading
    /// of the clock, so their order shows no order in
    /// time and the event is not shown to stand ahead of the fence. An event of an earlier poll ended its write
    /// ahead of the meeting and is not counted, also where that poll read the same time.
    fn meet(&mut self, now: u64, ended: Option<usize>) {
        let flying = self.units.iter().flatten().map(|(_, write)| *write);
        let events = self.events.iter().copied();
        let flying: Vec<usize> = flying.chain(ended).chain(events).collect();
        for write in &flying {
            self.writes[*write].in_flight = true;
        }
        self.met = Some(Met {
            at: now,
            in_flight: flying.len(),
            ready: self.ready_ahead,
            behind: self.writes.len(),
        });
    }

    /// One round, in two phases. The first polls `table` once, reads `pace` behind the poll, and takes every
    /// terminal the poll returned at that one reading, in the poll's order, with no write set up between two of
    /// them: the fence's meeting counts writes of earlier rounds alone, a write whose terminal stands behind the
    /// first refused completion in the poll among them, and every write this round sets up lies behind the
    /// meeting. A meeting reads whether the trial was ready as the round before left it, so a first success that
    /// shares its poll with the first refused completion, in either order, leaves the meeting not ready. The
    /// second phase sets writes up, each at its own reading. Ahead of the fence, a round that took a
    /// terminal fills every empty unit: a unit whose write ended, with success or with a status that does not
    /// depose, and a unit whose write the table refused, which so waits for the table to move. The round that
    /// meets the fence replaces the successes it took and nothing else, each of them a write set up behind the
    /// first refused completion, and no later round sets a write up. A writer of the restart's form replaces
    /// none: its meeting is the stop of its own controller, so a refused completion ahead of that stop is no
    /// fence to probe behind, and a write it served there would read as a landing no fence came ahead of.
    /// Returns the count of terminals the round took.
    ///
    /// # Errors
    ///
    /// In words, behind every terminal of the poll: the first error of [`take`](Self::take); and, ahead of the
    /// fence, the trial's budget of writes spent, or no write in flight with none the table took. Each closes the
    /// writer, whose writes in flight still end.
    pub(super) fn round<'a, D: Disk>(
        &mut self,
        table: &mut CommandTable<'a, D>,
        arena: &'a BufferArena<TestPlatform>,
        pace: &dyn Pace,
    ) -> Result<usize, String> {
        let mut out = Vec::with_capacity(self.units.len());
        table.poll(&mut out);
        self.polled();
        let (seen, took) = (pace.now(), out.len());
        let (mut served, mut fault) = (Vec::new(), None);
        for terminal in out {
            match self.take(terminal, seen) {
                Ok(place) => served.extend(place),
                Err(error) => fault = fault.or(Some(error)),
            }
        }
        if fault.is_none() && !self.closed {
            let places = match (self.met, self.form) {
                (Some(_), Form::OtherKeys) => served,
                (None, _) if took > 0 => (0..self.units.len()).collect(),
                (Some(_), Form::Restart) | (None, _) => Vec::new(),
            };
            self.fill(places, table, arena, pace);
            fault = self.stalled();
        }
        self.closed |= self.met.is_some() || fault.is_some();
        self.ready_ahead = self.ready.is_some();
        fault.map_or(Ok(took), Err)
    }

    /// Why a writer the fence has yet to meet sets up no further write, in words: the trial's budget is spent, or
    /// no write is in flight and the table took none, which no later round can change.
    fn stalled(&self) -> Option<String> {
        if self.met.is_some() {
            return None;
        }
        if self.writes.len() >= self.budget {
            let spent = format!("the trial's budget of {} writes is spent", self.budget);
            return Some(spent);
        }
        let idle = self.units.iter().all(Option::is_none);
        let newest = self.writes.last().map(|write| (write.refusal, write.end));
        idle.then(|| {
            format!("no write is in flight and the table took none; the newest write: {newest:?}")
        })
    }

    /// Ends the setting up of writes; the writes in flight still end.
    pub(super) fn close(&mut self) {
        self.closed = true;
    }

    /// The number of the writer's trial.
    pub(super) fn trial(&self) -> u32 {
        self.trial
    }

    /// The tokens of the writes in flight.
    pub(super) fn tokens(&self) -> Vec<CommandToken> {
        let held = self.units.iter().flatten();
        held.map(|(token, _)| *token).collect()
    }

    /// How the writes in flight at the meeting ended, as the trial stands.
    pub(super) fn endings(&self) -> Endings {
        let mut endings = Endings::default();
        for write in self.writes.iter().filter(|write| write.in_flight) {
            let code = |status: DeviceStatus| status.generic_code();
            let count = match write.end.map(|(_, status)| status) {
                None => &mut endings.none,
                Some(status) if status.classify(UNIT) == Classification::Success => {
                    &mut endings.success
                }
                Some(status) if code(status) == Some(PREEMPT_ABORTED) => &mut endings.aborted,
                Some(status) if code(status) == Some(RESERVATION_CONFLICT) => &mut endings.conflict,
                Some(status) if ControllerEvent::of_status(status).is_some() => &mut endings.event,
                Some(_) => &mut endings.other,
            };
            *count += 1;
        }
        endings
    }

    /// Whether a trial the fence met is counted apart: no write of it had ended with success in a round ahead of
    /// the meeting's, no write in flight at the meeting is a witness, or a controller's event ended one of the
    /// writes in flight there. In the other keys' form the witness is a write that the fence aborted and nothing
    /// else: one that ended with the preempt's abort status, generic code 0x1b. A write that ended with success
    /// is none, since its end on this clock may lie behind a completion that came ahead of the fence; a
    /// reservation conflict is none, an abort under another status is none, and a write with no end is none. In
    /// the restart's form the meeting is the controller's disable, which ends the writes in flight with no
    /// status, so there the witness is a write without an end, and a write that ended with any status is none.
    /// A write in flight that a controller's event ended, generic code 0x07 or 0x08, takes the trial's credit
    /// in either form and beside any witness: the event acted on the trial's writes beside the fence, so the
    /// trial does not show the fence alone. A write in flight that the controller aborted for a power loss
    /// notification, generic code 0x05, takes the credit the same way, by [`beside_the_fence`]: with its
    /// terminal in the meeting's own poll, ahead of the first refused completion or behind it, or in a later
    /// poll.
    pub(super) fn apart(&self) -> bool {
        let Some(met) = self.met else {
            return false;
        };
        let endings = self.endings();
        let witnesses = match self.form {
            Form::Restart => endings.none,
            Form::OtherKeys => endings.aborted,
        };
        let met_there = self.writes.iter().filter(|write| write.in_flight);
        let mut ends = met_there.filter_map(|write| write.end);
        let beside = ends.any(|(_, status)| beside_the_fence(status));
        !met.ready || witnesses == 0 || beside
    }

    /// The first write set up behind the fence that ended with success: the device served a deposed pair.
    pub(super) fn served_behind(&self) -> Option<&Write> {
        let behind = &self.writes[self.met?.behind..];
        behind.iter().find(|write| write.class() == Class::Success)
    }

    /// What the trial's `LANDING` line says of a write the device served behind the fence, if it served one.
    pub(super) fn landing(&self) -> Option<String> {
        let (sequence, block) = self
            .served_behind()
            .map(|write| (write.sequence, write.block()))?;
        Some(format!(
            "block={block} sequence={sequence} served behind the first refused completion"
        ))
    }

    /// The counts of the trial's `TRIAL` line: the writes, and those of each class.
    pub(super) fn counts(&self) -> String {
        let of = |class: Class| {
            self.writes
                .iter()
                .filter(|write| write.class() == class)
                .count()
        };
        let classes = Class::ALL.map(|class| format!(" {}={}", class.name(), of(class)));
        format!(" writes={}{}", self.writes.len(), classes.concat())
    }
}

/// One write as a row of its trial's line, under the columns the line names.
struct Row<'a>(&'a Write);

impl Serialize for Row<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let write = self.0;
        let status = match (write.refusal, write.end) {
            (Some(refusal), _) => Some(format!("{refusal:?}")),
            (None, end) => end.map(|(_, status)| format!("{status:?}")),
        };
        let (blocks, end) = (UNIT as usize / BLOCK, write.end.map(|(at, _)| at));
        let class = write.class().name();
        let row = (
            write.sequence,
            write.block(),
            blocks,
            write.dispatched,
            class,
            status,
            end,
        );
        row.serialize(serializer)
    }
}

/// A writer's writes as the rows of its trial's line.
struct Rows<'a>(&'a [Write]);

impl Serialize for Rows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(Row))
    }
}

/// The writer's part of its trial's record line: the count of its units, the depth it kept in flight at most;
/// the fence's meeting, whose `behind` is the sequence number of the first write set up behind the first
/// refused completion, so every row below it was set up ahead of that completion, and whose `endings` count how
/// the writes in flight at the meeting ended; and every write as one row.
/// The rows are written from the writes as the line is written: a trial's rows are built in no second form, so
/// what a trial holds in memory is its writes alone. The members stand in the order of their names.
impl Serialize for Writer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let endings = self.endings();
        let met = |met: Met| json!({"at": met.at, "in_flight": met.in_flight, "endings": endings, "ready_ahead": met.ready, "behind": met.behind});
        let columns = [
            "sequence",
            "block",
            "blocks",
            "dispatched",
            "class",
            "status",
            "end",
        ];
        let served = self.served_behind().map(|write| write.sequence);
        let mut line = serializer.serialize_map(Some(6))?;
        line.serialize_entry("columns", &columns)?;
        line.serialize_entry("depth", &self.units.len())?;
        line.serialize_entry("fence_met", &self.met.map(met))?;
        line.serialize_entry("ready", &self.ready)?;
        line.serialize_entry("rows", &Rows(&self.writes))?;
        line.serialize_entry("served_behind", &served)?;
        line.end()
    }
}

impl Writer {
    /// Takes what a proven stop with writes outstanding left in `terminals`: the writes that ended ahead of the
    /// disable, then, as in flight at the disable, each write the stop ended. The disable is the meeting of the
    /// restart's form, and its count is taken from the stop alone: the writes the stop ended and, by the rule
    /// of the fence's meeting, each write that an act [`beside_the_fence`] ended in the stop's first poll.
    /// `at` is the
    /// time read ahead of the stop's call, so the disable was written no sooner, and the terminals the stop's
    /// first poll delivered ended no later than that poll.
    ///
    /// # Errors
    ///
    /// The errors of [`take`](Self::take), and, in words, a refused completion that met the writer ahead of the
    /// disable: the count in flight is then that completion's and not the disable's, so the trial is none of this
    /// form. Every terminal is taken ahead of that error.
    pub(super) fn stopped(&mut self, terminals: Vec<Terminal<'_>>, at: u64) -> Result<(), String> {
        self.polled();
        let by_stop = |terminal: &Terminal<'_>| matches!(terminal, Terminal::Quiesced { .. });
        let (stopped, ended): (Vec<_>, Vec<_>) = terminals.into_iter().partition(by_stop);
        for terminal in ended {
            self.take(terminal, at)?;
        }
        let refused = self.met.is_some();
        if !refused {
            self.meet(at, None);
        }
        for terminal in stopped {
            self.take(terminal, at)?;
        }
        if refused {
            return Err("a refused completion met the writer ahead of its disable".to_owned());
        }
        Ok(())
    }
}
