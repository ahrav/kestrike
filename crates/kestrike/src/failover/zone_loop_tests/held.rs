//! A live owner whose report holds the diagnostic entry that `host::recover::held_status` builds gives its shard the
//! blocker `restart-held` at the record's tenure and one attempt above it, reads blocked, plans no step and writes
//! nothing.

use crate::failover::records::ShardRecord;
use crate::failover::report::status::{CLASSES, Class};
use crate::failover::report::{Phase, RecordedRole, VolumeEntry};
use crate::failover::sim::host;
use crate::failover::standbys::lists_standby;
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::device_hold;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};
use crate::storage::store::sim::MemLog;
use crate::storage::store::{Client, Key};

use super::observe::{Fixture, S, START, id, owner_of, volume};
use super::survey::{designate_all, warm};

fn record(fixture: &Fixture) -> ShardRecord {
    let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    *client
        .read::<ShardRecord>(Key::Shard(id(1)))
        .unwrap()
        .value()
}

/// Commits `n` bumps of shard 1's record.
fn bump(fixture: &Fixture, n: u32) {
    let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    for _ in 0..n {
        let stored = client.read::<ShardRecord>(Key::Shard(id(1))).unwrap();
        client.bump(&stored).unwrap();
    }
}

/// The held restart's entry for a restart that read `read`.
pub(super) fn held(read: &ShardRecord) -> VolumeEntry {
    let status = crate::host::agent::tests::held_final(read, crate::host::link::tests::run(7));
    status.entry.expect("the held restart's entry")
}

pub(super) fn held_unsent(read: &ShardRecord) -> VolumeEntry {
    let run = crate::host::link::tests::run(7);
    let status = crate::host::agent::tests::held_unsent_final(read, run);
    status.entry.expect("the unsent hold's entry")
}

fn class(tick: &Tick, class: Class) -> u32 {
    let at = CLASSES.iter().position(|listed| *listed == class);
    tick.part.classes[at.unwrap()]
}

struct Run {
    tick: Tick,
    wrote: bool,
}

/// Six hosts; shard 1 has owner H2 and named standby H3.
fn fixture() -> Fixture {
    let mut fixture = Fixture::new(6, 1);
    fixture.waiting = true;
    warm(&mut fixture, 12);
    designate_all(&mut fixture);
    let record = record(&fixture);
    assert_eq!(
        (record.owner, record.standby),
        (owner_of(1, 6), Some(host(3)))
    );
    fixture
}

/// After `bumps` bumps, `publisher` reports `entries` once and every other host reports none; then each tick for
/// 300 s every host outside `silent` reports again.
fn run(bumps: u32, publisher: u64, entries: &[VolumeEntry], silent: &[u64]) -> Run {
    let mut fixture = fixture();
    bump(&fixture, bumps);
    let before = fixture.commits();
    for number in 1..=fixture.hosts {
        let published = if number == publisher { entries } else { &[] };
        fixture.publish(number, published);
    }
    let mut last = None;
    for at in 0..=30 {
        for number in (1..=fixture.hosts).filter(|number| !silent.contains(number)) {
            let published = if number == publisher { entries } else { &[] };
            fixture.publish(number, published);
        }
        let now_us = START + (200 + 10 * at) * S;
        let directory = Ok(fixture.directory());
        last = Some(fixture.zone.tick(directory, &mut fixture.world, now_us));
    }
    Run {
        tick: last.unwrap(),
        wrote: fixture.commits() != before,
    }
}

fn row(run: &Run) -> (ShardState, Option<Blocker>) {
    let row = run.tick.survey.status().shards[0];
    (row.state, row.blocker)
}

/// The record stands at the `E` the restart read or, after a committed bump, at `E + 1`; both read `restart-held`,
/// the class blocked, no step and no write. The tick keeps that class for the row, whose state alone fixes none.
/// Without the match, `E` reads `DeviceFailureHold` and `E + 1` no blocker.
#[test]
fn a_live_owner_s_held_restart_reads_restart_held_at_either_bump_outcome() {
    let read = record(&fixture());
    for bumps in [0, 1] {
        let run = run(bumps, 2, &[held(&read)], &[]);
        assert_eq!(
            row(&run),
            (ShardState::Protected, Some(Blocker::RestartHeld)),
            "bumps {bumps}"
        );
        assert_eq!(class(&run.tick, Class::Blocked), 1, "bumps {bumps}");
        assert_eq!(run.tick.classes, [Class::Blocked], "bumps {bumps}");
        let at = Blocker::RestartHeld.position();
        assert_eq!(run.tick.part.blockers[at], 1, "bumps {bumps}");
        assert_eq!(run.tick.part.stale_serving, 0, "bumps {bumps}");
        let steps = &run.tick.survey.plan().steps;
        let fence = crate::failover::zone_loop::plan::Step::End {
            shard: read.shard,
            host: read.owner,
            fenced: true,
        };
        let fenced = steps.iter().all(|step| *step == fence);
        assert!(
            fenced,
            "bumps {bumps}: only the held owner's fence: {steps:?}"
        );
        assert!(!run.wrote, "bumps {bumps}: the blocker writes no store key");
    }
}

