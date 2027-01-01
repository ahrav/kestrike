use crate::failover::records::Host;
use crate::failover::report::{RecordedRole, VolumeEntry};
use crate::failover::standbys::Need;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{HostEvidence, InstanceState};
use crate::failover::zone_loop::plan::{Step, Survey, Unit};
use crate::failover::zone_loop::status::{Blocker, ShardState};

use super::actuate::{Cell, census_of, plant_shard, shard, take_over};
use super::config::config_of;
use super::survey::state_of;
use super::takeover_fence::{FRESH_US, fenced_cell, nominated_tick};
use super::units::slot_host;

const PROTECTED: (ShardState, Option<Blocker>) = (ShardState::Protected, None);
const UNHEALTHY: crate::failover::report::Health = crate::failover::report::Health::Unhealthy;

/// The loop has enrolled and named shard 1's standby when `designated` returns.
fn designated(hosts: u64) -> Cell {
    let mut cell = Cell::new(hosts, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    cell
}

/// `tick` pairs the survey with shard 1's recorded standby and census slot host as they stand after the cell
/// actuates the survey's plan.
fn tick(cell: &mut Cell) -> (Survey, Option<Host>, Option<Host>) {
    let (survey, _) = cell.tick();
    let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
    (survey, cell.shard(1).standby, slot.map(|slot| slot.host))
}

fn kinds(survey: &Survey) -> Vec<(&'static str, Host)> {
    let kind = |step: &Step| match *step {
        Step::Reserve { host, .. } => ("reserve", host),
        Step::RecordAttach { host, .. } => ("record", host),
        Step::Attach { host, .. } => ("attach", host),
        Step::Designate { host, .. } => ("designate", host),
        Step::End { host, .. } => ("end", host),
        Step::Detach { host, .. } => ("detach", host),
        Step::ReleaseAttach { host, .. } => ("release-attach", host),
        Step::Release { host, .. } => ("release", host),
        Step::Replace { .. } => panic!("no volume is lost"),
    };
    survey.plan().steps.iter().map(kind).collect()
}

#[test]
fn a_silent_standby_s_successor_is_enrolled_behind_the_bound_and_the_standby_stays_named_until_then()
 {
    let mut cell = designated(6);
    let record = cell.shard(1);
    let silent = record.standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for at in 0..10 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(silent), Some(silent))
        );
    }
    let (survey, named, slot) = tick(&mut cell);
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    assert!(successor != silent && successor != record.owner);
    assert_eq!((named, slot), (Some(silent), Some(successor)));
    let mut steps = Vec::new();
    for _ in 0..3 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(slot, Some(successor));
        steps.push((kinds(&survey), named));
    }
    assert_eq!(
        steps,
        [
            (vec![("record", successor)], Some(silent)),
            (vec![("attach", successor)], Some(silent)),
            (vec![("designate", successor)], Some(successor)),
        ]
    );
    for at in 0..20 {
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!((kinds(&survey), named), (vec![], Some(successor)));
    }
    let volume = cell.volume(1);
    assert!(volume.enrolled(silent).is_some(), "the rule ends no attach");
}

#[test]
fn a_zone_with_no_other_host_reads_standby_silent_and_keeps_its_standby_named() {
    let mut cell = designated(2);
    let silent = cell.shard(1).standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for at in 0..40 {
        let (survey, named, slot) = tick(&mut cell);
        let expected = match at < 10 {
            true => PROTECTED,
            false => (ShardState::StandbySilent, Some(Blocker::StandbySilent)),
        };
        assert_eq!(state_of(survey.plan(), 1), expected, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(silent), Some(silent))
        );
    }
}

#[test]
fn a_standby_whose_entry_is_absent_for_less_than_the_bound_keeps_its_slot() {
    let mut cell = designated(6);
    let standby = cell.shard(1).standby.unwrap();
    for _ in 0..3 {
        tick(&mut cell);
    }
    cell.fixture.stopped.insert((standby.get(), 1));
    for at in 0..9 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(standby), Some(standby))
        );
    }
    cell.fixture.stopped.clear();
    for at in 0..20 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(standby), Some(standby))
        );
    }
}

#[test]
fn an_owner_lost_inside_the_bound_or_behind_it_moves_no_slot_and_the_takeover_completes() {
    for ticks in [5, 15] {
        let mut cell = designated(6);
        let record = cell.shard(1);
        let standby = record.standby.unwrap();
        for _ in 0..5 {
            tick(&mut cell);
        }
        cell.lose(record.owner.get());
        cell.fixture.stopped.insert((standby.get(), 1));
        for at in 0..ticks {
            let (survey, named, slot) = tick(&mut cell);
            assert_eq!(state_of(survey.plan(), 1), PROTECTED, "{ticks}: tick {at}");
            assert_eq!(
                (kinds(&survey), named, slot),
                (vec![], Some(standby), Some(standby))
            );
        }
        assert_eq!(take_over(&cell, 1), standby);
        cell.run_until(20, Cell::designated);
        let taken = cell.shard(1);
        assert_eq!(taken.owner, standby);
        assert!(taken.standby.is_some_and(|next| next != record.owner));
    }
}

#[test]
fn an_unhealthy_owner_beside_a_standby_with_no_wait_entry_moves_no_slot_and_the_takeover_commits() {
    let mut cell = designated(6);
    let record = cell.shard(1);
    let standby = record.standby.unwrap();
    let unhealthy = crate::failover::report::Health::Unhealthy;
    cell.fixture.health.insert(record.owner.get(), unhealthy);
    cell.fixture.stopped.insert((standby.get(), 1));
    for at in 0..15 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(standby), Some(standby)),
            "tick {at}"
        );
    }
    assert_eq!(take_over(&cell, 1), standby);
    cell.run_until(20, Cell::designated);
    assert_eq!(cell.shard(1).owner, standby);
}

#[test]
fn a_deposed_owner_s_host_named_behind_a_takeover_is_succeeded_behind_the_bound() {
    let mut cell = designated(6);
    let deposed = cell.shard(1).owner;
    cell.fixture.stopped.insert((deposed.get(), 1));
    for _ in 0..6 {
        tick(&mut cell);
    }
    let owner = take_over(&cell, 1);
    let served = super::deposed::serving(&cell.shard(1));
    let reserved = super::moves::round(&mut cell, owner, &[served]);
    let (designated, named, _) = tick(&mut cell);
    assert_eq!(kinds(&reserved), [("reserve", deposed)]);
    assert_eq!(
        (kinds(&designated), named),
        (vec![("designate", deposed)], Some(deposed))
    );
    for at in 0..10 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(deposed), Some(deposed))
        );
    }
    let (survey, named, _) = tick(&mut cell);
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    assert!(successor != deposed && successor != owner);
    assert_eq!(named, Some(deposed));
    let mut names = Vec::new();
    for _ in 0..3 {
        names.push(tick(&mut cell).1);
    }
    assert_eq!(names, [Some(deposed), Some(deposed), Some(successor)]);
    let (survey, ..) = tick(&mut cell);
    assert_eq!(state_of(survey.plan(), 1), PROTECTED);
}

#[test]
fn a_takeover_by_the_silent_standby_behind_the_moved_entry_commits_and_the_new_tenure_gets_a_standby()
 {
    use crate::failover::records::ShardRecord;
    use crate::failover::retire::Target;
    use crate::storage::store::Key;
    let mut cell = designated(6);
    let silent = cell.shard(1).standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for _ in 0..10 {
        tick(&mut cell);
    }
    let (_, named, slot) = tick(&mut cell);
    let successor = slot.unwrap();
    assert!(successor != silent && named == Some(silent));
    let mut client = super::actuate::owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let target = Target::of(read.value());
    client.take_over(&read, target, silent).unwrap();
    let taken = cell.shard(1);
    assert_eq!((taken.owner, taken.standby), (silent, None));
    let moved = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
    assert_eq!(
        moved.map(|slot| (slot.host, slot.target)),
        Some((successor, target))
    );
    cell.run_until(20, Cell::designated);
    let next = cell.shard(1);
    assert_eq!(next.owner, silent);
    assert!(next.standby.is_some_and(|standby| standby != silent));
}

const NAMES_SILENT: Option<Blocker> = Some(Blocker::StandbySilent);

/// Shard 1's standby is silent and the plan has reserved its successor, which the cell returns with the standby.
fn succeeding(hosts: u64) -> (Cell, Host, Host) {
    let mut cell = designated(hosts);
    let silent = cell.shard(1).standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for _ in 0..10 {
        tick(&mut cell);
    }
    let (survey, _, slot) = tick(&mut cell);
    let (state, blocker) = state_of(survey.plan(), 1);
    assert!(matches!(state, ShardState::Enrolling { .. }), "{state:?}");
    assert_eq!(blocker, NAMES_SILENT, "the reserving row names the standby");
    (cell, silent, slot.unwrap())
}

/// The successor's process does not wait. A plan that designates an enrolled entry host whatever its reports
/// hold names the successor on the third tick, and the shard reads `Protected` beside a second silent standby.
#[test]
fn a_successor_takes_the_designation_once_its_own_wait_entry_stands() {
    let (mut cell, silent, successor) = succeeding(6);
    cell.fixture.stopped.insert((successor.get(), 1));
    for at in 0..10 {
        let (survey, named, slot) = tick(&mut cell);
        let (state, blocker) = state_of(survey.plan(), 1);
        assert!(matches!(state, ShardState::Enrolling { .. }), "{state:?}");
        assert_eq!(blocker, NAMES_SILENT, "tick {at}");
        let steps = kinds(&survey);
        assert!(steps.iter().all(|step| step.0 != "designate"), "{steps:?}");
        assert_eq!((named, slot), (Some(silent), Some(successor)), "tick {at}");
    }
    assert!(cell.volume(1).enrolled(successor).is_some());
    cell.fixture.stopped.remove(&(successor.get(), 1));
    let sealed = cell.fixture.waits(successor.get()).remove(0);
    let role = (sealed.role, sealed.named);
    assert_eq!(role, (Some(RecordedRole::Standby), Some(false)));
    cell.fixture.stopped.insert((successor.get(), 1));
    let other_shard = VolumeEntry {
        shard: crate::net::ownership::Shard::new(2).unwrap(),
        ..sealed
    };
    let other_volume = VolumeEntry {
        volume: crate::failover::records::VolumeId::new("vol-0000000000000beef").unwrap(),
        ..sealed
    };
    let unrecorded = VolumeEntry {
        role: Some(RecordedRole::Unrecorded),
        ..sealed
    };
    let rows = [
        ("another shard", other_shard),
        ("another volume", other_volume),
        ("role unrecorded", unrecorded),
    ];
    for (row, offered) in rows {
        for at in 0..3 {
            let survey = cell.survey_of(|number| match number == successor.get() {
                true => vec![offered],
                false => Vec::new(),
            });
            cell.actuate(&survey);
            cell.after_actuate();
            let steps = kinds(&survey);
            assert!(
                steps.iter().all(|step| step.0 != "designate"),
                "{row}, tick {at}: {steps:?}"
            );
        }
    }
    cell.fixture.stopped.remove(&(successor.get(), 1));
    let (survey, named, _) = tick(&mut cell);
    assert_eq!(kinds(&survey), [("designate", successor)]);
    assert_eq!(named, Some(successor));
    let (survey, ..) = tick(&mut cell);
    assert_eq!(state_of(survey.plan(), 1), PROTECTED);
}

#[test]
fn a_successor_with_no_wait_entry_takes_no_designation_behind_a_survey_gap() {
    let (mut cell, silent, successor) = succeeding(6);
    cell.fixture.stopped.insert((successor.get(), 1));
    for _ in 0..3 {
        tick(&mut cell);
    }
    assert!(cell.volume(1).enrolled(successor).is_some());
    cell.now_us += 40 * super::observe::S;
    for at in 0..4 {
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        assert!(
            steps.iter().all(|step| step.0 != "designate"),
            "tick {at}: {steps:?}"
        );
        assert_eq!((named, slot), (Some(silent), Some(successor)), "tick {at}");
    }
    cell.fixture.stopped.remove(&(successor.get(), 1));
    let (survey, named, _) = tick(&mut cell);
    assert_eq!(kinds(&survey), [("designate", successor)]);
    assert_eq!(named, Some(successor));
}

/// The first standby keeps its enrolled attach and no waiting process, and the successor's process stops behind
/// its designation. The successor reads `Protected` for its own bound and then `StandbySilent`, and it stays
/// named: the first standby is no candidate, and its attach closes the volume to a third host. A plan that passes
/// over the named standby alone reserves the first standby again, which ranks first by its attach, and reads
/// `Protected` for one bound behind each trade.
#[test]
fn two_hosts_with_no_waiting_process_trade_no_designation() {
    for hosts in [3, 6] {
        let (mut cell, first, second) = succeeding(hosts);
        cell.run_until(10, |cell| cell.shard(1).standby == Some(second));
        assert!(cell.volume(1).enrolled(first).is_some());
        cell.fixture.stopped.insert((second.get(), 1));
        for at in 0..40 {
            let (survey, named, slot) = tick(&mut cell);
            let expected = match at < 10 {
                true => PROTECTED,
                false => (ShardState::StandbySilent, NAMES_SILENT),
            };
            assert_eq!(state_of(survey.plan(), 1), expected, "{hosts}: tick {at}");
            assert_eq!(
                (kinds(&survey), named, slot),
                (vec![], Some(second), Some(second))
            );
        }
        cell.fixture.stopped.remove(&(first.get(), 1));
        cell.run_until(10, |cell| cell.shard(1).standby == Some(first));
        let named = cell.shard(1).standby;
        assert_eq!(named, Some(first), "{hosts}: a waiting host succeeds");
    }
}

/// The silent standby's wait entry returns behind the reservation of its successor: the row drops the blocker,
/// and the successor's enrollment goes on to its designation (SLOT-HOST).
#[test]
fn an_entry_that_returns_behind_the_reservation_leaves_the_successor_s_enrollment_standing() {
    let (mut cell, silent, successor) = succeeding(6);
    cell.fixture.stopped.clear();
    let (survey, named, slot) = tick(&mut cell);
    let (state, blocker) = state_of(survey.plan(), 1);
    assert!(matches!(state, ShardState::Enrolling { .. }), "{state:?}");
    assert_eq!(blocker, None);
    assert_eq!((named, slot), (Some(silent), Some(successor)));
    cell.run_until(10, |cell| cell.shard(1).standby == Some(successor));
    assert_eq!(cell.shard(1).standby, Some(successor));
}

