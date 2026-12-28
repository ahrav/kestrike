use crate::failover::reconcile::Reconciler;
use crate::failover::report::{Health, Phase, RecordedRole, VolumeEntry};
use crate::failover::sim::host;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::failover::zone_loop::{Tick, ZoneLoop};
use crate::net::ownership::ActivatedEpoch;
use crate::storage::store::Client;
use crate::storage::store::sim::{AsReconciler, MemLog};

use super::observe::{Fixture, S, START};
use super::survey::{designate_all, designate_attached, warm};
use super::world::Recording;

/// The first tick after designation starts the standby's silence bound.
pub(super) const NAMED: u64 = START + 200 * S;

const PROTECTED: (ShardState, Option<Blocker>) = (ShardState::Protected, None);
const SILENT: (ShardState, Option<Blocker>) =
    (ShardState::StandbySilent, Some(Blocker::StandbySilent));

pub(super) fn zone(shards: u32) -> Fixture {
    let mut fixture = Fixture::new(6, shards);
    fixture.waiting = true;
    warm(&mut fixture, 12);
    fixture
}

pub(super) fn tick(fixture: &mut Fixture, quiet: &[u64], now_us: u64) -> Tick {
    for number in (1..=fixture.hosts).filter(|number| !quiet.contains(number)) {
        fixture.publish(number, &[]);
    }
    let directory = Ok(fixture.directory());
    fixture.zone.tick(directory, &mut fixture.world, now_us)
}

/// The state and blocker of shard `number`'s row, the part's count of silent standbys and whether the shard's
/// exposure clock runs.
fn read(tick: &Tick, number: u32) -> ((ShardState, Option<Blocker>), u32, bool) {
    let rows = &tick.survey.status().shards;
    let row = rows.iter().find(|row| row.shard.get() == number).unwrap();
    let silent = tick.part.blockers[Blocker::StandbySilent.position()];
    ((row.state, row.blocker), silent, row.exposure_us.is_some())
}

#[test]
fn the_bound_is_the_restart_grace_the_staleness_bound_and_the_fresh_window() {
    let bounds = &zone(1).zone.bounds;
    assert_eq!(bounds.fresh_us(), 30 * S, "three report periods of 10 s");
    assert_eq!(bounds.standby_silent_us(), (60 + 3 + 30) * S);
}

/// H3's reports hold an empty entry list under an unavailable producer gauge: shard 1 reads `Protected` for 93 s,
/// then `StandbySilent`, counted once with its exposure clock open, until the entry returns.
#[test]
fn a_standby_with_no_wait_entry_reads_silent_past_the_bound_and_protected_once_the_entry_returns() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    for at in 0..=9 {
        let inside = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
        assert!(inside.survey.plan().steps.is_empty());
    }
    for at in 10..=40 {
        let past = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&past, 1), (SILENT, 1, true), "{at}0 s");
        assert!(
            past.survey.plan().steps.is_empty(),
            "the state plans no step"
        );
    }
    fixture.stopped.clear();
    let returned = tick(&mut fixture, &[], NAMED + 410 * S);
    assert_eq!(read(&returned, 1), (PROTECTED, 0, false));
}

/// The 93 s bound starts at the last accepted report containing the entry.
#[test]
fn a_standby_whose_entry_leaves_for_less_than_the_bound_stays_protected() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    for at in 0..=20 {
        let waiting = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&waiting, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    fixture.stopped.insert((3, 1));
    for at in 21..=29 {
        let restarting = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&restarting, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    fixture.stopped.clear();
    for at in 30..=45 {
        let back = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&back, 1), (PROTECTED, 0, false), "{at}0 s");
    }
}

/// H3 publishes nothing from 50 s to 400 s: the shard reads `StandbyUnknown` through 140 s and `StandbySilent`
/// from 150 s. The bound restarts at the first survey that reads H3 live again.
#[test]
fn a_standby_whose_host_is_itself_silent_reads_unknown_and_its_return_starts_the_bound_again() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    let unknown = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    assert_eq!(read(&tick(&mut fixture, &[], NAMED), 1).0, PROTECTED);
    for at in 5..=14 {
        let quiet = tick(&mut fixture, &[3], NAMED + at * 10 * S);
        assert_eq!(read(&quiet, 1), (unknown, 0, true), "{at}0 s");
    }
    for at in 15..=40 {
        let quiet = tick(&mut fixture, &[3], NAMED + at * 10 * S);
        assert_eq!(read(&quiet, 1), (SILENT, 1, true), "{at}0 s");
    }
    for at in 41..=50 {
        let back = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&back, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    let past = tick(&mut fixture, &[], NAMED + 510 * S);
    assert_eq!(read(&past, 1), (SILENT, 1, true));
}

