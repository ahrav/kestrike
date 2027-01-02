//! The tests check the first tick on which `shard-unserved` fires in the zone loop's `ZonePart` sequence.

use crate::failover::loss::Health;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{EventKind, Host, MAX_EVENTS, Record, ShardRecord};
use crate::failover::report::alarm_tests::controls::slot;
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::{ALARMS, Alarmed, CLASSES, Class, ZonePart, closed_at};
use crate::failover::report::{Hold, Phase, Refusal, VolumeEntry};
use crate::failover::serving::State;
use crate::failover::sim::{host, layout};
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::status::{Blocker, ShardState, Unserved};
use crate::net::ownership::ShardGeneration;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_shard, plant_volume, shard};
use super::loss::{garble, overwrite};
use super::observe::{S, reconciler};
use super::takeover_fence::{FRESH_US, nominating};
use super::wide_record::{NARROW_END, chain_ending_at};

/// 109 ticks of 10 s are the first to pass the default bound of 60 + 63 + 900 + 60 = 1083 s.
pub(super) const BOUND_TICKS: usize = 109;
const FENCE_TICKS: usize = 3 * 300 / 10;
const FRESH_TICKS: usize = 30 / 10;
pub(super) const SERVED_TICKS: usize = 30;
pub(super) const UNSERVED: &str = "shard-unserved";

pub(super) fn fires_first_at(row: &str, parts: &[ZonePart], at: usize) {
    assert_eq!(fired_on_parts(row, &parts[..at]), 0, "{row} ahead of {at}");
    assert_eq!(fired_on_parts(row, &parts[..=at]), 1, "{row} at {at}");
}

fn starting(record: &ShardRecord) -> VolumeEntry {
    let (number, generation) = (record.shard.get(), record.generation.get());
    VolumeEntry {
        phase: Some(Phase::Starting),
        ..super::observe::entry(record.active.as_str(), number, generation, record.attempts)
    }
}

fn publish(cell: &mut Cell, entries: impl Fn(&Cell, u64) -> Vec<VolumeEntry>) {
    for number in 1..=cell.fixture.hosts {
        if !cell.silent.contains(&number) {
            let entries = entries(cell, number);
            cell.fixture.publish(number, &entries);
        }
    }
}

fn acted(cell: &mut Cell) -> Tick {
    let directory = Ok(cell.fixture.directory());
    let tick = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
    cell.actuate(&tick.survey);
    cell.after_actuate();
    cell.clean();
    tick
}

fn stopping(cell: &Cell, number: u64, stopped: &[u32]) -> Vec<VolumeEntry> {
    let records = stopped.iter().map(|&stopped| cell.shard(stopped));
    let own = records.filter(|record| record.owner == host(number));
    own.map(|record| starting(&record)).collect()
}

fn ticked(cell: &mut Cell, stopped: &[u32]) -> Tick {
    publish(cell, |cell, number| stopping(cell, number, stopped));
    acted(cell)
}

fn round(cell: &mut Cell, stopped: &[u32]) -> ZonePart {
    ticked(cell, stopped).part
}

fn clock(tick: &Tick) -> Option<Unserved> {
    tick.survey.status().shards[0].unserved
}

/// The counts of `reason` in `part`: its alarms, then its beginnings.
fn events(part: &ZonePart, reason: Alarmed) -> [u32; 2] {
    [part.events.alarms, part.events.begun].map(|counts| counts[slot(ALARMS, reason)])
}

fn served_cell(shards: u32) -> Cell {
    served(Cell::new(6, shards))
}

fn served(mut cell: Cell) -> Cell {
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    publish(&mut cell, |_, _| Vec::new());
    let tick = acted(&mut cell);
    let rows = &tick.survey.status().shards;
    assert!(rows.iter().all(|row| row.unserved.is_none()), "{rows:?}");
    cell
}

fn rounds(cell: &mut Cell, stopped: &[u32], count: usize) -> Vec<ZonePart> {
    (0..count).map(|_| round(cell, stopped)).collect()
}

/// The owner reports the refused start's final status through `last.ended_us + STALE_US`.
#[test]
fn a_first_start_on_a_disk_that_stays_full_is_paced_and_pages_once_at_the_bound() {
    use crate::host::agent::STALE_US;
    use crate::host::first_start_host_fault_tests::starts_on_a_disk_that_stays_full;
    use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US};
    let ticks = BOUND_TICKS + 40;
    let time = |tick: usize| (tick as u64 + 1) * 10 * S;
    let starts = starts_on_a_disk_that_stays_full(S, time(ticks));
    let pauses: Vec<u64> = starts
        .windows(2)
        .map(|pair| pair[1].started_us - pair[0].ended_us)
        .collect();
    let doubled = [BACKOFF_US, 2 * S, 4 * S, BACKOFF_CAP_US];
    assert_eq!(pauses[..4], doubled);
    assert!(pauses[4..].iter().all(|pause| *pause == BACKOFF_CAP_US));
    let mut cell = served_cell(1);
    plant_shard(&cell, 1, |record| {
        record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
        record.attempts = 0;
    });
    let (mut parts, mut shown) = (Vec::new(), [0; 3]);
    for tick in 0..ticks {
        let now_us = time(tick);
        let last = starts.iter().rfind(|start| start.started_us <= now_us);
        let last = last.expect("a start ahead of the first report");
        let record = cell.shard(1);
        let own = VolumeEntry::unobserved(record.active, record.shard);
        let (shape, entry) = if now_us < last.ended_us {
            let phase = Some(Phase::Starting);
            (0, Some(VolumeEntry { phase, ..own }))
        } else if now_us - last.ended_us <= STALE_US {
            let ended = last.last.entry.expect("the final status's entry");
            let (volume, shard) = (own.volume, own.shard);
            (
                1,
                Some(VolumeEntry {
                    volume,
                    shard,
                    ..ended
                }),
            )
        } else {
            (2, None)
        };
        shown[shape] += 1;
        publish(&mut cell, |_, number| {
            let owner = host(number) == record.owner;
            entry.filter(|_| owner).into_iter().collect()
        });
        let survey = acted(&mut cell);
        let counted = clock(&survey).map(|clock| clock.counted_us);
        assert_eq!(counted, Some(tick as u64 * 10 * S), "tick {tick}");
        parts.push(survey.part);
    }
    assert!(
        shown.iter().all(|count| *count > 0),
        "reports of (a start in flight, a refused start, no entry): {shown:?}"
    );
    fires_first_at(UNSERVED, &parts, BOUND_TICKS);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 1);
}

#[test]
fn a_second_shard_unserved_behind_the_first_pages_beside_it() {
    for behind in [10, 1] {
        let mut cell = served_cell(2);
        let mut parts = rounds(&mut cell, &[1], behind);
        parts.extend(rounds(&mut cell, &[1, 2], BOUND_TICKS + 20));
        fires_first_at(UNSERVED, &parts, BOUND_TICKS);
        let second = BOUND_TICKS + behind;
        assert_eq!(fired_on_parts(UNSERVED, &parts[..second]), 1, "{behind}");
        assert_eq!(fired_on_parts(UNSERVED, &parts[..=second]), 2, "{behind}");
        assert_eq!(fired_on_parts(UNSERVED, &parts), 2, "{behind}");
    }
}

#[test]
fn two_shards_that_pass_the_bound_on_one_tick_count_two_beginnings_under_one_page() {
    let mut cell = served_cell(2);
    let parts = rounds(&mut cell, &[1, 2], BOUND_TICKS + 20);
    let counts = [BOUND_TICKS - 1, BOUND_TICKS, BOUND_TICKS + 1];
    let counts = counts.map(|at| events(&parts[at], Alarmed::Unserved));
    assert_eq!(counts, [[0, 0], [2, 2], [4, 2]], "alarms and beginnings");
    fires_first_at(UNSERVED, &parts, BOUND_TICKS);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 1, "one page for the two");
}

#[test]
fn a_restart_that_ends_inside_the_bound_pages_nobody_and_the_next_one_counts_from_its_own_start() {
    let mut cell = served_cell(1);
    let mut parts = rounds(&mut cell, &[1], BOUND_TICKS);
    parts.extend(rounds(&mut cell, &[], SERVED_TICKS));
    let again = parts.len();
    parts.extend(rounds(&mut cell, &[1], BOUND_TICKS));
    assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
    parts.extend(rounds(&mut cell, &[1], 1));
    fires_first_at(UNSERVED, &parts, again + BOUND_TICKS);
}

#[test]
fn a_shard_served_for_less_than_thirty_surveys_inside_each_bound_adds_its_outages_up() {
    for served in [1, SERVED_TICKS - 1] {
        let mut cell = served_cell(1);
        let mut parts = Vec::new();
        for _ in 0..2 {
            parts.extend(rounds(&mut cell, &[1], 50));
            parts.extend(rounds(&mut cell, &[], served));
        }
        // The first outage counts 490 s and the second 500 s, so 100 s of the third pass the bound of 1083 s.
        let third = parts.len();
        parts.extend(rounds(&mut cell, &[1], 50));
        fires_first_at(UNSERVED, &parts, third + 9);
        let paged = parts.last().unwrap().events;
        let counts = events(parts.last().unwrap(), Alarmed::Unserved);
        assert_eq!(counts, [50 - 9, 1], "{served}: ahead of the served stretch");
        parts.extend(rounds(&mut cell, &[], served));
        let behind = parts.last().unwrap().events;
        assert_eq!(behind, paged, "{served}: a served shard's alarm");
        parts.extend(rounds(&mut cell, &[1], 50));
        assert_eq!(fired_on_parts(UNSERVED, &parts), 1, "{served}: one alarm");
    }
}

