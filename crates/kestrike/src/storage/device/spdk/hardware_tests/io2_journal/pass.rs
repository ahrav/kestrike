//! One paced capture pass over a tenure whose suffix log is open: a pass through the storage's own capture calls, in the order a tenure's duties take them, one transition a step. Its start, at the reading its caller hands it, seals the log's open block where that block holds a record. The pass then walks the membership `UNIT_ENTRIES` slots a step, takes the side list, encodes the cut on the owner's thread, writes and reads back one checkpoint unit at a time, proves the cut intact and ends. It publishes nothing: the stage ends unpublished and releases its reservation, which leaves its slot quarantined once a unit write was staged and free otherwise.
//!
//! - ONE-SET: the pass stages its units through the tenure's one possibly-named set, which the tenure's first Publish settled with that checkpoint's slot named. The pass reserves another slot, so no unit write of the pass reaches the units the store's record names.
//! - PACED-PAST-THE-SPAN: unit writes are paced at one interval, the least whole number of microseconds that, taken once for each unit of the stage, sums past the time the pass is to outlast. The first write is due one interval behind the encode and each later one an interval behind the write before it, so the last is staged past that time.
//! - IN-FLIGHT: a pass is in flight from its start until it ends, while no unrecorded membership change has released it and the storage has not abandoned it; a pass the storage abandoned reads neither in flight nor released. A fill over the open log appends its record by its publication, so it releases no pass.
//! - ONE-PASS: a started pass that is dropped ahead of its end leaves the storage's pass in flight, so the storage refuses the start of another pass on that tenure. Dropped behind an encode that staged its units and ahead of its first try at its end, it also leaves its reservation in the tenure's set, which then offers no free slot; that first try releases the reservation, also where a busy capture mutex keeps the storage's end for a later step.
//!
//! The pass's unit commands and the log's sealed blocks share the volume's maintenance buffers, and over the storage of the kind's start commit the volume's journal cell as well. A block that seals while a unit command is out waits for that command's end: over the start commit's storage in every case, since the writer does not look at the log while the journal cell holds the command, and over this tree's storage where the command holds the last free maintenance buffer. There the writer's stage takes no block and sets its retry a nanosecond ahead of its sample: on the clock that a tenure's storage is built with, which stands still, that retry never comes, the block and each block behind it stay unwritten for the rest of the tenure, and the log refuses each append past its bound of unwritten blocks. So the step of the paced rig counts itself in the tenure's clock ahead of its poll ([`Clock::poll`]), which moves that clock by one nanosecond for each `POLLS_A_NS` polls of the tenure's one count, and the writer stages the block at a poll behind the command's end. That nanosecond brings no block to its age, so under the pass a block seals as it does with none: when it is full, or at a pass's start.

use std::cell::{Cell, RefCell};

use super::super::cell::binding::seal;
use super::super::cell::owner::Cut;
use super::super::io2::pass::{Flight, Turn, Unit, Word, pace_us};
use super::tenure::{AGED, Clock, SPENT, spent};
use crate::failover::records::UNIT_ENTRIES;
use crate::net::ownership::Shard;
use crate::storage::checkpoint::{self, Checkpoint, PossiblyNamed, StagedCheckpoint, Units};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{
    CaptureConfig, CaptureError, CapturePolicy, Disk, EngineBudget, ReadEvent, ServingAuthority,
    Storage, UnitDone, UnitRefused,
};

enum Stage {
    Idle,
    Walking(checkpoint::Cut),
    Saving(checkpoint::Cut),
    Encoding(checkpoint::Cut),
    Unit(StagedCheckpoint, Unit),
    Proving(StagedCheckpoint),
    /// The stage a pass ends over, held until the first try at the pass's end has released its reservation.
    Finishing(Option<StagedCheckpoint>),
    Ended,
}

struct Span {
    read_us: u64,
    flight: Flight,
    polled: Polled,
}

/// What one read of the storage says of a pass, as a span of this module counts it: the io2 case's three words, and `Unread` for a read that could not take the word, in each form of such a read: the capture mutex was busy or poisoned at the read's one try, or the storage was no longer live. The io2 case's [`Word`] reads such a read as `Out`, and so as one that saw no pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    InFlight,
    Released,
    Out,
    Unread,
}

