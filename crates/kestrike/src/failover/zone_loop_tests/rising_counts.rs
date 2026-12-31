use crate::failover::loss::{Health, Receipt};
use crate::failover::reconcile::{OperatorRelease, StandbyGate};
use crate::failover::records::{Record, ShardRecord};
use crate::failover::report::VolumeEntry;
use crate::failover::report::alarm_tests::{
    catalog, fired_on_parts, rises, row, row_fired_on_parts, signal_on_part,
};
use crate::failover::report::status::ZonePart;
use crate::failover::serving::State;
use crate::failover::sim::{host, layout};
use crate::failover::zone_loop::evidence::{InstanceState, ListedVolumeState, VolumeStatus};
use crate::failover::zone_loop::sources::Unreachable;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::directory::instance;
use super::observe::{
    Fixture, S, START, condition, entry, error, id, in_use, owner, reconciler, volume,
};
use super::survey::{designate_all, warm};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alarm {
    Lost,
    Quorum,
    Held,
    Exhausted,
    Stale,
    Moved,
    Silent,
    Past,
}

const ALARMS: [Alarm; 6] = [
    Alarm::Lost,
    Alarm::Quorum,
    Alarm::Held,
    Alarm::Exhausted,
    Alarm::Stale,
    Alarm::Moved,
];

const STANDBYS: [Alarm; 2] = [Alarm::Silent, Alarm::Past];

impl Alarm {
    fn row(self) -> &'static str {
        match self {
            Self::Lost => "volume-lost",
            Self::Quorum => "quorum-unreachable",
            Self::Held => "replacement-held",
            Self::Exhausted => "replacement-exhausted",
            Self::Stale => "stale-serving",
            Self::Moved => "moved-unserved",
            Self::Silent => "standby-silent",
            Self::Past => "no-standby-past-target",
        }
    }
}

struct Zone {
    alarm: Alarm,
    fixture: Fixture,
    ended: Vec<u64>,
    claims: Vec<(u64, VolumeEntry)>,
    unlisted: bool,
    now_us: u64,
    parts: Vec<ZonePart>,
}

impl Zone {
    fn of(alarm: Alarm) -> Self {
        let mut fixture = Fixture::new(6, 5);
        warm(&mut fixture, 12);
        designate_all(&mut fixture);
        let mut zone = Self {
            alarm,
            fixture,
            ended: Vec::new(),
            claims: Vec::new(),
            unlisted: false,
            now_us: START + 200 * S,
            parts: Vec::new(),
        };
        match alarm {
            Alarm::Quorum => zone.end(6),
            Alarm::Exhausted => [1, 5].into_iter().for_each(|number| zone.exhaust(number)),
            Alarm::Moved => [1, 5].into_iter().for_each(|number| zone.hand(number)),
            Alarm::Lost | Alarm::Held | Alarm::Stale => {}
            Alarm::Silent | Alarm::Past => zone.fixture.waiting = true,
        }
        zone.ticks(40);
        assert_eq!(zone.fired(), 0, "{alarm:?}: ahead of the first alarm");
        zone.parts.clear();
        zone
    }

    fn end(&mut self, number: u64) {
        let mut rows = self.fixture.world.instances.iter_mut();
        let row = rows.find(|row| row.instance == instance(number)).unwrap();
        row.state = InstanceState::Terminated;
        self.ended.push(number);
    }

    fn exhaust(&mut self, number: u32) {
        let key = Key::Shard(id(number));
        let read = owner(&self.fixture.store).read::<ShardRecord>(key);
        let mut record = *read.unwrap().value();
        record.generation = ShardGeneration::new(u64::from(u32::MAX) - 1).unwrap();
        super::loss::overwrite(&self.fixture.store, key, record.encode());
    }

    fn hand(&mut self, number: u32) {
        let key = Key::Shard(id(number));
        let read = owner(&self.fixture.store).read::<ShardRecord>(key);
        let mut record = *read.unwrap().value();
        let named = [Some(record.owner), record.standby];
        let mut others = (1..=self.fixture.hosts).map(host);
        record.owner = others.find(|other| !named.contains(&Some(*other))).unwrap();
        super::loss::overwrite(&self.fixture.store, key, record.encode());
    }

