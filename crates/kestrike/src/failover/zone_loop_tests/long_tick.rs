//! These tests check LISTING-FRESH on direct listings and through `ZoneLoop` at the service cadence.

use crate::failover::attachments::Unlisted;
use crate::failover::loss::{Health, Phase};
use crate::failover::reconcile::Reconciler;
use crate::failover::records::VolumeId;
use crate::failover::sim::host;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::evidence::{
    HostEvidence, Instance, InstanceEvidence, InstanceMemory, InstanceState, StatusCheck,
    VolumeCondition, VolumeMemory,
};
use crate::failover::zone_loop::plan::Survey;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::Client;
use crate::storage::store::sim::{AsReconciler, MemLog};

use super::config::{bounds, config_of};
use super::directory::{directory, instance};
use super::loss::reads;
use super::observe::{Fixture, S, START, error, id, in_use, volume};
use super::survey::state_of;
use super::world::Recording;

const MS: u64 = 1_000;
const TICK: u64 = 10 * S;

fn erring() -> [(VolumeId, VolumeCondition); 1] {
    [(volume(1), error())]
}

fn second_health(ended_us: Option<u64>, second_us: u64) -> Option<Health> {
    let mut memory = VolumeMemory::new(&bounds());
    memory.observe(Ok(&erring()), 1, START).unwrap();
    if let Some(ended_us) = ended_us {
        memory.ended(1, ended_us);
    }
    memory.observe(Ok(&erring()), 2, second_us).unwrap();
    memory.health(volume(1), 2)
}

fn second_absence(ended_us: Option<u64>, second_us: u64) -> InstanceEvidence {
    let mut memory = InstanceMemory::new(&bounds());
    let zone = directory(1, 1);
    memory.observe(&zone, Ok(&[]), 1, START).unwrap();
    if let Some(ended_us) = ended_us {
        memory.ended(1, ended_us);
    }
    memory.observe(&zone, Ok(&[]), 2, second_us).unwrap();
    memory.evidence(host(1), 2)
}

const CONTINUED: (Option<Health>, InstanceEvidence) =
    (Some(Health::Lost), InstanceEvidence::Absent { ticks: 2 });
const RESTARTED: (Option<Health>, InstanceEvidence) = (
    Some(Health::Impaired),
    InstanceEvidence::Absent { ticks: 1 },
);

/// Both ticks repeat the same observations so the tests isolate the effect of timing on evidence continuity.
fn second(ended_us: Option<u64>, second_us: u64) -> (Option<Health>, InstanceEvidence) {
    (
        second_health(ended_us, second_us),
        second_absence(ended_us, second_us),
    )
}

#[test]
fn a_tick_that_ran_over_keeps_its_listing_inside_the_gap_for_one_tick_period_behind_its_end() {
    let ended = START + 21_007 * MS;
    assert_eq!(second(None, ended), RESTARTED, "no end reported");
    assert_eq!(second(Some(ended), ended), CONTINUED, "the next tick");
    assert_eq!(second(Some(ended), ended + TICK), CONTINUED, "the bound");
    assert_eq!(second(Some(ended), ended + TICK + 1), RESTARTED, "past it");
    let hour = START + 3_600 * S;
    assert_eq!(second(Some(hour), hour + TICK), CONTINUED, "an hour's tick");
    assert_eq!(second(Some(hour), hour + TICK + 1), RESTARTED);
    for ended in [START + 15 * S, START + 2 * TICK] {
        assert_eq!(second(Some(ended), ended + TICK), CONTINUED, "{ended}");
        assert_eq!(second(Some(ended), ended + TICK + 1), RESTARTED, "{ended}");
    }
}

#[test]
fn a_tick_that_ended_inside_its_period_keeps_the_bound_of_two_tick_periods() {
    for ended in [None, Some(START), Some(START + 3 * S), Some(START + TICK)] {
        assert_eq!(second(ended, START + 2 * TICK), CONTINUED, "{ended:?}");
        assert_eq!(second(ended, START + 2 * TICK + 1), RESTARTED, "{ended:?}");
    }
    let before = Some(START - S);
    assert_eq!(second(before, START + 2 * TICK), CONTINUED, "an end below");
    assert_eq!(second(before, START + 2 * TICK + 1), RESTARTED);
}