/// A host reads live from its second accepted report, so a new loop's bound starts at its second survey.
#[test]
fn a_new_loop_s_bound_starts_behind_its_first_accepted_report_of_the_host() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    for at in 0..=9 {
        let aged = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&aged, 1).0, PROTECTED, "{at}0 s");
    }
    let aged = tick(&mut fixture, &[], NAMED + 100 * S);
    assert_eq!(read(&aged, 1).0, SILENT);
    let recording = Recording {
        inner: AsReconciler(fixture.store.clone()),
        log: fixture.world.log.clone(),
    };
    let client = Client::open(recording, MemLog::default()).unwrap();
    fixture.zone = ZoneLoop::new(Reconciler::new(client), fixture.zone.bounds.clone());
    let restarted = NAMED + 110 * S;
    let first = tick(&mut fixture, &[], restarted);
    assert_eq!(read(&first, 1).0.0, ShardState::StandbyUnknown);
    for at in 1..=10 {
        let inside = tick(&mut fixture, &[], restarted + at * 10 * S);
        assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    let past = tick(&mut fixture, &[], restarted + 110 * S);
    assert_eq!(read(&past, 1), (SILENT, 1, true));
}

/// H5 is standby of shards 1 and 2 and seals the wait entry of shard 2 alone.
#[test]
fn a_host_with_two_standby_roles_reads_silent_for_the_one_whose_entry_is_absent() {
    let mut fixture = zone(2);
    designate_attached(&mut fixture, 1, host(5));
    designate_attached(&mut fixture, 2, host(5));
    fixture.stopped.insert((5, 1));
    for at in 0..=9 {
        let inside = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    let past = tick(&mut fixture, &[], NAMED + 100 * S);
    assert_eq!(read(&past, 1), (SILENT, 1, true));
    assert_eq!(read(&past, 2), (PROTECTED, 1, false));
}

#[test]
fn the_loop_s_parts_give_the_standby_silent_row_its_control_pair() {
    use crate::failover::report::alarm_tests::controls::{self, Twin};
    use crate::failover::report::alarm_tests::fired_on_parts;
    let parts = |stopped: bool| {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        if stopped {
            fixture.stopped.insert((3, 1));
        }
        let ticks = (0..=20).map(|at| tick(&mut fixture, &[], NAMED + at * 10 * S).part);
        ticks.collect::<Vec<_>>()
    };
    let (fault, clean) = (parts(true), parts(false));
    let at = Blocker::StandbySilent.position();
    let last = |parts: &[crate::failover::report::status::ZonePart]| parts[20].blockers[at];
    assert_eq!(
        Twin {
            fault: last(&fault),
            clean: last(&clean),
        },
        controls::standby_silent()
    );
    assert_eq!(fired_on_parts("standby-silent", &fault), 1);
    assert_eq!(fired_on_parts("standby-silent", &clean), 0);
}

#[test]
fn a_standby_beside_an_owner_that_does_not_read_live_is_not_read_silent() {
    for stops_at in [5, 15] {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        fixture.stopped.insert((3, 1));
        for at in 0..stops_at {
            tick(&mut fixture, &[], NAMED + at * 10 * S);
        }
        for at in stops_at..=60 {
            let stopped = tick(&mut fixture, &[2], NAMED + at * 10 * S);
            let (row, silent, _) = read(&stopped, 1);
            let fresh = at < stops_at + 3;
            let expected = if fresh && at >= 10 { SILENT } else { PROTECTED };
            assert_eq!(row, expected, "owner silent from {stops_at}0 s, at {at}0 s");
            assert_eq!(silent, u32::from(row == SILENT));
            assert!(stopped.survey.plan().steps.is_empty());
        }
        for at in 61..=70 {
            let back = tick(&mut fixture, &[], NAMED + at * 10 * S);
            assert_eq!(read(&back, 1), (PROTECTED, 0, false), "{at}0 s");
        }
        let past = tick(&mut fixture, &[], NAMED + 710 * S);
        assert_eq!(read(&past, 1), (SILENT, 1, true));
    }
}

#[test]
fn the_control_that_reads_an_owner_of_any_verdict_as_live_reads_the_standby_silent() {
    use crate::failover::zone_loop::silent::OWNER_UNREAD;
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    OWNER_UNREAD.set(true);
    let mut planted = tick(&mut fixture, &[2], NAMED);
    for at in 1..=25 {
        planted = tick(&mut fixture, &[2], NAMED + at * 10 * S);
    }
    OWNER_UNREAD.set(false);
    let needs = (ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady));
    assert_eq!(
        read(&planted, 1),
        (needs, 0, true),
        "the planted owner condition reads a standby beside an owner that publishes nothing as silent"
    );
}