#[test]
fn an_entry_that_returns_beside_a_successor_whose_process_is_stopped_keeps_the_standby_named() {
    for sequence in ["plain", "a new loop", "an unhealthy owner", "a survey gap"] {
        let (mut cell, silent, successor) = succeeding(6);
        let owner = cell.shard(1).owner;
        cell.fixture.stopped.clear();
        cell.fixture.stopped.insert((successor.get(), 1));
        for at in 0..7 {
            match (sequence, at) {
                ("a new loop", 4) => cell.restart(),
                ("an unhealthy owner", 0) => {
                    assert!(cell.fixture.health.insert(owner.get(), UNHEALTHY).is_none())
                }
                ("an unhealthy owner", 1) => {
                    assert!(cell.fixture.health.remove(&owner.get()).is_some())
                }
                ("a survey gap", 4) => cell.now_us += 50 * super::observe::S,
                _ => {}
            }
            let (survey, named, slot) = tick(&mut cell);
            let steps = kinds(&survey);
            let told = format!("{sequence}: tick {at}");
            assert!(steps.iter().all(|step| step.0 != "designate"), "{told}");
            assert_eq!((named, slot), (Some(silent), Some(successor)), "{told}");
            let (_, blocker) = state_of(survey.plan(), 1);
            assert_ne!(blocker, NAMES_SILENT, "{told}: the standby waits");
        }
        assert!(cell.volume(1).enrolled(successor).is_some(), "{sequence}");
        cell.fixture.stopped.clear();
        cell.run_until(4, |cell| cell.shard(1).standby == Some(successor));
        assert_eq!(cell.shard(1).standby, Some(successor), "{sequence}");
    }
    let (mut cell, silent, successor) = succeeding(6);
    cell.fixture.stopped.clear();
    cell.fixture.stopped.insert((successor.get(), 1));
    for at in 0..40 {
        if at == 20 {
            cell.restart();
        }
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        assert!(steps.iter().all(|step| step.0 != "designate"), "{steps:?}");
        let held = if at < 12 { successor } else { silent };
        assert_eq!((named, slot), (Some(silent), Some(held)), "tick {at}");
        let (_, blocker) = state_of(survey.plan(), 1);
        assert_ne!(blocker, NAMES_SILENT, "tick {at}: the standby waits");
    }
}

/// The successor's host is lost behind its reservation, in a zone with no other host. A plan that reads the
/// silent standby only while the census entry names no other host reads `NoCandidate` here.
#[test]
fn a_successor_that_is_lost_leaves_the_row_naming_the_silent_standby() {
    let (mut cell, silent, successor) = succeeding(3);
    cell.lose(successor.get());
    let silenced = (ShardState::StandbySilent, NAMES_SILENT);
    for at in 0..=40 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), silenced, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(silent), Some(successor)),
            "tick {at}"
        );
    }
}

/// The silent standby's host reports a device-failure hold on the shard's volume, so DEVICE-HOLD-GUARD starts no
/// successor despite available hosts, and the row carries `Blocker::DeviceFailureHold`.
#[test]
fn a_device_failure_hold_beside_the_silent_standby_starts_no_successor_and_the_row_names_the_hold()
{
    use crate::failover::report::Phase;
    let mut cell = designated(6);
    cell.fixture.owners_serve = false;
    let silent = cell.shard(1).standby.unwrap();
    let mut held = cell.fixture.waits(silent.get()).remove(0);
    held.phase = Some(Phase::Held);
    let guarded = (ShardState::NoCandidate, Some(Blocker::DeviceFailureHold));
    for at in 0..20 {
        let survey = cell.survey_of(|number| match number == silent.get() {
            true => vec![held],
            false => Vec::new(),
        });
        cell.actuate(&survey);
        cell.after_actuate();
        let expected = if at < 10 { PROTECTED } else { guarded };
        assert_eq!(state_of(survey.plan(), 1), expected, "tick {at}");
        let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
        assert_eq!(
            (
                kinds(&survey),
                cell.shard(1).standby,
                slot.map(|slot| slot.host)
            ),
            (vec![], Some(silent), Some(silent)),
            "tick {at}"
        );
    }
}

#[test]
fn the_operator_hold_withholds_a_silent_standby_s_successor_until_it_clears() {
    use crate::failover::zone_loop::status::EnrollPhase;
    let mut cell = designated(6);
    let silent = cell.shard(1).standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    let hold = |cell: &mut Cell, held: bool| {
        let mut listing = cell.fixture.listing.clone().unwrap();
        listing.version += 1;
        listing.zone_hold = held;
        cell.fixture.listing = Some(listing);
    };
    hold(&mut cell, true);
    for at in 0..20 {
        let (survey, named, slot) = tick(&mut cell);
        assert!(survey.plan().holds.operator, "tick {at}");
        let (state, blocker) = state_of(survey.plan(), 1);
        match at < 10 {
            true => assert_eq!((state, blocker), PROTECTED, "tick {at}"),
            false => {
                let phase = EnrollPhase::Unreserved;
                let held = matches!(state, ShardState::Enrolling { phase: at, .. } if at == phase);
                assert!(held && blocker == NAMES_SILENT, "tick {at}: {state:?}");
            }
        }
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(silent), Some(silent)),
            "tick {at}"
        );
    }
    hold(&mut cell, false);
    let (survey, named, slot) = tick(&mut cell);
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    assert!(successor != silent);
    assert_eq!((named, slot), (Some(silent), Some(successor)));
}

#[test]
fn an_enrolled_successor_that_seals_no_wait_entry_holds_no_in_flight_unit() {
    for standby in ["silent", "returned", "unreported"] {
        let mut config = config_of(8);
        config.enroll_inflight_max = 1;
        let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
        cell.fixture.waiting = true;
        cell.run_until(80, Cell::designated);
        let silent = cell.shard(1).standby.unwrap();
        cell.fixture.stopped.insert((silent.get(), 1));
        let other = cell.shard(2).standby.unwrap();
        cell.fixture.stopped.insert((other.get(), 2));
        let reserved = |survey: &Survey, number: u32| {
            let steps = survey.plan().steps.iter();
            let mut hosts = steps.filter_map(|step| match *step {
                Step::Reserve {
                    shard: of, host, ..
                } if of == shard(number) => Some(host),
                _ => None,
            });
            hosts.next()
        };
        let units = |survey: &Survey| {
            let plan = survey.plan();
            (plan.shards[0].unit, plan.shards[1].unit, plan.inflight)
        };
        let roles_of = |named: Host, slot: Host| (Some(named), Some(slot));
        let mut successor = None;
        for _ in 0..12 {
            let (survey, ..) = tick(&mut cell);
            assert_eq!(reserved(&survey, 2), None, "shard 1's start takes the unit");
            successor = reserved(&survey, 1);
            if successor.is_some() {
                break;
            }
        }
        let successor = successor.expect("a successor behind the bound");
        cell.fixture.stopped.insert((successor.get(), 1));
        match standby {
            "returned" => assert!(cell.fixture.stopped.remove(&(silent.get(), 1))),
            "unreported" => cell.silent.push(silent.get()),
            _ => {}
        }
        let mut second = None;
        for at in 0..6 {
            let (survey, named, slot) = tick(&mut cell);
            let roles = roles_of(silent, successor);
            assert_eq!((named, slot), roles, "{standby}: tick {at}");
            second = reserved(&survey, 2);
            if second.is_some() {
                let free = (Unit::Absent, Unit::Absent, 0);
                assert_eq!(units(&survey), free, "{standby}");
                break;
            }
        }
        assert!(cell.volume(1).enrolled(successor).is_some(), "{standby}");
        assert!(second.is_some(), "{standby}: shard 2 takes its reservation");
        if standby != "silent" {
            let mut last = None;
            for at in 0..6 {
                let (survey, named, slot) = tick(&mut cell);
                assert_eq!(
                    (named, slot),
                    roles_of(silent, successor),
                    "{standby}: {at}"
                );
                let held = units(&survey);
                assert_eq!(held.0, Unit::Absent, "{standby}: tick {at}");
                last = Some(held);
            }
            let free = (Unit::Absent, Unit::Absent, 0);
            assert_eq!(last, Some(free), "{standby}: shard 2's unit returns");
            continue;
        }
        cell.fixture.stopped.remove(&(successor.get(), 1));
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(units(&survey), (Unit::Waiting, Unit::Held, 1));
        assert!(kinds(&survey).contains(&("designate", successor)));
        assert_eq!(named, Some(successor));
    }
}

#[test]
fn a_standby_whose_process_never_starts_beside_an_owner_that_is_gone_or_seals_no_report_reads_protected()
 {
    for gone in [true, false] {
        let mut cell = Cell::new(6, 1);
        cell.fixture.waiting = true;
        let waits = (1..=6).map(|number| (number, 1));
        cell.fixture.stopped.extend(waits);
        cell.run_until(80, Cell::designated);
        let record = cell.shard(1);
        let standby = record.standby.unwrap();
        match gone {
            true => cell.lose(record.owner.get()),
            false => cell.silent.push(record.owner.get()),
        }
        let stalled = (ShardState::Protected, Some(Blocker::StandbyStalled));
        let mut named_at = None;
        for at in 0..70 {
            let (survey, named, slot) = tick(&mut cell);
            let row = state_of(survey.plan(), 1);
            if row == stalled {
                named_at.get_or_insert(at);
            }
            if succeeds(row) {
                assert!(gone && named_at.is_some_and(|named_at| at > named_at));
                break;
            }
            let expected = if named_at.is_some() {
                stalled
            } else {
                PROTECTED
            };
            assert_eq!(row, expected, "{gone}: tick {at}");
            assert_eq!(
                (kinds(&survey), named, slot),
                (vec![], Some(standby), Some(standby)),
                "{gone}: tick {at}"
            );
            let row = &survey.status().shards[0];
            assert_eq!((row.overdue, cell.shard(1).owner), (false, record.owner));
        }
        assert_eq!(named_at.is_some(), gone, "{gone}: {named_at:?}");
        assert!(named_at.is_none_or(|at| at < 30), "{gone}: {named_at:?}");
    }
}

/// SILENT-STANDBY with every eighth instance listing failed, behind an owner that is gone and a named standby
/// whose process never starts. A survey with no instance listing reads the row as another than `StandbyStalled`,
/// and each survey with one reads `Protected` with no blocker until the bound and `StandbyStalled` from it on.
/// A run that ended on each failed listing would start its bound again every eighth tick and name nothing.
#[test]
fn an_unread_instance_listing_keeps_the_run_that_names_a_stalled_standby() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    let waits = (1..=6).map(|number| (number, 1));
    cell.fixture.stopped.extend(waits);
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    cell.lose(record.owner.get());
    let stalled = (ShardState::Protected, Some(Blocker::StandbyStalled));
    let mut named_at = None;
    for at in 0..70 {
        let unlisted = at % 8 == 7;
        cell.fixture.world.faults.instances = unlisted;
        let (survey, ..) = tick(&mut cell);
        let row = state_of(survey.plan(), 1);
        if unlisted {
            assert_ne!(row, stalled, "tick {at}");
        } else if row == stalled {
            named_at.get_or_insert(at);
        } else {
            assert_eq!((row, named_at), (PROTECTED, None), "tick {at}");
        }
    }
    assert!(named_at.is_some_and(|at| at < 30), "{named_at:?}");
}

#[test]
fn an_owner_that_reads_live_again_starts_the_bound_of_the_standby_s_silence_anew() {
    use crate::failover::zone_loop::evidence::InstanceState;
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner.get(), record.standby.unwrap());
    let instance_of = |cell: &mut Cell, state: InstanceState| {
        let mut found = cell.fixture.world.instances.iter_mut();
        let listed = found.find(|listed| listed.instance == super::directory::instance(owner));
        listed.unwrap().state = state;
    };
    instance_of(&mut cell, InstanceState::Stopped);
    cell.silent.push(owner);
    cell.fixture.stopped.insert((standby.get(), 1));
    let stalled = (ShardState::Protected, Some(Blocker::StandbyStalled));
    let mut reached = false;
    for _ in 0..80 {
        let (survey, ..) = tick(&mut cell);
        reached = state_of(survey.plan(), 1) == stalled;
        if reached {
            break;
        }
    }
    assert!(reached, "the standby reads stalled behind the lost owner");
    instance_of(&mut cell, InstanceState::Running);
    cell.silent.retain(|silent| *silent != owner);
    let mut reserved_at = None;
    for at in 0..30 {
        let (survey, ..) = tick(&mut cell);
        if kinds(&survey).iter().any(|(kind, _)| *kind == "reserve") {
            reserved_at.get_or_insert(at);
        }
        if at < 8 {
            let read = (state_of(survey.plan(), 1), kinds(&survey));
            assert_eq!(read, (PROTECTED, vec![]), "tick {at}");
        }
    }
    assert!(reserved_at.is_some_and(|at| at >= 8), "{reserved_at:?}");
}

/// RETURN-ONCE: the named standby's process never starts, and the owner's instance lists terminated and running
/// by turns of 80 s, each turn shorter than the silence bound. The first return starts the run anew. The second
/// keeps the run's start, so the plan reserves another host in the second turn that reads the owner live. A run
/// that started anew at every return would count 80 s behind each and reserve no host in any turn.
#[test]
fn an_owner_s_second_return_keeps_the_bound_of_the_standby_s_silence() {
    use crate::failover::zone_loop::evidence::InstanceState;
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner.get(), record.standby.unwrap());
    assert!(cell.bounds.standby_silent_us() > 80 * super::observe::S);
    let turn = |cell: &mut Cell, gone: bool| {
        let mut found = cell.fixture.world.instances.iter_mut();
        let listed = found.find(|listed| listed.instance == super::directory::instance(owner));
        listed.unwrap().state = match gone {
            true => InstanceState::Terminated,
            false => InstanceState::Running,
        };
        cell.silent.retain(|silent| *silent != owner);
        if gone {
            cell.silent.push(owner);
        }
    };
    cell.fixture.stopped.insert((standby.get(), 1));
    let mut reserved = Vec::new();
    for at in 0..48 {
        if at % 8 == 0 {
            turn(&mut cell, at % 16 == 0);
        }
        let (survey, ..) = tick(&mut cell);
        if kinds(&survey).iter().any(|(kind, _)| *kind == "reserve") {
            reserved.push(at);
        }
    }
    let first = reserved.first().copied();
    assert!(
        first.is_some_and(|at| (24..32).contains(&at)),
        "{reserved:?}"
    );
}

#[test]
fn a_return_behind_a_wait_entry_whose_stamp_expired_starts_the_bound_anew() {
    use crate::failover::zone_loop::evidence::InstanceState;
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner.get(), record.standby.unwrap());
    let turn = |cell: &mut Cell, gone: bool| {
        let mut found = cell.fixture.world.instances.iter_mut();
        let listed = found.find(|listed| listed.instance == super::directory::instance(owner));
        listed.unwrap().state = match gone {
            true => InstanceState::Terminated,
            false => InstanceState::Running,
        };
        cell.silent.retain(|silent| *silent != owner);
        if gone {
            cell.silent.push(owner);
        }
    };
    let reserves = |survey: &Survey| kinds(survey).iter().any(|(kind, _)| *kind == "reserve");
    let stamp = |cell: &Cell| cell.zone.reports.waited(standby, shard(1), record.active);
    cell.fixture.stopped.insert((standby.get(), 1));
    turn(&mut cell, true);
    for at in 0..8 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the first loss, tick {at}");
    }
    turn(&mut cell, false);
    for at in 0..3 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the first return, tick {at}");
    }
    cell.fixture.stopped.clear();
    for at in 0..3 {
        let (survey, ..) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "waiting, tick {at}");
    }
    assert!(
        stamp(&cell).is_some(),
        "a wait entry behind the first return"
    );
    cell.fixture.stopped.insert((standby.get(), 1));
    turn(&mut cell, true);
    for at in 0..14 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the second loss, tick {at}");
    }
    assert_eq!(stamp(&cell), None, "the stamp of that entry expired");
    turn(&mut cell, false);
    let mut reserved_at = None;
    for at in 0..30 {
        let (survey, ..) = tick(&mut cell);
        if reserves(&survey) {
            reserved_at.get_or_insert(at);
        }
    }
    assert!(reserved_at.is_some_and(|at| at >= 8), "{reserved_at:?}");
}

/// The owner's instance of `cell` lists terminated or running, and its host publishes reports when `reports`.
fn owner_turn(cell: &mut Cell, owner: u64, gone: bool, reports: bool) {
    use crate::failover::zone_loop::evidence::InstanceState;
    let mut found = cell.fixture.world.instances.iter_mut();
    let listed = found.find(|listed| listed.instance == super::directory::instance(owner));
    listed.unwrap().state = match gone {
        true => InstanceState::Terminated,
        false => InstanceState::Running,
    };
    cell.silent.retain(|silent| *silent != owner);
    if !reports {
        cell.silent.push(owner);
    }
}

