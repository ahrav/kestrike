//! The capture pass of the capture arm: one pass a run through the storage's own capture calls, in the order a tenure's duties take them, one transition a step. The pass starts at the capture `steady`'s opening reading, walks the membership `UNIT_ENTRIES` slots a step, takes the side list, encodes the cut on the owner's thread, writes and reads back one checkpoint unit at a time, proves the cut intact and ends. It publishes nothing: the stage ends unpublished and releases its reservation, which leaves its slot quarantined once a unit write was staged and free otherwise.
//!
//! Unit writes are paced at one interval: the least whole number of microseconds that, taken once for each unit of the stage, sums past the two capture spans and [`GAP_S`] between them. The first write is due one interval behind the encode and each later one an interval behind the write before it, so the last is staged past that sum and the units outlast the spans. A pass is in flight from its start until it ends, and while an unrecorded membership change has not released it. The capture spans send no fill, so no change releases it.

use super::super::cell::binding::seal;
use super::super::cell::owner::Cut;
use crate::failover::records::{Layout, UNIT_ENTRIES};
use crate::net::ownership::Shard;
use crate::storage::checkpoint::{self, Checkpoint, PossiblyNamed, StagedCheckpoint, Units};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{
    CaptureConfig, CaptureError, CapturePolicy, Disk, EngineBudget, MetadataOutcome, Storage,
    UnitDone, UnitRefused,
};

/// The seconds between the two capture spans that the pace of the unit writes allows for. A working value.
pub(crate) const GAP_S: u64 = 30;

/// What one read of the storage says of the pass: in flight (started, unreleased and not ended), released, or neither. `Out` is also the word of a read that found the capture mutex busy and of a pass the storage abandoned and has not ended, so a span counts the time under such a read in neither sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    InFlight,
    Released,
    Out,
}

/// The transition the pass's next step tries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    Idle,
    Walk,
    Save,
    Encode,
    Unit(Unit),
    Prove,
    Finish,
    Ended,
}

/// The command of one checkpoint unit that the pass stages next (`Write`, `Read`) or waits on (`Written`, `Reading`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Write(u32),
    Written(u32),
    Read(u32),
    Reading(u32),
}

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

/// The microseconds of one capture span that the pass stood in flight and released, summed over the reads of [`Pass::step`] and of the span's close.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flight {
    pub(crate) in_flight_us: u64,
    pub(crate) released_us: u64,
}

struct Span {
    read_us: u64,
    flight: Flight,
}

/// One capture pass over a tenure's storage, with the possibly-named set of that one pass: [`start`](Self::start) starts it once, [`step`](Self::step) makes its transitions, and it ends unpublished. The set names no checkpoint slot and quarantines none, so the pass stages its units into the lowest slot: the tenure it runs over names no checkpoint, as one opened cold behind a zeroing does. The type is this module's own, where the capture tenure makes a pass only behind an open it read as cold: the module's file is open to the sibling modules of the hardware tests for the shared types beside it, and none of them can name the pass, so none can make one over a tenure whose store names a checkpoint.
pub(super) struct Pass<'s> {
    storage: &'s Storage<TestPlatform>,
    tenure: (Shard, u64),
    policy: CapturePolicy,
    possible: PossiblyNamed,
    reached: Stage,
    counter: u32,
    outlast_us: u64,
    units: u32,
    pace_us: u64,
    due_us: u64,
    paced: bool,
    /// The reading of the step that encoded the cut, until the clock's first reading behind that step gives [`encode_us`](Self::encode_us).
    encoded_at: Option<u64>,
    encode_us: Option<u64>,
    intact: bool,
    ended_early: Option<Cut>,
    /// A step over another volume than the pass's, or the pass's owner ([`cut_off`](Self::cut_off)), cut the pass short of its end: each later step over the pass's own volume takes the way of [`cut_short`](Self::cut_short).
    cut: bool,
    /// The reading a span counts from behind the pass's start: the later of the reading the start was handed and the clock's first reading behind the storage's start, which [`start`](Self::start) takes itself. It stands past every reading where the clock gave none there, so such a pass counts nothing.
    started_us: Option<u64>,
    span: Option<Span>,
    kept: Units,
}

