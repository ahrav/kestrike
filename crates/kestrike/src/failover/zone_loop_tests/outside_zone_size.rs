//! Counts, over the zone loop's own double, the ticks and the requests from the loss of a host or a partition to
//! the takeover mark of each lost owner and to a standby for each shard, by the zone's hosts, partitions and shards.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::failover::arbiter::Partition;
use crate::failover::records::{Host, ShardRecord, VolumeRecord};
use crate::failover::report::VolumeEntry;
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::ZonePart;
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::Discard;
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::directory::Color;
use crate::failover::zone_loop::plan::Survey;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::Key;

use super::actuate::{Cell, owner as owner_client, shard};
use super::config::config_of;
use super::observe::{Fixture, S, START};
use super::takeover_fence::{FRESH_US, marked, nominating};
use super::world::Event;

const TICK: u64 = 10 * S;

/// What a zone holds after a time that it did not hold on its first day.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Aged {
    /// The hosts that the directory lists retired.
    pub(super) hosts: u64,
    /// The time of one report read.
    pub(super) report_us: u64,
    /// The displaced volumes whose records read retired and that the zone still lists.
    pub(super) volumes: usize,
    /// Whether those volumes list in state `error`, as lost ones do.
    pub(super) erring: bool,
    /// The rows that one volume listing holds at most.
    pub(super) listed_max: Option<usize>,
    /// Whether the loop starts anew at the loss.
    pub(super) restarted: bool,
    /// Whether shard 2 loses its volume in place of the loss of a host.
    pub(super) volume_lost: bool,
    /// Whether nothing is lost.
    pub(super) quiet: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) hosts: u64,
    pub(super) partitions: u64,
    /// The shards each host owns.
    pub(super) owned: u64,
    /// The zone's shards where they are no multiple of its hosts; the hosts then own them in turn.
    pub(super) total: Option<u64>,
    pub(super) colors: u64,
    /// Whether a whole partition is lost and not one host.
    pub(super) partition: bool,
    /// Whether the standbys of the lost owners nominate.
    pub(super) nominate: bool,
    /// Whether the directory's roles limit and the standbys a host may hold are raised above their defaults.
    pub(super) raised: bool,
    /// The time of one store request.
    pub(super) cost_us: u64,
    pub(super) ticks: usize,
    pub(super) aged: Aged,
}

/// What one tick of the loop sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Sent {
    survey_reads: u64,
    reads: u64,
    writes: u64,
    attaches: u64,
    detaches: u64,
    listings: u64,
}

pub(super) struct Told {
    pub(super) shape: Shape,
    pub(super) lost: Vec<u64>,
    pub(super) owners_lost: usize,
    pub(super) standbys_lost: usize,
    /// The ticks behind the loss at which each lost owner's shard was taken over.
    pub(super) led: BTreeMap<u32, usize>,
    /// The ticks behind the loss at which each shard had a live owner and a live, enrolled standby again.
    pub(super) stood: BTreeMap<u32, usize>,
    pub(super) sent: Vec<Sent>,
    pub(super) discards: usize,
    pub(super) overran: usize,
    /// The time behind the loss at which each tick started.
    pub(super) at_us: Vec<u64>,
    pub(super) rows: BTreeMap<String, usize>,
    pub(super) parts: Vec<ZonePart>,
    /// The tick behind the loss at which shard 2 was active on another volume.
    pub(super) flipped: Option<usize>,
}

fn shards_of(shape: &Shape) -> u64 {
    shape.total.unwrap_or(shape.hosts * shape.owned)
}

fn partition_of(shape: &Shape, number: u64) -> u32 {
    ((number - 1) % shape.partitions) as u32
}

fn configured(shape: &Shape) -> ZoneConfig {
    let mut config = config_of(shards_of(shape) as usize);
    if shape.raised {
        config.standbys_per_host_max = 64;
    }
    config
}

