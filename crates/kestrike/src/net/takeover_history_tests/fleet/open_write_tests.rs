//! Planned handoffs whose outgoing owner has a device write open when the transfer request arrives.
//!
//! The device ends the held write ahead of the withdrawal, or its bytes land behind the target's fence.

use super::hosts::HANDED;
use super::*;
use crate::net::DrainStage;
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::SimControl;
use crate::storage::record::Crc32c;
use crate::storage::{CacheVersion, CommandToken, IO_UNIT, WorkBudget};

/// `HELD_ROUNDS` exceeds the rounds from the mutation stop to the withdrawal on a quiet device.
const HELD_ROUNDS: u64 = 24;
const HANDOFF_ROUNDS: u64 = 4_000;
const PASS_END_ROUNDS: u64 = 8;
const ABANDONED: u8 = 60;
const FILLS_FROM: u8 = 70;
const ROW_UNIT: u32 = 1;

struct Open {
    device: SimControl,
    token: CommandToken,
    unit: u32,
    bytes: Vec<u8>,
}

impl Open {
    fn hold(serving: &Serving<'_>, units: std::ops::Range<u32>) -> Self {
        let held = serving.hold_write(units);
        let (token, unit) = held.expect("premise: the write waits at the device");
        let bytes = serving.control.submitted(token);
        let bytes = bytes.expect("premise: the write carries its bytes");
        assert_eq!(bytes.len(), IO_UNIT, "premise: a write of one unit");
        Self {
            device: serving.control.clone(),
            token,
            unit,
            bytes,
        }
    }

    fn stands(&self) -> bool {
        let held = self.device.held();
        held.iter()
            .any(|held| held.token == self.token && !held.posted)
    }

    fn plant_a_late_landing(&self, world: &World) {
        assert!(
            world.unit(self.unit) != self.bytes,
            "premise: the unit holds another write, over which the case plants a landing that no device run has shown"
        );
        world.land(self.unit, &self.bytes);
    }
}

/// `handed_off` returns whether the outgoing tenure withdrew with `write` open.
fn handed_off(fleet: &mut Fleet<'_>, live: &mut Live<'_>, write: &Open) -> bool {
    let (mut late, mut sealed) = (None, 0);
    for _ in 0..HANDOFF_ROUNDS {
        let Some(serving) = live[HANDED].as_ref() else {
            break;
        };
        if serving.owner.authority_report().state == State::Withdrawn && late.is_none() {
            late = Some(write.stands());
        }
        if serving.owner.draining() == Some(DrainStage::Mutations) {
            sealed += 1;
            if sealed == HELD_ROUNDS {
                write.device.release(write.token);
            }
        }
        fleet.turn(live);
    }
    assert!(live[HANDED].is_none(), "premise: H0's tenure ended");
    late.expect("premise: H0 withdrew for the transfer")
}

fn play(run: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>)) {
    let config = Config::planned_handoff(1);
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let _guards = guards(&config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        run(fleet, live, slots);
        Ok(())
    });
    played.expect("a run inside the limits");
}

fn abandoned_fill(serving: &mut Serving<'_>) -> Open {
    let sizes = (super::super::METADATA as usize, super::super::BODY as usize);
    let key = object_key(ABANDONED);
    let version = CacheVersion(0);
    let reserved =
        crate::storage::owner_fixture::reserve_at(serving.storage, &key, version, sizes.0, sizes.1);
    let mut fill = reserved.expect("premise: the owner reserves the fill");
    let bytes = content(ABANDONED, first(ABANDONED));
    let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
    let taken = serving.owner.receive_fill(&mut fill, &bytes, &mut budget);
    assert_eq!(
        taken.ok(),
        Some(bytes.len()),
        "premise: the owner takes the fill"
    );
    let payload = crate::storage::warm_sim::prefix() as u32..u32::MAX;
    Open::hold(serving, payload)
}

#[test]
fn a_transfer_asked_for_with_a_payload_write_open_costs_its_target_no_entry() {
    play(|fleet, live, slots| {
        let write = abandoned_fill(live[HANDED].as_mut().expect("H0's tenure"));
        let late = handed_off(fleet, live, &write);
        fleet.run_hosts(live, slots).expect("the target's restart");
        let world = &mut fleet.cells[HANDED].world;
        let serving = live[HANDED].as_mut().expect("H5's tenure");
        let taken = |serving: &Serving<'_>| {
            let resident = serving.resident();
            resident
                .iter()
                .any(|&(_, unit)| unit == u64::from(write.unit))
        };
        let mut fills = Vec::new();
        for n in FILLS_FROM..FILLS_FROM + 32 {
            if taken(serving) {
                break;
            }
            let filled = filled(world, serving, n, &mut actors::duties_alone);
            assert!(filled, "premise: the target publishes fill {n}");
            fills.push(n);
        }
        assert!(
            taken(serving),
            "premise: a fill of the target takes the place"
        );
        if late {
            write.plant_a_late_landing(world);
        }
        let mut served = serving.read_all(world);
        served.retain(|n| fills.contains(n));
        assert_eq!(served, fills, "the target serves each entry it filled");
    });
}