/// H3 seals its wait entry for 200 s and then stops: the bound runs from the last accepted report that holds it.
#[test]
fn a_standby_whose_entry_stops_reads_silent_past_the_bound_behind_its_last_accepted_entry() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    for at in 0..=20 {
        let waiting = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&waiting, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    fixture.stopped.insert((3, 1));
    for at in 21..=29 {
        let inside = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    let past = tick(&mut fixture, &[], NAMED + 300 * S);
    assert_eq!(read(&past, 1), (SILENT, 1, true));
}

/// H3 publishes `entry` in place of its wait entry of shard 1.
fn tick_with(fixture: &mut Fixture, entry: VolumeEntry, now_us: u64) -> Tick {
    for number in (1..=fixture.hosts).filter(|&number| number != 3) {
        fixture.publish(number, &[]);
    }
    fixture.publish(3, &[entry]);
    let directory = Ok(fixture.directory());
    fixture.zone.tick(directory, &mut fixture.world, now_us)
}

#[test]
fn the_wait_entry_is_read_by_its_phase_its_role_its_naming_and_its_volume() {
    let other = crate::failover::records::VolumeId::new("vol-0000000000000beef").unwrap();
    type Change = fn(&mut VolumeEntry);
    let rows: [(&str, Change, _); 5] = [
        ("as sealed", |_| {}, PROTECTED),
        ("phase parked", |e| e.phase = Some(Phase::Parked), SILENT),
        (
            "role unrecorded",
            |e| e.role = Some(RecordedRole::Unrecorded),
            SILENT,
        ),
        ("not named", |e| e.named = Some(false), SILENT),
        ("another volume", |_| {}, SILENT),
    ];
    for (row, change, expected) in rows {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        let mut entry = fixture.waits(3).remove(0);
        let sealed = (entry.phase, entry.role, entry.named);
        let waiting = (
            Some(Phase::Standby),
            Some(RecordedRole::Standby),
            Some(true),
        );
        assert_eq!(sealed, waiting);
        change(&mut entry);
        if row == "another volume" {
            entry.volume = other;
        }
        fixture.stopped.insert((3, 1));
        let mut last = tick_with(&mut fixture, entry, NAMED);
        for at in 1..=10 {
            last = tick_with(&mut fixture, entry, NAMED + at * 10 * S);
        }
        assert_eq!(read(&last, 1).0, expected, "{row}");
    }
}

/// At 100 s H3 publishes no new report, so the loop accepts none there. A rule that measures the absence to the
/// survey's time reads the standby silent at 100 s.
#[test]
fn the_bound_is_crossed_by_an_accepted_report_of_the_standby_s_host() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    for at in 0..=9 {
        let inside = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    let unpublished = tick(&mut fixture, &[3], NAMED + 100 * S);
    assert_eq!(read(&unpublished, 1), (PROTECTED, 0, false));
    let published = tick(&mut fixture, &[], NAMED + 110 * S);
    assert_eq!(read(&published, 1), (SILENT, 1, true));
    let kept = tick(&mut fixture, &[3], NAMED + 120 * S);
    assert_eq!(read(&kept, 1), (SILENT, 1, true), "a silent reading stands");
}

/// The instance listing fails on the survey at 50 s. A rule that ends the run on every survey without two live
/// verdicts starts the bound again at 60 s and reads the standby silent from 160 s.
#[test]
fn a_survey_with_no_instance_listing_keeps_the_run_and_reads_no_standby_silent() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    let unlisted = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    for at in 0..=11 {
        fixture.world.faults.instances = at == 5 || at == 11;
        let seen = tick(&mut fixture, &[], NAMED + at * 10 * S);
        let row = read(&seen, 1);
        match at {
            5 | 11 => {
                assert!(seen.survey.silent().is_empty(), "{at}0 s");
                assert_eq!(row, (unlisted, 0, true), "{at}0 s");
            }
            10 => assert_eq!(row, (SILENT, 1, true)),
            _ => assert_eq!(row, (PROTECTED, 0, false), "{at}0 s"),
        }
    }
}

#[test]
fn a_report_key_that_changes_on_a_survey_with_no_instance_listing_ends_the_run() {
    use crate::failover::report::ReportKey;
    use crate::failover::zone_loop::directory::{DerivedKey, Directory};
    const ROTATED: [u8; 32] = [0x91; 32];
    for rekeyed in [2, 3] {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        fixture.stopped.insert((3, 1));
        let rotated = |fixture: &mut Fixture, now_us: u64| {
            for number in 1..=fixture.hosts {
                fixture.publish(number, &[]);
            }
            let mut listing = super::directory::listing(fixture.hosts, fixture.shards);
            listing.version = 2;
            let mut keys = super::directory::report_keys(&listing);
            let report = |(of, key): &&mut (_, DerivedKey)| {
                *of == host(rekeyed) && matches!(key, DerivedKey::Report(_))
            };
            let key = keys.iter_mut().find(report).unwrap();
            key.1 = DerivedKey::Report(ReportKey::derive(&ROTATED));
            let directory = Directory::new(listing, keys).unwrap();
            fixture.zone.tick(Ok(directory), &mut fixture.world, now_us)
        };
        for at in 0..=16 {
            fixture.world.faults.instances = at == 5;
            if at == 5 {
                fixture.rekey(rekeyed, &ROTATED);
            }
            let seen = match at < 5 {
                true => tick(&mut fixture, &[], NAMED + at * 10 * S),
                false => rotated(&mut fixture, NAMED + at * 10 * S),
            };
            let silent = seen.survey.silent().len();
            assert_eq!(silent, usize::from(at == 16), "host {rekeyed}: {at}0 s");
        }
    }
}