/// The zone ticks every second and the report period stays 10 s: each host seals on every tenth tick, and the
/// owner of shard 1 only while it is up.
struct Seconds {
    cell: Cell,
    ticks: usize,
}

impl Seconds {
    /// `served` returns right after a tick on which all hosts sealed reports, with the standby designated.
    fn served() -> Self {
        let mut config = super::config::config_of(8);
        config.tick_us = S;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        cell.fixture.waiting = true;
        let mut zone = Self { cell, ticks: 0 };
        while !zone.cell.designated() || zone.ticks % 10 != 1 {
            assert!(zone.ticks < 3_000, "no standby designated");
            zone.tick(true);
        }
        zone
    }

    fn tick(&mut self, up: bool) -> Tick {
        let owner = self.cell.shard(1).owner.get();
        self.cell.silent.retain(|&number| number != owner);
        if !up {
            self.cell.silent.push(owner);
        }
        if self.ticks.is_multiple_of(10) {
            publish(&mut self.cell, |_, _| Vec::new());
        }
        self.ticks += 1;
        let tick = acted(&mut self.cell);
        // `acted` advances `now_us` by 10 s, and this zone's tick is 1 s.
        self.cell.now_us -= 9 * S;
        tick
    }

    fn run(&mut self, up: bool, count: usize) -> Vec<ZonePart> {
        (0..count).map(|_| self.tick(up).part).collect()
    }
}

#[test]
fn at_a_tick_of_one_second_an_owner_gone_behind_each_two_reports_adds_its_outages_up_to_one_page() {
    let mut zone = Seconds::served();
    let mut parts = Vec::new();
    for _ in 0..3 {
        parts.extend(zone.run(false, 339));
        parts.extend(zone.run(true, 11));
    }
    parts.extend(zone.run(false, 250));
    fires_first_at(UNSERVED, &parts, 3 * 350 + 30 + 158 - 1);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 1);
}

/// At a tick of 1 s the clock of a shard that keeps serving ends on the survey that takes the owner's thirtieth
/// report, 290 s after the first. The owner stays silent for 59 ticks after a report; 29 of them read the shard
/// unserved and count 28 s.
#[test]
fn at_a_tick_of_one_second_a_served_shard_s_clock_ends_on_the_survey_of_the_thirtieth_report() {
    let mut zone = Seconds::served();
    zone.run(false, 59);
    zone.run(true, 289);
    let held = Unserved {
        counted_us: 28 * S,
        past: false,
        judged: true,
    };
    assert_eq!(clock(&zone.tick(true)), Some(held), "29 reports");
    assert_eq!(clock(&zone.tick(true)), None, "30 reports");
}

/// A report that arrives one tick late leaves one survey that reads the held report again. That survey reads the
/// shard as served and preserves the count of consecutive serving reports. Five unserved surveys count 40 s; 15
/// reports, the late tick and 14 reports bring the count to 29, and the 30th report ends the clock.
#[test]
fn a_report_one_tick_late_joins_no_run_of_served_surveys_and_breaks_none() {
    let mut cell = served_cell(1);
    rounds(&mut cell, &[1], 5);
    rounds(&mut cell, &[], 15);
    let held = Unserved {
        counted_us: 40 * S,
        past: false,
        judged: true,
    };
    let owner = cell.shard(1).owner.get();
    cell.silent.push(owner);
    assert_eq!(clock(&ticked(&mut cell, &[])), Some(held), "the late tick");
    cell.silent.clear();
    rounds(&mut cell, &[], 13);
    assert_eq!(clock(&ticked(&mut cell, &[])), Some(held), "29 reports");
    assert_eq!(clock(&ticked(&mut cell, &[])), None, "30 reports");
}

#[test]
fn a_served_survey_that_takes_no_new_report_raises_no_alarm_and_joins_no_run() {
    let mut cell = served_cell(1);
    let parts = rounds(&mut cell, &[1], BOUND_TICKS + 1);
    let paged = events(parts.last().unwrap(), Alarmed::Unserved);
    publish(&mut cell, |cell, number| stopping(cell, number, &[]));
    cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
    let unread = acted(&mut cell);
    cell.faults.borrow_mut().unread = None;
    assert_eq!(clock(&unread).map(|held| held.judged), Some(false));
    let owner = cell.shard(1).owner.get();
    cell.silent.push(owner);
    let tick = ticked(&mut cell, &[]);
    cell.silent.clear();
    let held = Unserved {
        counted_us: BOUND_TICKS as u64 * 10 * S,
        past: false,
        judged: true,
    };
    assert_eq!(clock(&tick), Some(held));
    assert_eq!(events(&tick.part, Alarmed::Unserved), paged);
    rounds(&mut cell, &[], 28);
    assert_eq!(clock(&ticked(&mut cell, &[])), Some(held), "29 reports");
    assert_eq!(clock(&ticked(&mut cell, &[])), None, "30 reports");
}

#[test]
fn a_takeover_that_serves_inside_the_bound_pages_nobody_and_one_that_never_serves_counts_from_the_loss()
 {
    use super::takeover_detach::{invalidate, seeded, take_over};
    for serves in [true, false] {
        let (mut cell, roles, table, local) = seeded();
        cell.drops = false;
        cell.lose(roles.owner.get());
        let (mut parts, mut taken) = (Vec::new(), None);
        for _ in 0..2 * BOUND_TICKS {
            let entry = nominating(&cell.shard(1), FRESH_US);
            publish(&mut cell, |_, number| match number {
                _ if number == roles.standby.get() && taken.is_none() => vec![entry],
                _ => Vec::new(),
            });
            parts.push(acted(&mut cell).part);
            if taken.is_none() {
                let done = take_over(&cell, &table, (roles.standby, roles.c_pair), &local);
                taken = done.ok().map(|done| {
                    assert!(invalidate(&cell, done), "the successor's fencing");
                    parts.len()
                });
                cell.fixture.owners_serve = taken.is_none() || serves;
            }
        }
        let taken = taken.expect("the takeover inside the bound");
        assert_eq!(cell.shard(1).owner, roles.standby);
        let config = cell.bounds.config();
        let settled = 2 * config.detach_settle_us / config.tick_us;
        assert!((settled as usize..BOUND_TICKS).contains(&taken), "{taken}");
        match serves {
            true => assert_eq!(fired_on_parts(UNSERVED, &parts), 0),
            // The lost owner's last report stays fresh for three ticks.
            false => fires_first_at(UNSERVED, &parts, 3 + BOUND_TICKS),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unread {
    Reports,
    Silence,
    OwnerReport,
    RefusedReport,
    Record,
    Census,
    Directory,
}

impl Unread {
    const ALL: [Self; 7] = [
        Self::Reports,
        Self::Silence,
        Self::OwnerReport,
        Self::RefusedReport,
        Self::Record,
        Self::Census,
        Self::Directory,
    ];

    fn read(self) -> usize {
        match self {
            Self::Silence => FRESH_TICKS,
            _ => 0,
        }
    }

    fn round(self, cell: &mut Cell) -> ZonePart {
        self.ticked(cell).part
    }

    fn ticked(self, cell: &mut Cell) -> Tick {
        let owner = cell.shard(1).owner;
        if self != Self::Silence {
            publish(cell, |cell, number| stopping(cell, number, &[1]));
        }
        let hosts = (1..=cell.fixture.hosts).map(host);
        match self {
            Self::Reports => cell.fixture.world.faults.reports.extend(hosts),
            Self::OwnerReport => drop(cell.fixture.world.faults.reports.insert(owner)),
            Self::RefusedReport => {
                let sealed = cell.fixture.world.reports.get_mut(&owner).unwrap();
                sealed[5] += 1;
            }
            Self::Record => cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1))),
            Self::Census => {
                cell.faults.borrow_mut().unread = Some(Key::Standbys(super::observe::ZONE));
            }
            Self::Silence | Self::Directory => {}
        }
        let tick = match self {
            Self::Directory => {
                let unread = Err(crate::failover::zone_loop::sources::Unreachable);
                let tick = (cell.zone).tick(unread, &mut cell.fixture.world, cell.now_us);
                cell.after_actuate();
                tick
            }
            _ => acted(cell),
        };
        cell.fixture.world.faults.reports.clear();
        cell.faults.borrow_mut().unread = None;
        tick
    }
}

#[test]
fn an_unread_stretch_adds_one_fresh_window_at_most_and_keeps_what_the_clock_counted() {
    for unread in Unread::ALL {
        let mut cell = served_cell(1);
        let ahead = 50;
        let mut parts = rounds(&mut cell, &[1], ahead);
        parts.extend((0..BOUND_TICKS + 30).map(|_| unread.round(&mut cell)));
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0, "{unread:?}");
        let back = parts.len();
        parts.extend(rounds(&mut cell, &[1], BOUND_TICKS));
        let counted = ahead - 1 + unread.read();
        fires_first_at(UNSERVED, &parts, back + BOUND_TICKS - counted - FRESH_TICKS);
        assert_eq!(fired_on_parts(UNSERVED, &parts), 1, "{unread:?}");
    }
}

