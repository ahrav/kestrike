//! What a zone holds after years that it did not hold on its first day: hosts that the directory lists retired and
//! displaced volumes that the zone still lists. The cases bring the loop to the limit beside each and one step past it.

use crate::failover::records::{
    EventKind, MAX_EVENTS, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::retire::Target;
use crate::failover::sim::{host, layout};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Key;

use super::actuate::{Cell, attach_pair, fence, owner, plant_shard, plant_stored, shard, stored};
use super::directory::entry;
use super::observe::{condition, error, id, reconciler};
use super::outside_replaced::{join, replace};
use super::outside_zone_size::{Aged, Shape, across, line, told, unplaced};
use super::replace::record_of;
use super::spread::{Spread, left, live, lose, records, settle, wait};
use super::world::UNITS;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};

/// The numbers that the retired hosts take.
const RETIRED: u64 = 10_001;

/// Lays down what `aged` states: the directory rows of hosts retired earlier, and the records and the listing rows of
/// volumes that flips displaced. The loop then runs 20 ticks that take no time.
pub(super) fn age(cell: &mut Cell, aged: &Aged) {
    if *aged == Aged::default() {
        return;
    }
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    for number in RETIRED..RETIRED + aged.hosts {
        let mut row = entry(number, (number % 4) as u32);
        row.state = DirectoryState::Retired;
        listing.hosts.push(row);
    }
    cell.fixture.listing = Some(listing);
    let mut writer = reconciler(cell.store());
    let shards = cell.fixture.shards as usize;
    let kept = match aged.erring {
        true => error(),
        false => condition(ListedVolumeState::Available, VolumeStatus::Ok),
    };
    for at in 0..aged.volumes {
        let displaced = VolumeId::new(&format!("vol-d{at:05x}")).unwrap();
        let named = id((at % shards) as u32 + 1);
        let made = writer.provision(named, displaced, layout(), Reach::Shared);
        made.unwrap();
        plant_stored(cell.store(), displaced, |held| {
            held.state = VolumeState::Retired;
        });
        cell.fixture.world.volume(displaced, kept);
        cell.fixture.world.shape(displaced, UNITS, Some(layout()));
    }
    (0..20).for_each(|_| drop(cell.tick()));
}

/// From here on each report read takes its time and the listing holds its page bound.
pub(super) fn begin(cell: &mut Cell, aged: &Aged) {
    cell.fixture.world.report_us = aged.report_us;
    cell.fixture.world.listed_max = aged.listed_max;
    if aged.volume_lost {
        let active = cell.shard(2).active;
        cell.fixture.world.volume(active, error());
    }
    if aged.restarted {
        cell.restart();
    }
}

fn shape(hosts: u64, owned: u64, cost_us: u64, ticks: usize, aged: Aged) -> Shape {
    Shape {
        hosts,
        partitions: 4,
        owned,
        total: None,
        colors: 2,
        partition: false,
        nominate: true,
        raised: false,
        cost_us,
        ticks,
        aged,
    }
}

/// Runs each row of the file that `OZS_AGED` names: `hosts owned cost_us ticks`, then `retired_hosts report_us
/// retired_volumes available|error listed_max|0 steady|restarted host|volume|quiet`.
#[test]
fn outside_aged_zones_of_the_rows() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let path = std::env::var("OZS_AGED").expect("OZS_AGED names the rows");
    let text = std::fs::read_to_string(path).unwrap();
    let mut shapes = Vec::new();
    for row in text
        .lines()
        .filter(|row| !row.is_empty() && !row.starts_with('#'))
    {
        let words: Vec<&str> = row.split_whitespace().collect();
        let [
            hosts,
            owned,
            cost_us,
            ticks,
            retired,
            report_us,
            volumes,
            state,
            most,
            start,
            lost,
        ] = words[..]
        else {
            panic!("a row of eleven words: {row}");
        };
        let number = |word: &str| word.parse::<u64>().unwrap();
        let aged = Aged {
            hosts: number(retired),
            report_us: number(report_us),
            volumes: number(volumes) as usize,
            erring: state == "error",
            listed_max: Some(number(most) as usize).filter(|most| *most > 0),
            restarted: start == "restarted",
            volume_lost: lost == "volume",
            quiet: lost == "quiet",
        };
        let ticks = number(ticks) as usize;
        shapes.push(shape(
            number(hosts),
            number(owned),
            number(cost_us),
            ticks,
            aged,
        ));
    }
    across(&shapes, |shape| match unplaced(shape) {
        0 => line(&told(*shape)),
        left => format!("UNPLACED\t{left} shards hold no standby in the whole zone\t{shape:?}"),
    });
}