/// Two attempts past the read, another host's report, another volume, another generation and a silent owner give
/// no `restart-held`.
#[test]
fn a_held_restart_entry_matches_only_its_owner_volume_generation_and_one_attempt() {
    let read = record(&fixture());
    let entry = held(&read);
    let other_volume = VolumeEntry {
        volume: volume(2),
        ..entry
    };
    let other_generation = VolumeEntry {
        tenure: Some((
            ShardGeneration::new(read.generation.get() + 1).unwrap(),
            ActivatedEpoch::new(2 * read.attempts).unwrap(),
        )),
        ..entry
    };
    let cases = [
        ("two attempts past the read", run(2, 2, &[entry], &[])),
        ("another host", run(0, 4, &[entry], &[])),
        ("another volume", run(0, 2, &[other_volume], &[])),
        ("another generation", run(0, 2, &[other_generation], &[])),
        ("a silent owner", run(0, 2, &[entry], &[2])),
    ];
    for (name, run) in cases {
        let (_, blocker) = row(&run);
        assert_ne!(blocker, Some(Blocker::RestartHeld), "{name}");
        assert_eq!(class(&run.tick, Class::Blocked), 0, "{name}");
    }
}

/// The readers of an entry's tenure, at `E` and `E + 1`: the join keeps the entry out of `ShardRecords::entries` and
/// sets `ShardRecords::held` for it; the standby census credits nothing; `device_hold`, which `holds_device` reads,
/// reads no hold.
#[test]
fn every_reader_of_an_entry_s_tenure_reads_the_held_restart_entry_as_a_diagnostic_at_e_and_e_plus_one()
 {
    let read = record(&fixture());
    let entry = held(&read);
    assert_eq!(
        (entry.role, entry.phase),
        (Some(RecordedRole::Owner), Some(Phase::Held))
    );
    assert!(!device_hold(&entry), "no device hold");
    let device = VolumeEntry {
        recovery: crate::failover::report::Recovery {
            check: Some(crate::failover::report::RecoveryCheck::FirstReport),
            store: None,
            ..entry.recovery
        },
        ..entry
    };
    assert!(
        device_hold(&device),
        "a hold at Report #1 reads a device hold"
    );
    for bumps in [0, 1] {
        let mut fixture = fixture();
        bump(&fixture, bumps);
        for number in 1..=fixture.hosts {
            let published = if number == 2 { vec![entry] } else { vec![] };
            fixture.publish(number, &published);
        }
        let observation = fixture.observe(START + 200 * S);
        let view = observation.zone.as_ref().expect("a zone view");
        let records = match &view.shards[0].records {
            Ok(Some(records)) => records,
            other => panic!("bumps {bumps}: {other:?}"),
        };
        assert!(
            records.entries.is_empty(),
            "bumps {bumps}: {:?}",
            records.entries
        );
        assert!(records.held, "bumps {bumps}");
        let owner = (view.hosts.iter())
            .find(|view| view.entry.host == host(2))
            .unwrap();
        let report = owner.report.as_ref().unwrap();
        assert!(
            !lists_standby(report, 1, volume(1)),
            "bumps {bumps}: no standby credit"
        );
    }
}

/// The owner's tenure ended for the store and its host's reports hold the store alarm that the agent kept of it, while
/// the shard record still names that tenure. Nobody reports the owner's present state, so the shard reads silent on
/// each tick and the seventh one's ticket is the one of `shard-silent`, as under reports with no entry of the shard.
#[test]
fn a_kept_store_alarm_at_the_record_s_tenure_leaves_its_shard_silent_for_the_silence_s_ticket() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    let alarm = crate::host::agent::tests::kept_store_alarm(&record(&fixture()));
    assert!(alarm.kept_alarm(), "{alarm:?}");
    for entries in [&[][..], &[alarm]] {
        let mut fixture = fixture();
        let parts: Vec<_> = (0..7)
            .map(|at| {
                for number in 1..=fixture.hosts {
                    fixture.publish(number, if number == 2 { entries } else { &[] });
                }
                let directory = Ok(fixture.directory());
                let now_us = START + (200 + 10 * at) * S;
                let tick = (fixture.zone).tick(directory, &mut fixture.world, now_us);
                assert_eq!(class(&tick, Class::Silent), 1, "tick {at}: {entries:?}");
                tick.part
            })
            .collect();
        assert_eq!(
            fired_on_parts("shard-silent", &parts[..5]),
            0,
            "{entries:?}"
        );
        assert_eq!(fired_on_parts("shard-silent", &parts), 1, "{entries:?}");
    }
}