/// The reads of one span by the word each gave: those that read a pass in flight, those that read one released, and those that could not read the storage's word. A span's microseconds under a word are the sum of the time between its reads, and two reads at one reading of the clock add none, so a span that states no microsecond in flight can hold a read that saw a pass: these counts say whether one did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Polled {
    pub(crate) in_flight: u64,
    pub(crate) released: u64,
    pub(crate) unread: u64,
}

/// The word of a started pass's probe unit, from what the storage answered it: in flight where the probe passed, released where the storage refused it as released, and unread where the probe's access failed and so gave no word of the pass, in each of that failure's forms: a capture mutex that the one try did not take, a poisoned one, and a storage that is no longer live. Every other refusal is the storage's word that no such pass is running: a superseded, an idle or an abandoned one reads out.
pub(super) fn probed(probe: Result<(), CaptureError>) -> Seen {
    match probe {
        Ok(()) => Seen::InFlight,
        Err(CaptureError::Released) => Seen::Released,
        Err(CaptureError::Unavailable | CaptureError::Poisoned | CaptureError::Closed) => {
            Seen::Unread
        }
        Err(_) => Seen::Out,
    }
}

/// One capture pass over a journal tenure's storage, through the tenure's one possibly-named set: [`start`](Self::start) starts it once, [`step`](Self::step) makes its transitions, and it ends unpublished. It speaks the io2 case's words: its [`Turn`], its [`Word`] for the storage's reading, a span's [`Flight`] and the pace of [`pace_us`].
pub(crate) struct Pass<'s, 'p> {
    storage: &'s Storage<TestPlatform>,
    tenure: (Shard, u64),
    policy: CapturePolicy,
    possible: &'p mut PossiblyNamed,
    reached: Stage,
    counter: u32,
    outlast_us: u64,
    units: u32,
    slot: Option<u32>,
    pace_us: u64,
    due_us: u64,
    paced: bool,
    /// The reading of the step that encoded the cut, until the next step's reading gives [`encode_us`](Self::encode_us).
    encoded_at: Option<u64>,
    encode_us: Option<u64>,
    intact: bool,
    ended_early: Option<Cut>,
    span: Option<Span>,
    /// The clock of the pass's tenure, in which each step of a paced rig over this pass counts itself.
    clock: &'p Clock,
}

fn nanos(now_us: u64) -> u64 {
    now_us.saturating_mul(1_000)
}

impl<'s, 'p> Pass<'s, 'p> {
    /// A pass over `volume`'s storage for a checkpoint of the layout of `possible`, the set of `volume`'s tenure, through which it is staged, with unit writes paced by [`pace_us`] of `outlast_us`. `clock` is that tenure's clock, which each step of a paced rig over the pass counts itself in. No capture call of the storage is made: [`start`](Self::start) starts the pass.
    pub(crate) fn new<D: Disk>(
        volume: &RigVolume<'s, '_, D>,
        possible: &'p mut PossiblyNamed,
        clock: &'p Clock,
        outlast_us: u64,
    ) -> Result<Self, Cut> {
        let storage = volume.storage();
        let tenure = (volume.tenure().shard(), volume.session());
        let members = possible.layout().entries as usize;
        // The pass paces its unit writes itself, so the policy's own intervals are the least it takes, and its side list holds the whole snapshot.
        let config = CaptureConfig {
            n_max: members,
            slot_bound: storage.pool().records().len(),
            byte_trigger: 1,
            time_ceiling_ns: u64::MAX,
            paced_unit_ns: 1,
            fast_unit_ns: 1,
            decision_ns: 1,
            max_removals_per_second: 1,
            q_cap: members,
            extent_words: members,
        };
        let policy = CapturePolicy::new(config, 0, &mut EngineBudget::unlimited())
            .map_err(|error| Cut::new(format!("capture-policy {error:?}")))?;
        Ok(Self {
            storage,
            tenure,
            policy,
            possible,
            reached: Stage::Idle,
            counter: 0,
            outlast_us,
            units: 0,
            slot: None,
            pace_us: 0,
            due_us: 0,
            paced: true,
            encoded_at: None,
            encode_us: None,
            intact: false,
            ended_early: None,
            span: None,
            clock,
        })
    }

    /// The polls counted over the pass's tenure, by the count that the tenure's clock is set from: none at the tenure's opening, and one more for each step of a paced rig over a pass of the tenure and for each step of the check behind a run.
    pub(crate) fn polls(&self) -> u64 {
        self.clock.polls()
    }