    fn begin(&mut self, number: u32) {
        let own = u64::from(number) + 1;
        match self.alarm {
            Alarm::Lost | Alarm::Exhausted => self.fixture.world.volume(volume(number), error()),
            Alarm::Quorum => self.end(if number == 1 { 2 } else { 5 }),
            Alarm::Held => {
                let lost = (volume(number), Health::Lost);
                let mut loop_of = reconciler(&self.fixture.store);
                let gate = StandbyGate::qualified();
                let held = loop_of.replacement(&gate, id(number), lost, 1, layout());
                assert!(held.unwrap().unwrap().value().held);
            }
            Alarm::Stale => {
                let mut client = owner(&self.fixture.store);
                let read = client.read::<ShardRecord>(Key::Shard(id(number))).unwrap();
                let record = *read.value();
                client.bump(&read).unwrap();
                let (shard, generation) = (record.shard.get(), record.generation.get());
                let claim = VolumeEntry {
                    serving: Some(State::Serving),
                    ..entry(record.active.as_str(), shard, generation, record.attempts)
                };
                self.claims.push((own, claim));
            }
            Alarm::Moved => self.hand(number),
            Alarm::Silent | Alarm::Past => {
                let key = Key::Shard(id(number));
                let read = owner(&self.fixture.store).read::<ShardRecord>(key);
                let standby = read.unwrap().value().standby.unwrap();
                self.fixture.stopped.insert((standby.get(), number));
            }
        }
    }

    fn tick(&mut self) {
        for number in 1..=self.fixture.hosts {
            if !self.ended.contains(&number) {
                let own = self.claims.iter().filter(|(host, _)| *host == number);
                let entries: Vec<VolumeEntry> = own.map(|(_, claim)| *claim).collect();
                self.fixture.publish(number, &entries);
            }
        }
        let directory = match self.unlisted {
            true => Err(Unreachable),
            false => Ok(self.fixture.directory()),
        };
        let tick = (self.fixture.zone).tick(directory, &mut self.fixture.world, self.now_us);
        self.now_us += 10 * S;
        self.parts.push(tick.part);
    }

    fn ticks(&mut self, count: usize) {
        (0..count).for_each(|_| self.tick());
    }

    fn count(&self, part: &ZonePart) -> u64 {
        let read = signal_on_part(self.alarm.row(), part);
        read.as_u64().unwrap()
    }

    fn counts(&self) -> Vec<u64> {
        self.parts.iter().map(|part| self.count(part)).collect()
    }

    fn fired(&self) -> usize {
        fired_on_parts(self.alarm.row(), &self.parts)
    }
}

#[test]
fn a_second_alarm_ten_ticks_behind_the_first_pages_beside_it() {
    let mut driven: Vec<&str> = (ALARMS.iter().chain(&STANDBYS))
        .map(|alarm| alarm.row())
        .collect();
    driven.sort_unstable();
    assert_eq!(rises::rising(&catalog(), "status"), driven);
    for alarm in ALARMS.into_iter().chain(STANDBYS) {
        let mut zone = Zone::of(alarm);
        zone.tick();
        zone.begin(1);
        zone.ticks(10);
        zone.begin(5);
        zone.ticks(if alarm == Alarm::Past { 100 } else { 30 });
        let counts = zone.counts();
        let reads = |count: u64| counts.iter().position(|&read| read == count).unwrap();
        let fired = |parts: usize| fired_on_parts(alarm.row(), &zone.parts[..parts]);
        let (first, second) = (reads(1), reads(2));
        let apart = if alarm == Alarm::Quorum { 13 } else { 10 };
        assert_eq!(second - first, apart, "{alarm:?}: {counts:?}");
        let around = [first, first + 1, second, second + 1, counts.len()].map(fired);
        assert_eq!(around, [0, 1, 1, 2, 2], "{alarm:?}: {counts:?}");
        let mut standing = row(&catalog(), alarm.row());
        standing.as_object_mut().unwrap().remove("again");
        let once = row_fired_on_parts(&standing, &zone.parts);
        assert_eq!(once, 1, "{alarm:?}: {counts:?}");
    }
}