#[test]
fn a_listing_read_ahead_of_the_previous_one_restarts_behind_a_reported_end() {
    let ended = START + 30 * S;
    assert_eq!(second(Some(ended), START - 1), RESTARTED, "below the read");
    assert_eq!(second(Some(ended), ended - 1), RESTARTED, "below the end");
    assert_eq!(second(Some(ended), ended), CONTINUED, "at the end");
    assert_eq!(
        second(Some(u64::MAX), START + S),
        RESTARTED,
        "an end far on"
    );
}

fn stopped() -> Instance {
    Instance {
        instance: instance(1),
        state: InstanceState::Stopped,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::NotApplicable,
    }
}

#[test]
fn a_failed_or_two_form_listing_behind_a_reported_end_restarts_the_run_and_the_count() {
    let ended = START + 21_007 * MS;
    let third = ended + 21_007 * MS;
    let two_forms = [(volume(1), error()), (volume(1), in_use())];
    for listing in [Err(Unlisted), Ok(&two_forms[..])] {
        let mut memory = VolumeMemory::new(&bounds());
        memory.observe(Ok(&erring()), 1, START).unwrap();
        memory.ended(1, ended);
        assert_eq!(memory.observe(listing, 2, ended), Err(Unlisted));
        assert_eq!(memory.health(volume(1), 2), None);
        memory.ended(2, third);
        memory.observe(Ok(&erring()), 3, third).unwrap();
        assert_eq!(memory.health(volume(1), 3), Some(Health::Impaired));
    }
    let zone = directory(1, 1);
    let running = Instance {
        state: InstanceState::Running,
        ..stopped()
    };
    let two_forms = [stopped(), running];
    for listing in [Err(Unlisted), Ok(&two_forms[..])] {
        let mut memory = InstanceMemory::new(&bounds());
        memory.observe(&zone, Ok(&[]), 1, START).unwrap();
        memory.ended(1, ended);
        assert_eq!(memory.observe(&zone, listing, 2, ended), Err(Unlisted));
        assert_eq!(memory.evidence(host(1), 2), InstanceEvidence::Unlisted);
        memory.ended(2, third);
        memory.observe(&zone, Ok(&[]), 3, third).unwrap();
        let once = InstanceEvidence::Absent { ticks: 1 };
        assert_eq!(memory.evidence(host(1), 3), once);
    }
}

#[test]
fn a_dwell_over_ticks_that_ran_over_grows_by_two_tick_periods_a_pair_of_listings() {
    let zone = directory(1, 1);
    let mut memory = InstanceMemory::new(&bounds());
    let stopped_us = |memory: &InstanceMemory, tick: u64| match memory.evidence(host(1), tick) {
        InstanceEvidence::Listed { stopped_us, .. } => stopped_us,
        other => panic!("{other:?}"),
    };
    let mut now_us = START;
    memory.observe(&zone, Ok(&[stopped()]), 1, now_us).unwrap();
    for tick in 2..=16 {
        now_us += 100 * S;
        memory.ended(tick - 1, now_us);
        memory
            .observe(&zone, Ok(&[stopped()]), tick, now_us)
            .unwrap();
        assert_eq!(stopped_us(&memory, tick), (tick - 1) * 2 * TICK);
    }
    assert_eq!(
        stopped_us(&memory, 16),
        300 * S,
        "the default stopped dwell"
    );
    memory.ended(16, now_us + 100 * S);
    now_us += 100 * S + TICK;
    memory.observe(&zone, Ok(&[stopped()]), 17, now_us).unwrap();
    assert_eq!(
        stopped_us(&memory, 17),
        320 * S,
        "a rest of one tick period"
    );
    memory.ended(17, now_us + S);
    now_us += TICK;
    memory.observe(&zone, Ok(&[stopped()]), 18, now_us).unwrap();
    assert_eq!(stopped_us(&memory, 18), 330 * S, "a tick inside its period");
    now_us += 11 * S;
    memory.ended(18, now_us);
    memory.observe(&zone, Ok(&[stopped()]), 19, now_us).unwrap();
    assert_eq!(stopped_us(&memory, 19), 341 * S, "an overrun below the cap");
}