    /// Counts one step of the paced rig in the tenure's clock, which sets the clock of the tenure's storage to the count's reading. The step whose reading is the last one the clock gives latches the stop, in that step and whoever reads the clock behind it.
    fn poll(&mut self) {
        self.clock.poll(self.storage);
    }

    /// Starts the pass at the reading `now_us`, once: it credits the policy a byte count that passes its byte trigger whatever the load wrote, so the pass is due at this reading. A span that is open at the start is read from this reading on, so its time ahead of the start counts under neither sum. A pass that has started is not started again.
    pub(crate) fn start(&mut self, now_us: u64) -> Result<(), Cut> {
        if !matches!(self.reached, Stage::Idle) {
            return Err(Cut::new("capture-start: the pass has started"));
        }
        self.policy.changed_bytes(u64::MAX);
        let free = self.possible.free_slot().is_some();
        let started =
            (self.storage).try_start_capture(&mut self.policy, nanos(now_us), false, false, free);
        match started {
            Ok(Some(started)) => {
                if let Some(span) = self.span.as_mut() {
                    span.read_us = span.read_us.max(now_us);
                }
                self.counter = started.counter;
                self.reached = Stage::Walking(checkpoint::Cut::new());
                Ok(())
            }
            Ok(None) => Err(Cut::new("capture-start: no pass is due")),
            Err(error) => Err(Cut::new(format!("capture-start {error:?}"))),
        }
    }

    pub(crate) fn turn(&self) -> Turn {
        match &self.reached {
            Stage::Idle => Turn::Idle,
            Stage::Walking(_) => Turn::Walk,
            Stage::Saving(_) => Turn::Save,
            Stage::Encoding(_) => Turn::Encode,
            Stage::Unit(_, unit) => Turn::Unit(*unit),
            Stage::Proving(_) => Turn::Prove,
            Stage::Finishing(_) => Turn::Finish,
            Stage::Ended => Turn::Ended,
        }
    }

    /// The units of the stage; 0 until the encode.
    pub(crate) fn units(&self) -> u32 {
        self.units
    }

    /// The slot the stage's units are written to; `None` until the encode.
    pub(crate) fn slot(&self) -> Option<u32> {
        self.slot
    }

    /// The interval of the unit writes in microseconds; 0 until the encode.
    pub(crate) fn pace_us(&self) -> u64 {
        self.pace_us
    }

    /// The microseconds of the step that encoded the cut: from that step's reading to the reading of the step behind it. `None` until that step.
    pub(crate) fn encode_us(&self) -> Option<u64> {
        self.encode_us
    }

    /// Whether the pass ran to its end, with its cut proven intact and no early end.
    pub(crate) fn intact(&self) -> bool {
        self.intact && self.ended_early.is_none() && matches!(self.reached, Stage::Ended)
    }

    /// Whether the storage gave the pass the proof that its cut may publish, whatever the pass met behind it: one of the three things that [`intact`](Self::intact) holds, which a record states beside the other two.
    pub(crate) fn proven(&self) -> bool {
        self.intact
    }

    /// What ended the pass early.
    pub(crate) fn ended_early(&self) -> Option<&Cut> {
        self.ended_early.as_ref()
    }

    pub(crate) fn ended(&self) -> bool {
        matches!(self.reached, Stage::Ended)
    }

    /// Ends the pacing: each later unit write is due at once, and is staged at the first step at which the capture mutex is free and the volume admits it, with the journal cell free and a maintenance buffer at hand.
    pub(crate) fn unpace(&mut self) {
        self.paced = false;
    }

    /// One read of the storage's word for the pass, in the io2 case's words: [`seen`](Self::seen) with a read that could not take the word read as [`Word::Out`].
    pub(crate) fn word(&self) -> Word {
        match self.seen() {
            Seen::InFlight => Word::InFlight,
            Seen::Released => Word::Released,
            Seen::Out | Seen::Unread => Word::Out,
        }
    }

    /// One read of the storage's word for the pass: a probe unit that submits nothing passes only while the pass is in flight, and a released pass refuses it as released. A probe whose access failed, at a capture mutex that its one try does not take, at a poisoned one or at a storage that is no longer live, reads [`Seen::Unread`], and every other refusal [`Seen::Out`] ([`probed`]). A pass that has not started has no word of its own and reads the storage's word for whatever pass the storage holds ([`standing`](Self::standing)), so a span that is open ahead of the pass's start counts the reads at which any pass stood in flight or released.
    pub(crate) fn seen(&self) -> Seen {
        if matches!(self.reached, Stage::Idle) {
            return self.standing();
        }
        probed(self.storage.submit_capture_unit(self.counter, || ()))
    }