#[test]
fn one_standing_alarm_pages_once() {
    for alarm in ALARMS {
        let mut zone = Zone::of(alarm);
        zone.begin(1);
        zone.ticks(60);
        assert_eq!(zone.counts()[10..], [1; 50], "{alarm:?}");
        assert_eq!(zone.fired(), 1, "{alarm:?}: {:?}", zone.counts());
    }
}

#[test]
fn a_store_read_that_fails_beside_two_standing_alarms_pages_nobody() {
    for alarm in ALARMS {
        let mut zone = Zone::of(alarm);
        zone.begin(1);
        zone.begin(5);
        zone.ticks(30);
        let ahead = zone.fired();
        let asked = |zone: &Zone| zone.fixture.store.0.borrow().asked();
        let before = asked(&zone);
        zone.tick();
        let reads = asked(&zone) - before;
        let mut dips = std::collections::BTreeSet::new();
        for failed in 0..reads {
            (0..failed).for_each(|_| zone.fixture.store.schedule(Arm::Pass));
            zone.fixture.store.schedule(Arm::Unavailable);
            zone.tick();
            zone.fixture.store.0.borrow_mut().unschedule();
            let read = zone.parts.last().unwrap();
            assert!(!read.flags.store, "{alarm:?} {failed}");
            dips.insert(zone.count(read));
            zone.tick();
        }
        let carried = matches!(
            alarm,
            Alarm::Lost | Alarm::Stale | Alarm::Exhausted | Alarm::Moved
        );
        let read: &[u64] = if carried { &[2] } else { &[0, 1, 2] };
        let read: std::collections::BTreeSet<u64> = read.iter().copied().collect();
        assert_eq!(dips, read, "{alarm:?}: {:?}", zone.counts());
        assert_eq!(zone.fired(), ahead, "{alarm:?}: {:?}", zone.counts());
    }
}

#[test]
fn an_alarm_that_begins_on_the_tick_another_ends_on_pages_nobody_through_the_count() {
    let mut zone = Zone::of(Alarm::Held);
    zone.begin(1);
    zone.ticks(10);
    let read = owner(&zone.fixture.store).read::<Receipt>(Key::Replacement(id(1)));
    let request = read.unwrap().value().request;
    let released =
        reconciler(&zone.fixture.store).release_hold(&OperatorRelease::diagnosed(), request);
    released.unwrap();
    zone.begin(5);
    zone.ticks(10);
    assert_eq!(zone.counts(), [1; 20]);
    assert_eq!(zone.fired(), 1, "the second shard's hold");
}

#[test]
fn a_monitor_that_starts_while_two_alarms_stand_pages_once_for_both() {
    for alarm in ALARMS {
        let mut zone = Zone::of(alarm);
        zone.begin(1);
        zone.begin(5);
        zone.ticks(30);
        zone.parts.drain(..20);
        assert_eq!(zone.counts(), [2; 10], "{alarm:?}");
        assert_eq!(zone.fired(), 1, "{alarm:?}");
    }
}

#[derive(Debug, Clone, Copy)]
enum Fault {
    DirectoryRead,
    CensusRead,
    LostHostReportRead,
    VolumeListing,
    StatusOfOneVolume,
    RowOfOneVolume,
    ReportsOfOneHost,
}

