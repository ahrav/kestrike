use crate::failover::loss::{Health, Phase};
use crate::failover::records::{VolumeId, VolumeState};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::{ZonePart, health_at};
use crate::failover::sim::layout;
use crate::failover::zone_loop::evidence::VolumeCondition;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::Key;

use super::actuate::{Cell, plant_record, shard};
use super::observe::{error, in_use, owner, unvalued, volume};
use super::replace::{lost_zone, named, receipt};
use super::slot_host::part_tick;

const SURVEYS: usize = 6;

type Row = (ShardState, Option<Blocker>);

const HELD: Row = (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
const DECIDED: Row = (ShardState::Replacing { phase: Phase::Open }, None);

fn created(cell: &Cell) -> Option<VolumeId> {
    let made = receipt(cell, 1).and_then(|held| held.phase.volume())?;
    let recorded = cell
        .store()
        .0
        .borrow()
        .current(&Key::Volume(made))
        .is_some();
    recorded.then_some(made)
}

fn in_flight(spare: bool) -> (Cell, VolumeId) {
    let (mut cell, _) = lost_zone();
    let made = match spare {
        true => named(&mut cell),
        false => {
            cell.run_until(20, |cell| created(cell).is_some());
            created(&cell).unwrap()
        }
    };
    let slot = cell.shard(1).spare.map(|(volume, _)| volume);
    assert_eq!(slot, spare.then_some(made));
    (cell, made)
}

fn second_loss(cell: &mut Cell, made: VolumeId, listed: Option<VolumeCondition>) {
    cell.fixture.world.volume(volume(1), in_use());
    match listed {
        Some(condition) => cell.fixture.world.volume(made, condition),
        None => (cell.fixture.world.volumes).retain(|row| row.volume != made),
    }
    cell.fixture.world.volume(volume(2), error());
}

fn surveys(cell: &mut Cell, ticks: usize) -> Vec<(Row, ZonePart)> {
    let mut read = Vec::new();
    for _ in 0..ticks {
        let tick = part_tick(cell);
        let mut rows = tick.survey.status().shards.iter();
        let row = rows.find(|row| row.shard == shard(2)).unwrap();
        read.push(((row.state, row.blocker), tick.part));
        cell.after_actuate();
    }
    read
}

fn counts(part: &ZonePart) -> [u32; 4] {
    let at = |health| part.volumes[health_at(health)];
    [
        at(Some(Health::Available)),
        at(Some(Health::Impaired)),
        at(Some(Health::Lost)),
        at(None),
    ]
}

fn reads(cell: &mut Cell, row: Row, unknown: u32) {
    let read = surveys(cell, SURVEYS);
    for (at, (seen, part)) in read.iter().enumerate().skip(1) {
        assert_eq!(
            (*seen, counts(part)),
            (row, [1, 0, 1, unknown]),
            "survey {at}"
        );
    }
}

#[test]
fn a_created_volume_that_the_listing_omits_counts_unknown_while_another_shard_s_loss_waits_on_it() {
    let (mut cell, made) = in_flight(false);
    second_loss(&mut cell, made, None);
    reads(&mut cell, HELD, 1);
}

#[test]
fn a_named_spare_with_no_status_value_counts_unknown_while_another_shard_s_loss_waits_on_it() {
    let (mut cell, made) = in_flight(true);
    second_loss(&mut cell, made, Some(unvalued()));
    reads(&mut cell, HELD, 1);
}

#[test]
fn an_in_flight_volume_that_lists_sound_adds_zero_to_the_unknown_count_and_holds_no_loss() {
    for spare in [false, true] {
        let (mut cell, made) = in_flight(spare);
        second_loss(&mut cell, made, Some(in_use()));
        reads(&mut cell, DECIDED, 0);
    }
}

#[test]
fn a_created_volume_whose_record_reads_retired_adds_zero_to_the_unknown_count_and_holds_no_loss() {
    let (mut cell, made) = in_flight(false);
    plant_record(&cell, made, |held| held.state = VolumeState::Retired);
    second_loss(&mut cell, made, None);
    reads(&mut cell, DECIDED, 0);
}

#[test]
fn an_unnamed_cache_volume_with_no_status_value_counts_unknown_while_a_loss_waits_on_it() {
    let mut cell = Cell::new(4, 2);
    cell.run_until(80, Cell::designated);
    let stranded = VolumeId::new("vol-0e").unwrap();
    let record = crate::failover::reconcile_tests::unnamed(stranded, layout());
    (owner(cell.store()).create(Key::Volume(stranded), record)).unwrap();
    cell.fixture.world.volume(stranded, unvalued());
    cell.fixture.world.volume(volume(2), error());
    reads(&mut cell, HELD, 1);
}

#[test]
fn the_ticket_for_a_volume_with_no_health_fires_at_the_36th_status_that_counts_a_created_volume() {
    let (mut cell, made) = in_flight(false);
    second_loss(&mut cell, made, Some(unvalued()));
    let parts: Vec<ZonePart> = (surveys(&mut cell, 36).into_iter())
        .map(|(_, part)| part)
        .collect();
    assert!(parts.iter().all(|part| counts(part)[3] == 1));
    assert_eq!(fired_on_parts("volume-unjudged", &parts[..35]), 0);
    assert_eq!(fired_on_parts("volume-unjudged", &parts), 1);
}