/// The least whole number of microseconds that, taken once for each of `units` unit writes, sums past `outlast_us`.
pub(crate) fn pace_us(outlast_us: u64, units: u32) -> u64 {
    (outlast_us / u64::from(units.max(1))).saturating_add(1)
}

fn nanos(now_us: u64) -> u64 {
    now_us.saturating_mul(1_000)
}

/// Whether `volume` admits no unit command again: it is lost or closed, its readiness stopped its metadata work, or its metadata's outcome is no longer `Open`. Each of the four holds for the rest of the volume's attach, so a unit command it refuses for one of them is refused at every later step.
fn shut<D: Disk>(volume: &RigVolume<'_, '_, D>) -> bool {
    volume.is_lost()
        || volume.is_closed()
        || volume.readiness().stops_metadata()
        || volume.metadata_outcome() != MetadataOutcome::Open
}

impl<'s> Pass<'s> {
    /// A pass over `volume`'s storage for a checkpoint of `layout`, with unit writes paced by [`pace_us`] of `outlast_us`. `volume`'s tenure names no checkpoint and quarantines no slot. No capture call of the storage is made: [`start`](Self::start) starts the pass.
    pub(crate) fn new<D: Disk>(
        volume: &RigVolume<'s, '_, D>,
        layout: Layout,
        outlast_us: u64,
    ) -> Result<Self, Cut> {
        let storage = volume.storage();
        let tenure = (volume.tenure().shard(), volume.session());
        let members = layout.entries as usize;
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
            possible: PossiblyNamed::new(tenure, layout, None),
            reached: Stage::Idle,
            counter: 0,
            outlast_us,
            units: 0,
            pace_us: 0,
            due_us: 0,
            paced: true,
            encoded_at: None,
            encode_us: None,
            intact: false,
            ended_early: None,
            cut: false,
            started_us: None,
            span: None,
            kept: Units::new(),
        })
    }

    /// Starts the pass at the reading `now_us`, once, and takes the clock's first reading behind the storage's start from `behind`. It credits the policy a byte count that passes its byte trigger whatever the load wrote, so the pass is due at `now_us`, the reading the storage's start is handed. A pass that has started is not started again, and an idle pass that a step over another volume cut is not started: neither reads the clock.
    ///
    /// `behind` is called once, directly behind the storage's start, and at no other place, so a pass has exactly one such reading: no caller can leave it out or hand a second. `now_us` was taken ahead of the start, and the pass is in flight only from the start itself, so a span counts nothing ahead of the later of the two readings: the last read of a span that stands open moves up to it, and the pass keeps it for each span opened behind the start. The time between the two readings is credited to no word. Where `behind` gives no reading its cut is returned with the pass started, so the pass's owner still ends it, by [`cut_off`](Self::cut_off) and the steps it owes behind that, and no span of that pass counts a microsecond.
    pub(crate) fn start(
        &mut self,
        now_us: u64,
        behind: impl FnOnce() -> Result<u64, Cut>,
    ) -> Result<(), Cut> {
        if !matches!(self.reached, Stage::Idle) {
            return Err(Cut::new("capture-start: the pass has started"));
        }
        if self.cut {
            return Err(Cut::new("capture-start: the pass was cut"));
        }
        self.policy.changed_bytes(u64::MAX);
        let free = self.possible.free_slot().is_some();
        let started =
            (self.storage).try_start_capture(&mut self.policy, nanos(now_us), false, false, free);
        match started {
            Ok(Some(started)) => {
                self.counter = started.counter;
                self.reached = Stage::Walking(checkpoint::Cut::new());
                let read = behind();
                let from_us = (read.as_ref()).map_or(u64::MAX, |&at_us| at_us.max(now_us));
                self.started_us = Some(from_us);
                if let Some(span) = self.span.as_mut() {
                    span.read_us = span.read_us.max(from_us);
                }
                read.map(|_| ())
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

    /// The interval of the unit writes in microseconds; 0 until the encode.
    pub(crate) fn pace_us(&self) -> u64 {
        self.pace_us
    }

    /// The microseconds of the step that encoded the cut: from that step's reading to the clock's first reading behind the step, which [`polled`](Self::polled) takes. `None` until then.
    pub(crate) fn encode_us(&self) -> Option<u64> {
        self.encode_us
    }

    /// Takes `at_us`, the clock's first reading behind the pass's last step. Behind the step that encoded the cut it closes that step's interval, so [`encode_us`](Self::encode_us) holds the step and what ran between it and that reading, and none of what the owner's loop does behind the reading. Behind every other step it changes nothing.
    pub(crate) fn polled(&mut self, at_us: u64) {
        if let Some(encoded_at) = self.encoded_at.take() {
            self.encode_us = Some(at_us.saturating_sub(encoded_at));
        }
    }

    /// Whether the pass ran to its end, with its cut proven intact and no early end.
    pub(crate) fn intact(&self) -> bool {
        self.intact && self.ended_early.is_none() && matches!(self.reached, Stage::Ended)
    }

    /// What ended the pass early.
    pub(crate) fn ended_early(&self) -> Option<&Cut> {
        self.ended_early.as_ref()
    }

    pub(crate) fn ended(&self) -> bool {
        matches!(self.reached, Stage::Ended)
    }

    /// Ends the pacing: each later unit write is staged at the first step that finds the journal cell free.
    pub(crate) fn unpace(&mut self) {
        self.paced = false;
    }

    /// One read of the storage's word for the pass: a probe unit that submits nothing passes only while the pass is in flight, and a released pass refuses it as released. Every other refusal reads [`Word::Out`], a busy capture mutex among them.
    pub(crate) fn word(&self) -> Word {
        match self.storage.submit_capture_unit(self.counter, || ()) {
            Ok(()) => Word::InFlight,
            Err(CaptureError::Released) => Word::Released,
            Err(_) => Word::Out,
        }
    }

    /// Opens a capture span at `begin_us`: each later step, and the span's close, adds the time since the read before it to the word it reads. A step reads ahead of its own transition, so the time up to a step counts under the word the pass held until that step. Behind the pass's start the span's first read stands at the later of `begin_us` and the reading the pass keeps from its start, so a span opened with a reading ahead of that one counts nothing ahead of it.
    pub(crate) fn open(&mut self, begin_us: u64) {
        let read_us = (self.started_us).map_or(begin_us, |started_us| begin_us.max(started_us));
        self.span = Some(Span {
            read_us,
            flight: Flight::default(),
        });
    }

    /// Closes the open span at `end_us` with one more read and returns its sums.
    pub(crate) fn close(&mut self, end_us: u64) -> Flight {
        self.read(end_us);
        self.span
            .take()
            .map_or(Flight::default(), |span| span.flight)
    }

    fn read(&mut self, now_us: u64) {
        let word = self.word();
        let Some(span) = self.span.as_mut() else {
            return;
        };
        let elapsed = now_us.saturating_sub(span.read_us);
        span.read_us = span.read_us.max(now_us);
        match word {
            Word::InFlight => span.flight.in_flight_us += elapsed,
            Word::Released => span.flight.released_us += elapsed,
            Word::Out => {}
        }
    }

    /// Reads the pass's word for the open span at the reading `now_us`, then makes at most one transition of the pass over `volume`. `volume` is the one the pass was made over: a step over a volume that does not serve the pass's storage, or that holds another shard or session, reads nothing, stages nothing on that volume and takes nothing from it. It leaves an ended pass as it ended. A pass short of its end it cuts, by that step's words: the pass's turn stays where it stood, and the pass still owes its owner's steps, since only steps over its own volume end it, by the way of [`cut_short`](Self::cut_short).
    pub(crate) fn step<D: Disk>(&mut self, volume: &mut RigVolume<'_, '_, D>, now_us: u64) {
        let own = volume.serves(self.storage)
            && (volume.tenure().shard(), volume.session()) == self.tenure;
        if !own {
            if !matches!(self.reached, Stage::Ended) {
                let other = Cut::new("capture-step: a volume other than the pass's");
                self.ended_early.get_or_insert(other);
                self.cut = true;
            }
            return;
        }
        if self.span.is_some() {
            self.read(now_us);
        }
        let reached = std::mem::replace(&mut self.reached, Stage::Ended);
        self.reached = match reached {
            reached if self.cut => self.cut_short(volume, reached),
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

    /// Cuts a pass that started and has not ended, for an owner that hands a cut of its own on, and tells whether the pass still owes steps. From here on each step over the pass's own volume takes the way of [`cut_short`](Self::cut_short): the pass stages no further command, takes no proof and ends unpublished. A pass with no unit command in the device stands at its end's turn at once, so its next step ends the stage and then the pass in the storage, where the capture mutex is free. A pass with a unit command outstanding (`Written`, `Reading`) stays at that command until a step takes the command's result, which puts it at its end's turn, and ends at a later step. An idle pass and an ended one are left as they stand and owe no step. The call reads no clock, and a step is handed the reading its caller holds.
    pub(crate) fn cut_off(&mut self) -> bool {
        let reached = std::mem::replace(&mut self.reached, Stage::Ended);
        self.reached = Self::cut_stage(reached);
        let owes = !matches!(self.reached, Stage::Idle | Stage::Ended);
        self.cut |= owes;
        owes
    }

    /// The stage a cut pass stands at ahead of any step: its end's turn where it started and no unit command of it is in the device, and the stage it stood at otherwise.
    fn cut_stage(reached: Stage) -> Stage {
        match reached {
            Stage::Walking(_) | Stage::Saving(_) | Stage::Encoding(_) => Stage::Finishing(None),
            Stage::Unit(staged, Unit::Write(_) | Unit::Read(_)) | Stage::Proving(staged) => {
                Stage::Finishing(Some(staged))
            }
            reached => reached,
        }
    }

    /// One step, over the pass's own volume, of a pass that a step over another volume or its owner cut. A unit command that is outstanding is waited out, since the stage is abandoned only with no command of it in the device; every other stage goes to the pass's end at once ([`cut_stage`](Self::cut_stage)). The cut pass stages no write and no read-back and takes no proof, and an idle one stays idle.
    fn cut_short<D: Disk>(&mut self, volume: &mut RigVolume<'_, '_, D>, reached: Stage) -> Stage {
        match reached {
            Stage::Unit(mut staged, unit @ (Unit::Written(_) | Unit::Reading(_))) => {
                match volume.take_unit_for(&mut staged) {
                    None => Stage::Unit(staged, unit),
                    Some(_) => Stage::Finishing(Some(staged)),
                }
            }
            Stage::Finishing(staged) => self.finish(staged),
            reached => Self::cut_stage(reached),
        }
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

    /// Reserves the stage's slot and encodes the whole cut on the calling thread. The first unit write is due one pace behind the encode, and each later one a pace behind the write before it, so the stage's units spend one interval each. Only a step that encoded the cut keeps its reading for [`encode_us`](Self::encode_us): a refused reservation and a refused encode leave it `None`.
    fn encode(&mut self, cut: &checkpoint::Cut, now_us: u64) -> Stage {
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
        let kept = &mut self.kept;
        match StagedCheckpoint::encode(seal, reservation, (cut, kept), &EngineBudget::unlimited()) {
            Ok(staged) => {
                self.encoded_at = Some(now_us);
                self.units = staged.units().len() as u32;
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

    /// Stages or adopts one unit command: a write the pass paces, then its read-back. A busy journal cell, an unavailable buffer, a command the volume does not admit now and a busy capture mutex keep the command for a later step. At a write or a read-back, where no command is outstanding, a volume that admits no unit command again ([`shut`]) ends the pass early, ahead of the write's pace. Every other refusal, a failed command and a unit that reads back unequal end the pass early, at a unit with no command outstanding.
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
            && shut(volume)
        {
            let why = format!("capture-unit {at}: the volume admits no unit command");
            return self.early(why, Some(staged));
        }
        let next = match unit {
            Unit::Write(_) if self.paced && now_us < self.due_us => Ok(unit),
            Unit::Write(at) => {
                let possible = &self.possible;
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
            Unit::Read(at) => match volume.stage_unit_read(&self.possible, (staged.slot(), at)) {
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

    /// Takes the proof that the cut may publish. The proof requires the tenure's suffix, so the tenure sends no fill behind it.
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
        if let Some(mut staged) = staged {
            let mut units = staged.take_units();
            units.append(&mut self.kept);
            self.kept = units;
            staged.abandon(&mut self.possible);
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