/// An owner's own entry of the same ending names its role, so it is no kept alarm. It stands at the record's tenure and
/// its shard reads withdrawn.
#[test]
fn an_owner_s_own_entry_of_a_tenure_ended_for_the_store_leaves_its_shard_withdrawn() {
    let alarm = crate::host::agent::tests::kept_store_alarm(&record(&fixture()));
    let own = VolumeEntry {
        role: Some(RecordedRole::Owner),
        ..alarm
    };
    assert!(!own.kept_alarm(), "{own:?}");
    let reported = run(0, 2, &[own], &[]);
    assert_eq!(class(&reported.tick, Class::Withdrawn), 1);
}

/// The control: a match at the record's tenure alone misses the restart whose bump committed.
#[test]
fn the_control_that_matches_the_record_s_tenure_alone_misses_the_committed_bump() {
    use crate::failover::zone_loop::observe::HELD_AT_RECORD_ONLY;
    let read = record(&fixture());
    HELD_AT_RECORD_ONLY.set(true);
    let planted = run(1, 2, &[held(&read)], &[]);
    HELD_AT_RECORD_ONLY.set(false);
    assert_eq!(
        row(&planted),
        (ShardState::Protected, None),
        "the planted match at the record's tenure alone misses the committed bump"
    );
}

#[test]
fn a_restart_held_on_an_unsent_bump_sets_its_flag_and_leaves_the_survey_as_with_no_owner_entry() {
    let read = record(&fixture());
    let entry = held_unsent(&read);
    assert!(entry.held_unsent() && !entry.held_restart(), "{entry:?}");
    let (absent, reported) = (run(0, 2, &[], &[]), run(0, 2, &[entry], &[]));
    assert_eq!(row(&reported), (ShardState::Protected, None));
    assert_eq!(class(&reported.tick, Class::Silent), 1);
    assert_eq!(row(&reported), row(&absent));
    assert_eq!(reported.tick.part.classes, absent.tick.part.classes);
    assert_eq!(reported.tick.part.blockers, absent.tick.part.blockers);
    let steps = |run: &Run| run.tick.survey.plan().steps.clone();
    assert_eq!(steps(&reported), steps(&absent));
    assert!(!reported.wrote && !absent.wrote);
    let other_volume = VolumeEntry {
        volume: volume(2),
        ..entry
    };
    let cases = [
        ("the record at the read's E", 0, 2, entry, (true, false)),
        ("one attempt past the read", 1, 2, entry, (true, false)),
        ("two attempts past the read", 2, 2, entry, (false, false)),
        ("another host's report", 0, 4, entry, (false, false)),
        ("another volume", 0, 2, other_volume, (false, false)),
        ("the unknown bump's entry", 0, 2, held(&read), (false, true)),
    ];
    for (name, bumps, publisher, entry, flags) in cases {
        let mut fixture = fixture();
        bump(&fixture, bumps);
        for number in 1..=fixture.hosts {
            let published = if number == publisher {
                vec![entry]
            } else {
                vec![]
            };
            fixture.publish(number, &published);
        }
        let observation = fixture.observe(START + 200 * S);
        let view = observation.zone.as_ref().expect("a zone view");
        let records = match &view.shards[0].records {
            Ok(Some(records)) => records,
            other => panic!("{name}: {other:?}"),
        };
        assert_eq!((records.unsent, records.held), flags, "{name}");
        assert!(records.entries.is_empty(), "{name}: {:?}", records.entries);
    }
}

#[test]
fn an_owner_that_reads_other_than_live_sets_the_unsent_flag_from_its_last_report_and_no_held_restart_match()
 {
    let read = record(&fixture());
    let flags = |entry: VolumeEntry| {
        let run = run(0, 2, &[entry], &[2]);
        let view = (run.tick.survey.observation().zone.as_ref()).expect("a zone view");
        let owner = (view.hosts.iter())
            .find(|host| host.entry.host == read.owner)
            .expect("the owner's view");
        assert_ne!(owner.verdict, HostEvidence::Live, "the owner stayed silent");
        assert!(owner.report.is_some(), "the loop holds the owner's report");
        let records = match &view.shards[0].records {
            Ok(Some(records)) => records,
            other => panic!("{other:?}"),
        };
        (records.unsent, records.held)
    };
    assert_eq!(flags(held_unsent(&read)), (true, false));
    assert_eq!(
        flags(held(&read)),
        (false, false),
        "the held restart's match needs a live owner"
    );
}