/// RETURN-ONCE with the owner's report one tick behind its instance. The named standby's process never starts,
/// and the owner's instance lists terminated and running by turns of 80 s. On the first survey of each running
/// turn the owner's report has not arrived, so that survey reads the owner unknown and ends the run. The second
/// return still keeps the first return's time, so the plan reserves another host in the second running turn. A
/// mark written only where a run stands across the return starts the bound anew at every return and reserves no
/// host in any turn.
#[test]
fn an_owner_s_second_return_keeps_the_bound_where_its_report_comes_a_tick_behind_its_instance() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner, record.standby.unwrap());
    assert!(cell.bounds.standby_silent_us() > 80 * super::observe::S);
    cell.fixture.stopped.insert((standby.get(), 1));
    let verdict = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let seen = view.hosts.iter().find(|seen| seen.entry.host == owner);
        seen.unwrap().verdict
    };
    let mut reserved = Vec::new();
    let mut unknown = Vec::new();
    for at in 0..48 {
        match at % 16 {
            0 => owner_turn(&mut cell, owner.get(), true, false),
            8 => owner_turn(&mut cell, owner.get(), false, false),
            9 => owner_turn(&mut cell, owner.get(), false, true),
            _ => {}
        }
        let (survey, ..) = tick(&mut cell);
        if verdict(&survey) == crate::failover::zone_loop::evidence::HostEvidence::Unknown {
            unknown.push(at);
        }
        if kinds(&survey).iter().any(|(kind, _)| *kind == "reserve") {
            reserved.push(at);
        }
    }
    assert!(unknown.contains(&8) && unknown.contains(&24), "{unknown:?}");
    let first = reserved.first().copied();
    assert!(
        first.is_some_and(|at| (24..32).contains(&at)),
        "{reserved:?}"
    );
}

/// RETURN-ONCE: a wait entry spends the first return's mark on a survey that leaves the shard's record unread.
/// The standby's reports hold its wait entry for 30 s behind the owner's first return, and no survey reads the
/// shard's record from then until the stamp of that entry has expired, 120 s into the owner's second loss. The
/// owner's second return starts the bound anew, so the plan reserves no host for 80 s behind it. A mark that
/// only a survey of the read record tests against the stamp outlives the entry, and the second return counts
/// from the first and reserves at once.
#[test]
fn a_wait_entry_read_while_the_record_is_unread_spends_the_first_return_s_mark() {
    use crate::storage::store::sim::Arm;
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner.get(), record.standby.unwrap());
    let reserves = |survey: &Survey| kinds(survey).iter().any(|(kind, _)| *kind == "reserve");
    let stamp = |cell: &Cell| cell.zone.reports.waited(standby, shard(1), record.active);
    let unread = |cell: &mut Cell| {
        cell.store().schedule(Arm::Pass);
        cell.store().schedule(Arm::Unavailable);
        let (survey, ..) = tick(cell);
        let state = state_of(survey.plan(), 1).0;
        assert!(matches!(state, ShardState::Unobserved(_)), "{state:?}");
    };
    cell.fixture.stopped.insert((standby.get(), 1));
    owner_turn(&mut cell, owner, true, false);
    for at in 0..8 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the first loss, tick {at}");
    }
    owner_turn(&mut cell, owner, false, true);
    for at in 0..3 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the first return, tick {at}");
    }
    cell.fixture.stopped.clear();
    for _ in 0..3 {
        unread(&mut cell);
    }
    assert!(
        stamp(&cell).is_some(),
        "a wait entry behind the first return"
    );
    cell.fixture.stopped.insert((standby.get(), 1));
    owner_turn(&mut cell, owner, true, false);
    for _ in 0..12 {
        unread(&mut cell);
    }
    assert_eq!(stamp(&cell), None, "the stamp of that entry expired");
    for at in 0..2 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the second loss, tick {at}");
    }
    owner_turn(&mut cell, owner, false, true);
    let mut reserved_at = None;
    for at in 0..30 {
        let (survey, ..) = tick(&mut cell);
        if reserves(&survey) {
            reserved_at.get_or_insert(at);
        }
    }
    assert!(reserved_at.is_some_and(|at| at >= 8), "{reserved_at:?}");
}

/// One round whose survey reads no directory: the loop surveys, plans nothing, and the clock moves one tick.
fn unlisted_round(cell: &mut Cell) -> Survey {
    use crate::failover::zone_loop::sources::Unreachable;
    let world = &mut cell.fixture.world;
    let survey = (cell.zone).survey(Err(Unreachable), world, cell.now_us);
    assert!(survey.plan().steps.is_empty());
    cell.now_us += 10 * super::observe::S;
    survey
}

/// One round whose survey leaves shard 1's record unread.
fn unread_round(cell: &mut Cell) -> Survey {
    use crate::storage::store::sim::Arm;
    cell.store().schedule(Arm::Pass);
    cell.store().schedule(Arm::Unavailable);
    let (survey, ..) = tick(cell);
    let state = state_of(survey.plan(), 1).0;
    assert!(matches!(state, ShardState::Unobserved(_)), "{state:?}");
    survey
}

fn verdict_of(survey: &Survey, of: Host) -> crate::failover::zone_loop::evidence::HostEvidence {
    let view = survey.observation().zone.as_ref().unwrap();
    let seen = view.hosts.iter().find(|seen| seen.entry.host == of);
    seen.unwrap().verdict
}

/// RETURN-ONCE: the mark of the owner's first return serves the run that a later return starts, and no other
/// run. The standby's process never starts. The owner is lost and returns, which marks the return. 50 s behind
/// it the run ends for another reason: the standby's host falls silent beside a healthy instance for 50 s and
/// reports again, or the loop makes no survey for 60 s. The run that starts behind either counts the whole
/// bound from its own first survey, so the plan reserves no host for 80 s. A new run that takes the mark
/// wherever no run stands counts from the owner's return and reserves on its first surveys.
#[test]
fn a_run_that_starts_behind_a_silence_of_the_standby_s_host_or_a_pause_of_the_loop_takes_no_mark_of_the_owner_s_return()
 {
    for ended_by in ["the host's silence", "the loop's pause"] {
        let mut cell = Cell::new(6, 1);
        cell.fixture.waiting = true;
        cell.run_until(80, Cell::designated);
        let record = cell.shard(1);
        let (owner, standby) = (record.owner.get(), record.standby.unwrap());
        let reserves = |survey: &Survey| kinds(survey).iter().any(|(kind, _)| *kind == "reserve");
        cell.fixture.stopped.insert((standby.get(), 1));
        owner_turn(&mut cell, owner, true, false);
        for at in 0..8 {
            let (survey, ..) = tick(&mut cell);
            assert!(!reserves(&survey), "{ended_by}: the loss, tick {at}");
        }
        owner_turn(&mut cell, owner, false, true);
        for at in 0..5 {
            let (survey, ..) = tick(&mut cell);
            assert!(!reserves(&survey), "{ended_by}: the return, tick {at}");
        }
        match ended_by {
            "the host's silence" => {
                cell.silent.push(standby.get());
                let mut unknown = false;
                for at in 0..5 {
                    let (survey, ..) = tick(&mut cell);
                    assert!(!reserves(&survey), "the silence, tick {at}");
                    unknown = verdict_of(&survey, standby)
                        == crate::failover::zone_loop::evidence::HostEvidence::Unknown;
                }
                assert!(unknown, "the silent host reads unknown");
                cell.silent.retain(|silent| *silent != standby.get());
            }
            _ => cell.now_us += 60 * super::observe::S,
        }
        let mut reserved_at = None;
        for at in 0..30 {
            let (survey, ..) = tick(&mut cell);
            if reserves(&survey) {
                reserved_at.get_or_insert(at);
            }
        }
        assert!(
            reserved_at.is_some_and(|at| at >= 8),
            "{ended_by}: {reserved_at:?}"
        );
    }
}

/// RETURN-ONCE: a mark ends with a silence of the standby's host and with a pause of the loop. The standby's
/// process never starts. The owner is lost and returns, which marks the return. The standby's host then falls
/// silent beside a healthy instance and reports again, or the loop makes no survey for 60 s, and the owner is
/// lost across it: a survey reads the standby live beside the lost owner, and the owner returns behind it. That return counts the whole bound from its own survey, so the plan reserves no
/// host for 80 s behind the standby's first live survey. A mark that outlives the silence or the pause gives
/// the return the first return's time, and the plan reserves on the first survey that reads the owner live.
#[test]
fn a_mark_ends_with_a_silence_of_the_standby_s_host_and_with_a_pause_of_the_loop() {
    use crate::failover::zone_loop::evidence::HostEvidence;
    for ended_by in ["the host's silence", "the loop's pause"] {
        let mut cell = Cell::new(6, 1);
        cell.fixture.waiting = true;
        cell.run_until(80, Cell::designated);
        let record = cell.shard(1);
        let (owner, standby) = (record.owner, record.standby.unwrap());
        let reserves = |survey: &Survey| kinds(survey).iter().any(|(kind, _)| *kind == "reserve");
        cell.fixture.stopped.insert((standby.get(), 1));
        owner_turn(&mut cell, owner.get(), true, false);
        for at in 0..8 {
            let (survey, ..) = tick(&mut cell);
            assert!(!reserves(&survey), "{ended_by}: the loss, tick {at}");
        }
        owner_turn(&mut cell, owner.get(), false, true);
        for at in 0..5 {
            let (survey, ..) = tick(&mut cell);
            assert!(!reserves(&survey), "{ended_by}: the return, tick {at}");
        }
        if ended_by == "the host's silence" {
            cell.silent.push(standby.get());
            let mut unknown = false;
            for at in 0..5 {
                let (survey, ..) = tick(&mut cell);
                assert!(!reserves(&survey), "the silence, tick {at}");
                unknown = verdict_of(&survey, standby) == HostEvidence::Unknown;
            }
            assert!(unknown, "the silent host reads unknown");
        }
        owner_turn(&mut cell, owner.get(), true, false);
        if ended_by == "the host's silence" {
            for at in 0..2 {
                let (survey, ..) = tick(&mut cell);
                assert!(!reserves(&survey), "the second loss, tick {at}");
            }
            cell.silent.retain(|silent| *silent != standby.get());
        }
        let mut away = false;
        for at in 0..8 {
            let (survey, ..) = tick(&mut cell);
            assert!(!reserves(&survey), "{ended_by}: the second loss, tick {at}");
            away = verdict_of(&survey, owner) == HostEvidence::Lost
                && verdict_of(&survey, standby) == HostEvidence::Live;
            if away {
                break;
            }
        }
        assert!(
            away,
            "{ended_by}: the standby reads live beside the lost owner"
        );
        if ended_by == "the loop's pause" {
            cell.now_us += 60 * super::observe::S;
            let (survey, ..) = tick(&mut cell);
            assert!(!reserves(&survey), "the first survey behind the pause");
            assert_eq!(verdict_of(&survey, standby), HostEvidence::Live);
        }
        owner_turn(&mut cell, owner.get(), false, true);
        let mut reserved_at = None;
        for at in 0..30 {
            let (survey, ..) = tick(&mut cell);
            if reserves(&survey) {
                reserved_at.get_or_insert(at);
            }
        }
        assert!(
            reserved_at.is_some_and(|at| at >= 8),
            "{ended_by}: {reserved_at:?}"
        );
    }
}

/// RETURN-ONCE: a survey that reads the standby's host unknown takes no return, and the first survey that reads
/// both hosts live takes it. The standby's process never starts. The owner is lost, the standby's host falls
/// silent beside a healthy instance, and the owner returns on a survey that reads that host unknown. The host
/// reports again 40 s later. The owner is lost once more for 20 s and returns, and from then both hosts report.
/// The plan reserves on the first survey more than the bound behind the first survey that read both hosts live.
/// A return that the survey of the unknown host takes counts that host's silence into the bound and reserves
/// earlier, and a return that such a survey spends leaves the owner's next return to start the bound anew and
/// reserves later.
#[test]
fn a_return_on_a_survey_that_reads_the_standby_s_host_unknown_is_taken_by_the_first_that_reads_both_live()
 {
    use crate::failover::zone_loop::evidence::HostEvidence;
    const TICK_US: u64 = 10 * super::observe::S;
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner, record.standby.unwrap());
    let bound_us = cell.bounds.standby_silent_us();
    let reserves = |survey: &Survey| kinds(survey).iter().any(|(kind, _)| *kind == "reserve");
    let verdicts = |survey: &Survey| (verdict_of(survey, owner), verdict_of(survey, standby));
    let until = |cell: &mut Cell, reads: (HostEvidence, HostEvidence), what: &str| {
        for _ in 0..8 {
            let at_us = cell.now_us;
            let (survey, ..) = tick(cell);
            assert!(!reserves(&survey), "a reservation ahead of {what}");
            if verdicts(&survey) == reads {
                return at_us;
            }
        }
        panic!("no survey reads {what}");
    };
    cell.fixture.stopped.insert((standby.get(), 1));
    owner_turn(&mut cell, owner.get(), true, false);
    let lost = (HostEvidence::Lost, HostEvidence::Live);
    until(&mut cell, lost, "the owner lost beside a live standby");
    cell.silent.push(standby.get());
    let dark = (HostEvidence::Lost, HostEvidence::Unknown);
    until(&mut cell, dark, "the standby's host unknown");
    owner_turn(&mut cell, owner.get(), false, true);
    let quiet = (HostEvidence::Live, HostEvidence::Unknown);
    let quiet_us = until(
        &mut cell,
        quiet,
        "the owner's return beside the unknown host",
    );
    for at in 0..3 {
        let (survey, ..) = tick(&mut cell);
        assert_eq!(verdicts(&survey), quiet, "tick {at}");
        assert!(!reserves(&survey), "the silence, tick {at}");
    }
    cell.silent.retain(|silent| *silent != standby.get());
    let both = (HostEvidence::Live, HostEvidence::Live);
    let live_us = until(&mut cell, both, "both hosts live");
    assert!(live_us - quiet_us >= 4 * TICK_US, "{quiet_us} {live_us}");
    owner_turn(&mut cell, owner.get(), true, false);
    until(&mut cell, lost, "the owner's second loss");
    let (survey, ..) = tick(&mut cell);
    assert!(!reserves(&survey), "the second loss");
    owner_turn(&mut cell, owner.get(), false, true);
    let mut reserved_us = None;
    for _ in 0..30 {
        let at_us = cell.now_us;
        let (survey, ..) = tick(&mut cell);
        if reserves(&survey) {
            reserved_us = Some(at_us);
            break;
        }
    }
    let behind_us = reserved_us.expect("a reservation") - live_us;
    assert!(
        behind_us > bound_us && behind_us - TICK_US <= bound_us,
        "{behind_us} behind the first survey that read both hosts live"
    );
}