#[test]
fn an_unread_stretch_past_the_bound_keeps_the_alarm_and_pages_no_second_time() {
    let mut cell = served_cell(1);
    let mut parts = rounds(&mut cell, &[1], BOUND_TICKS + 5);
    let counts = |parts: &[ZonePart]| events(parts.last().unwrap(), Alarmed::Unserved);
    assert_eq!(counts(&parts), [5, 1]);
    let mut judged = 5;
    for unread in Unread::ALL {
        parts.extend((0..SERVED_TICKS + 10).map(|_| unread.round(&mut cell)));
        judged += unread.read() as u32;
        assert_eq!(counts(&parts), [judged, 1], "{unread:?}");
        parts.extend(rounds(&mut cell, &[1], 1));
        judged += 1;
    }
    assert_eq!(counts(&parts), [judged, 1]);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 1);
}

#[test]
fn a_warm_up_and_a_shard_with_no_record_run_no_clock() {
    let mut cell = served_cell(1);
    let mut listing = super::directory::listing(6, 2);
    listing.version = 9;
    cell.fixture.listing = Some(listing);
    cell.fixture.world.faults.volumes = true;
    cell.restart();
    let mut parts = rounds(&mut cell, &[1], BOUND_TICKS + 30);
    assert!(parts.iter().all(|part| part.flags.warm_up));
    assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
    cell.fixture.world.faults.volumes = false;
    let warmed = parts.len();
    publish(&mut cell, |cell, number| stopping(cell, number, &[1]));
    let tick = acted(&mut cell);
    let rows = &tick.survey.status().shards;
    assert_eq!(rows[1].state, ShardState::Initial);
    let counted = [0, 1].map(|at| rows[at].unserved.map(|held| held.counted_us));
    assert_eq!(counted, [Some(0), None]);
    parts.push(tick.part);
    parts.extend(rounds(&mut cell, &[1], 2 * BOUND_TICKS));
    fires_first_at(UNSERVED, &parts, warmed + BOUND_TICKS);
    assert_eq!(
        fired_on_parts(UNSERVED, &parts),
        1,
        "the shard with a record"
    );
}

#[test]
fn a_loop_paused_beside_an_unserved_shard_counts_one_fresh_window_for_the_pause() {
    let mut cell = served_cell(1);
    let mut parts = rounds(&mut cell, &[1], 2);
    let config = cell.bounds.config();
    let (tick_us, fresh_us) = (config.tick_us, cell.bounds.fresh_us());
    cell.now_us += 2 * cell.bounds.unserved_us();
    let back = parts.len();
    parts.extend(rounds(&mut cell, &[1], BOUND_TICKS));
    let ahead = 1 + (fresh_us / tick_us) as usize;
    fires_first_at(UNSERVED, &parts, back + BOUND_TICKS - ahead);
}

fn third(cell: &Cell, number: u32) -> Host {
    let (record, held) = (cell.shard(number), cell.volume(number));
    let named = |host: Host| host == record.owner || Some(host) == record.standby;
    let mut hosts = (1..=cell.fixture.hosts).map(host);
    let third = hosts.find(|&host| !named(host) && held.live(host).is_none());
    third.unwrap()
}

fn full(cell: &Cell, number: u32, host: Host) {
    use crate::failover::records::ERA;
    plant_volume(cell, number, |held| {
        while held.events.len() < MAX_EVENTS {
            held.push(EventKind::Detach, host, ERA).unwrap();
        }
    });
}

struct Fences {
    cell: Cell,
    stopped: Vec<u32>,
    parts: Vec<ZonePart>,
}

impl Fences {
    fn held() -> Self {
        let cell = served_cell(2);
        for number in [1, 2] {
            full(&cell, number, third(&cell, number));
        }
        Self {
            cell,
            stopped: Vec::new(),
            parts: Vec::new(),
        }
    }

    fn run(&mut self, nominated: &[u32], count: usize) {
        for _ in 0..count {
            let stopped = &self.stopped;
            publish(&mut self.cell, |cell, number| {
                let records = nominated.iter().map(|&fenced| cell.shard(fenced));
                let own = records.filter(|record| record.standby == Some(host(number)));
                let nominated = own.map(|record| nominating(&record, FRESH_US));
                nominated.chain(stopping(cell, number, stopped)).collect()
            });
            self.parts.push(acted(&mut self.cell).part);
        }
    }

    fn pages(&self) -> usize {
        fired_on_parts("fence-overdue", &self.parts)
    }
}

#[test]
fn a_second_shard_s_fence_past_its_bound_pages_beside_the_first_s_standing_alarm() {
    let mut fences = Fences::held();
    fences.run(&[1], 10);
    fences.run(&[1, 2], FENCE_TICKS - 10);
    assert_eq!(fences.pages(), 0);
    fences.run(&[1, 2], 2);
    assert_eq!(fences.pages(), 1, "the first shard's");
    fences.run(&[1, 2], 10);
    assert_eq!(fences.pages(), 2, "the second shard's, ten ticks behind");
    fences.run(&[1, 2], 40);
    assert_eq!(fences.pages(), 2, "no page of a standing alarm");
}

#[test]
fn a_fence_that_ends_on_the_tick_the_second_shard_s_begins_leaves_the_second_heard() {
    let mut fences = Fences::held();
    fences.run(&[1], 10);
    fences.run(&[1, 2], FENCE_TICKS);
    let (before, ends) = (fences.pages(), fences.parts.len());
    fences.run(&[2], 2);
    assert_eq!((before, fences.pages()), (1, 2));
    let rose = |at: usize| {
        let [now, last] = [at, at - 1].map(|at| fences.parts[at].events);
        let fence = slot(ALARMS, Alarmed::Fence);
        (
            now.alarms[fence] - last.alarms[fence],
            now.begun[fence] - last.begun[fence],
        )
    };
    let ticks = [ends - 1, ends, ends + 1].map(rose);
    assert_eq!(ticks, [(1, 0), (1, 0), (1, 1)], "one shard on each tick");
}

const HOUR: usize = 3_600 / 10;

#[test]
fn one_shard_s_standing_fence_alarm_pages_once_and_again_an_hour_behind_its_survey() {
    let mut fences = Fences::held();
    fences.run(&[1], FENCE_TICKS);
    assert_eq!(fences.pages(), 0);
    fences.cell.lag_us = S;
    fences.run(&[1], 1);
    fences.cell.lag_us = 0;
    fences.run(&[1], HOUR);
    assert_eq!(fences.pages(), 1, "the hour's last tick");
    fences.run(&[1], 1);
    assert_eq!(fences.pages(), 2, "an hour behind the first survey");
}

#[test]
fn a_shard_that_stays_unserved_pages_again_each_hour_and_an_unread_hour_pages_nobody() {
    let mut cell = served_cell(1);
    let mut parts = rounds(&mut cell, &[1], BOUND_TICKS + HOUR + 1);
    let last = BOUND_TICKS + HOUR;
    assert_eq!(fired_on_parts(UNSERVED, &parts[..last]), 1);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 2);
    parts.extend((0..HOUR + 10).map(|_| Unread::Record.round(&mut cell)));
    assert_eq!(fired_on_parts(UNSERVED, &parts), 2, "an unread hour");
    parts.extend(rounds(&mut cell, &[1], 1));
    assert_eq!(fired_on_parts(UNSERVED, &parts), 3, "the first judged tick");
}

#[test]
fn a_shard_whose_volume_reads_impaired_is_served_while_its_owner_serves() {
    use super::observe::{condition, volume};
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let mut cell = served_cell(1);
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(volume(1), impaired);
    let parts = rounds(&mut cell, &[], BOUND_TICKS + 10);
    let blocked = CLASSES.iter().position(|class| *class == Class::Blocked);
    assert_eq!(parts[BOUND_TICKS].classes[blocked.unwrap()], 1);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
}

#[test]
fn a_foreign_name_on_the_active_volume_is_the_row_s_blocker_where_the_plan_gave_none() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    use super::observe::{condition, error, volume};
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    for (listed, wide, ticks, expected) in [
        (None, false, 1, Blocker::ForeignVolume),
        (None, true, 1, Blocker::ForeignVolume),
        (Some(impaired), false, 1, Blocker::VolumeImpaired),
        (Some(error()), false, 2, Blocker::ForeignVolume),
    ] {
        let mut cell = served_cell(1);
        plant_volume(&cell, 1, |held| held.shard = Some(shard(9)));
        if wide {
            chain_ending_at(&cell, NARROW_END + 1);
        }
        assert_eq!(cell.shard(1).storable(), !wide);
        if let Some(listed) = listed {
            cell.fixture.world.volume(volume(1), listed);
        }
        rounds(&mut cell, &[1], ticks - 1);
        let tick = ticked(&mut cell, &[1]);
        let row = tick.survey.status().shards[0];
        assert_eq!(row.blocker, Some(expected), "{:?}", row.state);
        let replacing = matches!(row.state, ShardState::Replacing { .. });
        assert_eq!(replacing, ticks == 2, "{:?}", row.state);
        let calls = cell.fixture.world.provider.calls;
        assert_eq!((super::replace::receipt(&cell, 1), calls), (None, 0));
        let foreign = tick.part.blockers[Blocker::ForeignVolume.position()];
        assert_eq!(foreign, u32::from(expected == Blocker::ForeignVolume));
    }
}