    /// The storage's word for the pass it started last, by one try of the capture mutex, as the probe unit of a started pass takes one: in flight where that pass is running and no unrecorded membership change released it, released where one did, and out where no pass is running. Where the storage is no longer live, or the try does not take the mutex, busy or poisoned, the word is unread. The tenure's own flow leaves no pass running between its log's opening and this pass's start; this reading is what holds that.
    fn standing(&self) -> Seen {
        let pool = self.storage.live_pool();
        let Some(capture) = pool.and_then(|pool| pool.capture_lock().ok()) else {
            return Seen::Unread;
        };
        let running = capture.check_counter(capture.counter());
        match running.and_then(|()| capture.submission_allowed()) {
            Ok(()) => Seen::InFlight,
            Err(CaptureError::Released) => Seen::Released,
            Err(_) => Seen::Out,
        }
    }

    /// Opens a span at `begin_us`: each later step, and the span's close, adds the time since the read before it to the word it reads, and counts itself under that word. A step reads ahead of its own transition, so the time up to a step counts under the word the pass held until that step.
    pub(crate) fn open(&mut self, begin_us: u64) {
        self.span = Some(Span {
            read_us: begin_us,
            flight: Flight::default(),
            polled: Polled::default(),
        });
    }

    /// Moves the open span's last read to `now_us` with no word read: the time up to `now_us` counts under neither sum. A span that opens ahead of its pass's start is resumed at a reading behind that start, so the stretch between the span's begin and the start counts as not in flight, whatever it took.
    pub(crate) fn resume(&mut self, now_us: u64) {
        if let Some(span) = self.span.as_mut() {
            span.read_us = span.read_us.max(now_us);
        }
    }

    /// Closes the open span at `end_us` with one more read and returns its sums.
    pub(crate) fn close(&mut self, end_us: u64) -> Flight {
        self.closed(end_us).0
    }

    /// Closes the open span at `end_us` with one more read and returns its sums with the count of its reads by their word, the closing read among them.
    pub(crate) fn closed(&mut self, end_us: u64) -> (Flight, Polled) {
        self.read(end_us);
        let span = self.span.take();
        span.map_or((Flight::default(), Polled::default()), |span| {
            (span.flight, span.polled)
        })
    }

    fn read(&mut self, now_us: u64) {
        let seen = self.seen();
        let Some(span) = self.span.as_mut() else {
            return;
        };
        let elapsed = now_us.saturating_sub(span.read_us);
        span.read_us = span.read_us.max(now_us);
        match seen {
            Seen::InFlight => {
                span.flight.in_flight_us += elapsed;
                span.polled.in_flight += 1;
            }
            Seen::Released => {
                span.flight.released_us += elapsed;
                span.polled.released += 1;
            }
            Seen::Unread => span.polled.unread += 1,
            Seen::Out => {}
        }
    }

    /// Reads the pass's word for the open span at the reading `now_us`, then makes at most one transition of the pass over `volume`.
    pub(crate) fn step<D: Disk>(&mut self, volume: &mut RigVolume<'_, '_, D>, now_us: u64) {
        if self.span.is_some() {
            self.read(now_us);
        }
        if let Some(encoded_at) = self.encoded_at.take() {
            self.encode_us = Some(now_us.saturating_sub(encoded_at));
        }
        self.reached = match std::mem::replace(&mut self.reached, Stage::Ended) {
            Stage::Idle => Stage::Idle,
            Stage::Walking(cut) => self.walk(cut),
            Stage::Saving(cut) => self.save(cut),
            Stage::Encoding(cut) => self.encode(&cut, now_us),
            Stage::Unit(staged, unit) => self.unit(volume, staged, unit, now_us),
            Stage::Proving(staged) => self.prove(staged),
            Stage::Finishing(staged) => self.finish(staged),
            Stage::Ended => Stage::Ended,
        };
    }

    fn early(&mut self, why: String, staged: Option<StagedCheckpoint>) -> Stage {
        self.ended_early.get_or_insert_with(|| Cut::new(why));
        Stage::Finishing(staged)
    }