/// RETURN-ONCE: a return that the standby's wait entry meets on its own survey leaves no mark. The standby's
/// process is stopped through the owner's first loss and waits again on the survey that first reads the owner
/// live, so that survey holds both the return and a wait entry stamped at it. The process then stops, the owner
/// is lost again, and the directory is unread for 120 s; the first report behind it is more than the bound
/// behind the stamp, which expires. The owner's second return starts the bound anew, so the plan reserves no
/// host for 80 s behind it. A mark that is installed behind the test of the stamp, and tested behind the
/// pruning of the stamps, outlives the entry, and the second return counts from the first and reserves at once.
#[test]
fn a_return_that_the_standby_s_wait_entry_meets_on_its_own_survey_leaves_no_mark() {
    use crate::failover::zone_loop::evidence::HostEvidence;
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner, record.standby.unwrap());
    let reserves = |survey: &Survey| kinds(survey).iter().any(|(kind, _)| *kind == "reserve");
    let stamp = |cell: &Cell| cell.zone.reports.waited(standby, shard(1), record.active);
    cell.fixture.stopped.insert((standby.get(), 1));
    owner_turn(&mut cell, owner.get(), true, false);
    for at in 0..8 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the first loss, tick {at}");
    }
    owner_turn(&mut cell, owner.get(), false, true);
    cell.fixture.stopped.clear();
    let mut returned_us = None;
    for _ in 0..4 {
        let at_us = cell.now_us;
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the first return");
        if verdict_of(&survey, owner) == HostEvidence::Live {
            returned_us = Some(at_us);
            break;
        }
    }
    assert_eq!(stamp(&cell), returned_us, "a wait entry at the return");
    cell.fixture.stopped.insert((standby.get(), 1));
    owner_turn(&mut cell, owner.get(), true, false);
    for _ in 0..12 {
        unlisted_round(&mut cell);
    }
    let mut away = false;
    for at in 0..12 {
        let (survey, ..) = tick(&mut cell);
        assert!(!reserves(&survey), "the second loss, tick {at}");
        away = verdict_of(&survey, owner) == HostEvidence::Lost
            && verdict_of(&survey, standby) == HostEvidence::Live;
        if away {
            break;
        }
    }
    assert!(away, "a survey reads the owner lost beside a live standby");
    assert_eq!(stamp(&cell), None, "the stamp of that entry expired");
    owner_turn(&mut cell, owner.get(), false, true);
    let mut reserved_at = None;
    for at in 0..30 {
        let (survey, ..) = tick(&mut cell);
        if reserves(&survey) {
            reserved_at.get_or_insert(at);
        }
    }
    assert!(reserved_at.is_some_and(|at| at >= 8), "{reserved_at:?}");
}

/// RETURN-ONCE: a loss of the owner that only surveys with the shard's record unread saw still counts as the
/// loss that the next return ends. The named standby's process never starts, and the owner's instance lists
/// terminated and running by turns of 80 s, its report one tick behind its instance. No survey of the first
/// terminated turn reads the shard's record. The first return is marked all the same, so the second return
/// keeps its time and the plan reserves another host in the second running turn. A loss kept only where the
/// record was read leaves the first return unmarked, and the second return starts the bound anew.
#[test]
fn an_owner_s_loss_that_only_unread_surveys_saw_is_ended_by_the_return_that_marks_it() {
    use crate::failover::zone_loop::evidence::HostEvidence;
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner, record.standby.unwrap());
    assert!(cell.bounds.standby_silent_us() > 80 * super::observe::S);
    for _ in 0..3 {
        let (survey, ..) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED);
    }
    cell.fixture.stopped.insert((standby.get(), 1));
    let mut reserved = Vec::new();
    let mut lost_unread = false;
    for at in 0..48 {
        match at % 16 {
            0 => owner_turn(&mut cell, owner.get(), true, false),
            8 => owner_turn(&mut cell, owner.get(), false, false),
            9 => owner_turn(&mut cell, owner.get(), false, true),
            _ => {}
        }
        let survey = match at < 8 {
            true => unread_round(&mut cell),
            false => tick(&mut cell).0,
        };
        lost_unread |= at < 8 && verdict_of(&survey, owner) == HostEvidence::Lost;
        if kinds(&survey).iter().any(|(kind, _)| *kind == "reserve") {
            reserved.push(at);
        }
    }
    assert!(lost_unread, "an unread survey reads the owner lost");
    let first = reserved.first().copied();
    assert!(
        first.is_some_and(|at| (24..32).contains(&at)),
        "{reserved:?}"
    );
}

#[test]
fn a_standby_whose_wait_seals_the_entry_of_a_refused_local_check_is_succeeded_and_the_successor_takes_over()
 {
    let mut cell = designated(6);
    let record = cell.shard(1);
    let refusing = record.standby.unwrap();
    cell.fixture.refusing.insert((refusing.get(), 1));
    let (survey, named, _) = tick(&mut cell);
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    assert!(successor != refusing && successor != record.owner);
    assert_eq!(named, Some(refusing));
    cell.run_until(3, |cell| cell.shard(1).standby == Some(successor));
    cell.lose(record.owner.get());
    for _ in 0..3 {
        tick(&mut cell);
    }
    assert_eq!(take_over(&cell, 1), successor);

    let mut twin = designated(6);
    let sound = twin.shard(1).standby.unwrap();
    for at in 0..14 {
        let (survey, named, _) = tick(&mut twin);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "twin: tick {at}");
        assert_eq!((kinds(&survey), named), (vec![], Some(sound)));
    }
    twin.lose(record.owner.get());
    for _ in 0..3 {
        tick(&mut twin);
    }
    assert_eq!(take_over(&twin, 1), sound);
}

#[test]
fn a_standby_that_states_its_refusal_beside_a_live_owner_that_reads_unhealthy_is_succeeded() {
    let mut cell = designated(6);
    let record = cell.shard(1);
    let refusing = record.standby.unwrap();
    cell.fixture.refusing.insert((refusing.get(), 1));
    let unhealthy = crate::failover::report::Health::Unhealthy;
    cell.fixture.health.insert(record.owner.get(), unhealthy);
    let (survey, named, _) = tick(&mut cell);
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    assert!(successor != refusing && successor != record.owner);
    let (state, blocker) = state_of(survey.plan(), 1);
    assert!(matches!(state, ShardState::Enrolling { .. }), "{state:?}");
    assert_eq!((blocker, named), (NAMES_SILENT, Some(refusing)));
    cell.run_until(4, |cell| cell.shard(1).standby == Some(successor));
}

#[test]
fn a_census_entry_s_host_that_states_a_refused_local_check_loses_its_slot_to_a_host_that_waits() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(40, |cell| slot_host(cell, 1).is_some());
    let entry = slot_host(&cell, 1).unwrap();
    cell.fixture.refusing.insert((entry.get(), 1));
    cell.run_until(20, Cell::designated);
    let standby = cell.shard(1).standby;
    assert_eq!(standby, slot_host(&cell, 1));
    assert_ne!(standby, Some(entry));
    assert!(cell.volume(1).enrolled(entry).is_some());
}

#[test]
fn a_standby_that_states_its_refusal_behind_a_lost_owner_keeps_its_role_and_the_row_reads_protected()
 {
    let mut cell = designated(6);
    let record = cell.shard(1);
    let refusing = record.standby.unwrap();
    cell.fixture.refusing.insert((refusing.get(), 1));
    cell.lose(record.owner.get());
    let stalled = (ShardState::Protected, Some(Blocker::StandbyStalled));
    let mut named_at = None;
    for at in 0..30 {
        let (survey, named, slot) = tick(&mut cell);
        let row = state_of(survey.plan(), 1);
        if succeeds(row) {
            assert!(named_at.is_some_and(|named_at| at > named_at), "tick {at}");
            break;
        }
        if row == stalled {
            named_at.get_or_insert(at);
        }
        let expected = if named_at.is_some() {
            stalled
        } else {
            PROTECTED
        };
        assert_eq!(row, expected, "tick {at}");
        let held = (kinds(&survey), named, slot);
        assert_eq!(held, (vec![], Some(refusing), Some(refusing)), "tick {at}");
    }
    assert!(
        named_at.is_some(),
        "the row names the standby that does not act"
    );
}

#[test]
fn a_replaced_standby_s_attach_ends_on_a_full_volume_for_the_successor_of_a_standby_that_refuses() {
    let mut cell = designated(9);
    let record = cell.shard(1);
    let first = record.standby.unwrap();
    cell.fixture.stopped.insert((first.get(), 1));
    let replaced = |cell: &Cell| cell.shard(1).standby.is_some_and(|named| named != first);
    cell.run_until(40, replaced);
    let second = cell.shard(1).standby.unwrap();
    let live = |cell: &Cell| cell.volume(1).live_hosts().collect::<Vec<_>>();
    assert_eq!(live(&cell), [record.owner, first, second]);
    assert_eq!(live(&cell).len(), crate::failover::records::MAX_ATTACHED);
    cell.fixture.refusing.insert((second.get(), 1));
    let (survey, named, _) = tick(&mut cell);
    assert_eq!(kinds(&survey), [("end", first)]);
    assert_eq!(
        (named, live(&cell)),
        (Some(second), vec![record.owner, second])
    );
    let succeeded = |cell: &Cell| {
        let named = cell.shard(1).standby;
        named.is_some_and(|named| named != first && named != second)
    };
    cell.run_until(6, succeeded);
    let third = cell.shard(1).standby.unwrap();
    assert_eq!(live(&cell), [record.owner, second, third]);
}

fn reserved_of(survey: &Survey, number: u32) -> Option<Host> {
    let steps = survey.plan().steps.iter();
    let mut hosts = steps.filter_map(|step| match *step {
        Step::Reserve {
            shard: of, host, ..
        } if of == shard(number) => Some(host),
        _ => None,
    });
    hosts.next()
}

/// Two shards at an in-flight limit of one. Shard 1's standby has no waiting process, and its reserved successor
/// is attached and enrolled with its process stopped: the cell, that standby, the successor and shard 2's standby.
fn enrolled_successor_with_no_process() -> (Cell, Host, Host, Host) {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let silent = cell.shard(1).standby.unwrap();
    let other = cell.shard(2).standby.unwrap();
    let owners = [cell.shard(1).owner, cell.shard(2).owner];
    assert!(silent != other && !owners.contains(&silent));
    cell.fixture.stopped.insert((silent.get(), 1));
    let mut successor = None;
    for _ in 0..12 {
        let (survey, ..) = tick(&mut cell);
        successor = reserved_of(&survey, 1);
        if successor.is_some() {
            break;
        }
    }
    let successor = successor.expect("a successor behind the bound");
    cell.fixture.stopped.insert((successor.get(), 1));
    for _ in 0..3 {
        tick(&mut cell);
    }
    assert!(cell.volume(1).enrolled(successor).is_some());
    (cell, silent, successor, other)
}

/// The named standby's host falls silent beside a waiting entry host. For as long as the silence is unproven the
/// row reads `StandbyUnknown`, the slot holds no in-flight unit and the entry host takes no step. Once the bound
/// of the silence has passed the entry host takes the designation, and shard 2 takes its reservation. A plan
/// that lets an entry host go on beside any unknown standby designates on the first tick.
#[test]
fn a_waiting_slot_host_takes_the_designation_beside_a_named_standby_that_reads_unknown() {
    let (mut cell, silent, successor, other) = enrolled_successor_with_no_process();
    cell.silent.push(silent.get());
    for _ in 0..5 {
        tick(&mut cell);
    }
    cell.fixture.stopped.remove(&(successor.get(), 1));
    cell.fixture.stopped.insert((other.get(), 2));
    let enrolled = ShardState::Enrolling {
        need: crate::failover::standbys::Need::Standby,
        phase: crate::failover::zone_loop::status::EnrollPhase::Enrolled,
        host: successor,
    };
    let unknown = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    let mut second = None;
    let mut named_at = None;
    for at in 0..14 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(slot, Some(successor), "tick {at}");
        let row = state_of(survey.plan(), 1);
        let unit = survey.plan().shards[0].unit;
        match (named_at, named == Some(successor)) {
            (None, false) => {
                let read = (row, named, unit);
                assert_eq!(read, (unknown, Some(silent), Unit::Absent), "tick {at}");
            }
            (None, true) => {
                assert_eq!(row, (enrolled, NAMES_SILENT), "tick {at}");
                named_at = Some(at);
            }
            (Some(_), _) => assert_eq!((row, named), (PROTECTED, Some(successor)), "tick {at}"),
        }
        second = second.or(reserved_of(&survey, 2));
    }
    assert!(
        named_at.is_some_and(|at| (3..=6).contains(&at)),
        "{named_at:?}"
    );
    assert!(second.is_some(), "shard 2 takes its reservation");
}

/// The named standby's instance stops while its host reports, so the standby reads in conflict beside a waiting
/// entry host. The row reads `StandbyUnknown` for fourteen ticks, the slot holds no in-flight unit, the entry
/// host takes no step, and shard 2 takes its reservation. A slot that kept its unit there would hold shard 2's
/// start at the limit of one.
#[test]
fn a_slot_whose_named_standby_reads_in_conflict_holds_no_in_flight_unit() {
    use crate::failover::zone_loop::evidence::InstanceState;
    let (mut cell, silent, successor, other) = enrolled_successor_with_no_process();
    let stopped = super::directory::instance(silent.get());
    let mut listed = cell.fixture.world.instances.iter_mut();
    let row = listed.find(|listed| listed.instance == stopped);
    row.unwrap().state = InstanceState::Stopped;
    for _ in 0..5 {
        tick(&mut cell);
    }
    cell.fixture.stopped.remove(&(successor.get(), 1));
    cell.fixture.stopped.insert((other.get(), 2));
    let unknown = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    let mut second = None;
    for at in 0..14 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), unknown, "tick {at}");
        assert_eq!((named, slot), (Some(silent), Some(successor)), "tick {at}");
        assert_eq!(survey.plan().shards[0].unit, Unit::Absent, "tick {at}");
        second = second.or(reserved_of(&survey, 2));
    }
    assert!(second.is_some(), "shard 2 takes its reservation");
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
    WaitingStandby,
    FailingListing,
}

fn yields_at_the_bound(beside: Beside) {
    let (mut cell, silent, successor) = succeeding(6);
    cell.fixture.stopped.clear();
    cell.fixture.stopped.insert((successor.get(), 1));
    let mut returned = None;
    for at in 0..20 {
        cell.fixture.world.faults.instances = beside == Beside::FailingListing && at % 8 == 7;
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        assert!(steps.iter().all(|step| step.0 != "designate"), "{steps:?}");
        assert_eq!(named, Some(silent), "tick {at}");
        if slot == Some(silent) {
            assert_eq!(steps, [("reserve", silent)], "tick {at}");
            returned = Some(at);
            break;
        }
        assert_eq!(slot, Some(successor), "tick {at}");
    }
    assert_eq!(
        returned,
        Some(12),
        "ten ticks behind the survey that read the pair"
    );
    let (survey, named, slot) = tick(&mut cell);
    assert_eq!(state_of(survey.plan(), 1), PROTECTED);
    assert_eq!((named, slot), (Some(silent), Some(silent)));
    assert!(cell.volume(1).enrolled(successor).is_some());
}

#[test]
fn an_enrolled_successor_that_never_waits_yields_its_slot_behind_the_bound() {
    yields_at_the_bound(Beside::WaitingStandby);
}

#[test]
fn a_second_successor_replaces_a_first_that_never_waits_beside_a_silent_standby() {
    let (mut cell, silent, first) = succeeding(9);
    cell.fixture.stopped.insert((first.get(), 1));
    let (mut ended, mut second) = (None, None);
    for at in 0..30 {
        let (survey, named, _) = tick(&mut cell);
        let steps = kinds(&survey);
        assert!(!steps.contains(&("designate", first)), "tick {at}");
        if steps.contains(&("end", first)) {
            ended = ended.or(Some(at));
        }
        if named != Some(silent) {
            second = named;
            break;
        }
    }
    assert_eq!(ended, Some(12), "the survey that takes the first's slot");
    let second = second.expect("the record names a second successor");
    assert_ne!(second, first);
    assert!(cell.volume(1).live(first).is_none());
    let (survey, named, slot) = tick(&mut cell);
    assert_eq!(state_of(survey.plan(), 1), PROTECTED);
    assert_eq!((named, slot), (Some(second), Some(second)));
}