/// The loop makes no survey between 40 s and `resumed`. A gap of the fresh window, 30 s, keeps the run; a longer
/// one starts a new run at the first survey behind it. A rule that keeps the run across every gap reads the
/// standby silent at 100 s in both rows.
#[test]
fn a_run_ends_where_its_evidence_stands_on_no_survey_for_longer_than_the_fresh_window() {
    for (resumed, silent_at) in [(7, 10), (8, 18)] {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        fixture.stopped.insert((3, 1));
        for at in (0..=4).chain(resumed..=20) {
            let row = read(&tick(&mut fixture, &[], NAMED + at * 10 * S), 1);
            let expected = match at < silent_at {
                true => (PROTECTED, 0, false),
                false => (SILENT, 1, true),
            };
            assert_eq!(row, expected, "resumed at {resumed}0 s, at {at}0 s");
        }
    }
}

#[test]
fn an_owner_that_reads_unknown_on_one_survey_ends_the_run() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    for at in 0..=20 {
        let quiet: &[u64] = if (6..=9).contains(&at) { &[2] } else { &[] };
        let row = read(&tick(&mut fixture, quiet, NAMED + at * 10 * S), 1);
        let expected = match at < 20 {
            true => (PROTECTED, 0, false),
            false => (SILENT, 1, true),
        };
        assert_eq!(row, expected, "{at}0 s");
    }
}