/// Shard `number` behind a flip as its owner's fresh first acquisition leaves it: attempt 1, the owner's pair in the
/// volume's record, the record active and the coverage page fenced under the new session.
fn acquire(cell: &Cell, number: u32) {
    let record: ShardRecord = cell.shard(number);
    plant_shard(cell, number, |held| held.attempts = 1);
    let mut client = owner(cell.store());
    let read = client.read::<VolumeRecord>(Key::Volume(record.active));
    let read = read.unwrap();
    let pair = attach_pair(read.value(), record.owner.get());
    let enrolled = (read.value()).enroll(record.owner, pair, cell.bounds.bounds());
    let enrolled = enrolled.unwrap().unwrap();
    client.replace(&read, enrolled).unwrap();
    plant_stored(cell.store(), record.active, |held| {
        held.state = VolumeState::Active;
    });
    fence(cell.store(), number);
}

/// Loses the active volume of shard `number` and lets the loop replace it: the loop creates a volume, flips the shard
/// to it, retires the lost one's record and places the standby again.
fn replace_volume(cell: &mut Cell, number: u32) {
    let before = cell.shard(number);
    cell.fixture.world.volume(before.active, error());
    let flipped = |cell: &Cell| cell.shard(number).generation > before.generation;
    let retired = |cell: &Cell| record_of(cell, before.active).state == VolumeState::Retired;
    drop(cell.run_until(300, |cell| flipped(cell) && retired(cell)));
    acquire(cell, number);
    drop(cell.run_until(300, Cell::designated));
}

fn listed(cell: &Cell) -> usize {
    cell.fixture.world.volumes.len()
}

/// The volumes that a zone lists behind each replaced one, by the loop's own acts.
#[test]
fn outside_volumes_listed_behind_replacements() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let mut cell = Cell::new(4, 2);
    drop(cell.run_until(80, Cell::designated));
    let mut seen = vec![listed(&cell)];
    for round in 0..20u32 {
        replace_volume(&mut cell, round % 2 + 1);
        seen.push(listed(&cell));
    }
    let hours = (cell.now_us - super::observe::START) / super::observe::S / 3600;
    let held: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    eprintln!("VOLUMES\tlisted {seen:?}\thours {hours}\tgeneration {held:?}");
    cell.clean();
}

/// What the volume records of a zone hold behind a round of replacement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Held {
    /// The most events of one record, and the records that hold `MAX_EVENTS`.
    most: usize,
    full: usize,
    /// The most detach and force-detach events of one record.
    marks: usize,
    pairs: usize,
    /// The highest next event number.
    next: u32,
    /// The shards with no live owner or no enrolled live standby, and the rows that carry a `closed` bound.
    left: usize,
    closed: usize,
}

fn held(cell: &mut Cell) -> Held {
    let survey = cell.survey();
    let closed = (survey.status().shards.iter())
        .filter(|row| row.closed.is_some())
        .count();
    let mut held = Held {
        left: left(cell),
        closed,
        ..Held::default()
    };
    for number in 1..=cell.fixture.shards {
        let record = cell.volume(number);
        let marks = record
            .events
            .iter()
            .filter(|event| matches!(event.kind, EventKind::Detach | EventKind::Force));
        held.most = held.most.max(record.events.len());
        held.full += usize::from(record.events.len() >= MAX_EVENTS);
        held.marks = held.marks.max(marks.count());
        held.pairs = held.pairs.max(record.pairs.len());
        held.next = held.next.max(record.next);
    }
    held
}

