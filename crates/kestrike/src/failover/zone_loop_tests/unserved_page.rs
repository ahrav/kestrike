//! The tests check the first tick on which `shard-unserved` fires in the zone loop's `ZonePart` sequence.

use crate::failover::records::{EventKind, Host, MAX_EVENTS, ShardRecord};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::ZonePart;
use crate::failover::report::{Phase, VolumeEntry};
use crate::failover::sim::host;
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::Key;

use super::actuate::{Cell, plant_volume, shard};
use super::takeover_fence::{FRESH_US, nominating};

/// 109 ticks of 10 s are the first to pass the default bound of 60 + 63 + 900 + 60 = 1083 s.
pub(super) const BOUND_TICKS: usize = 109;
const FENCE_TICKS: usize = 3 * 300 / 10;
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
    tick
}

fn stopping(cell: &Cell, number: u64, stopped: &[u32]) -> Vec<VolumeEntry> {
    let records = stopped.iter().map(|&stopped| cell.shard(stopped));
    let own = records.filter(|record| record.owner == host(number));
    own.map(|record| starting(&record)).collect()
}

fn round(cell: &mut Cell, stopped: &[u32]) -> ZonePart {
    publish(cell, |cell, number| stopping(cell, number, stopped));
    acted(cell).part
}

fn served_cell(shards: u32) -> Cell {
    let mut cell = Cell::new(6, shards);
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
        cell.clean();
    }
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
    cell.clean();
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
        // Two outages of 50 surveys count 490 s each, so 110 s of the third pass the bound of 1083 s.
        let third = parts.len();
        parts.extend(rounds(&mut cell, &[1], 50));
        fires_first_at(UNSERVED, &parts, third + 11);
        let paged = parts.last().unwrap().events.alarms;
        parts.extend(rounds(&mut cell, &[], served));
        let behind = parts.last().unwrap().events.alarms;
        assert_eq!(behind, paged, "{served}: a served shard's alarm");
        parts.extend(rounds(&mut cell, &[1], 50));
        assert_eq!(fired_on_parts(UNSERVED, &parts), 1, "{served}: one alarm");
        cell.clean();
    }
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
        cell.clean();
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
    fn round(self, cell: &mut Cell) -> ZonePart {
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
        let part = match self {
            Self::Directory => {
                let unread = Err(crate::failover::zone_loop::sources::Unreachable);
                let tick = (cell.zone).tick(unread, &mut cell.fixture.world, cell.now_us);
                cell.after_actuate();
                tick.part
            }
            _ => acted(cell).part,
        };
        cell.fixture.world.faults.reports.clear();
        cell.faults.borrow_mut().unread = None;
        part
    }
}

#[test]
fn an_unread_stretch_adds_no_time_to_the_clock_and_keeps_what_it_counted() {
    for unread in [
        Unread::Reports,
        Unread::Silence,
        Unread::OwnerReport,
        Unread::RefusedReport,
        Unread::Record,
        Unread::Census,
        Unread::Directory,
    ] {
        let mut cell = served_cell(1);
        let ahead = 50;
        let mut parts = rounds(&mut cell, &[1], ahead);
        parts.extend((0..BOUND_TICKS + 30).map(|_| unread.round(&mut cell)));
        assert_eq!(fired_on_parts(UNSERVED, &parts), 0, "{unread:?}");
        let back = parts.len();
        parts.extend(rounds(&mut cell, &[1], BOUND_TICKS));
        let counted = ahead - 1 + if unread == Unread::Silence { 3 } else { 0 };
        fires_first_at(UNSERVED, &parts, back + BOUND_TICKS - counted);
        assert_eq!(fired_on_parts(UNSERVED, &parts), 1, "{unread:?}");
    }
}

#[test]
fn an_unread_stretch_past_the_bound_keeps_the_alarm_and_pages_no_second_time() {
    let mut cell = served_cell(1);
    let mut parts = rounds(&mut cell, &[1], BOUND_TICKS + 5);
    parts.extend((0..60).map(|_| Unread::Record.round(&mut cell)));
    parts.extend(rounds(&mut cell, &[1], 10));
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
    parts: Vec<ZonePart>,
}

impl Fences {
    fn held() -> Self {
        let cell = served_cell(2);
        for number in [1, 2] {
            let record = cell.shard(number);
            let third = (1..=6).map(host).find(|&third| {
                let live = cell.volume(number).live(third).is_some();
                third != record.owner && Some(third) != record.standby && !live
            });
            full(&cell, number, third.unwrap());
        }
        let parts = Vec::new();
        Self { cell, parts }
    }

    fn run(&mut self, nominated: &[u32], count: usize) {
        for _ in 0..count {
            publish(&mut self.cell, |cell, number| {
                let records = nominated.iter().map(|&fenced| cell.shard(fenced));
                let own = records.filter(|record| record.standby == Some(host(number)));
                own.map(|record| nominating(&record, FRESH_US)).collect()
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
    let before = fences.pages();
    fences.run(&[2], 2);
    assert_eq!((before, fences.pages()), (1, 2));
}

#[test]
fn one_shard_s_standing_fence_alarm_pages_once() {
    let mut fences = Fences::held();
    fences.run(&[1], 2 * FENCE_TICKS);
    assert_eq!(fences.pages(), 1);
}

#[test]
fn a_shard_that_stays_unserved_pages_again_each_hour_and_an_unread_hour_pages_nobody() {
    const HOUR: usize = 3_600 / 10;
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
    use crate::failover::report::status::{CLASSES, Class};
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
fn a_foreign_name_on_the_active_volume_is_the_row_s_blocker_behind_the_volume_s_own_states() {
    use super::observe::{condition, error, volume};
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    for (listed, ticks, expected) in [
        (None, 1, Some(Blocker::ForeignVolume)),
        (Some(impaired), 1, Some(Blocker::VolumeImpaired)),
        (Some(error()), 2, None),
    ] {
        let mut cell = served_cell(1);
        plant_volume(&cell, 1, |held| held.shard = Some(shard(9)));
        if let Some(listed) = listed {
            cell.fixture.world.volume(volume(1), listed);
        }
        rounds(&mut cell, &[1], ticks - 1);
        publish(&mut cell, |cell, number| stopping(cell, number, &[1]));
        let tick = acted(&mut cell);
        let row = tick.survey.status().shards[0];
        assert_eq!(row.blocker, expected, "{:?}", row.state);
        let replacing = matches!(row.state, ShardState::Replacing { .. });
        assert_eq!(replacing, expected.is_none(), "{:?}", row.state);
        let foreign = tick.part.blockers[Blocker::ForeignVolume.position()];
        assert_eq!(foreign, u32::from(expected == Some(Blocker::ForeignVolume)));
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