#[test]
fn a_successor_that_never_waits_yields_its_slot_at_the_bound_beside_an_unhealthy_owner_that_serves()
{
    use crate::failover::zone_loop::config::OWNER_REPORT_US;
    for serves in [true, false] {
        let (mut cell, silent, first) = succeeding(9);
        let owner = cell.shard(1).owner;
        cell.fixture.stopped.insert((first.get(), 1));
        cell.fixture.health.insert(owner.get(), UNHEALTHY);
        let mut served = cell.fixture.serves(owner.get());
        assert_eq!(served.len(), 1, "the owner's report holds shard 1 alone");
        served[0].report_age_us = serves.then_some(OWNER_REPORT_US);
        let (mut ended, mut second) = (None, None);
        for at in 0..30 {
            let survey = cell.survey_of(|number| match number == owner.get() {
                true => served.clone(),
                false => Vec::new(),
            });
            let _ = cell.actuate(&survey);
            cell.after_actuate();
            let named = cell.shard(1).standby;
            let steps = kinds(&survey);
            assert!(
                !steps.contains(&("designate", first)),
                "serves {serves}: tick {at}"
            );
            if steps.contains(&("end", first)) {
                ended = ended.or(Some(at));
            }
            if named != Some(silent) {
                second = named;
                break;
            }
        }
        assert_eq!(
            ended,
            serves.then_some(12),
            "serves {serves}: beside an owner that reads unhealthy and whose report shows the shard served at \
             the record's tenure, the survey that takes the first's slot is the one it is beside a healthy \
             owner; beside an unhealthy owner whose report gives no Report age the slot stands"
        );
        assert_eq!(second.is_some(), serves, "serves {serves}: {second:?}");
        assert_ne!(second, Some(first), "serves {serves}");
    }
}

#[test]
fn a_waiting_successor_whose_instance_the_listing_omits_yields_its_slot_at_the_attach_bound() {
    use super::world::AttachFault;
    let (mut cell, silent, first) = succeeding(9);
    cell.run_until(4, |cell| cell.volume(1).enrolled(first).is_some());
    let bound = crate::failover::sim::instance(first.get());
    let active = cell.shard(1).active;
    cell.fixture.world.detach(active, bound);
    let refusals = [AttachFault::Refuse; 16];
    cell.fixture.world.faults.attach.extend(refusals);
    let ticks = (cell.bounds.config().attach_stuck_us / (10 * super::observe::S)) as usize;
    let mut yielded = None;
    for at in 0..ticks + 10 {
        let (survey, named, _) = tick(&mut cell);
        let steps = kinds(&survey);
        assert_eq!(named, Some(silent), "tick {at}");
        assert!(
            !steps.contains(&("designate", first)),
            "tick {at}: {steps:?}"
        );
        if !steps.contains(&("attach", first)) {
            yielded = Some(at);
            break;
        }
    }
    assert_eq!(yielded, Some(ticks + 1));
    cell.fixture.world.faults.attach.clear();
    let succeeded = |cell: &Cell| cell.shard(1).standby.is_some_and(|host| host != silent);
    cell.run_until(30, succeeded);
    assert_ne!(cell.shard(1).standby, Some(first));
}

#[test]
fn a_waiting_successor_that_each_zone_listing_omits_and_each_read_of_the_volume_shows_yields_its_slot()
 {
    let (mut cell, silent, first) = succeeding(9);
    cell.run_until(4, |cell| cell.volume(1).enrolled(first).is_some());
    let ticks = (cell.bounds.config().attach_stuck_us / (10 * super::observe::S)) as usize;
    let calls = cell.attach_calls().len();
    let mut yielded = None;
    for at in 0..ticks + 10 {
        super::unlisted_standby::omit_from_zone_listing(&mut cell, first);
        let (survey, named, _) = tick(&mut cell);
        let steps = kinds(&survey);
        assert_eq!(named, Some(silent), "tick {at}");
        assert!(
            !steps.contains(&("designate", first)),
            "tick {at}: {steps:?}"
        );
        if !steps.contains(&("attach", first)) {
            yielded = Some(at);
            break;
        }
    }
    assert_eq!(
        cell.attach_calls().len(),
        calls,
        "each read shows the attach"
    );
    assert_eq!(yielded, Some(ticks + 1));
    let succeeded = |cell: &Cell| cell.shard(1).standby.is_some_and(|host| host != silent);
    cell.run_until(30, succeeded);
    assert_ne!(cell.shard(1).standby, Some(first));
}

/// The scene of the case above on the last survey inside the attach bound, with a second loop. This loop's
/// survey reads the silent standby named and plans the successor's `Attach`. Behind the survey and ahead of the
/// step a second loop designates the successor. The step reads the record that names the successor and a
/// listing that shows its instance, so the slot's clock counts from that read as it does for each such read of
/// an enrolled named standby. The next zone listing omits the instance again: the successor keeps its slot and
/// its role and takes its `Attach` request. A step that credits the read to the name its survey read counts
/// the successor as unnamed, leaves the clock where it stood, and the next omission fails a healthy standby.
#[test]
fn a_read_that_shows_a_successor_named_behind_the_survey_counts_for_the_name_the_step_read() {
    use crate::failover::records::ShardRecord;
    use crate::failover::retire::Target;
    use crate::storage::store::Key;
    let (mut cell, silent, first) = succeeding(9);
    cell.run_until(4, |cell| cell.volume(1).enrolled(first).is_some());
    let ticks = (cell.bounds.config().attach_stuck_us / (10 * super::observe::S)) as usize;
    for at in 0..ticks {
        super::unlisted_standby::omit_from_zone_listing(&mut cell, first);
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(named, Some(silent), "tick {at}");
        assert!(kinds(&survey).contains(&("attach", first)), "tick {at}");
    }
    super::unlisted_standby::omit_from_zone_listing(&mut cell, first);
    let survey = cell.survey();
    assert!(kinds(&survey).contains(&("attach", first)));
    let mut second = super::actuate::owner(cell.store());
    let read = second.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let target = Target::of(read.value());
    second.designate(&read, target, first).unwrap();
    cell.actuate(&survey);
    cell.after_actuate();
    for at in 0..3 {
        super::unlisted_standby::omit_from_zone_listing(&mut cell, first);
        let (survey, named, slot) = tick(&mut cell);
        assert!(
            !survey.failed().contains(&(shard(1), first)),
            "tick {at}: the named successor's slot failed"
        );
        assert_eq!(kinds(&survey), [("attach", first)], "tick {at}");
        assert_eq!((named, slot), (Some(first), Some(first)), "tick {at}");
    }
}

#[test]
fn an_enrolled_successor_beside_an_unhealthy_owner_keeps_its_slot_and_is_designated_once_it_waits()
{
    let (mut cell, silent, successor) = succeeding(6);
    let owner = cell.shard(1).owner;
    cell.fixture.stopped.insert((successor.get(), 1));
    cell.fixture.health.insert(owner.get(), UNHEALTHY);
    for at in 0..20 {
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        let moves = |step: &(&str, Host)| step.0 == "designate" || step.0 == "reserve";
        assert!(!steps.iter().any(moves), "tick {at}: {steps:?}");
        assert_eq!((named, slot), (Some(silent), Some(successor)), "tick {at}");
    }
    cell.fixture.stopped.remove(&(successor.get(), 1));
    let (survey, named, _) = tick(&mut cell);
    assert_eq!(kinds(&survey), [("designate", successor)]);
    assert_eq!(named, Some(successor));
    assert_eq!(take_over(&cell, 1), successor);
}

#[test]
fn an_enrolled_successor_beside_an_unhealthy_owner_whose_report_shows_the_shard_serving_yields_its_slot()
 {
    for (age, yields) in [(60_000_000, Some(13)), (60_000_001, None)] {
        let (mut cell, silent, successor) = succeeding(9);
        let record = cell.shard(1);
        cell.fixture.stopped.insert((successor.get(), 1));
        cell.fixture.health.insert(record.owner.get(), UNHEALTHY);
        let serving = VolumeEntry {
            report_age_us: Some(age),
            ..super::deposed::serving(&record)
        };
        let mut returned = None;
        for at in 0..20 {
            let survey = super::moves::round(&mut cell, record.owner, &[serving]);
            let steps = kinds(&survey);
            assert!(steps.iter().all(|step| step.0 != "designate"), "{steps:?}");
            assert_eq!(cell.shard(1).standby, Some(silent), "tick {at}");
            if slot_host(&cell, 1) != Some(successor) {
                returned = Some(at);
                break;
            }
        }
        assert_eq!(returned, yields, "a Report of {age} us");
    }
}

#[test]
fn a_failed_instance_listing_keeps_the_bound_of_an_enrolled_successor_that_never_waits() {
    yields_at_the_bound(Beside::FailingListing);
}

/// The successor's host is lost behind its enrollment and ahead of its wait entry, in a zone with a third
/// candidate. The plan ends the lost host's attach, reserves the third host and names it once its entry stands.
#[test]
fn a_successor_lost_ahead_of_its_wait_entry_is_replaced_by_a_second_successor() {
    let (mut cell, silent, first) = succeeding(9);
    cell.fixture.stopped.insert((first.get(), 1));
    cell.run_until(4, |cell| cell.volume(1).enrolled(first).is_some());
    cell.lose(first.get());
    let mut reserved = None;
    for at in 0..12 {
        let (survey, named, slot) = tick(&mut cell);
        let (_, blocker) = state_of(survey.plan(), 1);
        if named != Some(silent) {
            break;
        }
        assert_eq!(blocker, NAMES_SILENT, "tick {at}");
        let second = kinds(&survey).into_iter().find(|step| step.0 == "reserve");
        if let Some((_, second)) = second {
            assert!(second != first && second != silent, "tick {at}");
            assert_eq!(slot, Some(second), "tick {at}");
            reserved = Some(second);
        }
    }
    let second = reserved.expect("a second successor's reservation");
    let (survey, named, slot) = tick(&mut cell);
    assert_eq!(state_of(survey.plan(), 1), PROTECTED);
    assert_eq!((named, slot), (Some(second), Some(second)));
}

/// The successor is the three-host zone's sole candidate. Past the successor's own bound the row reads
/// `StandbySilent` and the census slot stays with the successor. The successor takes the designation on the tick
/// its entry stands.
#[test]
fn a_successor_that_waits_behind_its_bound_in_a_zone_with_no_other_host_takes_the_designation() {
    let (mut cell, silent, successor) = succeeding(3);
    cell.fixture.stopped.insert((successor.get(), 1));
    for at in 0..25 {
        let (survey, named, slot) = tick(&mut cell);
        let (state, blocker) = state_of(survey.plan(), 1);
        let enrolling = matches!(state, ShardState::Enrolling { .. });
        assert_eq!(enrolling, at < 12, "tick {at}: {state:?}");
        assert_eq!(blocker, NAMES_SILENT, "tick {at}");
        assert_eq!(
            (kinds(&survey).len(), named, slot),
            (usize::from(at < 2), Some(silent), Some(successor)),
            "tick {at}"
        );
    }
    cell.fixture.stopped.remove(&(successor.get(), 1));
    let (survey, named, _) = tick(&mut cell);
    assert_eq!(kinds(&survey), [("designate", successor)]);
    assert_eq!(named, Some(successor));
}

/// Another writer reserves the shard's census slot for a live rival between the survey that reserves a silent
/// standby's successor and its actuation. The survey's silent reading names the standby alone, so the
/// reservation waits `Taken` and the slot stays with the rival.
#[test]
fn a_live_rival_reserved_behind_the_survey_keeps_the_slot_from_a_silent_standby_s_successor() {
    use crate::failover::reconcile::{Reconciler, StandbyGate};
    use crate::failover::standbys::{Population, Refusal};
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    let mut cell = designated(9);
    let record = cell.shard(1);
    let silent = record.standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for _ in 0..10 {
        tick(&mut cell);
    }
    let survey = cell.survey();
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    let taken = [successor, silent, record.owner];
    let mut hosts = (1..=9).map(crate::failover::sim::host);
    let rival = hosts.find(|host| !taken.contains(host)).unwrap();
    let mut other = Reconciler::new(super::actuate::reconciler_client(cell.store()));
    let reserved = other.reserve(
        &StandbyGate::qualified(),
        &Population { cap: 1 },
        cell.bounds.bounds(),
        super::observe::ZONE,
        shard(1),
        crate::storage::store_tests::target_now(cell.store(), shard(1)),
        &crate::failover::standbys::tests::roomy(rival),
        |_| None,
        |_, _, host| host == silent,
    );
    reserved.unwrap();
    let outcomes = cell.actuate(&survey);
    let verdicts: Vec<Verdict> = (outcomes.iter())
        .filter(|outcome| matches!(outcome.step, Step::Reserve { .. }))
        .map(|outcome| outcome.verdict)
        .collect();
    assert_eq!(
        verdicts,
        [Verdict::Wait(Reason::Population(Refusal::Taken))]
    );
    let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
    let held = (slot.map(|slot| slot.host), cell.shard(1).standby);
    assert_eq!(held, (Some(rival), Some(silent)));
}

/// `holds` reports a device-failure hold for each shard whose census slot names that host.
pub(super) fn held_round(cell: &mut Cell, holds: Host) -> Option<Host> {
    let held = |number: u32| {
        let record = cell.shard(number);
        let generation = record.generation.get();
        let mut held =
            super::observe::entry(record.active.as_str(), number, generation, record.attempts);
        held.tenure = None;
        held.role = Some(RecordedRole::Unrecorded);
        held.phase = Some(crate::failover::report::Phase::Held);
        held
    };
    let drawn = (1..=cell.fixture.shards).filter(|&number| slot_host(cell, number) == Some(holds));
    let held: Vec<VolumeEntry> = drawn.map(held).collect();
    let survey = cell.survey_of(|number| match number == holds.get() {
        true => held.clone(),
        false => Vec::new(),
    });
    cell.actuate(&survey);
    cell.after_actuate();
    slot_host(cell, 1)
}

fn hold_zone(cell: &mut Cell, held: bool) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    listing.zone_hold = held;
    cell.fixture.listing = Some(listing);
}

#[test]
fn a_slot_whose_host_holds_on_a_device_fault_fails_at_the_bound_and_another_host_takes_the_role() {
    for paused in [0, 100] {
        let mut cell = Cell::new(6, 1);
        cell.run_until(20, |cell| slot_host(cell, 1).is_some());
        let held = slot_host(&cell, 1).unwrap();
        let mut moved = None;
        for at in 0..300 {
            if paused > 0 && (at == 30 || at == 30 + paused) {
                hold_zone(&mut cell, at == 30);
            }
            if held_round(&mut cell, held) != Some(held) {
                moved = Some(at);
                break;
            }
        }
        // At 10 s per tick, the slot moves on the 91st counted survey after the 900 s clock starts.
        assert_eq!(moved, Some(paused + 91), "{paused}");
        for _ in 0..10 {
            held_round(&mut cell, held);
        }
        let named = cell.shard(1).standby;
        assert!(named.is_some_and(|host| host != held), "{named:?}");
    }
}