#[test]
fn a_report_key_that_changes_on_a_survey_that_leaves_the_shard_unread_ends_the_run() {
    use crate::failover::report::ReportKey;
    use crate::failover::zone_loop::directory::{DerivedKey, Directory};
    use crate::storage::store::sim::Arm;
    const ROTATED: [u8; 32] = [0x91; 32];
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    for at in 0..=12 {
        let waiting = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&waiting, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    fixture.stopped.insert((3, 1));
    fixture.rekey(3, &ROTATED);
    let rotated = |fixture: &mut Fixture, now_us: u64| {
        for number in 1..=fixture.hosts {
            fixture.publish(number, &[]);
        }
        let mut listing = super::directory::listing(fixture.hosts, fixture.shards);
        listing.version = 2;
        let mut keys = super::directory::report_keys(&listing);
        let report = |(of, key): &&mut (_, DerivedKey)| {
            *of == host(3) && matches!(key, DerivedKey::Report(_))
        };
        let key = keys.iter_mut().find(report).unwrap();
        key.1 = DerivedKey::Report(ReportKey::derive(&ROTATED));
        let directory = Directory::new(listing, keys).unwrap();
        fixture.zone.tick(Ok(directory), &mut fixture.world, now_us)
    };
    fixture.store.schedule(Arm::Pass);
    fixture.store.schedule(Arm::Unavailable);
    let unread = rotated(&mut fixture, NAMED + 130 * S);
    assert!(matches!(read(&unread, 1).0.0, ShardState::Unobserved(_)));
    for at in 14..=23 {
        let inside = rotated(&mut fixture, NAMED + at * 10 * S);
        assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    let past = rotated(&mut fixture, NAMED + 240 * S);
    assert_eq!(read(&past, 1), (SILENT, 1, true));
}

#[test]
fn a_failed_read_of_the_shard_keeps_the_run_of_two_hosts_that_read_live() {
    use crate::failover::report::ReportKey;
    use crate::failover::zone_loop::directory::{DerivedKey, Directory};
    use crate::storage::store::sim::Arm;
    const ROTATED: [u8; 32] = [0x91; 32];
    for (rekeyed, silent_at) in [(None, 10), (Some(2), 20), (Some(3), 20)] {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        fixture.stopped.insert((3, 1));
        let survey = |fixture: &mut Fixture, rotated: Option<u64>, now_us: u64| {
            let Some(number) = rotated else {
                return tick(fixture, &[], now_us);
            };
            for number in 1..=fixture.hosts {
                fixture.publish(number, &[]);
            }
            let mut listing = super::directory::listing(fixture.hosts, fixture.shards);
            listing.version = 2;
            let mut keys = super::directory::report_keys(&listing);
            let report = |(of, key): &&mut (_, DerivedKey)| {
                *of == host(number) && matches!(key, DerivedKey::Report(_))
            };
            let key = keys.iter_mut().find(report).unwrap();
            key.1 = DerivedKey::Report(ReportKey::derive(&ROTATED));
            let directory = Directory::new(listing, keys).unwrap();
            fixture.zone.tick(Ok(directory), &mut fixture.world, now_us)
        };
        for at in 0..=20 {
            let rotated = rekeyed.filter(|_| at >= 9);
            if at == 9 {
                if let Some(number) = rekeyed {
                    fixture.rekey(number, &ROTATED);
                }
                fixture.store.schedule(Arm::Pass);
                fixture.store.schedule(Arm::Unavailable);
            }
            let row = read(&survey(&mut fixture, rotated, NAMED + at * 10 * S), 1);
            let told = format!("host {rekeyed:?} rekeyed, {at}0 s");
            match at {
                9 => assert!(matches!(row.0.0, ShardState::Unobserved(_)), "{told}"),
                _ if at < silent_at => assert_eq!(row, (PROTECTED, 0, false), "{told}"),
                _ => assert_eq!(row, (SILENT, 1, true), "{told}"),
            }
        }
    }
}

#[test]
fn a_standby_that_enrolls_a_new_attach_and_pair_starts_a_new_bound() {
    use crate::failover::evidence::Pair;
    use crate::failover::records::{EventKind, RecordedPair, ShardRecord, VolumeRecord};
    use crate::storage::store::Key;
    for changed in ["both", "the attach alone", "the pair alone"] {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        fixture.stopped.insert((3, 1));
        for at in 0..=8 {
            let inside = tick(&mut fixture, &[], NAMED + at * 10 * S);
            assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
        }
        let shard = crate::net::ownership::Shard::new(1).unwrap();
        let record: ShardRecord = super::actuate::stored(&fixture.store, Key::Shard(shard));
        let held = |fixture: &Fixture| -> VolumeRecord {
            super::actuate::stored(&fixture.store, Key::Volume(record.active))
        };
        let before = held(&fixture);
        let (seq, pair) = (before.live(host(3)), before.enrolled(host(3)));
        let (seq, pair) = (seq.unwrap(), pair.unwrap());
        super::actuate::plant_stored(&fixture.store, record.active, |next| {
            next.pairs.retain(|pair| pair.host != host(3));
            let attach = match changed {
                "the pair alone" => seq,
                _ => {
                    let era = next.events[0].era;
                    let entry = next.events.iter_mut().find(|event| event.seq == seq);
                    entry.unwrap().kind = EventKind::Ended;
                    next.push(EventKind::Attach, host(3), era).unwrap()
                }
            };
            let other = Pair {
                exhid: crate::failover::evidence_tests::exhid(77),
                ..pair
            };
            let recorded = match changed {
                "the attach alone" => pair,
                "the pair alone" => other,
                _ => super::survey::standby_pair(next, host(3)),
            };
            next.pairs.push(RecordedPair {
                host: host(3),
                pair: recorded,
                attach,
                limits: None,
            });
        });
        let after = held(&fixture);
        let moved = (
            Some(seq) != after.live(host(3)),
            Some(pair) != after.enrolled(host(3)),
        );
        let expected = match changed {
            "the attach alone" => (true, false),
            "the pair alone" => (false, true),
            _ => (true, true),
        };
        assert_eq!(moved, expected, "{changed}");
        assert!(after.enrolled(host(3)).is_some(), "{changed}");
        for at in 9..=18 {
            let inside = tick(&mut fixture, &[], NAMED + at * 10 * S);
            assert_eq!(
                read(&inside, 1),
                (PROTECTED, 0, false),
                "{changed}: {at}0 s"
            );
        }
        let past = tick(&mut fixture, &[], NAMED + 190 * S);
        assert_eq!(read(&past, 1), (SILENT, 1, true), "{changed}");
    }
}

#[test]
fn an_owner_that_reads_unhealthy_on_one_survey_ends_the_run() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    for at in 0..=17 {
        match at {
            6 => assert!(fixture.health.insert(2, Health::Unhealthy).is_none()),
            _ => drop(fixture.health.remove(&2)),
        }
        let seen = tick(&mut fixture, &[], NAMED + at * 10 * S);
        let silent = seen.survey.silent().len();
        assert_eq!(silent, usize::from(at == 17), "{at}0 s");
        if at != 6 {
            let expected = match at < 17 {
                true => (PROTECTED, 0, false),
                false => (SILENT, 1, true),
            };
            assert_eq!(read(&seen, 1), expected, "{at}0 s");
        }
    }
}

#[test]
fn an_unhealthy_owner_keeps_the_run_only_where_its_report_shows_the_shard_served_at_the_record_s_tenure()
 {
    const GRACE_US: u64 = 60 * S;
    type Change = fn(&mut VolumeEntry);
    let later = |e: &mut VolumeEntry| {
        let (generation, epoch) = e.tenure.expect("the serving entry's tenure");
        e.tenure = Some((generation, ActivatedEpoch::new(epoch.get() + 2).unwrap()));
    };
    let rows: [(&str, bool, Option<Change>, Option<u64>); 6] = [
        ("a Report at the grace", true, Some(|_| {}), None),
        (
            "a Report one microsecond older than the grace",
            false,
            Some(|e| e.report_age_us = Some(GRACE_US + 1)),
            None,
        ),
        (
            "no Report age",
            false,
            Some(|e| e.report_age_us = None),
            None,
        ),
        ("another tenure", false, Some(later), None),
        ("no entry of the shard", false, None, None),
        (
            "a Report at the grace until the reports stop",
            true,
            Some(|_| {}),
            Some(15),
        ),
    ];
    for (row, kept, change, stops_at) in rows {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        fixture.stopped.insert((3, 1));
        assert!(fixture.health.insert(2, Health::Unhealthy).is_none());
        let mut served = fixture.serves(2);
        assert_eq!(served.len(), 1, "{row}: H2 owns shard 1");
        served[0].report_age_us = Some(GRACE_US);
        let entries: Vec<VolumeEntry> = match change {
            Some(change) => {
                change(&mut served[0]);
                served
            }
            None => Vec::new(),
        };
        for at in 0..=25 {
            let stopped = stops_at.is_some_and(|stops_at| at >= stops_at);
            for number in (1..=fixture.hosts).filter(|&number| number != 2) {
                fixture.publish(number, &[]);
            }
            if !stopped {
                fixture.publish(2, &entries);
            }
            let directory = Ok(fixture.directory());
            let now_us = NAMED + at * 10 * S;
            let seen = fixture.zone.tick(directory, &mut fixture.world, now_us);
            let fresh = stops_at.is_none_or(|stops_at| at < stops_at + 3);
            let expected = match kept && at >= 10 && fresh {
                true => SILENT,
                false => PROTECTED,
            };
            assert_eq!(read(&seen, 1).0, expected, "{row}, at {at}0 s");
        }
    }
}

#[test]
fn a_record_that_names_another_owner_starts_a_new_bound() {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::{Key, Outcome as Written, Store, Tracked, Write};
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    for at in 0..=15 {
        if at == 5 {
            let key = Key::Shard(crate::net::ownership::Shard::new(1).unwrap());
            let mut store = fixture.store.clone();
            let item = store.0.borrow().current(&key).cloned().unwrap();
            let mut planted: ShardRecord = super::actuate::stored(&store, key);
            assert_eq!(planted.owner, host(2));
            planted.owner = host(4);
            let write = Write::Exact {
                expect: item.version,
                value: planted.encoded(&key).unwrap(),
            };
            let written = store.write(&key, &write);
            assert!(matches!(written, Written::Committed(_)), "{written:?}");
        }
        let seen = tick(&mut fixture, &[], NAMED + at * 10 * S);
        let silent = seen.survey.silent().len();
        assert_eq!(silent, usize::from(at == 15), "{at}0 s");
    }
}

#[test]
fn a_report_key_that_changes_between_two_surveys_ends_the_run() {
    use crate::failover::report::ReportKey;
    use crate::failover::zone_loop::directory::{DerivedKey, Directory};
    const ROTATED: [u8; 32] = [0x91; 32];
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    let rotated = |fixture: &mut Fixture| {
        for number in 1..=fixture.hosts {
            fixture.publish(number, &[]);
        }
        let mut listing = super::directory::listing(fixture.hosts, fixture.shards);
        listing.version = 2;
        let mut keys = super::directory::report_keys(&listing);
        let report = |(of, key): &&mut (_, DerivedKey)| {
            *of == host(3) && matches!(key, DerivedKey::Report(_))
        };
        let key = keys.iter_mut().find(report).unwrap();
        key.1 = DerivedKey::Report(ReportKey::derive(&ROTATED));
        Directory::new(listing, keys).unwrap()
    };
    for at in 0..=4 {
        let inside = tick(&mut fixture, &[], NAMED + at * 10 * S);
        assert_eq!(read(&inside, 1), (PROTECTED, 0, false), "{at}0 s");
    }
    fixture.rekey(3, &ROTATED);
    for behind in [3, 6] {
        let directory = rotated(&mut fixture);
        let now_us = NAMED + (40 + behind) * S;
        fixture
            .zone
            .observe(Ok(directory), &mut fixture.world, now_us);
    }
    for at in 5..=15 {
        let directory = rotated(&mut fixture);
        let now_us = NAMED + at * 10 * S;
        let seen = fixture.zone.tick(Ok(directory), &mut fixture.world, now_us);
        let expected = match at < 15 {
            true => (PROTECTED, 0, false),
            false => (SILENT, 1, true),
        };
        assert_eq!(read(&seen, 1), expected, "{at}0 s");
    }
}

#[test]
fn an_owner_lost_beside_an_unread_standby_reads_blocked_and_fires_shard_blocked() {
    use std::collections::BTreeMap;

    use crate::failover::report::alarm_tests::{catalog, fired_on_parts};
    use crate::failover::report::status::{Class, ZonePart};
    use crate::failover::zone_loop::evidence::InstanceState;

    let history = |unread: bool, lost: bool| {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        let (mut parts, mut rows, mut classes) = (Vec::new(), Vec::new(), Vec::new());
        for at in 0..=80 {
            let mut quiet = Vec::new();
            if unread && at >= 5 {
                quiet.push(3);
            }
            if lost && at >= 20 {
                quiet.push(2);
                fixture.world.instances[1].state = InstanceState::Terminated;
            }
            let tick = tick(&mut fixture, &quiet, NAMED + at * 10 * S);
            rows.push(read(&tick, 1).0);
            classes.push(tick.classes[0]);
            parts.push(tick.part);
        }
        (parts, rows, classes)
    };
    let fired = |parts: &[ZonePart]| -> BTreeMap<String, usize> {
        let catalog = catalog();
        let rows = catalog["rows"].as_array().unwrap().iter();
        let in_records = |row: &&serde_json::Value| row["window"]["reports"].is_u64();
        let status = rows
            .filter(|row| row["source"] == "status")
            .filter(in_records);
        let ids = status.map(|row| row["id"].as_str().unwrap().to_owned());
        let counted = ids.map(|id| {
            let count = fired_on_parts(&id, parts);
            (id, count)
        });
        counted.filter(|(_, count)| *count > 0).collect()
    };
    let own = |before: &BTreeMap<String, usize>, behind: &BTreeMap<String, usize>| -> Vec<String> {
        let new = behind.keys().filter(|row| !before.contains_key(*row));
        new.cloned().collect()
    };
    let blocked = |classes: &[Class]| classes.iter().position(|class| *class == Class::Blocked);

    let (whole, lost) = (history(false, false), history(false, true));
    assert_ne!(own(&fired(&whole.0), &fired(&lost.0)), Vec::<String>::new());
    assert_eq!(
        blocked(&lost.2),
        None,
        "a live standby takes the shard over"
    );

    let (alone, both) = (history(true, false), history(true, true));
    assert_eq!(blocked(&alone.2), None, "the owner serves");
    assert_eq!(own(&fired(&alone.0), &fired(&both.0)), ["shard-blocked"]);
    let unconfirmed = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    assert_eq!(both.1.last(), Some(&unconfirmed));
    assert_eq!(both.2.last(), Some(&Class::Blocked));
    assert!(blocked(&both.2).is_some_and(|at| at >= 20), "{:?}", both.2);
}

#[test]
fn a_new_boot_of_the_standby_s_host_starts_a_new_bound() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    for at in 0..=20 {
        if at == 10 {
            fixture.stopped.insert((3, 1));
            fixture.reboot(3);
        }
        let row = read(&tick(&mut fixture, &[], NAMED + at * 10 * S), 1);
        let expected = match at < 20 {
            true => (PROTECTED, 0, false),
            false => (SILENT, 1, true),
        };
        assert_eq!(row, expected, "{at}0 s");
    }
}

