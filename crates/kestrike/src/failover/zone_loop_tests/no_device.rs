//! Cases of a slot host whose report reads `Readiness::Detached` or whose host has no report.

use crate::failover::poll::Holder;
use crate::failover::records::Host;
use crate::failover::report::VolumeEntry;
use crate::failover::sim::host;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::actuate::{Outcome, Verdict};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{EnrollPhase, ShardState};
use crate::storage::Readiness;

use super::actuate::{Cell, census_of, shard};
use super::config::config_of;
use super::directory::instance;
use super::observe::{S, volume};
use super::reclaim::release_named;

/// The ticks in `attach_stuck_us` of the scenes here: 120 s at the fixture's tick of 10 s.
const STUCK_TICKS: u64 = 12;

/// The entry `host::recover::standing` builds for host `number` and shard 1 from the stored records, in phase
/// `Standby`, with `Readiness::Detached`.
fn detached(cell: &Cell, number: u64) -> VolumeEntry {
    let record = cell.shard(1);
    let holder = Holder {
        volume: record.active,
        host: host(number),
        instance: instance(number),
    };
    let run = crate::host::link::tests::run(1);
    let records = (&cell.volume(1), &record);
    let status = crate::host::recover::standing((&holder, record.shard, run), records, None, false);
    VolumeEntry {
        phase: Some(status.phase),
        readiness: Some(Readiness::Detached),
        ..status.entry.unwrap()
    }
}

/// One round in which each host of `blind` publishes its `detached` entry.
fn round(cell: &mut Cell, blind: &[Host]) -> (Survey, Vec<Outcome>) {
    let entries: Vec<(u64, VolumeEntry)> = (blind.iter())
        .map(|named| (named.get(), detached(cell, named.get())))
        .collect();
    let survey = cell.survey_of(|number| {
        let own = entries.iter().filter(|(named, _)| *named == number);
        own.map(|(_, entry)| *entry).collect()
    });
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    (survey, outcomes)
}

fn slot_host(cell: &Cell) -> Option<Host> {
    census_of(cell.store())?
        .slot(shard(1))
        .map(|slot| slot.host)
}

fn state(survey: &Survey) -> ShardState {
    let mut rows = survey.status().shards.iter();
    rows.find(|row| row.shard == shard(1)).unwrap().state
}

fn exposed(survey: &Survey) -> bool {
    let mut rows = survey.status().shards.iter();
    let row = rows.find(|row| row.shard == shard(1)).unwrap();
    row.exposure_us.is_some()
}

fn verdict(survey: &Survey, named: Host) -> HostEvidence {
    let view = survey.observation().zone.as_ref().unwrap();
    let found = view.hosts.iter().find(|held| held.entry.host == named);
    found.unwrap().verdict
}

fn attached_under(survey: &Survey, named: Host) -> bool {
    let phase = EnrollPhase::Attached;
    matches!(state(survey), ShardState::Enrolling { phase: at, host, .. } if at == phase && host == named)
}

/// Shard 1's record names a standby whose attach is live and listed and holds no pair, and whose host enrolls
/// nothing. Returns the cell behind the first survey that reads the attach listed, with the standby.
fn named_and_attached() -> (Cell, Host) {
    let mut config = config_of(8);
    config.attach_stuck_us = STUCK_TICKS * 10 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(80, Cell::designated);
    let standby = cell.shard(1).standby.unwrap();
    release_named(&mut cell, 1, standby);
    cell.unenrolled.push(standby.get());
    for _ in 0..60 {
        let (survey, _) = round(&mut cell, &[standby]);
        if attached_under(&survey, standby) {
            return (cell, standby);
        }
    }
    panic!("the named standby's attach is not listed within 60 rounds");
}