#[test]
fn a_foreign_name_takes_the_place_of_a_cause_that_keeps_a_standby_out_and_of_no_other_blocker() {
    use super::survey::{records, volume_record};
    use crate::failover::standbys::Closed;
    use crate::failover::zone_loop::plan::{ShardPlan, Unit};
    const WHY_NO_STANDBY_ENROLLS: [Blocker; 7] = [
        Blocker::CensusFull,
        Blocker::NoEligibleHost,
        Blocker::AttachClosed,
        Blocker::Headroom,
        Blocker::OwnerNotReady,
        Blocker::Placement,
        Blocker::PerHostCap,
    ];
    const HOLDS_THE_OWNER_OR_ASKS_AN_OPERATOR: [Blocker; 7] = [
        Blocker::RecordedHolderHold,
        Blocker::DeviceFailureHold,
        Blocker::VolumeImpaired,
        Blocker::CorrelatedHold,
        Blocker::RetirementRequested,
        Blocker::ReplacementExhausted,
        Blocker::RestartHeld,
    ];
    const OUTSIDE_BOTH_REASONS: [(Blocker, bool); 9] = [
        (Blocker::StandbySilent, true),
        (Blocker::ControlPlaneUnavailable, false),
        (Blocker::StoreUnavailable, false),
        (Blocker::LossUnconfirmed, false),
        (Blocker::SelfSuspect, false),
        (Blocker::QuorumUnreachable, false),
        (Blocker::StandbyStalled, true),
        (Blocker::MoveBound, false),
        (Blocker::OwnerRetired, true),
    ];
    let mut rows: Vec<(Option<Blocker>, bool)> = vec![(None, true)];
    rows.extend(WHY_NO_STANDBY_ENROLLS.map(|blocker| (Some(blocker), true)));
    rows.extend(HOLDS_THE_OWNER_OR_ASKS_AN_OPERATOR.map(|blocker| (Some(blocker), false)));
    rows.extend(OUTSIDE_BOTH_REASONS.map(|(blocker, yields)| (Some(blocker), yields)));
    for blocker in Blocker::ALL {
        let listed = rows.iter().filter(|(row, _)| *row == Some(blocker));
        let once = usize::from(blocker != Blocker::ForeignVolume);
        assert_eq!(listed.count(), once, "{blocker:?}");
    }
    let mut records = records(1, crate::storage::store_tests::OWNER, None, volume_record());
    records.active.shard = Some(shard(9));
    for (blocker, yields) in rows {
        let mut plan = ShardPlan {
            shard: shard(1),
            state: ShardState::Closed,
            blocker,
            target: None,
            protected: false,
            closed: Some(Closed::PairCap),
            unit: Unit::Absent,
            limit: None,
        };
        plan.name_foreign(&records);
        let expected = match yields {
            true => (Some(Blocker::ForeignVolume), None),
            false => (blocker, Some(Closed::PairCap)),
        };
        assert_eq!((plan.blocker, plan.closed), expected, "{blocker:?}");
    }
}

#[test]
fn control_a_row_over_the_count_of_a_standing_alarm_misses_the_second_shard() {
    use crate::failover::report::alarm_tests::{catalog, row, row_fired_on_parts};
    let mut fences = Fences::held();
    fences.run(&[1], 10);
    fences.run(&[1, 2], FENCE_TICKS + 20);
    assert_eq!(fences.pages(), 2);
    let mut standing = row(&catalog(), "fence-overdue");
    standing["signal"] = "zones.events.alarms.fence".into();
    standing.as_object_mut().unwrap().remove("again");
    let pages = row_fired_on_parts(&standing, &fences.parts);
    assert_eq!(pages, 1, "a standing count fires once for two shards");
}

#[test]
fn a_foreign_name_at_the_pair_cap_takes_the_place_of_the_closed_attach_and_of_its_cause() {
    use crate::failover::evidence::Pair;
    use crate::failover::records::ERA;
    use crate::failover::standbys::Closed;
    for foreign in [false, true] {
        let mut config = super::config::config_of(8);
        config.owner.registrant_max = 3;
        let mut cell = served(Cell::with(12, 1, true, config.validate().unwrap()));
        cell.drops = false;
        let record = cell.shard(1);
        let (third, bounds) = (third(&cell, 1), *cell.bounds.bounds());
        plant_volume(&cell, 1, |held| {
            let attach = held.push(EventKind::Attach, third, ERA).unwrap();
            let pair = Pair {
                key: held.attach_key(third).unwrap(),
                ..crate::failover::evidence_tests::pair(third.get() as u8, 1, 1)
            };
            *held = held.enroll(third, pair, &bounds).unwrap().unwrap();
            let entry = held.events.iter_mut().find(|event| event.seq == attach);
            let entry = entry.unwrap();
            entry.kind = EventKind::Ended;
            entry.instance = Some(super::directory::instance(third.get()));
            assert_eq!(held.pairs.len(), bounds.pair_cap());
            held.shard = if foreign { Some(shard(9)) } else { held.shard };
        });
        cell.drain(third);
        cell.lose(record.standby.unwrap().get());
        let part = rounds(&mut cell, &[1], 40).pop().unwrap();
        let blocked = |blocker: Blocker| part.blockers[blocker.position()];
        let read = (
            blocked(Blocker::AttachClosed),
            part.attaches.closed[closed_at(Closed::PairCap)],
            part.attaches.closed.iter().sum::<u32>(),
            blocked(Blocker::ForeignVolume),
        );
        let expected = if foreign { (0, 0, 0, 1) } else { (1, 1, 1, 0) };
        assert_eq!(read, expected, "foreign {foreign}");
    }
}

/// The sole owner seals the serving entry after `change` modifies it. `sealed_with` returns the zone's parts through
/// `BOUND_TICKS`.
fn sealed_with(change: impl Fn(&mut VolumeEntry)) -> Vec<ZonePart> {
    let mut cell = served_cell(1);
    let mut parts = Vec::new();
    for _ in 0..=BOUND_TICKS {
        publish(&mut cell, |cell, number| {
            let mut served = cell.fixture.serves(number);
            served.iter_mut().for_each(&change);
            served
        });
        parts.push(acted(&mut cell).part);
    }
    parts
}

#[test]
fn an_owner_that_withholds_every_get_keeps_its_class_and_pages_at_the_bound() {
    let parts = sealed_with(|entry| entry.withheld = true);
    fires_first_at(UNSERVED, &parts, BOUND_TICKS);
    let served = CLASSES.iter().position(|class| *class == Class::Served);
    assert_eq!(parts[BOUND_TICKS].classes[served.unwrap()], 1);
}

#[test]
fn an_entry_in_phase_serving_that_names_no_serving_state_counts_as_unserved() {
    let parts = sealed_with(|entry| {
        assert_eq!(entry.phase, Some(Phase::Serving));
        entry.serving = None;
    });
    fires_first_at(UNSERVED, &parts, BOUND_TICKS);
}

#[test]
fn an_entry_in_state_serving_that_a_refusal_or_a_hold_denies_counts_as_unserved() {
    let denied: [fn(&mut VolumeEntry); 2] = [
        |entry| entry.refusal = Some(Refusal::ReportTimeout),
        |entry| entry.hold = Some(Hold::Held),
    ];
    for deny in denied {
        let parts = sealed_with(|entry| {
            deny(entry);
            let read = (entry.serving, entry.withheld);
            assert_eq!(read, (Some(State::Serving), false));
        });
        fires_first_at(UNSERVED, &parts, BOUND_TICKS);
    }
}

#[test]
fn a_count_equal_to_the_bound_pages_nobody_and_the_tick_behind_it_pages() {
    let mut cell = served_cell(1);
    let mut parts = rounds(&mut cell, &[1], 1);
    cell.now_us += 3 * S;
    parts.extend(rounds(&mut cell, &[1], BOUND_TICKS - 2));
    let tick = ticked(&mut cell, &[1]);
    let counted = clock(&tick).map(|held| (held.counted_us, held.past));
    assert_eq!(counted, Some((cell.bounds.unserved_us(), false)));
    parts.push(tick.part);
    parts.extend(rounds(&mut cell, &[1], 1));
    fires_first_at(UNSERVED, &parts, BOUND_TICKS);
}

#[test]
fn an_owner_s_report_unread_on_every_other_survey_keeps_the_page_to_the_first_read_past_the_bound()
{
    let mut cell = served_cell(1);
    let mut parts = Vec::new();
    for _ in 0..60 {
        parts.push(round(&mut cell, &[1]));
        parts.push(Unread::OwnerReport.round(&mut cell));
    }
    fires_first_at(UNSERVED, &parts, 2 * 55);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 1);
}

#[test]
fn a_shard_served_on_every_other_survey_pages_at_twice_the_bound() {
    let mut cell = served_cell(1);
    let mut parts = Vec::new();
    for _ in 0..BOUND_TICKS + 20 {
        parts.push(round(&mut cell, &[1]));
        parts.push(round(&mut cell, &[]));
    }
    fires_first_at(UNSERVED, &parts, 2 * BOUND_TICKS);
    assert_eq!(fired_on_parts(UNSERVED, &parts), 1);
}

#[test]
fn an_unread_survey_joins_no_run_of_served_surveys_and_breaks_none() {
    for unread in [Unread::Record, Unread::OwnerReport] {
        let mut cell = served_cell(1);
        rounds(&mut cell, &[1], 5);
        rounds(&mut cell, &[], 15);
        unread.round(&mut cell);
        rounds(&mut cell, &[], 14);
        let held = clock(&unread.ticked(&mut cell)).unwrap();
        assert_eq!(held.counted_us, 40 * S, "{unread:?}: 29 served");
        assert_eq!((held.past, held.judged), (false, false), "{unread:?}");
        assert_eq!(clock(&ticked(&mut cell, &[])), None, "{unread:?}: 30");
    }
}

