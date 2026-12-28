//! The shards that a zone leaves with no standby, by the partitions and the colors its hosts are spread over.

use std::collections::BTreeMap;

use crate::failover::arbiter::Partition;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::VolumeEntry;
use crate::failover::retire::Target;
use crate::failover::zone_loop::directory::Color;
use crate::storage::store::Key;

use super::actuate::{Cell, owner, shard};
use super::config::config_of;
use super::takeover_fence::{FRESH_US, marked, nominating};

/// A zone of `hosts` at the default role limits, in partitions and colors that each hold an even share of them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Spread {
    pub(crate) hosts: u64,
    pub(crate) partitions: u64,
    pub(crate) colors: u64,
}

impl Spread {
    /// The shards of `shards`, owned evenly, with no live owner or no enrolled live standby once the loop places no
    /// more; `lost` hosts go down behind the first placement, and each standby of theirs nominates and takes over.
    pub(crate) fn unprotected(self, shards: u32, lost: &[u64]) -> usize {
        let mut config = config_of(shards as usize);
        (config.enroll_inflight_max, config.calls_per_tick) = (64, 65);
        (config.attach_starts_per_window, config.writes_per_tick) = (4096, 1024);
        let mut cell = Cell::with(self.hosts, shards, true, config.validate().unwrap());
        let mut listing = cell.fixture.listing.clone().unwrap();
        for entry in &mut listing.hosts {
            let at = entry.host.get() - 1;
            let (row, column) = (at / self.partitions, at % self.partitions);
            entry.placement.partition = Partition(column as u32);
            entry.placement.color = Color(((row + column) % self.colors) as u16);
        }
        cell.fixture.listing = Some(listing);
        settle(&mut cell);
        if !lost.is_empty() {
            lost.iter().for_each(|&host| cell.lose(host));
            for _ in 0..FENCED_TICKS {
                let survey = nominated(&mut cell);
                cell.actuate(&survey);
                cell.after_actuate();
                take_over_marked(&cell);
            }
            settle(&mut cell);
        }
        left(&cell)
    }
}

/// The ticks from a loss past the mark on each lost owner's entry: two settle times and the ticks around them.
const FENCED_TICKS: usize = 70;

fn records(cell: &Cell) -> impl Iterator<Item = (u32, ShardRecord)> + '_ {
    (1..=cell.fixture.shards).map(|number| (number, cell.shard(number)))
}

fn left(cell: &Cell) -> usize {
    let live = |host: Host| !cell.silent.contains(&host.get());
    let stands = |(number, record): &(u32, ShardRecord)| {
        let standby = record.standby.filter(|&named| live(named));
        live(record.owner) && standby.is_some_and(|at| cell.volume(*number).enrolled(at).is_some())
    };
    records(cell).filter(|row| !stands(row)).count()
}

/// Ticks until every shard stands or 20 ticks change no count.
fn settle(cell: &mut Cell) {
    let (mut least, mut still) = (left(cell), 0);
    while least > 0 && still < 20 {
        cell.tick();
        let now = left(cell);
        still = if now < least { 0 } else { still + 1 };
        least = least.min(now);
    }
}

fn nominated(cell: &mut Cell) -> crate::failover::zone_loop::plan::Survey {
    let mut entries: BTreeMap<u64, Vec<VolumeEntry>> = BTreeMap::new();
    for (_, record) in records(cell).filter(|(_, r)| cell.silent.contains(&r.owner.get())) {
        let standby = record.standby.expect("the first placement names one");
        let entry = nominating(&record, FRESH_US);
        entries.entry(standby.get()).or_default().push(entry);
    }
    cell.survey_of(|number| entries.get(&number).cloned().unwrap_or_default())
}

fn take_over_marked(cell: &Cell) {
    for (number, record) in records(cell) {
        let lost = cell.silent.contains(&record.owner.get());
        if lost && marked(&cell.volume(number), record.owner) {
            let mut client = owner(cell.store());
            let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
            let read = read.unwrap();
            let (target, successor) = (Target::of(&record), record.standby.unwrap());
            client.take_over(&read, target, successor).unwrap();
        }
    }
}