/// Replaces `old` by the planned road: `old` drains, each shard that it owns moves to its standby, the loop names
/// another standby where `old` was one, and the directory retires it.
fn replace_planned(cell: &mut Cell, old: u64, fresh: u64) {
    let retiring = host(old);
    join(cell, old, fresh);
    // `join` retires the old host in its one edit; a planned replacement drains it first.
    let mut listing = cell.fixture.listing.clone().unwrap();
    let at = listing.hosts.iter().position(|row| row.host == retiring);
    listing.hosts[at.unwrap()].state = DirectoryState::Draining;
    cell.fixture.listing = Some(listing);
    (0..6).for_each(|_| drop(cell.tick()));
    for _ in 0..600 {
        let mut named = false;
        for (number, record) in records(cell).collect::<Vec<_>>() {
            named |= record.owner == retiring || record.standby == Some(retiring);
            let ready = (record.standby).filter(|&to| {
                record.owner == retiring
                    && live(cell, to)
                    && cell.volume(number).enrolled(to).is_some()
            });
            if let Some(to) = ready {
                let mut client = owner(cell.store());
                let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
                let read = read.unwrap();
                client.take_over(&read, Target::of(&record), to).unwrap();
            }
        }
        cell.tick();
        if !named && left(cell) == 0 {
            break;
        }
    }
    // Two settle times and the ticks around them, in which the loop takes the old host's attaches back.
    (0..70).for_each(|_| drop(cell.tick()));
    cell.list(retiring, DirectoryState::Retired);
    cell.lose(old);
    settle(cell);
}

/// Loses the active volume of each of the first `count` shards in turn, and returns the ticks to each flip, 0 for one
/// that does not come in 300 ticks.
fn flips(cell: &mut Cell, count: u32) -> Vec<usize> {
    let mut ticks = Vec::new();
    for number in 1..=count {
        let before = cell.shard(number);
        cell.fixture.world.volume(before.active, error());
        let flipped = |cell: &Cell| cell.shard(number).generation > before.generation;
        let took = (1..=300).find(|_| {
            cell.tick();
            flipped(cell)
        });
        ticks.push(took.unwrap_or(0));
        if took.is_some() {
            (0..4).for_each(|_| drop(cell.tick()));
            acquire(cell, number);
            settle(cell);
        }
    }
    ticks
}

/// One zone whose hosts are replaced one at a time, `rounds` times. Each round prints what the records hold.
fn years(zone: Spread, shards: u32, rounds: u64, seed: u64, road: &str) -> String {
    let mut cell = zone.settled(shards, |config| config.standbys_per_host_max = 10);
    let mut draws = SplitMix64::new(seed);
    let mut seen = vec![held(&mut cell)];
    let mut fresh = 100;
    for _ in 0..rounds {
        let listing = cell.fixture.listing.clone().unwrap();
        let hosts: Vec<u64> = (listing.hosts.iter())
            .filter(|row| live(&cell, row.host) && row.state == DirectoryState::Active)
            .map(|row| row.host.get())
            .collect();
        let old = hosts[draws.below(hosts.len() as u64) as usize];
        // The double draws a host identifier from the low byte of the host number, and refuses zero.
        fresh += 1 + u64::from(fresh % 256 == 255);
        let planned = road == "planned" || (road == "mixed" && draws.below(2) == 0);
        match planned {
            true => replace_planned(&mut cell, old, fresh),
            false => {
                lose(&mut cell, &[old]);
                replace(&mut cell, old, fresh);
            }
        }
        seen.push(held(&mut cell));
    }
    let flips = flips(&mut cell, shards.min(8));
    let then = held(&mut cell);
    let most = |of: fn(&Held) -> usize| seen.iter().map(of).max().unwrap();
    let first = |of: fn(&Held) -> bool| seen.iter().position(of);
    format!(
        "YEARS\thosts {}\tshards {shards}\troad {road}\tseed {seed}\trounds {rounds}\tmost events {}\tfirst full {:?}\tmost full {}\tmost marks {}\tmost pairs {}\tnext {}\trounds with none {}\tfirst {:?}\trounds closed {}\tlast {:?}\tflips behind them {flips:?}\tthen {:?}\tbreaks {:?}",
        zone.hosts,
        most(|held| held.most),
        first(|held| held.full > 0),
        most(|held| held.full),
        most(|held| held.marks),
        most(|held| held.pairs),
        seen.last().unwrap().next,
        seen.iter().filter(|held| held.left > 0).count(),
        first(|held| held.left > 0),
        seen.iter().filter(|held| held.closed > 0).count(),
        seen.last().unwrap(),
        then,
        cell.breaks.first(),
    )
}