    fn walk(&mut self, mut cut: checkpoint::Cut) -> Stage {
        let (budget, mut copied) = (EngineBudget::unlimited(), true);
        let visited = (self.storage).capture_visit(self.counter, UNIT_ENTRIES as usize, |entry| {
            copied = copied && cut.push(entry, &budget).is_ok();
        });
        match visited {
            _ if !copied => self.early("capture-walk: no memory for the cut".to_owned(), None),
            Ok(0) => Stage::Saving(cut),
            Ok(_) | Err(CaptureError::Unavailable) => Stage::Walking(cut),
            Err(error) => self.early(format!("capture-walk {error:?}"), None),
        }
    }

    fn save(&mut self, mut cut: checkpoint::Cut) -> Stage {
        match self.storage.capture_saved(self.counter) {
            Ok(saved) => {
                cut.save(saved);
                Stage::Encoding(cut)
            }
            Err(CaptureError::Unavailable) => Stage::Saving(cut),
            Err(error) => self.early(format!("capture-saved {error:?}"), None),
        }
    }

    /// Reserves the stage's slot in the tenure's set and encodes the whole cut on the calling thread. The first unit write is due one pace behind the encode, and each later one a pace behind the write before it, so the stage's units spend one interval each.
    fn encode(&mut self, cut: &checkpoint::Cut, now_us: u64) -> Stage {
        self.encoded_at = Some(now_us);
        let checkpoint = Checkpoint {
            shard: self.tenure.0,
            session: self.tenure.1,
            capture: self.counter,
        };
        let Some(seal) = seal(self.storage) else {
            return self.early("capture-encode: no block-write verdict".to_owned(), None);
        };
        let reservation = match self.possible.reserve_stage(checkpoint, cut) {
            Ok(reservation) => reservation,
            Err(refusal) => return self.early(format!("capture-reserve {refusal:?}"), None),
        };
        let kept = &mut Units::new();
        match StagedCheckpoint::encode(seal, reservation, (cut, kept), &EngineBudget::unlimited()) {
            Ok(staged) => {
                self.units = staged.units().len() as u32;
                self.slot = Some(staged.slot());
                self.pace_us = pace_us(self.outlast_us, self.units);
                self.due_us = now_us.saturating_add(self.pace_us);
                Stage::Unit(staged, Unit::Write(0))
            }
            Err((refusal, reservation)) => {
                self.possible.release(reservation);
                self.early(format!("capture-encode {refusal:?}"), None)
            }
        }
    }

    /// Stages or adopts one unit command: a write the pass paces, then its read-back. A busy journal cell, an unavailable buffer, a command the volume does not admit now and a busy capture mutex keep the command for a later step. At a write or a read-back, where no command is outstanding, the pass reads ahead of every try whether the volume admits no unit command again ([`spent`]), a try behind the write's pace and one behind a refusal that kept the command among them: such a volume ends the pass early there with [`SPENT`], ahead of the write's pace, where a pass that tried on would try that command at every step with no end. Every other refusal, a failed command and a unit that reads back unequal end the pass early, at a unit with no command outstanding.
    fn unit<D: Disk>(
        &mut self,
        volume: &mut RigVolume<'_, '_, D>,
        mut staged: StagedCheckpoint,
        unit: Unit,
        now_us: u64,
    ) -> Stage {
        let waits = |refused: UnitRefused| {
            use UnitRefused::{Buffer, Busy, Unadmitted};
            matches!(refused, Busy | Buffer | Unadmitted)
        };
        if let Unit::Write(at) | Unit::Read(at) = unit
            && spent(volume)
        {
            let why = format!("capture-unit {at}: {SPENT}");
            return self.early(why, Some(staged));
        }
        let next = match unit {
            Unit::Write(_) if self.paced && now_us < self.due_us => Ok(unit),
            Unit::Write(at) => {
                let possible = &*self.possible;
                let written = (self.storage).submit_capture_unit(self.counter, || {
                    volume.stage_unit_write(possible, &mut staged, at)
                });
                match written {
                    Ok(Ok(())) => {
                        self.due_us = now_us.saturating_add(self.pace_us);
                        Ok(Unit::Written(at))
                    }
                    Ok(Err(refused)) if waits(refused) => Ok(unit),
                    Err(CaptureError::Unavailable) => Ok(unit),
                    Ok(Err(refused)) => Err(format!("capture-unit {at}: write {refused:?}")),
                    Err(error) => Err(format!("capture-unit {at}: {error:?}")),
                }
            }
            Unit::Written(at) => match volume.take_unit_for(&mut staged) {
                None => Ok(unit),
                Some(UnitDone::Written { .. }) => Ok(Unit::Read(at)),
                Some(done) => Err(format!("capture-unit {at}: {done:?}")),
            },
            Unit::Read(at) => match volume.stage_unit_read(self.possible, (staged.slot(), at)) {
                Ok(()) => Ok(Unit::Reading(at)),
                Err(refused) if waits(refused) => Ok(unit),
                Err(refused) => Err(format!("capture-unit {at}: read {refused:?}")),
            },
            Unit::Reading(at) => match volume.take_unit_for(&mut staged) {
                None => Ok(unit),
                Some(UnitDone::Read { .. }) if !staged.unit_verified(at) => {
                    Err(format!("capture-unit {at}: read back other bytes"))
                }
                Some(UnitDone::Read { .. }) if at + 1 >= self.units => {
                    return Stage::Proving(staged);
                }
                Some(UnitDone::Read { .. }) => Ok(Unit::Write(at + 1)),
                Some(done) => Err(format!("capture-unit {at}: {done:?}")),
            },
        };
        match next {
            Ok(unit) => Stage::Unit(staged, unit),
            Err(why) => self.early(why, Some(staged)),
        }
    }