#[test]
fn a_standby_with_no_wait_entry_reads_silent_past_the_bound_on_a_host_whose_agent_restarts_each_100_s()
 {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    fixture.stopped.insert((3, 1));
    for at in 0..=30 {
        if at > 0 && at % 10 == 0 {
            fixture.reboot(3);
        }
        let row = read(&tick(&mut fixture, &[], NAMED + at * 10 * S), 1);
        let expected = match at < 10 {
            true => (PROTECTED, 0, false),
            false => (SILENT, 1, true),
        };
        assert_eq!(row, expected, "{at}0 s");
    }
}

#[test]
fn the_loop_keeps_the_wait_stamps_of_each_shard_s_named_standby_alone() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    let sealed = fixture.waits(3).remove(0);
    assert_eq!(sealed.named, Some(true));
    for number in 1..=fixture.hosts {
        let entries = if number == 4 {
            vec![sealed]
        } else {
            Vec::new()
        };
        fixture.publish(number, &entries);
    }
    let directory = Ok(fixture.directory());
    fixture.zone.tick(directory, &mut fixture.world, NAMED);
    let stamp = |number: u64| {
        let reports = &fixture.zone.reports;
        reports.waited(host(number), sealed.shard, sealed.volume)
    };
    assert_eq!((stamp(3), stamp(4)), (Some(NAMED), None));
}