#[test]
fn a_shard_that_leaves_the_directory_and_returns_counts_from_zero() {
    let mut cell = served_cell(1);
    rounds(&mut cell, &[1], 100);
    let mut counted = Vec::new();
    for (version, shards) in [(20, 0), (21, 1)] {
        let mut listing = super::directory::listing(6, shards);
        listing.version = version;
        cell.fixture.listing = Some(listing);
        let tick = ticked(&mut cell, &[1]);
        let rows = &tick.survey.status().shards;
        assert_eq!(rows.len(), shards as usize);
        counted.extend(rows.iter().map(|row| row.unserved.unwrap().counted_us));
    }
    assert_eq!(counted, [0]);
}

/// The tick and the report period are 80 s. A report is silent past 6 * 80 = 480 s, and the bound is
/// 63 + 900 + 2 * 480 = 1923 s, so 24 ticks count 1920 s inside it and 25 ticks count 2000 s past it. The owner's host
/// has ended, and the loop refuses its report from tick 0 on. The last report that the loop accepted is 480 s old at
/// tick 5 and 560 s old at tick 6, where the clock starts, so the page fires at tick 31. Each row gives tick 32 another
/// directory. From tick 33 on the directory lists the shard, whose record names its standby as the owner, and that
/// owner serves at tick 33 and on no later tick.
///
/// A directory that leaves the shard out ends its clock and its alarm: the second outage counts from tick 34, and its
/// own alarm begins at tick 59, 28 ticks behind the first page. Behind a directory that does not read, and behind one
/// that lists the shard, the count is past the bound at tick 34 already, and the first alarm stands.
#[test]
fn an_outage_behind_a_directory_that_leaves_the_shard_out_begins_an_alarm_of_its_own() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Next {
        LeavesOut,
        Unread,
        Lists,
    }
    const PAGED: usize = 6 + 25;
    const BACK: usize = PAGED + 2;
    const AGAIN: usize = BACK + 1 + 25;
    const READ: [usize; 6] = [PAGED - 1, PAGED, BACK, BACK + 1, AGAIN - 1, AGAIN];
    // The alarms and the beginnings at each tick of `READ`, then the pages.
    #[rustfmt::skip]
    let rows = [
        (Next::LeavesOut, [[0, 0], [1, 1], [1, 1], [1, 1], [1, 1], [2, 2]], 2),
        (Next::Unread, [[0, 0], [1, 1], [1, 1], [2, 1], [26, 1], [27, 1]], 1),
        (Next::Lists, [[0, 0], [1, 1], [2, 1], [3, 1], [27, 1], [28, 1]], 1),
    ];
    for (next, expected, pages) in rows {
        let mut config = super::config::config_of(8);
        (config.tick_us, config.report_period_us) = (80 * S, 80 * S);
        let mut cell = served(Cell::with(6, 1, true, config.validate().unwrap()));
        let owner = cell.shard(1).owner;
        cell.lose(owner.get());
        let mut parts = Vec::new();
        for at in 0..=AGAIN {
            // `acted` advances `now_us` by 10 s, and this zone's tick is 80 s.
            cell.now_us += 70 * S;
            cell.fixture.world.reports.get_mut(&owner).unwrap()[5] += 1;
            if at == PAGED + 1 || at == BACK {
                let listing = cell.fixture.listing.as_mut().unwrap();
                let out = at != BACK && next == Next::LeavesOut;
                let shards = (!out).then(|| super::directory::shard_entry(1));
                listing.version += 1;
                listing.shards = shards.into_iter().collect();
            }
            if at == BACK {
                plant_shard(&cell, 1, |record| {
                    record.owner = record.standby.take().unwrap();
                    record.attempts += 1;
                });
            }
            let stopped: &[u32] = if at > BACK { &[1] } else { &[] };
            let tick = match next == Next::Unread && at == PAGED + 1 {
                true => Unread::Directory.ticked(&mut cell),
                false => ticked(&mut cell, stopped),
            };
            parts.push(tick.part);
        }
        let counts = READ.map(|at| events(&parts[at], Alarmed::Unserved));
        assert_eq!(counts, expected, "{next:?}, ticks {READ:?}");
        fires_first_at(UNSERVED, &parts, PAGED);
        assert_eq!(fired_on_parts(UNSERVED, &parts), pages, "{next:?}");
    }
}

#[test]
fn a_shard_whose_owner_the_directory_leaves_out_pages_at_the_bound() {
    let mut cell = served_cell(1);
    let owner = cell.shard(1).owner;
    let mut listing = super::directory::listing(6, 1);
    listing.version = 9;
    listing.hosts.retain(|entry| entry.host != owner);
    cell.fixture.listing = Some(listing);
    cell.restart();
    let mut parts = Vec::new();
    for _ in 0..2 * BOUND_TICKS {
        publish(&mut cell, |_, _| Vec::new());
        let directory = Ok(cell.fixture.directory());
        let tick = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
        cell.after_actuate();
        parts.push(tick.part);
    }
    let warmed = parts.iter().position(|part| !part.flags.warm_up);
    fires_first_at(UNSERVED, &parts, warmed.unwrap() + BOUND_TICKS);
}

#[test]
fn a_zone_whose_every_host_is_lost_pages_for_each_shard_at_the_bound() {
    let mut cell = served_cell(2);
    for number in 1..=cell.fixture.hosts {
        cell.lose(number);
    }
    let lost = |tick: &Tick| {
        let hosts = &tick.survey.observation().zone.as_ref().unwrap().hosts;
        hosts.iter().all(|held| held.verdict == HostEvidence::Lost)
    };
    let (mut parts, mut first) = (Vec::new(), None);
    for at in 0..2 * BOUND_TICKS {
        let tick = ticked(&mut cell, &[]);
        first = first.or(lost(&tick).then_some(at));
        parts.push(tick.part);
    }
    let first = first.expect("every host reads lost");
    assert!(
        (FRESH_TICKS..=2 * FRESH_TICKS + 1).contains(&first),
        "{first}"
    );
    fires_first_at(UNSERVED, &parts, first + BOUND_TICKS);
    assert_eq!(events(&parts[first + BOUND_TICKS], Alarmed::Unserved)[1], 2);
}

#[test]
fn a_zone_whose_every_host_is_silent_beside_a_running_instance_runs_no_clock() {
    let mut cell = served_cell(1);
    cell.silent = (1..=cell.fixture.hosts).collect();
    let mut parts = Vec::new();
    for at in 0..250 {
        let tick = ticked(&mut cell, &[]);
        assert_eq!(clock(&tick), None, "tick {at}");
        assert_eq!(events(&tick.part, Alarmed::Unserved), [0, 0], "tick {at}");
        parts.push(tick.part);
    }
    assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
}

fn served_by(cell: &Cell, number: u64, owner: Host) -> Vec<VolumeEntry> {
    let own = stopping(cell, number, &[1]).into_iter();
    let own = own.filter(|_| host(number) == owner);
    own.map(|mut entry| {
        (entry.phase, entry.serving) = (Some(Phase::Serving), Some(State::Serving));
        entry
    })
    .collect()
}

#[test]
fn a_shard_whose_volume_record_does_not_read_pages_at_the_bound_once_its_owner_s_host_is_gone() {
    let mut cell = served_cell(1);
    let record = cell.shard(1);
    let unread = Some(Key::Volume(record.active));
    let mut parts = Vec::new();
    for at in 0..2 * BOUND_TICKS {
        cell.faults.borrow_mut().unread = unread;
        publish(&mut cell, |cell, number| {
            served_by(cell, number, record.owner)
        });
        let tick = acted(&mut cell);
        assert_eq!(clock(&tick), None, "tick {at}");
        parts.push(tick.part);
    }
    cell.lose(record.owner.get());
    let (lost, mut first) = (parts.len(), None);
    for at in lost..lost + 2 * BOUND_TICKS {
        cell.faults.borrow_mut().unread = unread;
        publish(&mut cell, |_, _| Vec::new());
        let tick = acted(&mut cell);
        first = first.or(clock(&tick).map(|_| at));
        parts.push(tick.part);
    }
    let first = first.expect("the clock behind the loss of the owner's host");
    assert!((FRESH_TICKS..=2 * FRESH_TICKS + 1).contains(&(first - lost)));
    fires_first_at(UNSERVED, &parts, first + BOUND_TICKS);
}

