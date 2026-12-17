//! The stamped writes one side keeps in flight over a trial's region, one write a unit, and each write's record:
//! its dispatch, its terminal and whether it was in flight when the fence met the writer.

use serde_json::{Value, json};

use super::super::dispatch_writes;
use super::stamp::{BLOCK, Form, Stamp, UNIT};
use crate::failover::evidence::PREEMPT_ABORTED;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, Classification, CommandTable, CommandToken, DeviceStatus, Disk, Refusal, Terminal,
};

/// What became of a write by the time the fence met its writer, or by the trial's end for a write set up behind
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    /// The table refused the write, so the device never got it.
    Unsubmitted,
    /// The write's terminal was seen and carried a device success.
    Success,
    /// The write's terminal was seen and carried another status.
    Failed,
    /// The write was accepted and no terminal of it was seen.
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
    /// the answer to a write that reached the device behind the fence.
    pub(super) in_flight: usize,
    /// A write of the trial had ended with success ahead of it.
    pub(super) ready: bool,
    /// The place in the writer's list of the first write set up behind it.
    behind: usize,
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
    pub(super) writes: Vec<Write>,
    /// The sequence number of the next write, from zero in each trial.
    next: u64,
    /// When the trial's first write ended with success.
    pub(super) ready: Option<u64>,
    pub(super) met: Option<Met>,
    closed: bool,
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
            next: 0,
            ready: None,
            met: None,
            closed: false,
        }
    }

    /// Sets up a write on every unit that holds none.
    pub(super) fn start<'a, D: Disk>(
        &mut self,
        table: &mut CommandTable<'a, D>,
        arena: &'a BufferArena<TestPlatform>,
        now: u64,
    ) {
        for at in 0..self.units.len() {
            if self.units[at].is_none() {
                self.dispatch(at, table, arena, now);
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
        let (unit, sequence) = (self.first + at as u64, self.next);
        self.next += 1;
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
        let sent = dispatch_writes(table, arena, [unit], |_, bytes| stamp.fill(bytes)).pop();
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

    /// Records the fence at `now`: every write still without a terminal was in flight, and so was `ended`, a write
    /// the fence itself ended.
    fn meet(&mut self, now: u64, ended: Option<usize>) {
        let flying = self.units.iter().flatten().map(|(_, write)| *write);
        let flying: Vec<usize> = flying.chain(ended).collect();
        for write in &flying {
            self.writes[*write].in_flight = true;
        }
        self.met = Some(Met {
            at: now,
            in_flight: flying.len(),
            ready: self.ready.is_some(),
            behind: self.writes.len(),
        });
    }

    /// One round: polls `table` once, takes each terminal in order, and sets up the next write on each unit whose
    /// write ended with success. The round that meets the fence finishes, so it still replaces each success it
    /// holds behind the refusal, and no later round sets a write up.
    ///
    /// # Errors
    ///
    /// The errors of [`take`](Self::take).
    pub(super) fn round<'a, D: Disk>(
        &mut self,
        table: &mut CommandTable<'a, D>,
        arena: &'a BufferArena<TestPlatform>,
        now: u64,
    ) -> Result<(), String> {
        let mut out = Vec::with_capacity(self.units.len());
        table.poll(&mut out);
        for terminal in out {
            if let Some(at) = self.take(terminal, now)?
                && !self.closed
            {
                self.dispatch(at, table, arena, now);
            }
        }
        self.closed |= self.met.is_some();
        Ok(())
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

    /// The writer's part of its trial's record line: every write as one row.
    pub(super) fn json(&self) -> Value {
        let row = |write: &Write| {
            let status = match (write.refusal, write.end) {
                (Some(refusal), _) => Some(format!("{refusal:?}")),
                (None, end) => end.map(|(_, status)| format!("{status:?}")),
            };
            let (blocks, end) = (UNIT as usize / BLOCK, write.end.map(|(at, _)| at));
            let class = write.class().name();
            json!([
                write.sequence,
                write.block(),
                blocks,
                write.dispatched,
                class,
                status,
                end
            ])
        };
        let met =
            |met: Met| json!({"at": met.at, "in_flight": met.in_flight, "ready_ahead": met.ready});
        json!({
            "ready": self.ready,
            "fence_met": self.met.map(met),
            "served_behind": self.served_behind().map(|write| write.sequence),
            "columns": ["sequence", "block", "blocks", "dispatched", "class", "status", "end"],
            "rows": self.writes.iter().map(row).collect::<Vec<_>>(),
        })
    }

    /// Takes what a proven stop with writes outstanding left in `terminals`: the writes that ended ahead of the
    /// disable, then, as in flight at the disable written at `at`, each write the stop ended. A writer that a
    /// refused completion met ahead of the disable keeps that meeting.
    ///
    /// # Errors
    ///
    /// The errors of [`take`](Self::take).
    pub(super) fn stopped(&mut self, terminals: Vec<Terminal<'_>>, at: u64) -> Result<(), String> {
        let by_stop = |terminal: &Terminal<'_>| matches!(terminal, Terminal::Quiesced { .. });
        let (stopped, ended): (Vec<_>, Vec<_>) = terminals.into_iter().partition(by_stop);
        for terminal in ended {
            self.take(terminal, at)?;
        }
        if self.met.is_none() {
            self.meet(at, None);
        }
        for terminal in stopped {
            self.take(terminal, at)?;
        }
        Ok(())
    }
}