type Row = (ShardState, Option<Blocker>);

const IMPAIRED: Row = (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired));
const REPLACING: Row = (ShardState::Replacing { phase: Phase::Open }, None);

/// The next tick starts `rest_us` after the later of the previous tick's end and its start plus `tick_us`.
struct Service {
    fixture: Fixture,
    now_us: u64,
    read_us: u64,
    silent: Option<u64>,
}

impl Service {
    fn new(hosts: u64, shards: u32, tick_us: u64, read_us: u64) -> Self {
        let mut fixture = Fixture::new(hosts, shards);
        let mut config = config_of(shards as usize);
        config.tick_us = tick_us;
        let recording = Recording {
            inner: AsReconciler(fixture.store.clone()),
            log: fixture.world.log.clone(),
        };
        let client = Client::open(recording, MemLog::default()).unwrap();
        fixture.zone = ZoneLoop::new(Reconciler::new(client), config.validate().unwrap());
        Self {
            fixture,
            now_us: START,
            read_us,
            silent: None,
        }
    }

    fn survey(&mut self) -> (Survey, usize) {
        let fixture = &mut self.fixture;
        for number in (1..=fixture.hosts).filter(|number| Some(*number) != self.silent) {
            fixture.publish(number, &[]);
        }
        fixture.world.log.borrow_mut().clear();
        let directory = fixture.directory();
        let survey = (fixture.zone).survey(Ok(directory), &mut fixture.world, self.now_us);
        let count = reads(&fixture.world).len();
        (survey, count)
    }

    fn tick(&mut self, rest_us: u64) -> (Survey, usize) {
        let (survey, count) = self.survey();
        let fixture = &mut self.fixture;
        let ended_us = self.now_us + count as u64 * self.read_us;
        fixture.zone.ended(&survey.observation().id, ended_us);
        let tick_us = fixture.zone.bounds.config().tick_us;
        self.now_us = ended_us.max(self.now_us + tick_us) + rest_us;
        (survey, count)
    }

    fn warmed(hosts: u64, shards: u32, tick_us: u64, read_us: u64) -> Self {
        let mut service = Self::new(hosts, shards, tick_us, read_us);
        for _ in 0..10 {
            let (survey, count) = service.tick(0);
            assert_eq!(
                count,
                1 + 3 * shards as usize,
                "the census and three a shard"
            );
            assert_eq!(health(&survey, 1), Some(Health::Available));
        }
        service.fixture.world.volume(volume(1), error());
        service
    }
}

fn health(survey: &Survey, number: u32) -> Option<Health> {
    let shards = &survey.observation().zone.as_ref().unwrap().shards;
    let view = shards.iter().find(|view| view.shard == id(number)).unwrap();
    let records = view.records.as_ref().unwrap().as_ref().unwrap();
    records.judgement.health
}

fn verdict(survey: &Survey, number: u64) -> HostEvidence {
    let hosts = &survey.observation().zone.as_ref().unwrap().hosts;
    let view = hosts.iter().find(|view| view.entry.host == host(number));
    view.unwrap().verdict
}

#[test]
fn a_zone_of_1000_shards_at_7_ms_a_read_reads_its_error_volume_lost_on_the_second_listing() {
    let mut service = Service::warmed(100, 1_000, TICK, 7 * MS);
    let (first, _) = service.tick(0);
    assert_eq!(health(&first, 1), Some(Health::Impaired));
    assert_eq!(state_of(first.plan(), 1), IMPAIRED);
    let started_us = service.now_us;
    let (second, count) = service.tick(0);
    assert_eq!(count, 3_001);
    assert_eq!(
        service.now_us - started_us,
        21_007 * MS,
        "the tick's length"
    );
    assert_eq!(health(&second, 1), Some(Health::Lost));
    assert_eq!(state_of(second.plan(), 1), REPLACING);
}