#[test]
fn a_named_standby_whose_wait_entry_reads_its_volume_detached_reads_silent_past_the_bound() {
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    let [wait] = fixture.waits(3)[..] else {
        panic!("one wait entry of host 3");
    };
    let blind = VolumeEntry {
        readiness: Some(crate::storage::Readiness::Detached),
        ..wait
    };
    fixture.stopped.insert((3, 1));
    let mut read_at = |at: u64| {
        for number in 1..=fixture.hosts {
            let entries: &[VolumeEntry] = if number == 3 { &[blind] } else { &[] };
            fixture.publish(number, entries);
        }
        let directory = Ok(fixture.directory());
        let now_us = NAMED + at * 10 * S;
        let tick = fixture.zone.tick(directory, &mut fixture.world, now_us);
        read(&tick, 1)
    };
    for at in 0..=9 {
        assert_eq!(read_at(at), (PROTECTED, 0, false), "{at}0 s");
    }
    for at in 10..=20 {
        assert_eq!(read_at(at), (SILENT, 1, true), "{at}0 s");
    }
}

/// QUIET-HOST: H3 sends its last report at the survey that names the run, and a doubt falls on a survey that
/// reads less than the whole zone. In the first history the shard's record read and H5's report read fail
/// together at 10 s. In the second H5 sends no report from 60 s to 90 s, so it is silent on the survey at 90 s
/// alone, whose instance listing fails. Each time the standby reads silent more than the bound behind the first
/// whole survey that follows the doubt, at 120 s and at 200 s. A run that keeps such a survey with no doubt
/// reads the standby silent at 100 s.
#[test]
fn a_doubt_on_a_survey_that_leaves_the_shard_or_the_listing_unread_starts_the_bound_anew() {
    use crate::storage::store::sim::Arm;
    let silent_at = |unread_shard: bool| {
        let mut fixture = zone(1);
        designate_all(&mut fixture);
        for at in 0..=3 {
            tick(&mut fixture, &[], NAMED + at * 10 * S);
        }
        let last_us = NAMED + 30 * S;
        let mut first = None;
        for at in 1..=22 {
            let quiet: &[u64] = match (unread_shard, at) {
                (false, 6..=9) => &[3, 5],
                _ => &[3],
            };
            match (unread_shard, at) {
                (true, 1) => {
                    fixture.store.schedule(Arm::Pass);
                    fixture.store.schedule(Arm::Unavailable);
                    fixture.world.faults.reports.insert(host(5));
                }
                (false, 9) => fixture.world.faults.instances = true,
                _ => {
                    fixture.world.faults.reports.clear();
                    fixture.world.faults.instances = false;
                }
            }
            let read = read(&tick(&mut fixture, quiet, last_us + at * 10 * S), 1);
            if read.1 == 1 && first.is_none() {
                assert_eq!(read.0.1, Some(Blocker::StandbySilent));
                first = Some(at * 10);
            }
        }
        first
    };
    assert_eq!(
        silent_at(true),
        Some(120),
        "an unread shard beside a failed read"
    );
    assert_eq!(
        silent_at(false),
        Some(200),
        "an unread listing beside a second silent host"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sixth {
    Answers,
    SettledAndUnreachable,
    RunningAndUnreachable,
}

fn silent_beside_retired_host_6(sixth: Sixth, every: bool) -> Option<u64> {
    use crate::failover::zone_loop::directory::DirectoryState;
    use crate::failover::zone_loop::observe::READS_EVERY_HOST;
    READS_EVERY_HOST.set(every);
    let mut fixture = zone(1);
    designate_all(&mut fixture);
    let mut listing = super::directory::listing(fixture.hosts, fixture.shards);
    listing.version += 1;
    listing.hosts[5].state = DirectoryState::Retired;
    fixture.listing = Some(listing);
    if sixth != Sixth::RunningAndUnreachable {
        let listed = &mut fixture.world.instances;
        listed.retain(|row| row.instance != super::directory::instance(6));
    }
    for at in 0..=5 {
        tick(&mut fixture, &[6], NAMED + at * 10 * S);
    }
    if sixth != Sixth::Answers {
        fixture.world.faults.reports.insert(host(6));
    }
    let last_us = NAMED + 50 * S;
    let mut first = None;
    for at in 1..=22 {
        let read = read(&tick(&mut fixture, &[3, 6], last_us + at * 10 * S), 1);
        if read.1 == 1 && first.is_none() {
            first = Some(at * 10);
        }
    }
    READS_EVERY_HOST.set(false);
    first
}

#[test]
fn a_failing_report_source_doubts_the_survey_for_a_retired_host_that_runs_and_not_for_a_settled_one()
 {
    let undoubted = silent_beside_retired_host_6(Sixth::Answers, false);
    assert!(undoubted.is_some());
    let settled = silent_beside_retired_host_6(Sixth::SettledAndUnreachable, false);
    assert_eq!(settled, undoubted);
    let running = silent_beside_retired_host_6(Sixth::RunningAndUnreachable, false);
    assert_eq!(running, None);
    let every = silent_beside_retired_host_6(Sixth::SettledAndUnreachable, true);
    assert_eq!(every, None, "a loop that reads every host on each tick");
}
