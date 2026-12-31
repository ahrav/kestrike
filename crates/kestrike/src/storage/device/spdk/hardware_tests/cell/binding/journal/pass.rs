//! Capture passes for the measured owner's journal.
//!
//! [`Pass::step`] walks the policy's `walk_slots` slots, dispatches an encode, adopts its result, issues or completes one unit command, proves and publishes the checkpoint, or calls `finish_capture`. [`driven`] repeats these steps until the pass reaches [`Pass::Done`].
//!
//! - RESERVED-IN-THE-TENURE-SET: the journal's set reserves a free slot for the pass, so unit writes preserve every checkpoint the store's record may name.
//! - UNWRITTEN-FREES-ITS-SLOT: a pass that ends before its first unit write releases its reservation. A pass that ends unpublished after a staged unit write quarantines its slot.
//! - Every started pass calls `finish_capture` before entering [`Pass::Done`].

use std::time::Instant;

use super::super::super::journal::{Admit, Clock, Ended};
use super::super::super::owner::{CellRig, Cut, EVENTS, idle};
use super::Store;
use crate::storage::checkpoint::{self, Checkpoint, StagedCheckpoint, Units, publish};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{
    CaptureError, CapturePolicy, Disk, Encode, EngineBudget, Storage, UnitDone, UnitRefused,
};

/// `Write(at)` writes a run from unit `at`, and `Read(at, end)` reads back the run `at..end`. `Written` and `Reading` await the staged command's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Write(u32),
    Written(u32),
    Read(u32, u32),
    Reading(u32, u32),
}

/// The write of the run behind [`Unit`]'s run, staged while that run's read-back is out. `Out(at)` awaits its result, and `Landed(at, end)` holds `at..end` for its read-back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Behind {
    None,
    Out(u32),
    Landed(u32, u32),
}

#[derive(Debug)]
pub(crate) enum Pass {
    Walking {
        counter: u32,
        cut: checkpoint::Cut,
        visited: usize,
    },
    Encoding {
        counter: u32,
        members: usize,
    },
    Writing {
        counter: u32,
        members: usize,
        staged: StagedCheckpoint,
        unit: Unit,
        behind: Behind,
    },
    Proving {
        counter: u32,
        members: usize,
        staged: StagedCheckpoint,
    },
    Ending {
        counter: u32,
        ended: Ended,
    },
    Done(Ended),
}

fn unbounded() -> EngineBudget {
    EngineBudget::new(usize::MAX)
}

fn unwritten(counter: u32, step: impl Into<String>) -> Pass {
    Pass::Ending {
        counter,
        ended: Ended::Unwritten(step.into()),
    }
}

fn keep(store: &mut Store, mut units: Units) {
    units.append(&mut store.kept);
    store.kept = units;
}

fn abandoned(
    counter: u32,
    mut staged: StagedCheckpoint,
    store: &mut Store,
    (exposed, step): (bool, String),
) -> Pass {
    keep(store, staged.take_units());
    staged.abandon(&mut store.possible);
    let ended = match exposed {
        true => Ended::Quarantined(step),
        false => Ended::Unwritten(step),
    };
    Pass::Ending { counter, ended }
}

impl Pass {
    pub(crate) fn start(
        storage: &Storage<TestPlatform>,
        store: &mut Store,
        policy: &mut CapturePolicy,
        (now, planned): (u64, bool),
    ) -> Result<Option<Self>, CaptureError> {
        let free = store.possible.free_slot().is_some();
        let started = storage.try_start_capture(policy, now, planned, planned, free)?;
        Ok(started.map(|started| Self::Walking {
            counter: started.counter,
            cut: std::mem::take(&mut store.spare),
            visited: 0,
        }))
    }