#[test]
fn two_shards_at_400_ms_a_read_read_their_error_volume_lost_on_the_second_listing() {
    for (tick_us, length_us) in [(TICK, TICK), (S, 2_800 * MS)] {
        let mut service = Service::warmed(3, 2, tick_us, 400 * MS);
        let (first, _) = service.tick(0);
        assert_eq!(health(&first, 1), Some(Health::Impaired), "{tick_us}");
        let started_us = service.now_us;
        let (second, count) = service.tick(0);
        assert_eq!(count, 7);
        assert_eq!(service.now_us - started_us, length_us, "{tick_us}");
        assert_eq!(health(&second, 1), Some(Health::Lost), "{tick_us}");
        assert_eq!(state_of(second.plan(), 1), REPLACING, "{tick_us}");
    }
}

#[test]
fn under_ticks_that_ran_over_a_host_s_absence_count_grows_and_its_answered_window_restarts() {
    let mut service = Service::new(3, 2, S, 400 * MS);
    service.silent = Some(1);
    (service.fixture.world.instances).retain(|listed| listed.instance != instance(1));
    for tick in 1..=30 {
        let (survey, _) = service.tick(0);
        let zone = &service.fixture.zone;
        let absent = InstanceEvidence::Absent { ticks: tick };
        assert_eq!(zone.instances.evidence(host(1), zone.ticks), absent);
        let message = "each tick starts 2.8 s after the last, past two tick periods of 1 s";
        let unknown = HostEvidence::Unknown;
        assert_eq!(verdict(&survey, 1), unknown, "tick {tick}: {message}");
    }
}

#[test]
fn over_the_same_84_s_in_ticks_inside_their_period_that_host_reads_lost() {
    let mut service = Service::new(3, 2, S, 0);
    service.silent = Some(1);
    (service.fixture.world.instances).retain(|listed| listed.instance != instance(1));
    let mut last = HostEvidence::Unknown;
    for tick in 1..=84 {
        let (survey, _) = service.tick(0);
        let zone = &service.fixture.zone;
        let absent = InstanceEvidence::Absent { ticks: tick };
        assert_eq!(zone.instances.evidence(host(1), zone.ticks), absent);
        last = verdict(&survey, 1);
    }
    assert_eq!(
        last,
        HostEvidence::Lost,
        "each tick starts 1 s after the last"
    );
}

#[test]
fn a_loop_that_stood_still_past_the_bound_between_ticks_restarts_the_error_run() {
    for (tick_us, rest_us) in [(S, S), (TICK, TICK)] {
        let mut service = Service::warmed(3, 2, tick_us, 400 * MS);
        service.tick(rest_us);
        let (second, _) = service.tick(0);
        assert_eq!(health(&second, 1), Some(Health::Lost), "{tick_us}");
        let mut service = Service::warmed(3, 2, tick_us, 400 * MS);
        service.tick(rest_us + 1);
        let (second, _) = service.tick(0);
        assert_eq!(health(&second, 1), Some(Health::Impaired), "{tick_us}");
    }
}

#[test]
fn the_end_of_a_tick_whose_listing_failed_leaves_the_next_listing_the_first_of_its_run() {
    let mut service = Service::warmed(3, 2, S, 400 * MS);
    let (first, _) = service.tick(0);
    assert_eq!(health(&first, 1), Some(Health::Impaired));
    service.fixture.world.faults.volumes = true;
    let (failed, _) = service.tick(0);
    assert_eq!(health(&failed, 1), None);
    service.fixture.world.faults.volumes = false;
    let (third, _) = service.tick(0);
    assert_eq!(health(&third, 1), Some(Health::Impaired), "a run of one");
    let (fourth, _) = service.tick(0);
    assert_eq!(health(&fourth, 1), Some(Health::Lost), "a run of two");
}

fn stopped_for_us(service: &Service) -> u64 {
    let zone = &service.fixture.zone;
    match zone.instances.evidence(host(1), zone.ticks) {
        InstanceEvidence::Listed { stopped_us, .. } => stopped_us,
        other => panic!("{other:?}"),
    }
}

fn stop_first(service: &mut Service) {
    let mut listed = service.fixture.world.instances.iter_mut();
    let first = listed.find(|listed| listed.instance == instance(1));
    *first.unwrap() = stopped();
}