fn lay_out(shape: &Shape, cell: &mut Cell) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    for entry in &mut listing.hosts {
        let number = entry.host.get();
        entry.placement.partition = Partition(partition_of(shape, number));
        let row = (number - 1) / shape.partitions;
        entry.placement.color =
            Color(((row + (number - 1) % shape.partitions) % shape.colors) as u16);
    }
    if shape.raised {
        listing.host_roles_max = 64;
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

/// The shards that hold no standby once the zone stands, under a loop of raised rates and the default host limits:
/// the hosts' limits, partitions and colors leave them none.
pub(super) fn unplaced(shape: &Shape) -> usize {
    let cell = enrolled(shape);
    shards(&cell)
        .filter(|&number| !stands(&cell, number))
        .count()
}

/// The zone behind 400 ticks at raised rates, or at the tick on which each shard has an enrolled standby.
fn enrolled(shape: &Shape) -> Cell {
    let mut fast = configured(shape);
    (fast.enroll_inflight_max, fast.calls_per_tick) = (64, 65);
    (fast.attach_starts_per_window, fast.writes_per_tick) = (4096, 1024);
    let shards_all = shards_of(shape) as u32;
    let mut cell = Cell::with(shape.hosts, shards_all, true, fast.validate().unwrap());
    lay_out(shape, &mut cell);
    for _ in 0..400 {
        if shards(&cell).all(|number| stands(&cell, number)) {
            break;
        }
        cell.tick();
    }
    cell
}

/// A zone whose every shard has an enrolled standby, under a loop of the default limits that has just warmed up. The
/// standbys enroll under raised rates, so the start window of the loop that is counted holds no start.
fn standing(shape: &Shape) -> Cell {
    let mut cell = enrolled(shape);
    let left = shards(&cell)
        .filter(|&number| !stands(&cell, number))
        .count();
    assert_eq!(
        left, 0,
        "shards with no standby in the standing zone: {shape:?}"
    );
    cell.bounds = configured(shape).validate().unwrap();
    cell.restart();
    for _ in 0..100 {
        cell.tick();
    }
    let left = shards(&cell)
        .filter(|&number| !stands(&cell, number))
        .count();
    assert_eq!(
        left, 0,
        "shards with no standby behind the warm-up: {shape:?}"
    );
    cell
}

fn count(cell: &Cell, from: usize) -> Sent {
    let log = cell.fixture.world.log.borrow();
    let mut sent = Sent::default();
    for event in &log[from..] {
        match event {
            Event::Read(_) => sent.reads += 1,
            Event::Write(_) => sent.writes += 1,
            Event::Attach(..) => sent.attaches += 1,
            Event::Detach(..) => sent.detaches += 1,
            Event::Attachments(_) => sent.listings += 1,
            Event::Report(_) | Event::Instances | Event::Volumes => {}
        }
    }
    sent
}

fn rows(survey: &Survey) -> impl Iterator<Item = (ShardState, Option<Blocker>)> + '_ {
    survey
        .status()
        .shards
        .iter()
        .map(|row| (row.state, row.blocker))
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

pub(super) fn told(shape: Shape) -> Told {
    let mut cell = standing(&shape);
    super::outside_clock::age(&mut cell, &shape.aged);
    let lost: Vec<u64> = match shape.partition {
        true => (1..=shape.hosts)
            .filter(|&n| partition_of(&shape, n) == 0)
            .collect(),
        false => vec![1],
    };
    let lost = match shape.aged.volume_lost || shape.aged.quiet {
        true => Vec::new(),
        false => lost,
    };
    lost.iter().for_each(|&number| cell.lose(number));
    let gone = |host: Host| lost.contains(&host.get());
    let records: Vec<ShardRecord> = shards(&cell).map(|number| cell.shard(number)).collect();
    let owners_lost = records.iter().filter(|record| gone(record.owner)).count();
    let standbys_lost = records
        .iter()
        .filter(|r| r.standby.is_some_and(gone))
        .count();
    let mut told = Told {
        shape,
        lost: lost.clone(),
        owners_lost,
        standbys_lost,
        led: BTreeMap::new(),
        stood: BTreeMap::new(),
        sent: Vec::new(),
        discards: 0,
        overran: 0,
        at_us: Vec::new(),
        rows: BTreeMap::new(),
        parts: Vec::new(),
        flipped: None,
    };
    cell.fixture.world.cost_us.set(shape.cost_us);
    super::outside_clock::begin(&mut cell, &shape.aged);
    let begun = cell.now_us;
    let before = cell.shard(2).generation;
    for tick in 1..=shape.ticks {
        tick_once(&mut cell, &mut told, tick, begun);
        if shape.aged.volume_lost && cell.shard(2).generation > before {
            told.flipped = Some(tick);
        }
        let ends = match shape.aged.volume_lost || shape.aged.quiet {
            true => told.flipped.is_some(),
            false => told.stood.len() == shards(&cell).count(),
        };
        if ends {
            break;
        }
    }
    cell.fixture.world.cost_us.set(0);
    cell.fixture.world.report_us = 0;
    let survey = cell.survey();
    for (state, blocker) in rows(&survey) {
        let state = format!("{state:?}");
        let state = state.split(['{', '(', ' ']).next().unwrap_or_default();
        let name = format!("{state} {blocker:?}");
        *told.rows.entry(name).or_default() += 1;
    }
    cell.clean();
    told
}

fn tick_once(cell: &mut Cell, told: &mut Told, tick: usize, begun: u64) {
    let started = cell.now_us;
    told.at_us.push(started - begun);
    let mut entries: BTreeMap<u64, Vec<VolumeEntry>> = BTreeMap::new();
    let mut waiting = Vec::new();
    for number in shards(cell) {
        let record = cell.shard(number);
        if told.lost.contains(&record.owner.get()) {
            waiting.push((number, record.owner));
            let standby = record
                .standby
                .filter(|named| !told.lost.contains(&named.get()));
            if let Some(standby) = standby.filter(|_| told.shape.nominate) {
                let entry = nominating(&record, FRESH_US);
                entries.entry(standby.get()).or_default().push(entry);
            }
        }
    }
    let clock = cell.fixture.world.clock.clone();
    clock.set(Some(0));
    let from = cell.fixture.world.log.borrow().len();
    for number in 1..=cell.fixture.hosts {
        if !cell.silent.contains(&number) {
            let sealed = entries.get(&number).cloned().unwrap_or_default();
            cell.fixture.publish(number, &sealed);
        }
    }
    let directory = Ok(cell.fixture.directory());
    crate::failover::zone_loop::plan::FRESH_FIRST.set(cell.withholds);
    let ticked = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
    told.parts.push(ticked.part);
    let survey = ticked.survey;
    let surveyed = count(cell, from);
    cell.lag_us = clock.get().unwrap();
    clock.set(Some(0));
    let from = cell.fixture.world.log.borrow().len();
    match cell.try_actuate(&survey) {
        Ok(_) => {}
        Err(Discard::Overrun) => told.discards += 1,
        Err(discard) => panic!("{discard:?}"),
    }
    let acted = count(cell, from);
    told.sent.push(Sent {
        survey_reads: surveyed.reads,
        ..acted
    });
    let took = cell.lag_us + (acted.reads + acted.writes) * told.shape.cost_us;
    let latest = cell.zone.latest.clone().expect("a survey");
    cell.zone.ended(&latest, started + took);
    clock.set(Some(0));
    cell.after_actuate();
    if took > TICK {
        told.overran += 1;
        cell.now_us = started + took;
    }
    for (number, owner) in waiting {
        let held: VolumeRecord = cell.volume(number);
        if marked(&held, owner) {
            hand_over(cell, number);
            told.led.insert(number, tick);
        }
    }
    for number in shards(cell) {
        if !told.stood.contains_key(&number) && stands(cell, number) {
            told.stood.insert(number, tick);
        }
    }
}

/// The rows of the alarm catalog that read the zone's status over a count of records.
fn status_rows() -> Vec<String> {
    let catalog = include_str!("../report/alarms.json");
    let catalog: serde_json::Value = serde_json::from_str(catalog).unwrap();
    let of_status = |row: &&serde_json::Value| {
        let signal = row["signal"].as_str().unwrap();
        row["source"] == "status"
            && signal.starts_with("zones.")
            && row["window"]["reports"].is_u64()
    };
    let rows = catalog["rows"].as_array().unwrap().iter().filter(of_status);
    rows.map(|row| row["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Each alarm row that fires over the run's status parts, with the tick of its first firing.
fn alarms(told: &Told) -> Vec<(String, usize)> {
    let first = |id: &str| {
        let fired = |ticks: usize| fired_on_parts(id, &told.parts[..ticks]) > 0;
        let (mut low, mut high) = (0, told.parts.len());
        if high == 0 || !fired(high) {
            return None;
        }
        while high - low > 1 {
            let mid = low + (high - low) / 2;
            match fired(mid) {
                true => high = mid,
                false => low = mid,
            }
        }
        Some(high)
    };
    status_rows()
        .into_iter()
        .filter_map(|id| first(&id).map(|tick| (id, tick)))
        .collect()
}

pub(super) fn line(told: &Told) -> String {
    let shape = &told.shape;
    let hit: Vec<u32> = (told.stood.iter())
        .filter(|(number, at)| **at > 1 || told.led.contains_key(number))
        .map(|(number, _)| *number)
        .collect();
    let mut stood: Vec<usize> = hit.iter().map(|number| told.stood[number]).collect();
    stood.sort_unstable();
    let mut led: Vec<usize> = told.led.values().copied().collect();
    led.sort_unstable();
    let ends = |ticks: &[usize]| match ticks {
        [] => "-".to_owned(),
        [first, .., last] => format!("{first}..{last} mid {}", ticks[(ticks.len() - 1) / 2]),
        [one] => one.to_string(),
    };
    let seconds = |tick: Option<&usize>| match tick {
        Some(&tick) => (told.at_us.get(tick - 1).map_or(0, |at| at / S)).to_string(),
        None => "-".to_owned(),
    };
    let most = |of: fn(&Sent) -> u64| told.sent.iter().map(of).max().unwrap_or(0);
    let all = |of: fn(&Sent) -> u64| told.sent.iter().map(of).sum::<u64>();
    let shards = shards_of(shape);
    let needs = told.owners_lost + told.standbys_lost;
    format!(
        "LOOP\thosts {}\tpartitions {}\towned {}\tshards {shards}\tlost {}\tneeds {needs}\tled {}/{} {} (s {})\tstood {}/{needs} {} (s {})\tunstood {}\tsurvey reads max {}\tacts reads max {} writes max {}\tcalls max {} all a{} d{}\tcost {} us\tdiscards {}\toverran {}\tticks {}\tflipped {:?}\taged {:?}\trows {:?}\talarms {:?}",
        shape.hosts,
        shape.partitions,
        shape.owned,
        told.lost.len(),
        told.led.len(),
        told.owners_lost,
        ends(&led),
        seconds(led.last()),
        hit.len(),
        ends(&stood),
        seconds(stood.last()),
        shards as usize - told.stood.len(),
        most(|sent| sent.survey_reads),
        most(|sent| sent.reads),
        most(|sent| sent.writes),
        most(|sent| sent.attaches + sent.detaches),
        all(|sent| sent.attaches),
        all(|sent| sent.detaches),
        shape.cost_us,
        told.discards,
        told.overran,
        told.sent.len(),
        told.flipped,
        shape.aged,
        told.rows,
        alarms(told),
    )
}

fn print(text: &str) {
    let mut out = std::io::stderr().lock();
    writeln!(out, "{text}").unwrap();
}

pub(super) fn across<T: Sync>(work: &[T], run: impl Fn(&T) -> String + Sync) {
    let next = AtomicUsize::new(0);
    let lines = Mutex::new(());
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(one) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let text = run(one);
                    let _held = lines.lock().unwrap();
                    print(&text);
                }
            });
        }
    });
}