/// The slot of a host that holds on a device fault fails at the attach bound, and the host seals no wait entry
/// behind it, so neither a new volume, a new instance nor a wait ends the failure. Its time ranks the host
/// behind the untried ones (`Slots::failed_us`) for the move window of one hour from the survey that failed
/// it, and ends there: the 360th survey behind that one, 3,600 s later, holds no time for the host. A rank
/// with no end keeps the host behind every untried one for as long as it keeps its instance.
#[test]
fn a_failure_s_time_ranks_its_host_for_one_hour_from_the_survey_that_failed_it() {
    assert_eq!(
        rank_ends(Cell::new(6, 1)),
        Some(360),
        "3,600 s behind the survey that failed the slot"
    );
    let mut config = config_of(1);
    config.attach_stuck_us = 2_000 * super::observe::S;
    let long = Cell::with(6, 1, true, config.validate().unwrap());
    assert_eq!(
        rank_ends(long),
        Some(400),
        "twice an attach bound of 2,000 s behind the survey that failed the slot"
    );
}

fn rank_ends(mut cell: Cell) -> Option<usize> {
    cell.run_until(20, |cell| slot_host(cell, 1).is_some());
    let held = slot_host(&cell, 1).unwrap();
    let mut rounds = 0;
    while held_round(&mut cell, held) == Some(held) {
        rounds += 1;
        assert!(rounds < 300, "the slot fails at the attach bound");
    }
    let ranks = |cell: &Cell| cell.zone.survey.slots.failed_us(shard(1), held).is_some();
    assert!(ranks(&cell), "the failed host is ranked");
    let mut ended = None;
    for at in 1..=410 {
        cell.tick();
        if !ranks(&cell) {
            ended = Some(at);
            break;
        }
    }
    ended
}

#[test]
fn a_host_behind_three_that_hold_on_a_device_fault_takes_the_role_within_four_bounds() {
    let mut cell = Cell::new(9, 1);
    let bound = (cell.bounds.config().attach_stuck_us / (10 * super::observe::S)) as usize + 1;
    let mut holding: Vec<Host> = Vec::new();
    let mut named = None;
    for _ in 0..4 * bound + 20 {
        let slot = slot_host(&cell, 1);
        if let Some(host) = slot.filter(|host| holding.len() < 3 && !holding.contains(host)) {
            holding.push(host);
        }
        match slot.filter(|host| holding.contains(host)) {
            Some(host) => drop(held_round(&mut cell, host)),
            None => drop(cell.tick()),
        }
        named = cell.shard(1).standby;
        if named.is_some() {
            break;
        }
    }
    assert_eq!(holding.len(), 3, "{holding:?}");
    assert!(
        named.is_some_and(|host| !holding.contains(&host)),
        "the record names {named:?} behind the slots of {holding:?}, each failed at the 900 s bound"
    );
}

#[test]
fn an_enrolled_successor_keeps_its_slot_through_the_wait_bound_where_the_attach_bound_is_shorter() {
    let mut config = config_of(1);
    config.attach_stuck_us = 70 * super::observe::S;
    let bounds = config.validate().unwrap();
    assert_eq!(bounds.standby_silent_us(), 93 * super::observe::S);
    let mut cell = Cell::with(9, 1, true, bounds);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let silent = cell.shard(1).standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    let mut successor = None;
    for _ in 0..12 {
        let (_, _, slot) = tick(&mut cell);
        successor = slot.filter(|&host| host != silent);
        if successor.is_some() {
            break;
        }
    }
    let successor = successor.expect("the silent standby's successor is reserved");
    cell.fixture.stopped.insert((successor.get(), 1));
    let (mut paired, mut designated) = (None, None);
    for at in 0..20 {
        if cell.volume(1).enrolled(successor).is_some() {
            paired = paired.or(Some(at));
        }
        if paired.is_some_and(|first| at == first + 9) {
            cell.fixture.stopped.remove(&(successor.get(), 1));
        }
        let (survey, named, _) = tick(&mut cell);
        let failed = survey.failed().contains(&(shard(1), successor));
        assert!(!failed, "tick {at}, the pair first read at tick {paired:?}");
        if named == Some(successor) {
            designated = Some(at);
            break;
        }
    }
    assert_eq!(
        designated,
        paired.map(|first| first + 9),
        "the process waits from 85 s behind the survey that first read its pair, inside the 93 s wait bound"
    );
}

#[test]
fn a_device_fault_behind_an_owner_s_wait_fails_the_slot_at_the_bound() {
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    let mut cell = Cell::with(6, 1, false, config_of(1).validate().unwrap());
    cell.run_until(20, |cell| slot_host(cell, 1).is_some());
    let held = slot_host(&cell, 1).unwrap();
    let (_, outcomes) = cell.tick();
    let unready = Verdict::Wait(Reason::OwnerNotReady);
    assert!(outcomes.iter().any(|outcome| outcome.verdict == unready));
    let moved = (0..120).position(|_| held_round(&mut cell, held) != Some(held));
    assert_eq!(moved, Some(91));
}

/// A page 0 that does not decode shows the attach record step no owner ready: the step alarms on each tick, and the
/// slot's host, which the record does not name standby, keeps its slot past `attach_stuck_us`.
#[test]
fn a_slot_behind_a_page_0_that_does_not_decode_times_out_no_host() {
    use crate::failover::reconcile::ReconcileError;
    use crate::failover::records::CodecError;
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    use crate::storage::store::StoreError;
    let mut cell = Cell::with(6, 1, false, config_of(1).validate().unwrap());
    let generation = cell.shard(1).generation.get();
    super::unfenced::stamp(&cell, (generation << 32) | 3);
    cell.run_until(20, |cell| slot_host(cell, 1).is_some());
    let held = slot_host(&cell, 1).unwrap();
    let undecoded = ReconcileError::Store(StoreError::Codec(CodecError::Field));
    let alarm = Verdict::Alarm(Reason::Step(undecoded));
    let stuck = cell.bounds.config().attach_stuck_us / (10 * super::observe::S);
    for at in 0..stuck + 20 {
        let (_, outcomes) = cell.tick();
        let alarmed = outcomes.iter().any(|outcome| outcome.verdict == alarm);
        assert!(alarmed, "tick {at}: {outcomes:?}");
        let failed = cell.zone.survey.slots.failed(shard(1), held);
        assert_eq!((slot_host(&cell, 1), failed), (Some(held), false), "{at}");
    }
}

#[test]
fn a_slot_whose_owner_fences_records_no_attach_while_another_slot_holds_the_one_unit() {
    let mut config = config_of(2);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 2, false, config.validate().unwrap());
    super::actuate::fence(cell.store(), 2);
    let round = |cell: &mut Cell| {
        let holds = slot_host(cell, 2).unwrap_or(crate::failover::sim::host(99));
        held_round(cell, holds);
        let first = slot_host(cell, 1).filter(|&host| host != holds);
        first.map(|host| cell.volume(1).live(host).is_some())
    };
    let before = (0..12).map(|_| round(&mut cell)).last();
    assert_eq!(before, Some(Some(false)));
    super::actuate::fence(cell.store(), 1);
    assert!((0..12).all(|_| round(&mut cell) == Some(false)));
}

#[test]
fn a_slot_that_waits_for_the_one_unit_past_the_stuck_bound_times_out_no_host() {
    let mut config = config_of(2);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 2, false, config.validate().unwrap());
    super::actuate::fence(cell.store(), 2);
    let holds = |cell: &Cell| slot_host(cell, 2).unwrap_or(crate::failover::sim::host(99));
    for _ in 0..12 {
        let holder = holds(&cell);
        held_round(&mut cell, holder);
    }
    let holder = holds(&cell);
    super::actuate::fence(cell.store(), 1);
    let waits = slot_host(&cell, 1).unwrap();
    assert!(waits != holder && cell.volume(1).live(waits).is_none());
    let waited_from = cell.now_us;
    let waiting = |cell: &Cell| {
        let failed = cell.zone.survey.slots.failed(shard(1), waits);
        slot_host(cell, 1) == Some(waits) && !failed
    };
    for at in 0..80 {
        held_round(&mut cell, holder);
        assert!(waiting(&cell), "held round {at}");
    }
    cell.unenrolled.push(holder.get());
    while cell.volume(1).live(waits).is_none() {
        cell.tick();
        assert!(waiting(&cell), "at {}", cell.now_us - waited_from);
    }
    let stuck_us = cell.bounds.config().attach_stuck_us;
    assert!(cell.now_us - waited_from > stuck_us + 200 * super::observe::S);
    cell.run_until(200, |cell| cell.shard(1).standby.is_some());
    assert_eq!(cell.shard(1).standby, Some(waits));
}

#[test]
fn a_recorded_slot_fails_at_the_attach_bound_under_an_unread_listing_and_another_shard_takes_its_unit()
 {
    let mut config = config_of(2);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    let recorded = |cell: &Cell| {
        let host = slot_host(cell, 1)?;
        cell.volume(1).live(host).map(|_| host)
    };
    cell.run_until(8, |cell| recorded(cell).is_some());
    let host = recorded(&cell).unwrap();
    assert_eq!(cell.attach_calls(), []);
    assert_eq!((slot_host(&cell, 2), cell.shard(2).standby), (None, None));
    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == super::observe::volume(1));
    row.unwrap().attachments.push(String::new());
    let unavailable = Some(Blocker::ControlPlaneUnavailable);
    let stuck = cell.bounds.config().attach_stuck_us / (10 * super::observe::S);
    for round in 0..=stuck {
        let (survey, _) = cell.tick();
        assert_eq!(state_of(survey.plan(), 1).1, unavailable, "{round}");
        assert_eq!(kinds(&survey), [], "{round}");
        assert!(!cell.zone.survey.slots.failed(shard(1), host), "{round}");
        assert_eq!(slot_host(&cell, 2), None, "{round}");
    }
    let (survey, _) = cell.tick();
    assert!(cell.zone.survey.slots.failed(shard(1), host));
    let other = slot_host(&cell, 2).unwrap();
    assert_eq!(kinds(&survey), [("reserve", other)]);
    for _ in 0..4 {
        let (survey, _) = cell.tick();
        assert_eq!(state_of(survey.plan(), 1).1, unavailable);
    }
    assert_eq!(cell.shard(2).standby, Some(other));
    let calls = cell.attach_calls();
    let second = super::observe::volume(2);
    assert!(!calls.is_empty() && calls.iter().all(|call| call.0 == second));
}

#[test]
fn every_shard_of_a_zone_names_a_standby_beside_a_host_that_holds_each_slot_it_draws() {
    let rows = [(6, 2), (30, 1)];
    crate::failover::sim::on_threads(rows.len(), |at| {
        let (hosts, draws) = rows[at];
        let mut cell = Cell::with(hosts, 24, true, config_of(24).validate().unwrap());
        let holds = crate::failover::sim::host(1);
        let (mut last, mut drew) = (0, false);
        for at in 1..=900 {
            drew |= (1..=24).any(|number| slot_host(&cell, number) == Some(holds));
            held_round(&mut cell, holds);
            if !cell.designated() {
                last = at;
            }
        }
        let standbys = (1..=24).filter_map(|number| cell.shard(number).standby);
        let named: Vec<Host> = standbys.filter(|&host| host != holds).collect();
        let by = 70 + draws * 91;
        assert!(drew && named.len() == 24 && last <= by, "{hosts}: {last}");
    });
}

#[test]
fn a_replaced_standby_with_no_process_takes_no_role_back_behind_a_lost_successor() {
    for hosts in [6, 9] {
        let (mut cell, first, successor) = succeeding(hosts);
        cell.run_until(20, |cell| cell.shard(1).standby == Some(successor));
        cell.lose(successor.get());
        let mut last = None;
        for at in 0..40 {
            let (survey, named, slot) = tick(&mut cell);
            let steps = kinds(&survey);
            let role = |step: &(&str, Host)| step.0 == "reserve" || step.0 == "designate";
            let taken = steps.iter().any(|step| step.1 == first && role(step));
            assert!(!taken, "{hosts}: tick {at}: {steps:?}");
            assert!(
                named != Some(first) && slot != Some(first),
                "{hosts}: tick {at}"
            );
            last = Some(state_of(survey.plan(), 1));
        }
        let named = cell.shard(1).standby;
        // The cell of six hosts places a standby on the two hosts alone.
        let placed = (ShardState::NoCandidate, Some(Blocker::Placement));
        match hosts {
            6 => assert_eq!((last, named), (Some(placed), Some(successor))),
            _ => assert!(named.is_some_and(|host| host != successor), "{named:?}"),
        }
    }
}

fn withheld_until_it_waits(cell: &mut Cell, silent: Host, first: Host) {
    let shard_key = crate::storage::store::Key::Shard(shard(1));
    cell.faults.borrow_mut().unwritten.push(shard_key);
    let mut waited = false;
    for _ in 0..8 {
        let (survey, named, slot) = tick(cell);
        assert_eq!((named, slot), (Some(silent), Some(first)));
        if kinds(&survey).contains(&("designate", first)) {
            waited = true;
            break;
        }
    }
    assert!(waited, "the successor seals its wait entry");
}

#[test]
fn a_successor_whose_agent_stops_behind_one_wait_entry_yields_its_slot_past_the_attach_bound() {
    let (mut cell, silent, first) = succeeding(9);
    withheld_until_it_waits(&mut cell, silent, first);
    cell.silent.push(first.get());
    let stuck = (cell.bounds.config().attach_stuck_us / (10 * super::observe::S)) as usize;
    let (mut failed, mut second) = (None, None);
    for at in 0..stuck + 20 {
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(named, Some(silent), "tick {at}");
        if survey.failed().contains(&(shard(1), first)) {
            failed = failed.or(Some(at));
        }
        let steps = kinds(&survey);
        let other = steps
            .iter()
            .find(|step| step.0 == "reserve" && step.1 != first);
        if let Some(&(_, host)) = other {
            assert!(survey.failed().contains(&(shard(1), first)));
            second = Some((at, host));
            break;
        }
    }
    assert_eq!(
        failed,
        Some(2 + stuck + 1),
        "the host reads live on three surveys behind its last report, and the 91st survey behind the third \
         fails it"
    );
    let (at, second) = second.expect("the plan reserves another host");
    assert_eq!(
        Some(at - 1),
        failed,
        "one survey ends the failed host's attach"
    );
    assert!(second != first && second != silent);
    cell.faults.borrow_mut().unwritten.clear();
    for at in 0..20 {
        let (survey, named, _) = tick(&mut cell);
        let steps = kinds(&survey);
        let role = |step: &(&str, Host)| step.0 == "reserve" || step.0 == "designate";
        let taken = steps.iter().any(|step| step.1 == first && role(step));
        assert!(!taken, "tick {at}: {steps:?}");
        if named == Some(second) {
            return;
        }
    }
    panic!("the record names no second successor");
}

#[test]
fn a_successor_whose_wait_entry_left_fails_at_the_attach_bound_beside_an_owner_that_reads_unknown()
{
    let (mut cell, silent, first) = succeeding(9);
    let owner = cell.shard(1).owner;
    withheld_until_it_waits(&mut cell, silent, first);
    cell.fixture.stopped.insert((first.get(), 1));
    cell.silent.push(owner.get());
    let stuck = (cell.bounds.config().attach_stuck_us / (10 * super::observe::S)) as usize;
    let unknown = (ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady));
    let mut failed = None;
    for at in 0..stuck + 20 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!((named, slot), (Some(silent), Some(first)), "tick {at}");
        if at >= 3 {
            assert_eq!(state_of(survey.plan(), 1), unknown, "tick {at}");
        }
        if survey.failed().contains(&(shard(1), first)) {
            failed = Some(at);
            break;
        }
    }
    assert_eq!(
        failed,
        Some(stuck),
        "the 91st survey behind the last one that read the entry"
    );
}