/// The loop refuses each report of the owner for its schema. Beside the running host a refused report stops the clock.
/// The host ends behind 218 refused ticks of 10 s, and its last accepted report is then older than the silent window of
/// 60 s, so the host is gone at tick 218 already. The bound of 1083 s passes 109 ticks behind it, at tick 327.
#[test]
fn a_shard_whose_owner_s_last_report_is_refused_pages_at_the_bound_once_its_host_is_gone() {
    let mut cell = served_cell(1);
    let owner = cell.shard(1).owner;
    let mut parts = Vec::new();
    for at in 0..2 * BOUND_TICKS {
        publish(&mut cell, |_, _| Vec::new());
        cell.fixture.world.reports.get_mut(&owner).unwrap()[5] += 1;
        let tick = acted(&mut cell);
        assert_eq!(clock(&tick), None, "tick {at}");
        parts.push(tick.part);
    }
    cell.lose(owner.get());
    let (lost, mut first) = (parts.len(), None);
    for at in lost..lost + 2 * BOUND_TICKS {
        publish(&mut cell, |_, _| Vec::new());
        let tick = acted(&mut cell);
        let hosts = &tick.survey.observation().zone.as_ref().unwrap().hosts;
        let held = hosts.iter().find(|held| held.entry.host == owner).unwrap();
        let gone = held.verdict == HostEvidence::Lost && held.down;
        first = first.or(gone.then_some(at));
        parts.push(tick.part);
    }
    assert_eq!(cell.shard(1).owner, owner);
    assert_eq!(first, Some(218), "the owner's host reads lost and down");
    fires_first_at(UNSERVED, &parts, 327);
}

/// The loop refuses each report of the owner, whose instance runs with its status checks impaired. Each row gives the
/// tick of the first impaired listing, that of the first refused report and that from which on the host reads lost and
/// answers no probe: the checks then read impaired for 180 s, and the last report that the loop accepted is older than
/// 60 s. Such an owner can still serve, so no survey counts for its shard.
#[test]
fn an_owner_refused_beside_an_impaired_instance_pages_nobody_behind_the_dwell_and_the_silence() {
    use crate::failover::zone_loop::evidence::StatusCheck;
    for (impaired, refused, first) in [(20, 0, 38), (0, 20, 26)] {
        let mut cell = served_cell(1);
        let owner = cell.shard(1).owner;
        let mut parts = Vec::new();
        for at in 0..=first + BOUND_TICKS {
            if at == impaired {
                let own = crate::failover::sim::instance(owner.get());
                let mut listed = cell.fixture.world.instances.iter_mut();
                let listed = listed.find(|listed| listed.instance == own).unwrap();
                listed.instance_check = StatusCheck::Impaired;
            }
            publish(&mut cell, |_, _| Vec::new());
            if at >= refused {
                cell.fixture.world.reports.get_mut(&owner).unwrap()[5] += 1;
            }
            let tick = acted(&mut cell);
            let hosts = &tick.survey.observation().zone.as_ref().unwrap().hosts;
            let held = hosts.iter().find(|held| held.entry.host == owner).unwrap();
            let lost = held.verdict == HostEvidence::Lost && held.down;
            let read = (lost, clock(&tick));
            let expected = (at >= first, None);
            assert_eq!(read, expected, "impaired from {impaired}, tick {at}");
            parts.push(tick.part);
        }
        assert_eq!(cell.shard(1).owner, owner);
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
    }
}

/// The owner's instance has ended and no read of its report gets an answer. A directory that retires the host proves its
/// loss by itself, and the loss of an active host needs reads that answer. A read with no answer shows nothing of the
/// owner, so no survey counts for the shard in either state.
#[test]
fn a_host_whose_instance_has_ended_pages_nobody_where_no_read_of_its_report_gets_an_answer() {
    for retired in [true, false] {
        let mut cell = served_cell(1);
        let owner = cell.shard(1).owner;
        if retired {
            cell.list(owner, DirectoryState::Retired);
        }
        cell.lose(owner.get());
        cell.fixture.world.faults.reports.insert(owner);
        let mut parts = Vec::new();
        for at in 0..2 * BOUND_TICKS {
            publish(&mut cell, |_, _| Vec::new());
            let tick = acted(&mut cell);
            let hosts = &tick.survey.observation().zone.as_ref().unwrap().hosts;
            let held = hosts.iter().find(|held| held.entry.host == owner).unwrap();
            let lost = held.verdict == HostEvidence::Lost;
            assert_eq!((lost, held.down), (retired, true), "tick {at}");
            assert_eq!(clock(&tick), None, "retired {retired}, tick {at}");
            parts.push(tick.part);
        }
        assert_eq!(cell.shard(1).owner, owner);
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
    }
}

/// The directory retires the owner's host, its instance has ended, and its last accepted report stays fresh for three
/// ticks. A read of its report gets no answer, or returns one of two older reports in turn: the loop refuses each as a
/// repeat and marks the read as unanswered, since its tag is not that of the refusal before it. Through 113 such ticks,
/// one bound and the fresh window, no clock runs. Ten reads that the loop refuses for the schema run the clock to 90 s,
/// 109 reads with no answer leave it there, and the next refused read adds one fresh window of 30 s.
#[test]
fn a_retired_owner_whose_instance_is_down_runs_no_clock_on_a_read_that_gets_no_answer() {
    const REFUSED: usize = FRESH_TICKS + BOUND_TICKS + 1;
    const STANDS: usize = REFUSED + 10;
    const AGAIN: usize = STANDS + BOUND_TICKS;
    for repeated in [false, true] {
        let mut cell = served_cell(1);
        let owner = cell.shard(1).owner;
        let sealed = [(); 3].map(|()| {
            round(&mut cell, &[]);
            cell.fixture.world.reports[&owner].clone()
        });
        let mut later = sealed[2].clone();
        later[5] += 1;
        cell.list(owner, DirectoryState::Retired);
        cell.lose(owner.get());
        let mut parts = Vec::new();
        for at in 0..=AGAIN {
            let refused = (REFUSED..STANDS).contains(&at) || at == AGAIN;
            let read = if refused { &later } else { &sealed[at % 2] };
            cell.fixture.world.reports.insert(owner, read.clone());
            cell.fixture.world.faults.reports.clear();
            if !refused && !repeated {
                cell.fixture.world.faults.reports.insert(owner);
            }
            let tick = ticked(&mut cell, &[]);
            let hosts = &tick.survey.observation().zone.as_ref().unwrap().hosts;
            let held = hosts.iter().find(|held| held.entry.host == owner).unwrap();
            let host = (held.verdict, held.instance_down, held.answered);
            assert_eq!(host, (HostEvidence::Lost, true, refused), "tick {at}");
            let seconds = match at {
                0..REFUSED => None,
                REFUSED..STANDS => Some((at - REFUSED) as u64 * 10),
                STANDS..AGAIN => Some(90),
                _ => Some(90 + 30),
            };
            let counted = seconds.map(|seconds| Unserved {
                counted_us: seconds * S,
                past: false,
                judged: refused,
            });
            assert_eq!(clock(&tick), counted, "repeated {repeated}, tick {at}");
            parts.push(tick.part);
        }
        assert_eq!(cell.shard(1).owner, owner);
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
    }
}

/// Behind the page the owner seals one report that reads served, and then its instance ends. Up to `ANSWERED`, where a
/// read answers that no report stands, the loop refuses each report of the owner or each read of it gets no answer. A
/// retired host is gone once its last report is older than the fresh window, so behind refused reports each survey from
/// `GONE` on raises the alarm, which stands and begins once. On a read with no answer the clock stands still, be the host
/// retired or active, so no survey raises the alarm on the 30 ticks behind `BOUND_TICKS`, and the answered read begins
/// it again.
#[test]
fn one_serving_report_ahead_of_the_end_of_a_retired_owner_s_host_begins_no_second_alarm_behind_refused_reports()
 {
    // Ticks 109, 110, 114 and 140. The report of tick 110 stays fresh for three ticks.
    const SERVED: usize = BOUND_TICKS + 1;
    const GONE: usize = SERVED + FRESH_TICKS + 1;
    const ANSWERED: usize = BOUND_TICKS + SERVED_TICKS + 1;
    let (retired, active) = (DirectoryState::Retired, DirectoryState::Active);
    for (state, refused, raised, begun) in [
        (retired, true, GONE, 1),
        (retired, false, ANSWERED, 2),
        (active, false, ANSWERED, 2),
    ] {
        let mut cell = served_cell(1);
        let owner = cell.shard(1).owner;
        let mut parts = rounds(&mut cell, &[1], SERVED);
        parts.extend(rounds(&mut cell, &[], 1));
        let counts = [BOUND_TICKS - 1, BOUND_TICKS, SERVED];
        let counts = counts.map(|at| events(&parts[at], Alarmed::Unserved));
        assert_eq!(counts, [[0, 0], [1, 1], [1, 1]], "alarms and beginnings");
        cell.list(owner, state);
        cell.lose(owner.get());
        if !refused {
            cell.fixture.world.faults.reports.insert(owner);
        }
        for at in SERVED + 1..=ANSWERED {
            cell.fixture.world.reports.get_mut(&owner).unwrap()[5] += 1;
            if at == ANSWERED {
                cell.fixture.world.faults.reports.clear();
                cell.fixture.world.reports.remove(&owner);
            }
            let tick = ticked(&mut cell, &[]);
            let alarms = 1 + (at + 1).saturating_sub(raised) as u32;
            let expected = [alarms, if at < ANSWERED { 1 } else { begun }];
            let counts = events(&tick.part, Alarmed::Unserved);
            let row = format!("{state:?}, refused {refused}, tick {at}");
            assert_eq!(counts, expected, "{row}");
            parts.push(tick.part);
        }
        assert_eq!(cell.shard(1).owner, owner);
        assert_eq!(fired_on_parts(UNSERVED, &parts) as u32, begun, "{state:?}");
    }
}