/// Runs each row of the file that `OZS_LOOP` names: `hosts partitions owned host|partition nominate|mute
/// default|raised cost_us ticks`, then the zone's shards and its colors where they differ from the defaults.
#[test]
fn outside_loop_of_the_rows() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let path = std::env::var("OZS_LOOP").expect("OZS_LOOP names the rows");
    let text = std::fs::read_to_string(path).unwrap();
    let rows = text
        .lines()
        .filter(|row| !row.is_empty() && !row.starts_with('#'));
    let number = |word: &str| word.parse::<u64>().unwrap();
    let shapes: Vec<Shape> = rows
        .map(|row| {
            let words: Vec<&str> = row.split_whitespace().collect();
            let [
                hosts,
                partitions,
                owned,
                lost,
                votes,
                limits,
                cost_us,
                ticks,
                ref more @ ..,
            ] = words[..]
            else {
                panic!("a row of eight words or more: {row}");
            };
            Shape {
                hosts: number(hosts),
                total: more
                    .first()
                    .map(|word| number(word))
                    .filter(|total| *total > 0),
                colors: more.get(1).map_or(2, |word| number(word)),
                partitions: number(partitions),
                owned: number(owned),
                partition: lost == "partition",
                nominate: votes == "nominate",
                raised: limits == "raised",
                cost_us: number(cost_us),
                ticks: number(ticks) as usize,
                aged: Aged::default(),
            }
        })
        .collect();
    across(&shapes, |shape| match unplaced(shape) {
        0 => line(&told(*shape)),
        left => format!("UNPLACED\t{left} shards hold no standby in the whole zone\t{shape:?}"),
    });
}