fn stopped_successor_fails(refuses: bool, sick_owner: bool) -> Option<usize> {
    let mut cell = designated(9);
    let record = cell.shard(1);
    let (owner, standby) = (record.owner, record.standby.unwrap());
    match refuses {
        true => assert!(cell.fixture.refusing.insert((standby.get(), 1))),
        false => {
            let unhealthy = cell.fixture.health.insert(standby.get(), UNHEALTHY);
            assert!(unhealthy.is_none() && cell.fixture.stopped.insert((standby.get(), 1)));
        }
    }
    if sick_owner {
        cell.fixture.health.insert(owner.get(), UNHEALTHY);
    }
    let mut successor = None;
    for _ in 0..8 {
        let (survey, ..) = tick(&mut cell);
        let steps = kinds(&survey);
        if let Some(&(_, host)) = steps.iter().find(|step| step.0 == "reserve") {
            successor = Some(host);
            break;
        }
    }
    let first = successor.expect("the standby's successor is reserved");
    cell.fixture.stopped.insert((first.get(), 1));
    for at in 0..30 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(named, Some(standby), "tick {at}");
        let steps = kinds(&survey);
        assert!(!steps.contains(&("designate", first)), "tick {at}");
        if survey.failed().contains(&(shard(1), first)) {
            return Some(at);
        }
        assert_eq!(slot, Some(first), "tick {at}");
    }
    None
}

#[test]
fn a_stopped_successor_yields_beside_an_unhealthy_owner_and_a_standby_that_its_own_reports_judge() {
    for refuses in [true, false] {
        let healthy = stopped_successor_fails(refuses, false);
        assert_eq!(
            healthy,
            Some(12),
            "refuses {refuses}: ten ticks behind the survey that read the pair"
        );
        let sick = stopped_successor_fails(refuses, true);
        assert_eq!(sick, healthy, "refuses {refuses}");
    }
}

#[test]
fn a_stopped_successor_yields_beside_an_unhealthy_owner_once_the_standby_s_host_reads_lost() {
    use crate::failover::standbys::Need;
    use crate::failover::zone_loop::evidence::HostEvidence;
    use crate::failover::zone_loop::status::EnrollPhase;
    let (mut cell, silent, successor) = succeeding(9);
    let owner = cell.shard(1).owner;
    cell.fixture.stopped.insert((successor.get(), 1));
    cell.fixture.health.insert(owner.get(), UNHEALTHY);
    let mut row = None;
    for at in 0..20 {
        let (survey, named, slot) = tick(&mut cell);
        assert!(!survey.failed().contains(&(shard(1), successor)), "{at}");
        assert_eq!((named, slot), (Some(silent), Some(successor)), "tick {at}");
        assert!(
            survey.silent().is_empty(),
            "tick {at}: beside an unhealthy owner no survey reads the standby silent, so a failed slot \
             would go back to the standby that an earlier survey read silent"
        );
        row = Some(state_of(survey.plan(), 1));
        let enrolls =
            |state| matches!(state, ShardState::Enrolling { host, .. } if host == successor);
        assert!(
            row.is_some_and(|(state, _)| enrolls(state)),
            "tick {at}: {row:?}"
        );
    }
    let enrolled = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Enrolled,
        host: successor,
    };
    assert_eq!(
        row,
        Some((enrolled, Some(Blocker::NoEligibleHost))),
        "the row reads the successor's enrollment with a blocker, where a clock that ran would read \
         `Protected` beside a standby and a successor that run no process"
    );
    assert!(cell.volume(1).enrolled(successor).is_some());
    cell.lose(silent.get());
    let lost = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let seen = view.hosts.iter().find(|seen| seen.entry.host == silent);
        seen.map(|seen| seen.verdict) == Some(HostEvidence::Lost)
    };
    let (mut read_lost, mut failed) = (None, None);
    for at in 0..40 {
        let (survey, ..) = tick(&mut cell);
        if lost(&survey) {
            read_lost = read_lost.or(Some(at));
        }
        if survey.failed().contains(&(shard(1), successor)) {
            failed = Some(at);
            break;
        }
    }
    let read_lost = read_lost.expect("a survey reads the standby's host lost");
    assert_eq!(
        failed,
        Some(read_lost + 9),
        "ten ticks behind the last survey on which the clock stood, the one ahead of the first that read the \
         standby lost"
    );
}

#[test]
fn a_stopped_successor_yields_beside_an_unhealthy_owner_once_the_standby_s_attach_has_ended() {
    use crate::failover::records::EventKind;
    let (mut cell, silent, successor) = succeeding(9);
    let owner = cell.shard(1).owner;
    cell.fixture.stopped.insert((successor.get(), 1));
    cell.fixture.health.insert(owner.get(), UNHEALTHY);
    for at in 0..20 {
        let (survey, named, slot) = tick(&mut cell);
        assert!(!survey.failed().contains(&(shard(1), successor)), "{at}");
        assert_eq!((named, slot), (Some(silent), Some(successor)), "tick {at}");
    }
    assert!(cell.volume(1).enrolled(successor).is_some());
    super::actuate::plant_volume(&cell, 1, |held| {
        let seq = held.live(silent).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().kind = EventKind::Ended;
    });
    let mut failed = None;
    for at in 0..40 {
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(verdict_of(&survey, silent), HostEvidence::Live, "{at}");
        assert_eq!(named, Some(silent), "tick {at}");
        if survey.failed().contains(&(shard(1), successor)) {
            failed = Some(at);
            break;
        }
    }
    assert!(cell.volume(1).live(silent).is_none());
    assert_eq!(
        failed,
        Some(9),
        "ten ticks behind the last survey on which the clock stood, the one ahead of the first that read the \
         standby's attach ended"
    );
}

#[test]
fn a_successor_whose_first_wait_entry_an_unjudged_survey_reads_fails_at_the_bound_from_its_enrollment()
 {
    let (mut cell, silent, first) = succeeding(9);
    cell.fixture.stopped.insert((first.get(), 1));
    cell.run_until(8, |cell| cell.volume(1).enrolled(first).is_some());
    let stuck = (cell.bounds.config().attach_stuck_us / (10 * super::observe::S)) as usize;
    let mut failed = None;
    for at in 0..stuck + 20 {
        match at {
            2 => {
                cell.fixture.stopped.remove(&(first.get(), 1));
                cell.fixture.world.faults.instances = true;
            }
            3 => cell.silent.push(first.get()),
            6 => cell.fixture.world.faults.instances = false,
            _ => {}
        }
        let (survey, named, slot) = tick(&mut cell);
        let verdict = verdict_of(&survey, first);
        assert_eq!(
            verdict == HostEvidence::Live,
            at < 2,
            "tick {at}: {verdict:?}"
        );
        if at == 2 {
            let sealed = cell.fixture.waits(first.get());
            assert_eq!(sealed.len(), 1, "the successor's process waits");
        }
        if survey.failed().contains(&(shard(1), first)) {
            failed = Some(at);
            break;
        }
        assert_eq!((named, slot), (Some(silent), Some(first)), "tick {at}");
    }
    assert_eq!(
        failed,
        Some(stuck + 1),
        "the ninety-first survey behind the one that first read the successor enrolled"
    );
}

#[test]
fn a_slot_marked_unready_asks_for_no_unit_behind_a_record_step_that_the_budget_stops() {
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    let mut config = config_of(2);
    config.enroll_inflight_max = 1;
    config.writes_per_tick = 1;
    let mut cell = Cell::with(6, 2, false, config.validate().unwrap());
    let records =
        |step: &Step| matches!(step, Step::RecordAttach { shard: of, .. } if *of == shard(1));
    let reserves = |step: &Step| matches!(step, Step::Reserve { shard: of, .. } if *of == shard(2));
    let unready = Verdict::Wait(Reason::OwnerNotReady);
    let mut marked = false;
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        let mut ran = outcomes.iter();
        marked = ran.any(|outcome| records(&outcome.step) && outcome.verdict == unready);
        if marked {
            break;
        }
    }
    assert!(marked, "shard 1's record step reads its owner unfenced");
    let mut survey = cell.survey();
    assert_eq!(survey.plan().shards[0].unit, Unit::Absent);
    let steps = &mut survey.edit().plan.steps;
    assert!(
        steps.iter().any(records) && steps.iter().any(reserves),
        "{steps:?}"
    );
    steps.sort_by_key(|step| !reserves(step));
    let outcomes = cell.actuate(&survey);
    let verdict_of = |of: &dyn Fn(&Step) -> bool| {
        let ran = outcomes.iter().find(|outcome| of(&outcome.step));
        ran.map(|outcome| outcome.verdict)
    };
    assert_eq!(verdict_of(&reserves), Some(Verdict::Advance));
    assert_eq!(
        verdict_of(&records),
        Some(Verdict::Wait(Reason::Budget)),
        "shard 2's reservation takes the tick's one write first"
    );
    cell.after_actuate();
    let behind = cell.survey();
    assert_eq!(
        behind.plan().shards[0].unit,
        Unit::Absent,
        "the record step read no owner, so the slot stays marked"
    );
}

const STALLED: (ShardState, Option<Blocker>) =
    (ShardState::Protected, Some(Blocker::StandbyStalled));
const DUE: usize = 16;

fn reads(survey: &Survey, host: Host, verdict: HostEvidence) -> bool {
    let view = survey.observation().zone.as_ref().unwrap();
    let seen = view.hosts.iter().find(|seen| seen.entry.host == host);
    seen.is_some_and(|seen| seen.verdict == verdict)
}

fn lost(survey: &Survey, host: Host) -> bool {
    reads(survey, host, HostEvidence::Lost)
}

fn until_lost(cell: &mut Cell, owner: Host) {
    let found = (0..40).any(|_| lost(&cell.tick().0, owner));
    assert!(found, "the owner reads lost");
}

fn rows(cell: &mut Cell, ticks: usize) -> Vec<(ShardState, Option<Blocker>)> {
    (0..ticks)
        .map(|_| state_of(cell.tick().0.plan(), 1))
        .collect()
}

fn succeeds(row: (ShardState, Option<Blocker>)) -> bool {
    let need = Need::Fresh;
    matches!(row.0, ShardState::Enrolling { need: named, .. } if named == need)
        && row.1 == Some(Blocker::StandbyStalled)
}

fn succeeded() -> (Cell, Host, Host, Host) {
    let (mut cell, owner, first) = orphaned();
    assert_eq!(rows(&mut cell, DUE - 1), [PROTECTED; DUE - 1]);
    let (survey, named, slot) = tick(&mut cell);
    let successor = slot.unwrap();
    assert!(succeeds(state_of(survey.plan(), 1)));
    assert_eq!(
        (kinds(&survey), named),
        (vec![("reserve", successor)], Some(first))
    );
    assert!(![owner, first].contains(&successor));
    (cell, owner, first, successor)
}

fn designated_behind(cell: &mut Cell, successor: Host) {
    cell.run_until(8, |cell| cell.shard(1).standby == Some(successor));
}

fn orphaned() -> (Cell, Host, Host) {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    until_lost(&mut cell, owner);
    (cell, owner, standby)
}

#[test]
fn a_lost_owner_s_live_standby_that_states_no_nomination_reads_stalled_past_the_bound() {
    let (mut cell, owner, first, successor) = succeeded();
    designated_behind(&mut cell, successor);
    let live: Vec<Host> = cell.volume(1).live_hosts().collect();
    assert_eq!(live, [owner, first, successor]);
    assert!(cell.volume(1).enrolled(first).is_some());
    assert_eq!(cell.shard(1).owner, owner);
    cell.clean();
}

fn list(cell: &mut Cell, host: Host, state: InstanceState) {
    let mut found = cell.fixture.world.instances.iter_mut();
    let listed = found.find(|listed| listed.instance == super::directory::instance(host.get()));
    listed.unwrap().state = state;
}

fn direct(cell: &mut Cell, version: u64, retired: &[Host]) {
    let mut listing = super::directory::listing(cell.fixture.hosts, cell.fixture.shards);
    listing.version = version;
    for host in retired {
        listing.hosts[host.get() as usize - 1].state = DirectoryState::Retired;
    }
    cell.fixture.listing = Some(listing);
}

fn surveyed(cell: &mut Cell) -> Survey {
    let survey = cell.survey();
    cell.now_us += 10 * super::observe::S;
    survey
}

#[test]
fn a_nomination_a_returned_owner_a_changed_record_and_a_new_loop_each_start_the_wait_anew() {
    type Act = fn(&mut Cell, Host, Host);
    let acts: [(&str, usize, Act); 8] = [
        ("nomination", DUE - 1, |cell, _, standby| {
            cell.ends = false;
            nominated_tick(cell, standby, FRESH_US);
            cell.tick();
        }),
        ("returned owner", DUE - 1, |cell, owner, _| {
            list(cell, owner, InstanceState::Running);
            cell.silent.retain(|silent| *silent != owner.get());
            rows(cell, 3);
            cell.lose(owner.get());
            until_lost(cell, owner);
        }),
        ("changed record", DUE - 1, |cell, _, _| {
            plant_shard(cell, 1, |record| record.attempts += 1);
            cell.tick();
        }),
        ("new loop", DUE - 1, |cell, owner, _| {
            cell.restart();
            until_lost(cell, owner);
        }),
        ("rebooted standby", DUE - 1, |cell, _, standby| {
            cell.fixture.reboot(standby.get());
            cell.tick();
        }),
        ("lost standby", DUE - 1, |cell, _, standby| {
            cell.lose(standby.get());
            let gone = (0..40).any(|_| lost(&surveyed(cell), standby));
            assert!(gone, "the standby reads lost");
            list(cell, standby, InstanceState::Running);
            cell.silent.retain(|silent| *silent != standby.get());
            let back = (0..4).any(|_| reads(&cell.tick().0, standby, HostEvidence::Live));
            assert!(back, "the standby reads live");
        }),
        ("suspecting standby", DUE - 13, |cell, _, standby| {
            cell.fixture.suspects.insert(standby.get(), 1);
            let suspecting = (ShardState::Protected, Some(Blocker::SelfSuspect));
            assert_eq!(rows(cell, 1), [suspecting]);
            cell.fixture.suspects.clear();
            cell.tick();
        }),
        ("quorum unreachable", DUE - 1, |cell, owner, standby| {
            let hosts = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
            let others: Vec<Host> = hosts
                .filter(|host| ![owner, standby].contains(host))
                .collect();
            for &other in &others {
                cell.drain(other);
                cell.lose(other.get());
            }
            let unreachable = (ShardState::Protected, Some(Blocker::QuorumUnreachable));
            let cut = (0..40).any(|_| state_of(cell.tick().0.plan(), 1) == unreachable);
            assert!(cut, "the standby's probers read lost");
            for &other in &others {
                list(cell, other, InstanceState::Running);
                cell.silent.retain(|silent| *silent != other.get());
            }
            let back = (0..4).any(|_| state_of(cell.tick().0.plan(), 1) != unreachable);
            assert!(back, "the standby's probers answer again");
        }),
    ];
    for (name, quiet, act) in acts {
        let (mut cell, owner, standby) = orphaned();
        assert_eq!(rows(&mut cell, 10), [PROTECTED; 10], "{name}");
        act(&mut cell, owner, standby);
        assert_eq!(rows(&mut cell, quiet), vec![PROTECTED; quiet], "{name}");
        let (survey, named, _) = tick(&mut cell);
        let row = state_of(survey.plan(), 1);
        let stops = name == "quorum unreachable";
        assert_eq!((row == STALLED, succeeds(row)), (stops, !stops), "{name}");
        assert_eq!((kinds(&survey).is_empty(), named), (stops, Some(standby)));
    }
}