/// A named standby reads `detached` in every view period and enrolls no pair. The slot's clock runs on each
/// survey that judges the owner live or lost. For `STUCK_TICKS` such surveys the row reads `Enrolling` in phase
/// `Attached` under the standby with its exposure clock open. The next one fails the standby for the slot and
/// reserves another host, which the record then names. The second run loses the owner behind the first listed
/// survey, and its need reads `Fresh` once the owner reads lost.
#[test]
fn a_named_standby_that_reads_detached_fails_its_slot_at_the_bound_and_another_host_is_named() {
    for owner_lost in [false, true] {
        let (mut cell, standby) = named_and_attached();
        let owner = cell.shard(1).owner;
        if owner_lost {
            cell.lose(owner.get());
        }
        let mut judged = 0;
        let failing = loop {
            let (survey, outcomes) = round(&mut cell, &[standby]);
            let failed = survey.failed().contains(&(shard(1), standby));
            let read = verdict(&survey, owner);
            let unjudged = !matches!(read, HostEvidence::Live | HostEvidence::Lost);
            judged += u64::from(!unjudged);
            if judged > STUCK_TICKS {
                assert!(failed, "{owner_lost}: round {judged}");
                break survey;
            }
            assert!(!failed, "{owner_lost}: round {judged}");
            assert!(outcomes.is_empty(), "{owner_lost}: {outcomes:?}");
            assert_eq!(slot_host(&cell), Some(standby));
            if unjudged {
                assert_eq!(state(&survey), ShardState::OwnerUnknown);
            } else {
                assert!(attached_under(&survey, standby), "{:?}", state(&survey));
                assert!(exposed(&survey), "{owner_lost}: round {judged}");
            }
        };
        let need = if owner_lost {
            Need::Fresh
        } else {
            Need::Standby
        };
        let reserved = (failing.plan().steps.iter()).find_map(|step| match *step {
            Step::Reserve { host, .. } => Some(host),
            _ => None,
        });
        let next = reserved.expect("the failing survey reserves another host");
        assert!(next != standby && next != owner);
        let phase = EnrollPhase::Unreserved;
        let host = next;
        assert_eq!(state(&failing), ShardState::Enrolling { need, phase, host });
        assert_eq!(slot_host(&cell), Some(next));
        for _ in 0..20 {
            if cell.shard(1).standby == Some(next) {
                break;
            }
            round(&mut cell, &[standby]);
        }
        assert_eq!(cell.shard(1).standby, Some(next), "{owner_lost}");
        assert!(cell.volume(1).enrolled(next).is_some());
        cell.clean();
    }
}

#[test]
fn a_pair_enrolled_with_no_attachment_takes_no_designation_and_its_slot_moves_at_the_bound() {
    let mut config = config_of(8);
    config.attach_stuck_us = STUCK_TICKS * 10 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    let attaching = cell.planned(|step| matches!(step, Step::Attach { .. }));
    let found = (attaching.plan().steps.iter()).find_map(|step| match *step {
        Step::Attach { host, .. } => Some(host),
        _ => None,
    });
    let blind = found.unwrap();
    let id = instance(blind.get());
    cell.fixture.world.attach(volume(1), id);
    cell.enroll_listed();
    cell.fixture.world.detach(volume(1), id);
    assert!(cell.volume(1).enrolled(blind).is_some());
    cell.now_us += 10 * S;
    let designates = |survey: &Survey| {
        let mut steps = survey.plan().steps.iter();
        steps.any(|step| matches!(*step, Step::Designate { host, .. } if host == blind))
    };
    for tick in 0..=STUCK_TICKS {
        let (survey, _) = round(&mut cell, &[blind]);
        assert!(!designates(&survey), "tick {tick}");
        let failed = survey.failed().contains(&(shard(1), blind));
        assert!(!failed, "tick {tick}");
        assert_eq!(cell.shard(1).standby, None, "tick {tick}");
    }
    let (failing, _) = round(&mut cell, &[blind]);
    assert!(failing.failed().contains(&(shard(1), blind)));
    for _ in 0..30 {
        if cell.shard(1).standby.is_some() {
            break;
        }
        round(&mut cell, &[blind]);
    }
    let named = cell.shard(1).standby.expect("another host takes the role");
    assert_ne!(named, blind);
    cell.clean();
}

#[test]
fn a_named_standby_whose_listing_omits_its_attach_once_fails_its_slot_at_the_bound_of_the_first_sighting()
 {
    let (mut cell, standby) = named_and_attached();
    let owner = cell.shard(1).owner;
    let active = cell.shard(1).active;
    let mut judged = 0;
    loop {
        let omitted = judged == STUCK_TICKS / 2;
        if omitted {
            cell.fixture.world.detach(active, instance(standby.get()));
        }
        let (survey, _) = round(&mut cell, &[standby]);
        if omitted {
            cell.fixture.world.attach(active, instance(standby.get()));
        }
        let failed = survey.failed().contains(&(shard(1), standby));
        let read = verdict(&survey, owner);
        judged += u64::from(matches!(read, HostEvidence::Live | HostEvidence::Lost));
        if judged > STUCK_TICKS {
            assert!(failed, "round {judged}");
            break;
        }
        assert!(!failed, "round {judged}");
        assert_eq!(slot_host(&cell), Some(standby));
    }
    cell.clean();
}

#[test]
fn a_slot_timeout_yields_to_a_pair_the_host_enrolls_between_the_survey_and_the_reservation() {
    let (mut cell, standby) = named_and_attached();
    let failing = loop {
        let entry = detached(&cell, standby.get());
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        if survey.failed().contains(&(shard(1), standby)) {
            break survey;
        }
        cell.actuate(&survey);
        cell.after_actuate();
    };
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host != standby);
    assert!(failing.plan().steps.iter().any(reserves));
    cell.unenrolled.clear();
    cell.enroll_listed();
    assert!(cell.volume(1).enrolled(standby).is_some());
    let outcomes = cell.actuate(&failing);
    let reserved = outcomes.iter().find(|of| reserves(&of.step)).unwrap();
    assert_ne!(reserved.verdict, Verdict::Advance);
    assert_eq!(slot_host(&cell), Some(standby));
    cell.clean();
}