    pub(crate) fn step<D: Disk>(
        self,
        volume: &mut RigVolume<'_, '_, D>,
        store: &mut Store,
        policy: &mut CapturePolicy,
        now: u64,
    ) -> Self {
        match self {
            Self::Walking {
                counter,
                cut,
                visited,
            } => {
                let slots = policy.walk_slots() as usize;
                walked(volume, store, (counter, slots), (cut, visited))
            }
            Self::Encoding { counter, members } => encoded(volume, store, (counter, members)),
            Self::Writing {
                counter,
                members,
                staged,
                unit,
                behind,
            } => written(
                volume,
                store,
                policy,
                ((counter, members), staged, (unit, behind)),
                now,
            ),
            Self::Proving {
                counter,
                members,
                staged,
            } => proved(volume, store, (counter, members), staged),
            Self::Ending { counter, ended } => {
                match volume.storage().finish_capture(policy, counter) {
                    Err(CaptureError::Unavailable) => Self::Ending { counter, ended },
                    Ok(()) => Self::Done(ended),
                    Err(_) => {
                        policy.finished();
                        Self::Done(ended)
                    }
                }
            }
            Self::Done(ended) => Self::Done(ended),
        }
    }
}

fn walked<D: Disk>(
    volume: &mut RigVolume<'_, '_, D>,
    store: &mut Store,
    (counter, most): (u32, usize),
    (mut cut, visited): (checkpoint::Cut, usize),
) -> Pass {
    let storage = volume.storage();
    let budget = unbounded();
    let mut copied = true;
    let walked = storage.capture_walk(counter, most, |entry, captured| {
        copied = copied && cut.push_captured(entry, captured, &budget).is_ok();
    });
    let walked = walked.map_err(|unvisited| unvisited.error);
    let walking = |cut, slots: usize| Pass::Walking {
        counter,
        cut,
        visited: visited.saturating_add(slots),
    };
    match walked {
        _ if !copied => return unwritten(counter, "walk: the copy"),
        Ok(0) => {}
        Ok(slots) => return walking(cut, slots),
        Err(CaptureError::Unavailable) => return walking(cut, 0),
        Err(error) => return unwritten(counter, format!("walk {error:?}")),
    }
    match storage.capture_saved(counter) {
        Ok(saved) => cut.save(saved),
        Err(CaptureError::Unavailable) => return walking(cut, 0),
        Err(error) => return unwritten(counter, format!("walk {error:?}")),
    }
    if let Some(pair) = storage.capture_key_pair() {
        cut.key(pair);
    }
    let checkpoint = Checkpoint {
        shard: volume.tenure().shard(),
        session: volume.session(),
        capture: counter,
    };
    let reservation = match store.possible.reserve_stage(checkpoint, &cut) {
        Ok(reservation) => reservation,
        Err(refusal) => return unwritten(counter, format!("stage {refusal:?}")),
    };
    let members = cut.len();
    let encode = Encode {
        reservation,
        input: cut.bytes(),
        cut,
        budget,
        kept: std::mem::take(&mut store.kept),
    };
    match volume.encode(encode) {
        Ok(()) => Pass::Encoding { counter, members },
        Err(encode) => {
            let Encode {
                reservation, kept, ..
            } = *encode;
            store.kept = kept;
            store.possible.release(reservation);
            unwritten(counter, "encode: the volume takes no job")
        }
    }
}

fn encoded<D: Disk>(
    volume: &mut RigVolume<'_, '_, D>,
    store: &mut Store,
    (counter, members): (u32, usize),
) -> Pass {
    match volume.take_encoded() {
        None => Pass::Encoding { counter, members },
        Some(Err(_)) => unwritten(counter, "encode: the helper panicked"),
        Some(Ok(encoded)) => {
            (store.spare, store.kept) = (encoded.cut, encoded.kept);
            match encoded.staged {
                Ok(staged) => Pass::Writing {
                    counter,
                    members,
                    staged,
                    unit: Unit::Write(0),
                    behind: Behind::None,
                },
                Err((refusal, reservation)) => {
                    store.possible.release(reservation);
                    unwritten(counter, format!("stage {refusal:?}"))
                }
            }
        }
    }
}