/// Runs each row of the file that `OZS_YEARS` names: `hosts partitions colors shards rounds seeds lost|planned|mixed`.
#[test]
fn outside_years_of_replaced_hosts() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let path = std::env::var("OZS_YEARS").expect("OZS_YEARS names the rows");
    let text = std::fs::read_to_string(path).unwrap();
    let mut work = Vec::new();
    for row in text
        .lines()
        .filter(|row| !row.is_empty() && !row.starts_with('#'))
    {
        let (numbers, road) = row.rsplit_once(' ').unwrap();
        let words: Vec<u64> = numbers
            .split_whitespace()
            .map(|word| word.parse().unwrap())
            .collect();
        let [hosts, partitions, colors, shards, rounds, seeds] = words[..] else {
            panic!("a row of six numbers and a road: {row}");
        };
        let zone = Spread {
            hosts,
            partitions,
            colors,
        };
        work.extend((1..=seeds).map(|seed| (zone, shards as u32, rounds, seed, road.to_owned())));
    }
    across(&work, |(zone, shards, rounds, seed, road)| {
        years(*zone, *shards, *rounds, *seed, road)
    });
}

/// 48 hosts of four shards at 7 ms for each store read and each report read. The directory lists `retired` hosts that
/// earlier replacements left. One host goes down.
fn led_beside_retired_hosts(retired: u64) {
    let aged = Aged {
        hosts: retired,
        report_us: 7_000,
        ..Aged::default()
    };
    let told = told(shape(48, 4, 7_000, 200, aged));
    assert_eq!(told.led.len(), told.owners_lost, "{}", line(&told));
}

#[test]
fn outside_a_lost_host_beside_743_retired_ones_is_taken_over() {
    led_beside_retired_hosts(743);
}

#[test]
fn outside_a_lost_host_beside_823_retired_ones_is_taken_over() {
    led_beside_retired_hosts(823);
}

/// A zone of two shards whose volumes the loop replaced, one at a time, until the zone listed `rows` volumes, under a
/// listing of one page of 100. The owner of shard 1 then goes down and its standby nominates.
fn led_behind_replaced_volumes(rows: usize) {
    let mut cell = Cell::new(4, 2);
    drop(cell.run_until(80, Cell::designated));
    let mut turn = 0;
    while listed(&cell) < rows {
        replace_volume(&mut cell, turn % 2 + 1);
        turn += 1;
    }
    cell.fixture.world.listed_max = Some(100);
    let lost = cell.shard(1).owner;
    cell.lose(lost.get());
    wait(&mut cell, 200);
    let owner = cell.shard(1).owner;
    assert!(
        live(&cell, owner),
        "shard 1 stays with {lost:?}, 200 ticks behind its loss"
    );
}

#[test]
fn outside_a_lost_host_is_taken_over_where_the_replaced_volumes_fill_the_listing_s_page() {
    led_behind_replaced_volumes(100);
}

#[test]
fn outside_a_lost_host_is_taken_over_where_one_replaced_volume_more_is_listed() {
    led_behind_replaced_volumes(101);
}

/// The processor time of one tick of a zone of 48 hosts and 192 shards, by the hosts that its directory lists retired.
#[test]
fn outside_processor_time_of_a_tick_by_retired_hosts() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for _ in 0..3 {
        for hosts in [0u64, 1_000, 2_000, 4_048] {
            let zone = Spread {
                hosts: 48,
                partitions: 4,
                colors: 2,
            };
            let mut cell = zone.settled(192, |_| {});
            age(
                &mut cell,
                &Aged {
                    hosts,
                    report_us: 1,
                    ..Aged::default()
                },
            );
            for number in 1..=48 {
                cell.fixture.publish(number, &[]);
            }
            let begun = std::time::Instant::now();
            for _ in 0..20 {
                let directory = cell.fixture.directory();
                let survey =
                    (cell.zone).survey(Ok(directory), &mut cell.fixture.world, cell.now_us);
                drop(survey);
                cell.now_us += 10 * super::observe::S;
            }
            eprintln!(
                "CPU\tretired {hosts}\tms a survey {:.2}",
                begun.elapsed().as_secs_f64() * 50.0
            );
        }
    }
}