/// A host that the directory retires reads lost from the first tick on, and its instance runs with its status checks
/// impaired from that tick, for 180 s at tick 18. The loop accepts the owner's last report at tick 19. Each later read
/// fails on the ticks of `failed` and is refused on every other, and a refusal leaves the loop's answered time running.
/// The host answers no probe from `first` on: with no failed read the silence and the answered time are 60 s at tick 25
/// and 70 s at tick 26, and behind the failed read of tick 30 the answered time alone is 60 s at tick 36 and 70 s at
/// tick 37. Its owner can still serve, so no survey counts for the shard while the loop refuses the report. From
/// `answered` on each read answers that no report stands, and the shard counts by the impaired checks alone: its
/// volume's record does not read there.
#[test]
fn a_retired_host_beside_an_impaired_instance_pages_nobody_while_its_report_is_refused() {
    use crate::failover::zone_loop::evidence::StatusCheck;
    const REFUSED: usize = 20;
    for (failed, first) in [(REFUSED..REFUSED, 26), (REFUSED..31, 37)] {
        let mut cell = served_cell(1);
        let owner = cell.shard(1).owner;
        cell.list(owner, DirectoryState::Retired);
        let own = crate::failover::sim::instance(owner.get());
        let mut listed = cell.fixture.world.instances.iter_mut();
        let listed = listed.find(|listed| listed.instance == own).unwrap();
        listed.instance_check = StatusCheck::Impaired;
        let mut parts = Vec::new();
        let answered = first + BOUND_TICKS + 1;
        for at in 0..answered + 2 {
            publish(&mut cell, |_, _| Vec::new());
            if at >= answered {
                cell.fixture.world.reports.remove(&owner);
                cell.faults.borrow_mut().unread = Some(Key::Volume(cell.shard(1).active));
            } else if at >= REFUSED {
                cell.fixture.world.reports.get_mut(&owner).unwrap()[5] += 1;
            }
            cell.fixture.world.faults.reports.clear();
            if failed.contains(&at) {
                cell.fixture.world.faults.reports.insert(owner);
            }
            let tick = acted(&mut cell);
            let hosts = &tick.survey.observation().zone.as_ref().unwrap().hosts;
            let held = hosts.iter().find(|held| held.entry.host == owner).unwrap();
            let counted = clock(&tick).map(|held| held.counted_us);
            let runs = at.checked_sub(answered).map(|ticks| ticks as u64 * 10 * S);
            let read = (held.verdict, held.down, counted);
            let expected = (HostEvidence::Lost, at >= first, runs);
            assert_eq!(read, expected, "failed {failed:?}, tick {at}");
            parts.push(tick.part);
        }
        assert_eq!(cell.shard(1).owner, owner);
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
    }
}

/// No read of a host's report gets an answer, as in a service with no source of host reports. The directories ahead of
/// `LISTED` list no host, so that source reads complete there. Those behind it list the host under the owner's number,
/// whose instance has ended, as `state`. The shard's live attach entry names that instance, or one that no directory of
/// the zone lists, as in the table of another fleet. Over that table the loop's hold stays on. No clock runs ahead of a
/// read that answers, whosever the table is, and behind one the clock runs over the other fleet's table as well.
#[test]
fn with_no_report_source_no_clock_runs_whosever_the_store_table_is() {
    const LISTED: usize = 5;
    let (retired, active) = (DirectoryState::Retired, DirectoryState::Active);
    for (foreign, state) in [(false, retired), (false, active), (true, retired)] {
        let mut cell = Cell::new(6, 1);
        let owner = cell.shard(1).owner;
        let bound = if foreign { 900 } else { owner.get() };
        plant_volume(&cell, 1, |held| {
            let attach = held.events.last_mut().unwrap();
            attach.instance = Some(crate::failover::sim::instance(bound));
        });
        cell.fixture.world.faults.reports = (1..=cell.fixture.hosts).map(host).collect();
        cell.lose(owner.get());
        let listing = cell.fixture.listing.as_mut().unwrap();
        let mut hosts = std::mem::take(&mut listing.hosts);
        let mut parts = Vec::new();
        for at in 0..=LISTED + BOUND_TICKS {
            if at == LISTED {
                let listing = cell.fixture.listing.as_mut().unwrap();
                listing.hosts = std::mem::take(&mut hosts);
                cell.list(owner, state);
            }
            let tick = acted(&mut cell);
            let read = (clock(&tick), tick.part.flags.warm_up);
            let expected = (None, foreign || at < LISTED);
            assert_eq!(read, expected, "foreign {foreign}, {state:?}, tick {at}");
            parts.push(tick.part);
        }
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
        if foreign {
            // The reports read from here on, and the owner's names a start of the shard that serves nobody.
            cell.fixture.world.faults.reports.clear();
            cell.silent.clear();
            for at in 0..5 {
                let tick = ticked(&mut cell, &[1]);
                let counted = clock(&tick).map(|held| held.counted_us);
                assert_eq!(counted, Some(at * 10 * S), "read tick {at}");
                assert!(tick.part.flags.warm_up, "read tick {at}");
            }
        }
    }
}

/// Has each read of `host`'s report return one that the loop refuses for its schema.
fn refuse(cell: &mut Cell, host: Host) {
    cell.fixture.publish(host.get(), &[]);
    cell.fixture.world.reports.get_mut(&host).unwrap()[5] += 1;
    cell.fixture.world.faults.reports.remove(&host);
}