fn proved<D: Disk>(
    volume: &mut RigVolume<'_, '_, D>,
    store: &mut Store,
    (counter, members): (u32, usize),
    mut staged: StagedCheckpoint,
) -> Pass {
    let storage = volume.storage();
    let tenure = (volume.tenure().shard(), volume.session());
    let proof = match storage.cut_intact(tenure, counter) {
        Ok(proof) => proof,
        Err(CaptureError::Unavailable) => {
            return Pass::Proving {
                counter,
                members,
                staged,
            };
        }
        Err(error) => {
            return abandoned(counter, staged, store, (true, format!("proof {error:?}")));
        }
    };
    let pass = (&proof, storage.capture_epoch());
    let held = (store.own, store.read.value().checkpoint);
    keep(store, staged.take_units());
    let published = {
        let Store {
            client,
            possible,
            read,
            ..
        } = &mut *store;
        publish(client, possible, read, held, pass, &mut staged).map(|committed| *read = committed)
    };
    match published {
        Ok(()) => {
            volume.replaced();
            while volume.returning() {
                volume.return_left();
            }
            Pass::Ending {
                counter,
                ended: Ended::Published { members },
            }
        }
        Err(refused) => abandoned(
            counter,
            staged,
            store,
            (true, format!("publish {refused:?}")),
        ),
    }
}

fn written<D: Disk>(
    volume: &mut RigVolume<'_, '_, D>,
    store: &mut Store,
    policy: &mut CapturePolicy,
    ((counter, members), mut staged, (unit, mut behind)): (
        (u32, usize),
        StagedCheckpoint,
        (Unit, Behind),
    ),
    now: u64,
) -> Pass {
    use UnitRefused::{Buffer, Busy, Unadmitted};
    let storage = volume.storage();
    let units = staged.units().len() as u32;
    let failed = |staged, store: &mut Store, at: u32, step: String| {
        abandoned(counter, staged, store, (at > 0, step))
    };
    if let Behind::Out(at) = behind {
        behind = match volume.take_unit_at(&mut staged, at) {
            None => behind,
            Some(UnitDone::Written { count, .. }) => {
                let bytes = u64::from(count) * crate::storage::IO_UNIT as u64;
                store.moved.0 = store.moved.0.saturating_add(bytes);
                Behind::Landed(at, at.saturating_add(count))
            }
            Some(done) => {
                let step = format!("unit {at}: behind {done:?}");
                return abandoned(counter, staged, store, (true, step));
            }
        };
    }
    let run = policy.run_units().min(volume.pass_run());
    let next = match unit {
        Unit::Write(at) if at >= units => {
            return Pass::Proving {
                counter,
                members,
                staged,
            };
        }
        Unit::Write(at) => {
            let count = run.min(units.saturating_sub(at));
            if !(policy.unit_due(now, 0) && volume.unit_share_holds(count)) {
                unit
            } else {
                let set = &store.possible;
                let staging = storage.submit_capture_unit(counter, || {
                    super::super::stage_run(volume, set, &mut staged, (at, count))
                });
                match staging {
                    Ok(Ok(())) => {
                        let _ = policy.submitted_run(now, count);
                        Unit::Written(at)
                    }
                    Ok(Err(Busy | Buffer | Unadmitted)) | Err(CaptureError::Unavailable) => unit,
                    Ok(Err(refused)) => {
                        return failed(staged, store, at, format!("unit {at}: write {refused:?}"));
                    }
                    Err(error) => {
                        return failed(staged, store, at, format!("unit {at}: write {error:?}"));
                    }
                }
            }
        }
        Unit::Written(at) => match volume.take_unit_at(&mut staged, at) {
            None => unit,
            Some(UnitDone::Written { count, .. }) => {
                let bytes = u64::from(count) * crate::storage::IO_UNIT as u64;
                store.moved.0 = store.moved.0.saturating_add(bytes);
                Unit::Read(at, at.saturating_add(count))
            }
            Some(done) => {
                return abandoned(
                    counter,
                    staged,
                    store,
                    (true, format!("unit {at}: {done:?}")),
                );
            }
        },
        Unit::Read(at, end) => {
            let (run, count) = ((staged.slot(), at), end.saturating_sub(at));
            if !volume.unit_share_holds(count) {
                unit
            } else {
                match volume.stage_unit_read_run(&store.possible, run, count) {
                    Ok(()) => Unit::Reading(at, end),
                    Err(Busy | Buffer | Unadmitted) => unit,
                    Err(refused) => {
                        let step = format!("unit {at}: read {refused:?}");
                        return abandoned(counter, staged, store, (true, step));
                    }
                }
            }
        }
        Unit::Reading(at, end) => match volume.take_unit_at(&mut staged, at) {
            None => unit,
            Some(UnitDone::Read { .. }) => {
                let bytes = u64::from(end.saturating_sub(at)) * crate::storage::IO_UNIT as u64;
                store.moved.1 = store.moved.1.saturating_add(bytes);
                match (at..end).find(|&unit| !staged.unit_verified(unit)) {
                    Some(unequal) => {
                        let step = format!("unit {unequal}: read back other bytes");
                        return abandoned(counter, staged, store, (true, step));
                    }
                    None if end >= units => {
                        return Pass::Proving {
                            counter,
                            members,
                            staged,
                        };
                    }
                    None => match std::mem::replace(&mut behind, Behind::None) {
                        Behind::None => Unit::Write(end),
                        Behind::Out(at) => Unit::Written(at),
                        Behind::Landed(at, end) => Unit::Read(at, end),
                    },
                }
            }
            Some(done) => {
                return abandoned(
                    counter,
                    staged,
                    store,
                    (true, format!("unit {at}: {done:?}")),
                );
            }
        },
    };
    if let (Unit::Reading(_, end), Behind::None) = (next, behind)
        && end < units
        && policy.pairs()
        && policy.unit_due(now, 0)
    {
        let count = run.min(units - end);
        if volume.unit_share_holds(count) {
            let set = &store.possible;
            let staging = storage.submit_capture_unit(counter, || {
                super::super::stage_run(volume, set, &mut staged, (end, count))
            });
            match staging {
                Ok(Ok(())) => {
                    let _ = policy.submitted_run(now, count);
                    behind = Behind::Out(end);
                }
                Ok(Err(Busy | Buffer | Unadmitted)) | Err(CaptureError::Unavailable) => {}
                Ok(Err(refused)) => {
                    let step = format!("unit {end}: behind {refused:?}");
                    return abandoned(counter, staged, store, (true, step));
                }
                Err(error) => {
                    let step = format!("unit {end}: behind {error:?}");
                    return abandoned(counter, staged, store, (true, step));
                }
            }
        }
    }
    Pass::Writing {
        counter,
        members,
        staged,
        unit: next,
        behind,
    }
}