/// The store reads of one quiet survey, held to the guide's count: one of the census and three for each shard.
#[test]
fn outside_reads_of_a_quiet_survey_are_the_guide_s_count() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for shards in [1u32, 8, 48, 192, 384, 1000] {
        let mut fixture = Fixture::new(48, shards);
        (1..=48).for_each(|number| fixture.publish(number, &[]));
        let from = fixture.world.log.borrow().len();
        fixture.observe(START);
        let log = fixture.world.log.borrow();
        let reads = log[from..]
            .iter()
            .filter(|event| matches!(event, Event::Read(_)));
        assert_eq!(reads.count() as u32, 1 + 3 * shards, "{shards} shards");
    }
}

/// The ticks in which a new zone, no shard of which has a standby, gets one for each shard at the default limits.
#[test]
fn outside_ticks_of_a_new_zone_to_its_last_standby() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let mut work = Vec::new();
    for owned in [1, 4] {
        for hosts in [8, 12, 16, 24, 32, 48] {
            work.push((hosts, owned));
        }
    }
    across(&work, |&(hosts, owned)| {
        let shape = Shape {
            hosts,
            total: None,
            colors: 2,
            partitions: 4,
            owned,
            partition: false,
            nominate: false,
            raised: false,
            cost_us: 0,
            ticks: 2_000,
            aged: Aged::default(),
        };
        let bounds = configured(&shape).validate().unwrap();
        let mut cell = Cell::with(hosts, (hosts * owned) as u32, true, bounds);
        lay_out(&shape, &mut cell);
        let done = |cell: &Cell| shards(cell).all(|number| stands(cell, number));
        let mut ticks = 0;
        while !done(&cell) && ticks < shape.ticks {
            cell.tick();
            ticks += 1;
        }
        format!(
            "NEW\thosts {hosts}\tshards {}\tticks {ticks}\tdone {}",
            hosts * owned,
            done(&cell)
        )
    });
}

/// At 20 ms a store read, each shard of one lost host is taken over: green at 32 hosts of four shards, whose
/// survey reads for 7.7 s, and red at 48, whose survey reads for 11.5 s of a tick of 10 s.
fn led_at_20_ms(hosts: u64) {
    let told = told(Shape {
        hosts,
        total: None,
        colors: 2,
        partitions: 4,
        owned: 4,
        partition: false,
        nominate: true,
        raised: false,
        cost_us: 20_000,
        ticks: 360,
        aged: Aged::default(),
    });
    assert_eq!(told.led.len(), told.owners_lost, "{}", line(&told));
}

#[test]
fn outside_a_lost_host_of_128_shards_at_20_ms_a_read_is_taken_over() {
    led_at_20_ms(32);
}

#[test]
fn outside_a_lost_host_of_192_shards_at_20_ms_a_read_is_taken_over() {
    led_at_20_ms(48);
}