fn unheld_parked(read: &ShardRecord) -> VolumeEntry {
    use crate::failover::report::{
        Ended, Recovery, RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome,
    };
    VolumeEntry {
        role: Some(RecordedRole::Owner),
        phase: Some(Phase::Parked),
        ended: Some(Ended::Refused),
        recovery: Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Unheld),
            next: Some(RecoveryNext::Hold),
            attempts: Some(1),
            age_us: None,
            ..Recovery::UNAVAILABLE
        },
        ..VolumeEntry::unobserved(read.active, read.shard)
    }
}

#[test]
fn a_parked_owner_s_unheld_entry_leaves_the_survey_as_with_no_owner_entry() {
    let read = record(&fixture());
    let entry = unheld_parked(&read);
    assert!(!device_hold(&entry), "no device hold");
    assert!(!entry.held_restart() && !entry.held_unsent() && !entry.waiting_takeover());
    for silent in [&[][..], &[2][..]] {
        let (absent, reported) = (run(0, 2, &[], silent), run(0, 2, &[entry], silent));
        assert_eq!(row(&reported), row(&absent), "silent {silent:?}");
        assert_eq!(reported.tick.part.classes, absent.tick.part.classes);
        assert_eq!(reported.tick.part.blockers, absent.tick.part.blockers);
        let steps = |run: &Run| run.tick.survey.plan().steps.clone();
        assert_eq!(steps(&reported), steps(&absent), "silent {silent:?}");
        assert!(!reported.wrote && !absent.wrote, "silent {silent:?}");
        if silent.is_empty() {
            assert_eq!(row(&reported), (ShardState::Protected, None));
            assert_eq!(class(&reported.tick, Class::Silent), 1);
            assert_eq!(class(&reported.tick, Class::Blocked), 0);
        }
    }
    let mut fixture = fixture();
    for number in 1..=fixture.hosts {
        let published = if number == 2 { vec![entry] } else { vec![] };
        fixture.publish(number, &published);
    }
    let observation = fixture.observe(START + 200 * S);
    let view = observation.zone.as_ref().expect("a zone view");
    let records = match &view.shards[0].records {
        Ok(Some(records)) => records,
        other => panic!("{other:?}"),
    };
    assert!(records.entries.is_empty(), "{:?}", records.entries);
    assert_eq!((records.held, records.unsent), (false, false));
    let owner = (view.hosts.iter())
        .find(|view| view.entry.host == host(2))
        .unwrap();
    let report = owner.report.as_ref().unwrap();
    assert_eq!(report.entries.len(), 1, "the loop holds the entry");
    assert!(!lists_standby(report, 1, volume(1)), "no standby credit");
}

#[test]
fn a_held_restart_s_sealed_refusal_raises_its_blocker_and_plans_the_steps_of_a_run_with_no_owner_entry()
 {
    use crate::failover::restart::{Check, Driver, Failed, Lineage};
    use crate::storage::page_coverage::FenceRefused;
    use crate::storage::store::StoreError;
    let read = record(&fixture());
    let absent = run(0, 2, &[], &[]);
    let steps = |run: &Run| run.tick.survey.plan().steps.clone();
    let failed = Failed(None);
    let device = Blocker::DeviceFailureHold;
    let holder = Blocker::RecordedHolderHold;
    let rows = [
        ("first-report", Check::FirstReport(failed), device),
        ("driver", Check::Driver(Driver::KernelBinding), device),
        (
            "bump unavailable",
            Check::Bump(StoreError::Unavailable),
            device,
        ),
        (
            "coverage",
            Check::Coverage(FenceRefused::Unresolved { page: 0 }),
            device,
        ),
        (
            "lineage preempt",
            Check::Lineage(Lineage::Preempt(failed)),
            device,
        ),
        ("recorded holder", Check::RecordedHolder, holder),
        ("unfenced", Check::Unfenced, holder),
    ];
    for (name, check, blocker) in rows {
        let last = crate::host::agent::tests::refused_final(
            &read,
            crate::host::link::tests::run(7),
            check,
        );
        let entry = last.entry.expect("the refusal's entry");
        assert_eq!(
            entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
            Ok(entry),
            "{name}"
        );
        let reported = run(0, 2, &[entry], &[]);
        assert_eq!(
            row(&reported),
            (ShardState::Protected, Some(blocker)),
            "{name}"
        );
        assert_eq!(class(&reported.tick, Class::Blocked), 1, "{name}");
        assert_eq!(
            steps(&reported),
            steps(&absent),
            "{name}: the entry plans no step of its own"
        );
        assert!(
            !reported.wrote && !absent.wrote,
            "{name}: the blocker writes no store key"
        );
    }
}