impl Zone {
    fn faulted(&mut self, fault: Fault, count: usize) {
        let gap = condition(ListedVolumeState::Error, VolumeStatus::InsufficientData);
        let mut omitted = None;
        match fault {
            Fault::DirectoryRead => self.unlisted = true,
            Fault::LostHostReportRead => drop(self.fixture.world.faults.reports.insert(host(2))),
            Fault::CensusRead => self.fixture.store.schedule(Arm::Unavailable),
            Fault::VolumeListing => self.fixture.world.faults.volumes = true,
            Fault::StatusOfOneVolume => self.fixture.world.volume(volume(5), gap),
            Fault::RowOfOneVolume => {
                let listed = &mut self.fixture.world.volumes;
                let at = listed.iter().position(|row| row.volume == volume(5));
                omitted = at.map(|at| listed.remove(at));
            }
            Fault::ReportsOfOneHost => self.ended.push(2),
        }
        self.ticks(count);
        self.unlisted = false;
        self.fixture.world.volumes.extend(omitted);
        self.fixture.world.faults.reports.clear();
        self.fixture.world.faults.volumes = false;
        match fault {
            Fault::StatusOfOneVolume => self.fixture.world.volume(volume(5), error()),
            Fault::ReportsOfOneHost => drop(self.ended.pop()),
            _ => {}
        }
    }
}

#[test]
fn a_dip_that_outlasts_its_flag_pages_again_for_the_alarms_that_stand() {
    for (alarm, fault, ticks, lowest, pages, pages_at_1) in [
        (Alarm::Lost, Fault::DirectoryRead, 1, 2, 0, 0),
        (Alarm::Lost, Fault::StatusOfOneVolume, 1, 2, 0, 0),
        (Alarm::Lost, Fault::RowOfOneVolume, 1, 1, 1, 0),
        (Alarm::Quorum, Fault::LostHostReportRead, 1, 2, 0, 0),
        (Alarm::Quorum, Fault::DirectoryRead, 1, 2, 0, 0),
        (Alarm::Exhausted, Fault::VolumeListing, 1, 2, 0, 0),
        (Alarm::Exhausted, Fault::CensusRead, 1, 2, 0, 0),
        (Alarm::Exhausted, Fault::DirectoryRead, 1, 2, 0, 0),
        (Alarm::Exhausted, Fault::StatusOfOneVolume, 1, 2, 0, 0),
        (Alarm::Exhausted, Fault::RowOfOneVolume, 1, 1, 1, 0),
        (Alarm::Stale, Fault::ReportsOfOneHost, 6, 2, 0, 0),
    ] {
        let mut zone = Zone::of(alarm);
        zone.begin(1);
        zone.begin(5);
        zone.ticks(30);
        let standing = zone.parts.len() - 1;
        zone.faulted(fault, ticks);
        zone.ticks(20);
        let case = format!("{alarm:?} {fault:?}");
        let counts = zone.counts();
        let whole = |part: &ZonePart| {
            let flags = part.flags;
            flags.reports && flags.instances && flags.volumes && flags.store
        };
        let behind = zone.parts.iter().zip(&counts).skip(standing);
        let dipped = behind
            .filter(|(part, _)| whole(part))
            .map(|(_, count)| *count);
        assert_eq!(dipped.min(), Some(lowest), "{case}: {counts:?}");
        assert_eq!(counts.last(), Some(&2), "{case}: {counts:?}");
        let mut stated = row(&catalog(), alarm.row());
        let fired = |row: &serde_json::Value| row_fired_on_parts(row, &zone.parts[standing..]) - 1;
        assert_eq!(fired(&stated), pages, "{case}: {counts:?}");
        stated["again"] = serde_json::json!({"reports": 1});
        assert_eq!(fired(&stated), pages_at_1, "{case}: again 1: {counts:?}");
    }
}

impl Zone {
    fn stop(&mut self, number: u32) {
        match self.alarm {
            Alarm::Lost => self.fixture.world.volume(volume(number), in_use()),
            Alarm::Stale => {
                let own = u64::from(number) + 1;
                self.claims.retain(|(host, _)| *host != own);
            }
            other => panic!("{other:?} takes no end in this fixture"),
        }
    }