impl Pass {
    pub(super) fn place(&self) -> (u8, usize) {
        match self {
            Self::Walking { visited, .. } => (0, *visited),
            Self::Encoding { .. } => (1, 0),
            Self::Writing { unit, .. } => match *unit {
                Unit::Write(at) => (2, 4 * at as usize),
                Unit::Written(at) => (2, 4 * at as usize + 1),
                Unit::Read(at, _) => (2, 4 * at as usize + 2),
                Unit::Reading(at, _) => (2, 4 * at as usize + 3),
            },
            Self::Proving { .. } => (3, 0),
            Self::Ending { .. } => (4, 0),
            Self::Done(_) => (5, 0),
        }
    }
}

pub(crate) fn driven<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    (store, policy): (&mut Store, &mut CapturePolicy),
    mut pass: Pass,
    (now, admit): (Clock<'_>, Admit<'_>),
) -> Result<Ended, Cut> {
    let mut out = Vec::with_capacity(EVENTS);
    let (mut since, mut polls, mut place) = (Instant::now(), 0, pass.place());
    loop {
        if let Some(failure) = rig.read_failure() {
            return Err(Cut::new(format!("read-step {failure}")));
        }
        let at = now().ok_or_else(|| Cut::new("clock"))?;
        pass = pass.step(volume, store, policy, at);
        if let Pass::Done(ended) = pass {
            return Ok(ended);
        }
        let reached = pass.place();
        if reached != place {
            (since, polls, place) = (Instant::now(), 0, reached);
            admit()?;
        } else if !R::PATIENCE.allows(polls, since.elapsed()) {
            return Err(Cut::new(format!("pass: unfinished at {place:?}")));
        }
        idle(rig, volume, &mut out);
        polls += 1;
    }
}