#[test]
fn a_repeated_survey_s_end_keeps_the_volume_run_and_the_stopped_dwell_across_long_ticks() {
    let mut service = Service::warmed(3, 2, TICK, 3 * S);
    stop_first(&mut service);
    let directory = service.fixture.directory();
    let world = &mut service.fixture.world;
    (service.fixture.zone).survey(Ok(directory), world, service.now_us);
    let counted = service.fixture.zone.ticks;
    service.now_us += S;
    let (repeat, _) = service.tick(0);
    assert_eq!(service.fixture.zone.ticks, counted, "one numbered tick");
    assert_eq!(repeat.status().tick, counted + 1, "two surveys");
    assert_eq!(health(&repeat, 1), Some(Health::Impaired));
    assert_eq!(stopped_for_us(&service), S, "from the first survey");
    for listing in 1..=4 {
        let started_us = service.now_us;
        let (survey, _) = service.tick(0);
        assert_eq!(service.now_us - started_us, 21 * S, "listing {listing}");
        assert_eq!(health(&survey, 1), Some(Health::Lost), "listing {listing}");
        let dwelt_us = S + listing * 2 * TICK;
        assert_eq!(stopped_for_us(&service), dwelt_us, "listing {listing}");
    }
}

#[test]
fn a_late_listing_starts_its_own_run_or_dwell_anew_and_leaves_the_other_listing_s_as_it_stands() {
    let (lost, impaired) = (Some(Health::Lost), Some(Health::Impaired));
    for late in [(false, false), (true, false), (false, true), (true, true)] {
        let mut service = Service::warmed(3, 2, TICK, 400 * MS);
        stop_first(&mut service);
        let (first, _) = service.tick(0);
        assert_eq!(health(&first, 1), impaired, "{late:?}");
        assert_eq!(stopped_for_us(&service), 0, "{late:?}");
        service.fixture.world.faults.late = late;
        let (second, _) = service.tick(0);
        let (run, dwell_us) = (
            if late.1 { impaired } else { lost },
            if late.0 { 0 } else { TICK },
        );
        assert_eq!(health(&second, 1), run, "{late:?}");
        assert_eq!(stopped_for_us(&service), dwell_us, "{late:?}");
        service.fixture.world.faults.late = (false, false);
        let (third, _) = service.tick(0);
        assert_eq!(health(&third, 1), lost, "{late:?}");
<<<<<<< HEAD
        let dwell_us = if late.0 { 0 } else { 2 * TICK };
        assert_eq!(stopped_us(&service), dwell_us, "{late:?}");
        service.tick(0);
        assert_eq!(stopped_us(&service), dwell_us + TICK, "{late:?}");
||||||| merged common ancestors
        assert_eq!(stopped_us(&service), dwell_us + TICK, "{late:?}");
=======
        assert_eq!(stopped_for_us(&service), dwell_us + TICK, "{late:?}");
>>>>>>> c3a8048656e545897d734f6150d7ac3e873f31c0
    }
}

#[test]
fn an_end_for_another_tick_or_a_second_end_that_differs_changes_nothing() {
    let ended = START + 21_007 * MS;
    let reported = |ends: &[(u64, u64)], second_us: u64| {
        let mut volumes = VolumeMemory::new(&bounds());
        let mut instances = InstanceMemory::new(&bounds());
        let zone = directory(1, 1);
        volumes.observe(Ok(&erring()), 1, START).unwrap();
        instances.observe(&zone, Ok(&[]), 1, START).unwrap();
        for &(tick, ended_us) in ends {
            volumes.ended(tick, ended_us);
            instances.ended(tick, ended_us);
        }
        volumes.observe(Ok(&erring()), 2, second_us).unwrap();
        instances.observe(&zone, Ok(&[]), 2, second_us).unwrap();
        (volumes.health(volume(1), 2), instances.evidence(host(1), 2))
    };
    let listing = "the listing's tick";
    assert_eq!(reported(&[(1, ended)], ended), CONTINUED, "{listing}");
    assert_eq!(reported(&[(2, ended)], ended), RESTARTED, "a later tick");
    assert_eq!(reported(&[(0, ended)], ended), RESTARTED, "an earlier one");
    let hour = START + 3_600 * S;
    let both = [(1, ended), (1, hour)];
    assert_eq!(reported(&both, ended), CONTINUED, "the first end");
    assert_eq!(reported(&both, hour), RESTARTED, "the second end");
}