    /// Takes the proof that the cut may publish, which the storage gives for a pass that no unrecorded membership change released. A returned proof marks the tenure's suffix required; over a journal tenure that suffix is open, so a fill behind the proof is recorded as one ahead of it.
    fn prove(&mut self, staged: StagedCheckpoint) -> Stage {
        match self.storage.cut_intact(self.tenure, self.counter) {
            Ok(_) => {
                self.intact = true;
                Stage::Finishing(Some(staged))
            }
            Err(CaptureError::Unavailable) => Stage::Proving(staged),
            Err(error) => self.early(format!("capture-proof {error:?}"), Some(staged)),
        }
    }

    /// Ends the stage unpublished over the set, then the pass in the storage; a busy capture mutex keeps the pass's end for a later step. A storage that refuses the end otherwise ends the pass early, so a pass that read intact stands only where the storage ended it.
    fn finish(&mut self, staged: Option<StagedCheckpoint>) -> Stage {
        if let Some(staged) = staged {
            staged.abandon(self.possible);
        }
        match (self.storage).finish_capture(&mut self.policy, self.counter) {
            Ok(()) => Stage::Ended,
            Err(CaptureError::Unavailable) => Stage::Finishing(None),
            Err(error) => {
                self.policy.finished();
                let refused = || Cut::new(format!("capture-finish {error:?}"));
                self.ended_early.get_or_insert_with(refused);
                Stage::Ended
            }
        }
    }
}

/// The rig of a tenure while its pass runs: each step counts itself in the tenure's clock, which sets the clock of the tenure's storage to that count's reading, makes one step of the pass over the volume at the last reading `read_us` of its owner's clock, and then runs the rig under it. Beside the check behind a run it is the one place that moves a tenure's clock ([`Clock::poll`]), once ahead of the poll of the volume that the rig's step makes, and it reports a clock that has moved as far as it may as a read failure of its own, with [`AGED`], ahead of a failure of the rig under it: the step that sets the clock's last reading latches that failure, so the rig reports it from that step on, also where no reader has taken that reading yet. The pass's step stands ahead of the rig's, so a caller that reads its clock behind each step reads it behind the device's poll with no work of the pass between the two, and the reading it hands the step behind the one that encodes the cut closes that poll's interval.
pub(super) struct Paced<'r, 's, 'p, R> {
    pub(super) rig: &'r mut R,
    pub(super) pass: &'r RefCell<Pass<'s, 'p>>,
    pub(super) read_us: &'r Cell<u64>,
}

impl<'a, R: Rig<'a>> Rig<'a> for Paced<'_, '_, '_, R> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    fn attach<'v>(
        &mut self,
        storage: &'v Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'v, 'a, Self::Disk> {
        self.rig.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        let mut pass = self.pass.borrow_mut();
        pass.poll();
        pass.step(volume, self.read_us.get());
        drop(pass);
        self.rig.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        match self.pass.borrow().clock.aged() {
            true => Some(AGED.to_owned()),
            false => self.rig.read_failure(),
        }
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.rig.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.rig.close(volume);
    }
}