#[test]
fn a_survey_that_leaves_the_shard_s_records_unread_ends_the_wait_by_its_hosts() {
    use crate::failover::zone_loop::observe::HostView;
    use crate::storage::store::sim::Arm;
    type Turn = fn(&mut Cell, Host, bool);
    type Reads = fn(&HostView) -> bool;
    let runs: Turn = |cell, host, up| match up {
        true => {
            list(cell, host, InstanceState::Running);
            cell.silent.retain(|silent| *silent != host.get());
        }
        false => cell.lose(host.get()),
    };
    let suspects: Turn = |cell, host, on| {
        cell.fixture.suspects.remove(&host.get());
        if on {
            let left_us = super::observe::S;
            cell.fixture.suspects.insert(host.get(), left_us);
        }
    };
    let suspecting: Reads = |view| {
        let report = view.report.as_ref();
        let left = report.and_then(|report| report.host.detector.self_suspect_us);
        left.is_some_and(|left| left > 0)
    };
    let live: Reads = |view| view.verdict == HostEvidence::Live;
    let lost: Reads = |view| view.verdict == HostEvidence::Lost;
    let seen = |survey: &Survey, host: Host, reads: Reads| {
        let view = survey.observation().zone.as_ref().unwrap();
        (view.hosts.iter()).any(|seen| seen.entry.host == host && reads(seen))
    };
    let unread = |cell: &mut Cell| {
        cell.store().schedule(Arm::Pass);
        cell.store().schedule(Arm::Unavailable);
        let (survey, _) = cell.tick();
        let state = state_of(survey.plan(), 1).0;
        assert!(matches!(state, ShardState::Unobserved(_)), "{state:?}");
        survey
    };
    let cases: [(&str, bool, Turn, bool, Reads); 3] = [
        ("returned owner", true, runs, true, live),
        ("lost standby", false, runs, false, lost),
        ("suspecting standby", false, suspects, true, suspecting),
    ];
    for (name, of_owner, turn, first, ends) in cases {
        let (mut cell, owner, standby) = orphaned();
        assert_eq!(rows(&mut cell, 10), [PROTECTED; 10], "{name}");
        let host = if of_owner { owner } else { standby };
        turn(&mut cell, host, first);
        let ended = (0..40).any(|_| seen(&unread(&mut cell), host, ends));
        assert!(ended, "{name}: read beside the unread records");
        turn(&mut cell, host, !first);
        let left = (0..40).any(|_| !seen(&unread(&mut cell), host, ends));
        assert!(left, "{name}: no longer read");
        let stands = |survey: &Survey| seen(survey, owner, lost) && seen(survey, standby, live);
        assert!((0..40).any(|_| stands(&cell.tick().0)), "{name}");
        assert_eq!(rows(&mut cell, DUE - 1), [PROTECTED; DUE - 1], "{name}");
        assert!(succeeds(state_of(cell.tick().0.plan(), 1)), "{name}");
    }
}

#[test]
fn an_ended_attach_of_the_owner_ends_the_wait() {
    let (mut cell, owner, standby) = orphaned();
    assert_eq!(rows(&mut cell, 10), [PROTECTED; 10]);
    nominated_tick(&mut cell, standby, FRESH_US);
    assert!(cell.volume(1).ended(owner));
    let read = rows(&mut cell, 2 * DUE);
    assert!(!read.contains(&STALLED), "{read:?}");
}

#[test]
fn a_retired_owner_whose_host_still_reports_starts_no_wait() {
    let (mut cell, owner) = fenced_cell();
    direct(&mut cell, 2, &[owner]);
    let (survey, _) = cell.tick();
    let view = survey.observation().zone.as_ref().unwrap();
    let seen = view.hosts.iter().find(|seen| seen.entry.host == owner);
    assert_eq!(
        seen.map(|seen| (seen.verdict, seen.down)),
        Some((HostEvidence::Lost, false))
    );
    assert_eq!(rows(&mut cell, 2 * DUE), [PROTECTED; 2 * DUE]);
}

#[test]
fn a_standby_slow_by_one_retry_states_its_nomination_inside_the_bound() {
    const RETRY_TICKS: usize = 6;
    let (mut cell, owner, standby) = orphaned();
    assert_eq!(
        rows(&mut cell, RETRY_TICKS - 1),
        [PROTECTED; RETRY_TICKS - 1]
    );
    let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(
        kinds(&survey).contains(&("end", owner)),
        "{:?}",
        kinds(&survey)
    );
}

#[test]
fn a_failed_report_read_counts_no_time_and_names_no_stalled_standby() {
    type Plant = fn(&mut Cell, Host);
    let plants: [(&str, Plant); 2] = [
        ("a source that gives no answer", |cell, standby| {
            cell.fixture.world.faults.reports.insert(standby);
        }),
        ("a report whose seal does not verify", |cell, standby| {
            cell.silent.push(standby.get());
            let bytes = cell.fixture.world.reports.get_mut(&standby);
            let bytes = bytes.expect("the standby's publication");
            *bytes.last_mut().expect("a sealed report") ^= 1;
        }),
    ];
    for (name, plant) in plants {
        let (mut cell, owner, standby) = orphaned();
        let restore = |cell: &mut Cell| {
            cell.fixture.world.faults.reports.clear();
            cell.silent.retain(|silent| *silent != standby.get());
        };
        assert_eq!(rows(&mut cell, 4), [PROTECTED; 4], "{name}");
        plant(&mut cell, standby);
        assert_eq!(rows(&mut cell, 2), [PROTECTED; 2], "{name}");
        restore(&mut cell);
        assert_eq!(rows(&mut cell, DUE - 4), [PROTECTED; DUE - 4], "{name}");
        assert_eq!(rows(&mut cell, 2), [STALLED; 2], "{name}");
        plant(&mut cell, standby);
        assert_eq!(rows(&mut cell, 1), [PROTECTED], "{name}");
        cell.fixture
            .world
            .faults
            .reports
            .extend((1..=6).map(crate::failover::sim::host));
        assert_eq!(rows(&mut cell, 1), [PROTECTED], "{name}");
        restore(&mut cell);
        until_lost(&mut cell, owner);
        assert_eq!(rows(&mut cell, 1), [STALLED], "{name}");
    }
}

#[test]
fn a_successor_states_its_first_nomination_inside_its_own_bound_and_no_third_host_is_named() {
    const RETRY_TICKS: usize = 6;
    let (mut cell, owner, _, successor) = succeeded();
    designated_behind(&mut cell, successor);
    for at in 1..RETRY_TICKS {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        let held = (kinds(&survey), named, slot);
        assert_eq!(held, (vec![], Some(successor), Some(successor)), "{at}");
    }
    let (survey, _) = nominated_tick(&mut cell, successor, FRESH_US);
    assert_eq!(kinds(&survey)[0], ("end", owner), "{:?}", kinds(&survey));
}

#[test]
fn a_stalled_successor_gets_no_second_host_and_no_attach_is_taken_back_also_behind_a_new_loop() {
    let (mut cell, owner, first, successor) = succeeded();
    designated_behind(&mut cell, successor);
    for restarted in [false, true] {
        if restarted {
            cell.restart();
            until_lost(&mut cell, owner);
        }
        assert_eq!(rows(&mut cell, DUE - 2), [PROTECTED; DUE - 2]);
        for at in 0..DUE {
            let (survey, named, slot) = tick(&mut cell);
            let row = state_of(survey.plan(), 1);
            assert!([PROTECTED, STALLED].contains(&row), "{restarted} {at}");
            let held = (kinds(&survey), named, slot);
            let kept = (vec![], Some(successor), Some(successor));
            assert_eq!(held, kept, "{restarted}: tick {at}");
        }
        assert_eq!(rows(&mut cell, 1), [STALLED], "{restarted}");
    }
    let live: Vec<Host> = cell.volume(1).live_hosts().collect();
    assert_eq!(live, [owner, first, successor]);
}

#[test]
fn a_standby_that_nominates_on_the_tick_of_the_bound_takes_its_fence_and_no_host_is_reserved() {
    let (mut cell, owner, standby) = orphaned();
    assert_eq!(rows(&mut cell, DUE - 1), [PROTECTED; DUE - 1]);
    let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(kinds(&survey), [("end", owner)]);
    assert_eq!(slot_host(&cell, 1), Some(standby));
}

#[test]
fn a_standby_that_nominates_behind_the_reservation_keeps_its_name_and_its_fence() {
    for ahead in [0, 2] {
        let (mut cell, owner, first, successor) = succeeded();
        for _ in 0..ahead {
            tick(&mut cell);
        }
        let enrolled = cell.volume(1).enrolled(successor).is_some();
        assert_eq!(enrolled, ahead == 2);
        let mut seen = Vec::new();
        for _ in 0..6 {
            let (survey, _) = nominated_tick(&mut cell, first, FRESH_US);
            seen.extend(kinds(&survey));
        }
        assert_eq!(seen[0], ("end", owner), "{ahead}: {seen:?}");
        let enrolls = ["record", "attach", "designate"];
        let stepped = |step: &(&str, Host)| step.1 == successor && enrolls.contains(&step.0);
        assert!(!seen.iter().any(stepped), "{ahead}: {seen:?}");
        assert!(
            !enrolled || seen.contains(&("end", successor)),
            "{ahead}: the fence ends the enrolled attach of the reserved host with the owner's: {seen:?}"
        );
        assert_eq!(cell.shard(1).standby, Some(first), "{ahead}");
    }
}

#[test]
fn a_replaced_standby_s_nomination_ends_no_attach_and_the_successor_s_ends_the_owner_s() {
    let (mut cell, owner, first, successor) = succeeded();
    designated_behind(&mut cell, successor);
    for at in 0..4 {
        let (survey, _) = nominated_tick(&mut cell, first, FRESH_US);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(kinds(&survey), [], "tick {at}");
    }
    let record = cell.shard(1);
    assert_eq!((record.owner, record.standby), (owner, Some(successor)));
    let (survey, _) = nominated_tick(&mut cell, successor, FRESH_US);
    assert_eq!(kinds(&survey)[0], ("end", owner), "{:?}", kinds(&survey));
}

#[test]
fn an_outage_of_the_reports_or_an_unread_record_starts_the_bound_anew_and_moves_no_standby() {
    for whole in ["reports", "one report", "the record"] {
        let (mut cell, owner, standby) = orphaned();
        assert_eq!(rows(&mut cell, 10), [PROTECTED; 10], "{whole}");
        let failing = if whole == "reports" { 1..=6 } else { 6..=6 };
        let hosts = failing.map(crate::failover::sim::host);
        match whole {
            "the record" => drop(unread_round(&mut cell)),
            _ => {
                cell.fixture.world.faults.reports.extend(hosts);
                assert_eq!(rows(&mut cell, 1), [PROTECTED], "{whole}");
                cell.fixture.world.faults.reports.clear();
            }
        }
        match whole {
            "reports" => until_lost(&mut cell, owner),
            _ => drop(cell.tick()),
        }
        let quiet = rows(&mut cell, DUE - 1);
        let held = |row: &(ShardState, Option<Blocker>)| [PROTECTED, STALLED].contains(row);
        assert!(quiet.iter().all(held), "{whole}: {quiet:?}");
        assert_eq!(quiet[DUE - 2], STALLED, "{whole}");
        let (survey, named, _) = tick(&mut cell);
        assert!(succeeds(state_of(survey.plan(), 1)), "{whole}");
        assert_eq!(named, Some(standby), "{whole}");
    }
}

#[test]
fn a_standby_that_reports_its_own_suspicion_through_the_bound_is_succeeded() {
    let (mut cell, _, standby) = orphaned();
    cell.fixture.suspects.insert(standby.get(), 1);
    let suspecting = (ShardState::Protected, Some(Blocker::SelfSuspect));
    assert_eq!(rows(&mut cell, DUE - 1), [suspecting; DUE - 1]);
    let (survey, named, slot) = tick(&mut cell);
    let (state, blocker) = state_of(survey.plan(), 1);
    let fresh = matches!(state, ShardState::Enrolling { need, .. } if need == Need::Fresh);
    assert!(fresh && blocker == Some(Blocker::SelfSuspect), "{state:?}");
    assert_eq!(kinds(&survey), [("reserve", slot.unwrap())]);
    assert_eq!(named, Some(standby));
}

#[test]
fn a_shard_whose_standby_was_replaced_ahead_of_the_loss_gets_no_successor_on_its_full_volume() {
    let mut cell = designated(9);
    let record = cell.shard(1);
    let first = record.standby.unwrap();
    cell.fixture.stopped.insert((first.get(), 1));
    let replaced = |cell: &Cell| cell.shard(1).standby.is_some_and(|named| named != first);
    cell.run_until(40, replaced);
    let second = cell.shard(1).standby.unwrap();
    cell.lose(record.owner.get());
    until_lost(&mut cell, record.owner);
    assert_eq!(rows(&mut cell, DUE - 1), [PROTECTED; DUE - 1]);
    for at in 0..4 {
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), STALLED, "tick {at}");
        assert_eq!((kinds(&survey), named), (vec![], Some(second)), "{at}");
    }
    let live: Vec<Host> = cell.volume(1).live_hosts().collect();
    assert_eq!(live, [record.owner, first, second]);
}

#[test]
fn a_row_that_reads_quorum_unreachable_on_the_tick_of_the_bound_keeps_that_blocker() {
    let (mut cell, owner, standby) = orphaned();
    assert_eq!(rows(&mut cell, DUE - 1), [PROTECTED; DUE - 1]);
    let hosts = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
    let others: Vec<Host> = hosts
        .filter(|host| ![owner, standby].contains(host))
        .collect();
    direct(&mut cell, 2, &others);
    for &other in &others {
        list(&mut cell, other, InstanceState::Terminated);
    }
    let (survey, named, _) = tick(&mut cell);
    let unreachable = (ShardState::Protected, Some(Blocker::QuorumUnreachable));
    assert_eq!(state_of(survey.plan(), 1), unreachable);
    assert_eq!((kinds(&survey), named), (vec![], Some(standby)));
}

#[test]
fn a_record_with_no_room_for_the_fence_s_marks_keeps_attach_closed_past_the_bound() {
    let (mut cell, _, standby) = orphaned();
    super::takeover_fence::fill(&cell, super::takeover_fence::bystander(&cell));
    let capped = (ShardState::Protected, Some(Blocker::AttachClosed));
    for at in 0..DUE + 2 {
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), capped, "tick {at}");
        assert_eq!((kinds(&survey), named), (vec![], Some(standby)), "{at}");
    }
}

#[test]
fn a_designation_that_reads_the_owner_s_attach_ended_behind_its_survey_waits_and_names_nobody() {
    use crate::failover::records::EventKind;
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    let (mut cell, owner, first, successor) = succeeded();
    let designates = |survey: &Survey| kinds(survey).contains(&("designate", successor));
    let mut survey = cell.survey();
    for _ in 0..8 {
        if designates(&survey) {
            break;
        }
        cell.actuate(&survey);
        cell.after_actuate();
        survey = cell.survey();
    }
    assert!(designates(&survey), "{:?}", kinds(&survey));
    super::actuate::plant_volume(&cell, 1, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == owner);
        entry.unwrap().kind = EventKind::Ended;
    });
    let outcomes = cell.actuate(&survey);
    let verdicts: Vec<Verdict> = (outcomes.iter())
        .filter(|of| matches!(of.step, Step::Designate { host, .. } if host == successor))
        .map(|of| of.verdict)
        .collect();
    assert_eq!(verdicts, [Verdict::Wait(Reason::Moved)], "{outcomes:?}");
    assert_eq!(cell.shard(1).standby, Some(first));
}

mod kept_attach;
mod lost_owner;
mod quiet_host;
mod run_ends;
mod share;