fn own_checkpoint(fleet: &mut Fleet<'_>, live: &mut Live<'_>) -> records::NamedCheckpoint {
    let serving = live[HANDED].as_mut().expect("the tenure");
    let tenure = serving.tenure;
    let session = crate::net::ownership::session_of(tenure.g as u32, tenure.a as u32);
    let duties = serving.duties.as_mut().expect("the tenure's duties");
    duties.owe_publication();
    for _ in 0..4 * OPEN_ROUNDS {
        let named = fleet.record_now(HANDED).checkpoint;
        if let Some(named) = named.filter(|named| named.session == session) {
            for _ in 0..PASS_END_ROUNDS {
                let serving = live[HANDED].as_ref().expect("the tenure");
                let duties = serving.duties.as_ref().expect("the tenure's duties");
                if !duties.passing() {
                    return named;
                }
                fleet.turn(live);
            }
            panic!("premise: the pass ends behind its Publish");
        }
        fleet.turn(live);
    }
    panic!("premise: the tenure publishes a checkpoint of its own");
}

fn left_unit(named: records::NamedCheckpoint, serving: &mut Serving<'_>) -> Open {
    let storage = serving.storage;
    let tenure = (serving.shard, named.session);
    let mut possible = PossiblyNamed::new(tenure, layout(), Some(named));
    let counter = storage.start_capture(layout().entries as usize, true, 1024);
    let counter = counter.expect("premise: the owner starts a pass");
    let mut entries = Vec::new();
    while storage
        .capture_visit(counter, 64, |entry| entries.push(entry.clone()))
        .expect("premise: a capture batch")
        > 0
    {}
    entries.extend((storage.capture_saved(counter)).expect("premise: the side list"));
    let checkpoint = Checkpoint {
        shard: serving.shard,
        session: named.session,
        capture: counter,
    };
    let seal = (Crc32c::detect(), BlockWrite::Atomic);
    let budget = EngineBudget::unlimited();
    let staged = StagedCheckpoint::new(seal, &mut possible, (checkpoint, &entries), &budget);
    let mut staged = staged.expect("premise: the pass stages its checkpoint in a free slot");
    let owner = &mut serving.owner;
    let written = storage.submit_capture_unit(counter, || {
        owner.stage_unit_write(&possible, &mut staged, ROW_UNIT)
    });
    assert_eq!(written, Ok(Ok(())), "premise: the unit's write is staged");
    assert_eq!(actors::duties(serving), None);
    let unit = layout().prefix_unit(staged.slot(), ROW_UNIT);
    let unit = unit.expect("premise: the unit lies in the slot") as u32;
    Open::hold(serving, unit..unit + 1)
}

#[test]
fn a_transfer_asked_for_with_a_checkpoint_unit_write_open_costs_its_target_no_row() {
    play(|fleet, live, slots| {
        let named = own_checkpoint(fleet, live);
        let write = left_unit(named, live[HANDED].as_mut().expect("H0's tenure"));
        let late = handed_off(fleet, live, &write);
        fleet.run_hosts(live, slots).expect("the target's restart");
        let named = own_checkpoint(fleet, live);
        assert_eq!(
            layout().prefix_unit(named.slot, ROW_UNIT),
            Some(u64::from(write.unit)),
            "premise: the target's checkpoint takes the slot"
        );
        let world = &mut fleet.cells[HANDED].world;
        let serving = live[HANDED].as_mut().expect("H5's tenure");
        let held = serving.read_all(world);
        assert!(!held.is_empty(), "premise: the checkpoint holds rows");
        if late {
            write.plant_a_late_landing(world);
        }
        let ended = live[HANDED].take().expect("H5's tenure");
        fleet.cells[HANDED].close(&ended, true);
        drop(ended);
        fleet.restarts.push_back(HANDED);
        fleet
            .run_hosts(live, slots)
            .expect("the target's next restart");
        let world = &mut fleet.cells[HANDED].world;
        let restarted = live[HANDED].as_mut().expect("H5's next tenure");
        assert_eq!(
            restarted.read_all(world),
            held,
            "the restart serves each row of the target's checkpoint"
        );
    });
}
