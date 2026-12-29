use std::collections::BTreeMap;

use crate::failover::arbiter::Partition;
use crate::failover::records::{Host, ShardRecord, VolumeRecord};
use crate::failover::report::VolumeEntry;
use crate::failover::retire::Target;
use crate::failover::rollout::{Reason, State};
use crate::failover::zone_loop::actuate::Discard;
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::directory::Color;
use crate::storage::store::Key;

use super::actuate::{Cell, owner as owner_client, shard};
use super::config::config_of;
use super::observe::S;
use super::takeover_fence::{FRESH_US, marked, nominating};
use super::world::Event;

const TICK: u64 = 10 * S;
const PARTITIONS: u64 = 4;
const SHARDS_A_HOST: u64 = 4;
pub(super) const TICKS: usize = 360;

#[derive(Default)]
pub(super) struct Told {
    pub(super) lost_owners: usize,
    pub(super) taken_over: BTreeMap<u32, usize>,
    pub(super) discards: usize,
    pub(super) surveys: Vec<Vec<Event>>,
    pub(super) gates: Vec<Option<(State, Option<Reason>)>>,
    pub(super) lengths: Vec<u64>,
}

fn configured(hosts: u64) -> ZoneConfig {
    config_of((hosts * SHARDS_A_HOST) as usize)
}

fn lay_out(cell: &mut Cell) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    for entry in &mut listing.hosts {
        let number = entry.host.get();
        entry.placement.partition = Partition(((number - 1) % PARTITIONS) as u32);
        let row = (number - 1) / PARTITIONS;
        entry.placement.color = Color(((row + (number - 1) % PARTITIONS) % 2) as u16);
    }
    cell.fixture.listing = Some(listing);
}

fn stands(cell: &Cell, number: u32) -> bool {
    let record: ShardRecord = cell.shard(number);
    let live = |host: Host| !cell.silent.contains(&host.get());
    let enrolled = |standby: Host| cell.volume(number).enrolled(standby).is_some();
    live(record.owner)
        && record
            .standby
            .is_some_and(|named| live(named) && enrolled(named))
}

fn shards(cell: &Cell) -> std::ops::RangeInclusive<u32> {
    1..=cell.fixture.shards
}

fn unstood(cell: &Cell) -> usize {
    shards(cell).filter(|&number| !stands(cell, number)).count()
}

pub(super) fn standing(hosts: u64) -> Cell {
    let mut fast = configured(hosts);
    (fast.enroll_inflight_max, fast.calls_per_tick) = (64, 65);
    (fast.attach_starts_per_window, fast.writes_per_tick) = (4096, 1024);
    let shards_all = (hosts * SHARDS_A_HOST) as u32;
    let mut cell = Cell::with(hosts, shards_all, true, fast.validate().unwrap());
    lay_out(&mut cell);
    for _ in 0..400 {
        if unstood(&cell) == 0 {
            break;
        }
        cell.tick();
    }
    assert_eq!(unstood(&cell), 0, "the standing zone of {hosts} hosts");
    cell.bounds = configured(hosts).validate().unwrap();
    cell.restart();
    for _ in 0..100 {
        cell.tick();
    }
    assert_eq!(unstood(&cell), 0, "behind the warm-up, {hosts} hosts");
    cell
}

fn requests(cell: &Cell, from: usize) -> u64 {
    let log = cell.fixture.world.log.borrow();
    let sent = |event: &&Event| matches!(event, Event::Read(_) | Event::Write(_));
    log[from..].iter().filter(sent).count() as u64
}

fn hand_over(cell: &Cell, number: u32) {
    let mut client = owner_client(cell.store());
    let read = client
        .read::<ShardRecord>(Key::Shard(shard(number)))
        .unwrap();
    let successor = read.value().standby.unwrap();
    client
        .take_over(&read, Target::of(read.value()), successor)
        .unwrap();
}

fn lose_host_1(hosts: u64, cost_us: u64) -> Told {
    lose_host_1_of(standing(hosts), cost_us)
}

pub(super) fn lose_host_1_of(mut cell: Cell, cost_us: u64) -> Told {
    cell.lose(1);
    let records: Vec<ShardRecord> = shards(&cell).map(|number| cell.shard(number)).collect();
    let lost = |host: &Host| host.get() == 1;
    let lost_owners = records.iter().filter(|held| lost(&held.owner)).count();
    let mut told = Told {
        lost_owners,
        ..Told::default()
    };
    cell.fixture.world.cost_us.set(cost_us);
    for tick in 1..=TICKS {
        tick_once(&mut cell, &mut told, tick, cost_us);
        if unstood(&cell) == 0 {
            break;
        }
    }
    cell.fixture.world.cost_us.set(0);
    cell.clean();
    told
}

pub(super) fn tick_once(cell: &mut Cell, told: &mut Told, tick: usize, cost_us: u64) {
    let started = cell.now_us;
    let mut entries: BTreeMap<u64, Vec<VolumeEntry>> = BTreeMap::new();
    let mut waiting = Vec::new();
    for number in shards(cell) {
        let record = cell.shard(number);
        if record.owner.get() == 1 {
            waiting.push((number, record.owner));
            if let Some(standby) = record.standby.filter(|named| named.get() != 1) {
                let entry = nominating(&record, FRESH_US);
                entries.entry(standby.get()).or_default().push(entry);
            }
        }
    }
    let clock = cell.fixture.world.clock.clone();
    clock.set(Some(0));
    for number in 1..=cell.fixture.hosts {
        if !cell.silent.contains(&number) {
            let sealed = entries.get(&number).cloned().unwrap_or_default();
            cell.fixture.publish(number, &sealed);
        }
    }
    let directory = Ok(cell.fixture.directory());
    crate::failover::zone_loop::plan::FRESH_FIRST.set(cell.withholds);
    let ahead = cell.fixture.world.log.borrow().len();
    let ticked = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
    let survey = ticked.survey;
    cell.lag_us = clock.get().unwrap();
    clock.set(Some(0));
    let from = cell.fixture.world.log.borrow().len();
    (told.surveys).push(cell.fixture.world.log.borrow()[ahead..from].to_vec());
    match cell.try_actuate(&survey) {
        Ok(_) => {}
        Err(Discard::Overrun) => told.discards += 1,
        Err(discard) => panic!("{discard:?}"),
    }
    let gate = cell.zone.deployed();
    (told.gates).push(gate.map(|outcome| (outcome.state, outcome.reason)));
    let took = cell.lag_us + requests(cell, from) * cost_us;
    told.lengths.push(took);
    let latest = cell.zone.latest.clone().expect("a survey");
    cell.zone.ended(&latest, started + took);
    clock.set(Some(0));
    cell.after_actuate();
    if took > TICK {
        cell.now_us = started + took;
    }
    for (number, owner) in waiting {
        let held: VolumeRecord = cell.volume(number);
        if marked(&held, owner) {
            hand_over(cell, number);
            told.taken_over.insert(number, tick);
        }
    }
}

fn taken_over_at_20_ms(hosts: u64) {
    let told = lose_host_1(hosts, 20_000);
    assert_eq!(
        told.taken_over.len(),
        told.lost_owners,
        "{} shards: the ticks of each takeover {:?}, {} discarded steps",
        hosts * SHARDS_A_HOST,
        told.taken_over,
        told.discards
    );
}

#[test]
fn a_lost_host_of_128_shards_at_20_ms_a_store_call_is_taken_over() {
    taken_over_at_20_ms(32);
}

#[test]
fn a_lost_host_of_192_shards_at_20_ms_a_store_call_is_taken_over() {
    taken_over_at_20_ms(48);
}