/// Plants a loss receipt of shard 1 whose record format is above every format that this build decodes.
fn later_receipt(cell: &Cell) {
    let evidence = (cell.shard(1).active, Health::Lost);
    let receipt = reconciler(cell.store())
        .replacement(&StandbyGate::qualified(), shard(1), evidence, 0, layout())
        .unwrap();
    let mut bytes = receipt.unwrap().value().encode();
    // Bytes 4..6 encode the record format in big-endian order.
    bytes[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    overwrite(cell.store(), Key::Replacement(shard(1)), bytes);
}

/// The loop refuses the report of shard 1's owner for its schema, and no read of another host's report gets an answer.
/// From `LISTED` on the directory lists shard 1 and, as retired, its owner, whose instance has ended. `Ahead` is what the
/// directories before it show of the store table, and `Held` is what shard 1's records hold. An instance that shard 1's
/// live attach entry binds is its owner's in the rows of `Ahead::Foreign`, and one that no directory lists, as in the
/// table of another fleet, in the others. `unread` names a key that does not read and its ticks. `reads` is
/// `Observation::records_foreign` on the ticks ahead of `TIED`, on those from `TIED` to `LISTED`, at `LISTED` and on every
/// tick behind it. `starts` is the clock's first tick: its page fires at the bound behind that tick, and a row with no
/// such tick has no clock and no page.
#[test]
fn the_last_reading_of_the_table_as_foreign_holds_the_clock_of_a_retired_owner_whose_report_is_refused()
 {
    const TIED: usize = 2;
    const LISTED: usize = 5;
    const LAST: usize = LISTED + 1 + BOUND_TICKS;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Ahead {
        /// No host, and a shard with no record: no binding reads.
        Nothing,
        /// No host, and shard 1, whose binding, where it has one, names an instance that the directory does not list.
        Foreign,
        /// Shard 2, whose binding names its owner's instance: the hosts are listed from `TIED` on.
        Own,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Held {
        /// The live attach entry of the active volume's record binds an instance.
        Bound,
        /// Every record decodes, and that entry binds no instance.
        Unbound,
        /// The active volume's record holds bytes that do not decode, from the start on.
        Undecoded,
        /// As `Bound`, and at `LISTED` a replacement receipt arrives in a format that this build does not decode.
        LaterReceipt,
    }
    let (absent, record) = (Key::Shard(shard(9)), Key::Shard(shard(1)));
    let census = Key::Standbys(super::observe::ZONE);
    let active = Key::Volume(Cell::new(6, 1).shard(1).active);
    let on = |key, tick| Some((key, tick..=tick));
    let behind = |key, tick| Some((key, tick..=LAST));
    // Whether the table reads as another fleet's.
    let (none, no, yes) = (None, Some(false), Some(true));
    #[rustfmt::skip]
    let rows = [
        (Ahead::Nothing, Held::Bound, None, [none, none, yes, yes], None),
        (Ahead::Nothing, Held::Bound, on(absent, LISTED - 1), [none, none, yes, yes], None),
        (Ahead::Nothing, Held::Bound, on(record, LISTED), [none, none, none, yes], None),
        (Ahead::Nothing, Held::Bound, on(census, LISTED), [none, none, none, yes], None),
        // A read that fails and a record that does not decode are no reading of the table, so they start no clock.
        (Ahead::Nothing, Held::Bound, on(active, LISTED), [none, none, none, yes], None),
        (Ahead::Nothing, Held::Bound, behind(active, LISTED), [none; 4], None),
        (Ahead::Nothing, Held::Undecoded, None, [none; 4], None),
        (Ahead::Foreign, Held::Bound, None, [yes, yes, no, no], Some(LISTED)),
        (Ahead::Foreign, Held::Bound, on(active, LISTED), [yes, yes, none, no], Some(LISTED + 1)),
        // The binding read at the listing ties the table to the zone for each later survey that cannot tell.
        (Ahead::Foreign, Held::Bound, behind(active, LISTED + 1), [yes, yes, no, none], Some(LISTED)),
        // The last binding read is another fleet's, whatever the binding ahead of it tied.
        (Ahead::Own, Held::Bound, behind(active, LISTED + 1), [yes, no, yes, none], None),
        // Another fleet's volume that reads whole and binds no instance does not tie the table to the zone.
        (Ahead::Nothing, Held::Unbound, None, [none; 4], None),
    ];
    // Each of these pins a limit of the rule and no wanted end. Shard 1 is the zone's own and its owner's host is gone,
    // but no survey of the run reads the table as the zone's, so the clock never starts and no page comes.
    let limits = [
        (
            "a limit, the zone's own volume binds no instance",
            (Ahead::Foreign, Held::Unbound, None, [none; 4], None),
        ),
        (
            "a limit, the zone's own receipt is of a later format",
            (
                Ahead::Foreign,
                Held::LaterReceipt,
                None,
                [yes, yes, none, none],
                None,
            ),
        ),
    ];
    let rows = rows.map(|row| ("the rule", row)).into_iter().chain(limits);
    for (number, (name, (ahead, held, unread, reads, starts))) in rows.enumerate() {
        let row = format!("row {number}, {name}: {ahead:?} ahead, {held:?}, unread {unread:?}");
        let mut cell = Cell::new(6, 2);
        let (owner, beside) = (cell.shard(1).owner, cell.shard(2).owner);
        let bound = match (held, ahead) {
            (Held::Unbound, _) => None,
            (_, Ahead::Foreign) => Some(owner.get()),
            (_, Ahead::Nothing | Ahead::Own) => Some(900),
        };
        for (number, bound) in [(1, bound), (2, Some(beside.get()))] {
            plant_volume(&cell, number, |volume| {
                let attach = volume.events.last_mut().unwrap();
                attach.instance = bound.map(crate::failover::sim::instance);
            });
        }
        if held == Held::Undecoded {
            garble(cell.store(), active);
        }
        cell.fixture.world.faults.reports = (1..=cell.fixture.hosts).map(host).collect();
        refuse(&mut cell, owner);
        cell.lose(owner.get());
        let listing = cell.fixture.listing.as_mut().unwrap();
        let hosts = std::mem::take(&mut listing.hosts);
        listing.shards = vec![super::directory::shard_entry(match ahead {
            Ahead::Nothing => 9,
            Ahead::Foreign => 1,
            Ahead::Own => 2,
        })];
        let mut parts = Vec::new();
        for at in 0..=LAST {
            if at == LISTED || (ahead == Ahead::Own && at == TIED) {
                let listing = cell.fixture.listing.as_mut().unwrap();
                listing.hosts = hosts.clone();
                if at == LISTED {
                    listing.shards = vec![super::directory::shard_entry(1)];
                }
                cell.list(owner, DirectoryState::Retired);
            }
            if held == Held::LaterReceipt && at == LISTED {
                later_receipt(&cell);
            }
            let failed = unread.as_ref().filter(|(_, ticks)| ticks.contains(&at));
            cell.faults.borrow_mut().unread = failed.map(|(key, _)| *key);
            let directory = Ok(cell.fixture.directory());
            let tick = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
            assert!(tick.survey.plan().steps.is_empty(), "{row}: tick {at}");
            cell.now_us += 10 * S;
            let listed = at >= LISTED;
            let period = [TIED, LISTED, LISTED + 1].partition_point(|&from| from <= at);
            let reading = tick.survey.observation().records_foreign();
            assert_eq!(reading, reads[period], "{row}: the table at tick {at}");
            let runs = starts.filter(|&first| at >= first);
            let counted = runs.map(|first| (at - first) as u64 * 10 * S);
            let warm_up = ahead == Ahead::Foreign && held == Held::Bound && runs.is_none();
            let read = clock(&tick).map(|held| held.counted_us);
            if listed {
                let pair = (read, tick.part.flags.warm_up);
                assert_eq!(pair, (counted, warm_up), "{row}: tick {at}");
            } else {
                assert_eq!(read, None, "{row}: tick {at}");
            }
            parts.push(tick.part);
        }
        match starts {
            Some(first) => fires_first_at(UNSERVED, &parts, first + BOUND_TICKS),
            None => assert_eq!(fired_on_parts(UNSERVED, &parts), 0, "{row}"),
        }
    }
}

/// This pins a limit of the rule and no wanted end. The loop refuses the report of shard 1's owner for its schema, no
/// read of another host's report gets an answer, and the run reads the store table as the zone's own at `TIED`, by the
/// binding of shard 2. From `LISTED` on the directory lists shard 1, which is another fleet's, beside the retired host of
/// its owner's number, whose instance has ended. The binding that names the other fleet stands in the record of shard 1's
/// active volume, which does not read ahead of `READ`. So no survey from `LISTED` on reads the table as another fleet's
/// ahead of `READ`, and the page fires 109 ticks behind the first survey that counts the shard. The survey that reads the
/// record stops the clock.
#[test]
fn a_limit_another_fleet_s_shard_pages_behind_the_zone_s_own_table_while_its_volume_is_unread() {
    const TIED: usize = 2;
    const LISTED: usize = 5;
    const READ: usize = LISTED + BOUND_TICKS + 1;
    let mut cell = Cell::new(6, 2);
    let (owner, beside) = (cell.shard(1).owner, cell.shard(2).owner);
    for (number, bound) in [(1, 900), (2, beside.get())] {
        plant_volume(&cell, number, |volume| {
            let attach = volume.events.last_mut().unwrap();
            attach.instance = Some(crate::failover::sim::instance(bound));
        });
    }
    let active = Key::Volume(cell.shard(1).active);
    cell.fixture.world.faults.reports = (1..=cell.fixture.hosts).map(host).collect();
    refuse(&mut cell, owner);
    cell.lose(owner.get());
    let listing = cell.fixture.listing.as_mut().unwrap();
    let mut hosts = std::mem::take(&mut listing.hosts);
    listing.shards = vec![super::directory::shard_entry(2)];
    let mut parts = Vec::new();
    for at in 0..=READ {
        let listing = cell.fixture.listing.as_mut().unwrap();
        if at == TIED {
            listing.hosts = std::mem::take(&mut hosts);
            cell.list(owner, DirectoryState::Retired);
        } else if at == LISTED {
            listing.shards = vec![super::directory::shard_entry(1)];
            cell.list(owner, DirectoryState::Retired);
        }
        let unread = (LISTED..READ).contains(&at);
        cell.faults.borrow_mut().unread = unread.then_some(active);
        let directory = Ok(cell.fixture.directory());
        let tick = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
        cell.now_us += 10 * S;
        let foreign = [Some(true), Some(false), None, Some(true)];
        let period = [TIED, LISTED, READ].partition_point(|&from| from <= at);
        let counted = at.min(READ - 1).checked_sub(LISTED);
        let held = counted.map(|ticks| Unserved {
            counted_us: ticks as u64 * 10 * S,
            past: ticks == BOUND_TICKS,
            judged: unread,
        });
        let read = (tick.survey.observation().records_foreign(), clock(&tick));
        assert_eq!(read, (foreign[period], held), "tick {at}");
        parts.push(tick.part);
    }
    fires_first_at(UNSERVED, &parts, LISTED + BOUND_TICKS);
}

#[test]
fn a_retired_owner_that_can_still_serve_pages_nobody_where_its_service_is_unread() {
    for (silent, ended) in [(true, false), (false, false), (false, true)] {
        let mut cell = served_cell(1);
        let record = cell.shard(1);
        let mut listing = super::directory::listing(6, 1);
        listing.version = 9;
        let mut hosts = listing.hosts.iter_mut();
        let owner = hosts.find(|entry| entry.host == record.owner).unwrap();
        owner.state = DirectoryState::Retired;
        cell.fixture.listing = Some(listing);
        if ended {
            cell.lose(record.owner.get());
            cell.silent.clear();
        }
        if silent {
            cell.silent = (1..=cell.fixture.hosts).collect();
        }
        let mut parts = Vec::new();
        for at in 0..2 * BOUND_TICKS {
            cell.faults.borrow_mut().unread = (!silent).then_some(Key::Volume(record.active));
            publish(&mut cell, |cell, number| {
                served_by(cell, number, record.owner)
            });
            let tick = acted(&mut cell);
            let hosts = &tick.survey.observation().zone.as_ref().unwrap().hosts;
            let owner = hosts.iter().find(|held| held.entry.host == record.owner);
            let owner = owner.unwrap();
            assert_eq!(
                (owner.verdict, owner.down),
                (HostEvidence::Lost, ended),
                "tick {at}"
            );
            assert_eq!(
                clock(&tick),
                None,
                "silent {silent}, ended {ended}, tick {at}"
            );
            parts.push(tick.part);
        }
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
    }
}

#[test]
fn a_shard_whose_fence_and_service_pass_their_bounds_on_one_tick_pages_for_each() {
    let mut fences = Fences::held();
    fences.stopped = vec![1];
    fences.run(&[], BOUND_TICKS - FENCE_TICKS);
    fences.run(&[1], FENCE_TICKS + 20);
    let first = |reason: Alarmed| {
        let mut parts = fences.parts.iter();
        parts.position(|part| part.events.begun[slot(ALARMS, reason)] == 1)
    };
    // A tick builds its part ahead of its steps, so a fence that begins on a tick stands in the next tick's part.
    assert_eq!(first(Alarmed::Unserved), Some(BOUND_TICKS));
    assert_eq!(first(Alarmed::Fence), Some(BOUND_TICKS + 1));
    assert_eq!(fences.pages(), 1);
    assert_eq!(fired_on_parts(UNSERVED, &fences.parts), 1);
}