#[test]
fn an_end_reported_behind_a_survey_made_early_reaches_its_listing() {
    let mut service = Service::new(3, 2, S, 0);
    for _ in 0..30 {
        service.tick(0);
    }
    let numbered = service.fixture.zone.ticks;
    service.now_us -= S / 2 + 1;
    let (early, _) = service.tick(0);
    assert_eq!(service.fixture.zone.ticks, numbered, "inside half a period");
    assert_eq!(early.status().tick, numbered + 1, "the survey's own count");
    service.read_us = 400 * MS;
    service.fixture.world.volume(volume(1), error());
    (service.fixture.world.instances).retain(|listed| listed.instance != instance(1));
    let absences = |service: &Service| {
        let zone = &service.fixture.zone;
        zone.instances.evidence(host(1), zone.ticks)
    };
    let (first, _) = service.tick(0);
    assert_eq!(health(&first, 1), Some(Health::Impaired));
    assert_eq!(absences(&service), InstanceEvidence::Absent { ticks: 1 });
    let (second, count) = service.tick(0);
    assert_eq!(count, 7, "a tick of 2.8 s under a tick period of 1 s");
    assert_eq!(absences(&service), InstanceEvidence::Absent { ticks: 2 });
    assert_eq!(health(&second, 1), Some(Health::Lost));
    assert_eq!(state_of(second.plan(), 1), REPLACING);
}

#[test]
fn an_end_reported_for_a_superseded_observation_reaches_no_listing() {
    let third = |delayed: bool| {
        let mut service = Service::warmed(3, 2, TICK, 0);
        let started = service.now_us;
        let (first, _) = service.survey();
        assert_eq!(health(&first, 1), Some(Health::Impaired));
        service.now_us = started + 6 * S;
        let (second, _) = service.survey();
        assert_eq!(health(&second, 1), Some(Health::Lost), "a run of two");
        let zone = &mut service.fixture.zone;
        if delayed {
            zone.ended(&first.observation().id, started + 30 * S);
        }
        zone.ended(&second.observation().id, started + 7 * S);
        service.now_us = started + 38 * S;
        let (third, _) = service.survey();
        health(&third, 1)
    };
    let restarted = Some(Health::Impaired);
    assert_eq!(third(false), restarted, "32 s behind the second listing");
    assert_eq!(third(true), restarted, "the first observation's end");
}

#[test]
fn a_second_listing_of_one_numbered_tick_takes_an_end_of_its_own() {
    let (first_end, second_us, second_end) = (START + 5 * S, START + 6 * S, START + 40 * S);
    let third = |ends: &[u64], third_us: u64| {
        let mut volumes = VolumeMemory::new(&bounds());
        let mut instances = InstanceMemory::new(&bounds());
        let zone = directory(1, 1);
        volumes.observe(Ok(&erring()), 1, START).unwrap();
        instances.observe(&zone, Ok(&[]), 1, START).unwrap();
        volumes.ended(1, first_end);
        instances.ended(1, first_end);
        volumes.observe(Ok(&erring()), 1, second_us).unwrap();
        instances.observe(&zone, Ok(&[]), 1, second_us).unwrap();
        for &ended_us in ends {
            volumes.ended(1, ended_us);
            instances.ended(1, ended_us);
        }
        volumes.observe(Ok(&erring()), 2, third_us).unwrap();
        instances.observe(&zone, Ok(&[]), 2, third_us).unwrap();
        (volumes.health(volume(1), 2), instances.evidence(host(1), 2))
    };
    let hour = START + 3_600 * S;
    assert_eq!(third(&[second_end], second_end + TICK), CONTINUED);
    assert_eq!(third(&[second_end], second_end + TICK + 1), RESTARTED);
    assert_eq!(third(&[second_end, hour], second_end + TICK), CONTINUED);
    assert_eq!(third(&[second_end, hour], hour), RESTARTED, "its first end");
    assert_eq!(third(&[], second_us + 2 * TICK), CONTINUED);
    assert_eq!(third(&[], second_us + 2 * TICK + 1), RESTARTED);
}