    fn spoil(&mut self, number: u32) -> Vec<u8> {
        let key = Key::Shard(id(number));
        let store = self.fixture.store.0.borrow();
        let record = store.current(&key).unwrap().value.clone();
        drop(store);
        super::loss::overwrite(&self.fixture.store, key, vec![0xff; 9]);
        record
    }

    fn restore(&mut self, number: u32, record: Vec<u8>) {
        super::loss::overwrite(&self.fixture.store, Key::Shard(id(number)), record);
    }

    fn store_flags(&self) -> Vec<bool> {
        self.parts.iter().map(|part| part.flags.store).collect()
    }
}

#[test]
fn an_alarm_behind_the_end_of_another_pages_beside_a_record_that_stays_unread() {
    for alarm in [Alarm::Lost, Alarm::Stale] {
        let mut zone = Zone::of(alarm);
        zone.spoil(3);
        zone.begin(1);
        zone.ticks(10);
        zone.stop(1);
        zone.ticks(10);
        zone.begin(5);
        zone.ticks(30);
        let counts = zone.counts();
        assert_eq!(zone.store_flags(), [false; 50], "{alarm:?}");
        assert_eq!(counts[10..20], [0; 10], "{alarm:?}: {counts:?}");
        assert_eq!(counts[40..], [1; 10], "{alarm:?}: {counts:?}");
        let fired = |parts: usize| fired_on_parts(alarm.row(), &zone.parts[..parts]);
        assert_eq!([10, 20, 50].map(fired), [1, 1, 2], "{alarm:?}: {counts:?}");
    }
}

/// During directory refusal, `stale-serving` uses the claim's last observed dwell. For a claim seen once,
/// `stale_oldest_us` stays `None`.
#[test]
fn a_claim_seen_once_counts_zero_through_ticks_whose_directory_is_refused() {
    for (sightings, count, dwell, firings) in [(1, 0, None, 0), (5, 1, Some(40 * S), 1)] {
        let mut zone = Zone::of(Alarm::Stale);
        zone.begin(1);
        zone.ticks(sightings);
        zone.stop(1);
        zone.unlisted = true;
        zone.ticks(5);
        zone.unlisted = false;
        zone.ticks(2);
        let counts = zone.counts();
        let refused = sightings..sightings + 5;
        assert_eq!(
            (&counts[refused.clone()], zone.fired()),
            (&[count; 5][..], firings),
            "{sightings}: {counts:?}"
        );
        for part in &zone.parts[refused] {
            let flags = part.flags;
            let sources = [flags.reports, flags.instances, flags.volumes, flags.store];
            assert_eq!(sources, [false; 4], "{sightings}: tick {}", part.tick);
            assert_eq!(part.stale_oldest_us, dwell, "{sightings}: {counts:?}");
        }
        assert_eq!(counts[sightings + 5..], [0; 2], "{sightings}: {counts:?}");
    }
}

#[test]
fn one_standing_alarm_pages_once_through_ticks_that_cannot_read_its_own_record() {
    let ten = ALARMS.map(|alarm| (alarm, 10));
    for (alarm, unread) in ten.into_iter().chain([(Alarm::Exhausted, 1)]) {
        let mut zone = Zone::of(alarm);
        zone.begin(1);
        zone.ticks(10);
        let record = zone.spoil(1);
        zone.ticks(unread);
        zone.restore(1, record);
        zone.ticks(10);
        let counts = zone.counts();
        let read: Vec<bool> = (0..20 + unread)
            .map(|tick| !(10..10 + unread).contains(&tick))
            .collect();
        assert_eq!(zone.store_flags(), read, "{alarm:?}");
        let carried = matches!(
            alarm,
            Alarm::Lost | Alarm::Stale | Alarm::Exhausted | Alarm::Moved
        );
        let beside = vec![u64::from(carried); unread];
        assert_eq!(counts[10..10 + unread], beside, "{alarm:?}: {counts:?}");
        assert_eq!(counts[10 + unread..], [1; 10], "{alarm:?}: {counts:?}");
        assert_eq!(zone.fired(), 1, "{alarm:?}: {counts:?}");
    }
}
