//! Each wait of the takeover fence, for the owner and for another displaced host, reads `Alarm(Fence)` by that host
//! from the fence's bound on, and the fence completes once the cause is gone.

use crate::failover::records::{ERA, EventKind, Host, MAX_EVENTS};
use crate::failover::report::VolumeEntry;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::net::takeover_history_tests::fleet::degraded::{Deadlines, sent};
use crate::net::takeover_history_tests::fleet::reconcile::Stepped;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_volume, shard, take_over};
use super::directory::instance;
use super::observe::volume;
use super::takeover_fence::{
    FRESH_US, TICKS, alarmed, attachments, detach_calls, fenced_cell, first_at, free_host,
    nominated_tick, nomination, owner_step, run,
};
use super::takeover_set::{attach, marked_owner};
use super::world::{AttachFault, DetachFault};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    ListingUnread,
    ListingLate,
    InstancesUnread,
    StandbyUnlisted,
    NoRoom,
    NothingToBind,
    GoneRelisted,
    SharedInstance,
    Stray,
    BudgetSpent,
    WriteUnanswered,
    Unreadable,
    AnotherHostTakesNoMark,
    DetachLingers,
    PointListingOmits,
    PointListingUnreadable,
}

const LIVE: [Wait; 13] = [
    Wait::ListingUnread,
    Wait::ListingLate,
    Wait::InstancesUnread,
    Wait::StandbyUnlisted,
    Wait::NoRoom,
    Wait::NothingToBind,
    Wait::GoneRelisted,
    Wait::SharedInstance,
    Wait::Stray,
    Wait::BudgetSpent,
    Wait::WriteUnanswered,
    Wait::Unreadable,
    Wait::AnotherHostTakesNoMark,
];

const ENDED: [Wait; 11] = [
    Wait::ListingUnread,
    Wait::ListingLate,
    Wait::StandbyUnlisted,
    Wait::SharedInstance,
    Wait::Stray,
    Wait::BudgetSpent,
    Wait::WriteUnanswered,
    Wait::Unreadable,
    Wait::DetachLingers,
    Wait::PointListingOmits,
    Wait::PointListingUnreadable,
];

fn planted(n: u64) -> Host {
    crate::failover::sim::host(n)
}

struct Case {
    cell: Cell,
    host: Host,
    standby: Host,
    bounds: crate::failover::zone_loop::config::ZoneBounds,
}

impl Case {
    fn new(second: bool, ended: bool) -> Self {
        let (mut cell, host, standby) = match second {
            true => {
                let (mut cell, _, standby) = marked_owner();
                let third = free_host(&cell, &[]);
                attach(&mut cell, third);
                (cell, third, standby)
            }
            false => {
                let (cell, owner) = fenced_cell();
                let standby = cell.shard(1).standby.unwrap();
                (cell, owner, standby)
            }
        };
        cell.drops = false;
        if ended {
            nominated_tick(&mut cell, standby, FRESH_US);
            assert!(cell.volume(1).ended(host) && detach_calls(&cell, host) == 0);
        }
        let bounds = cell.bounds.clone();
        Self {
            cell,
            host,
            standby,
            bounds,
        }
    }

    fn bind(&mut self, to: Option<Host>) {
        let host = self.host;
        plant_volume(&self.cell, 1, |held| {
            let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
            entry.unwrap().instance = to.map(|to| instance(to.get()));
        });
    }

    fn hold(&mut self, wait: Wait, held: bool) {
        let (host, standby) = (self.host, self.standby);
        let row = |host: Host| instance(host.get()).as_str().to_owned();
        let list = |cell: &mut Cell, id: String, shown: bool| {
            attachments(cell).retain(|listed| *listed != id);
            if shown {
                attachments(cell).push(id);
            }
        };
        let world = &mut self.cell.fixture.world;
        match wait {
            Wait::ListingUnread => world.faults.volumes = held,
            Wait::ListingLate => world.faults.late.1 = held,
            Wait::InstancesUnread => world.faults.instances = held,
            Wait::StandbyUnlisted => {
                list(&mut self.cell, row(standby), !held);
                let requests = &mut self.cell.fixture.world.faults.attach;
                requests.clear();
                if held {
                    requests.extend(vec![AttachFault::Unlanded; 4 * TICKS]);
                }
            }
            Wait::NoRoom => plant_volume(&self.cell, 1, |record| {
                record.events.retain(|entry| entry.host != planted(77));
                while held && record.events.len() < MAX_EVENTS {
                    record.push(EventKind::Detach, planted(77), ERA).unwrap();
                }
            }),
            Wait::NothingToBind => {
                self.bind((!held).then_some(host));
                plant_volume(&self.cell, 1, |record| {
                    record.events.retain(|entry| entry.host != planted(78));
                    if held {
                        record.push(EventKind::Ended, planted(78), ERA).unwrap();
                        let entry = record.events.last_mut().unwrap();
                        entry.instance = Some(instance(host.get()));
                    }
                });
            }
            Wait::GoneRelisted => {
                self.bind((!held).then_some(host));
                plant_volume(&self.cell, 1, |record| {
                    record.events.retain(|entry| entry.host != planted(80));
                    if held {
                        record.push(EventKind::Gone, planted(80), ERA).unwrap();
                        let entry = record.events.last_mut().unwrap();
                        entry.instance = Some(instance(host.get()));
                    }
                });
            }
            Wait::SharedInstance => self.bind(Some(if held { standby } else { host })),
            Wait::Stray => list(&mut self.cell, row(planted(9)), held),
            Wait::Unreadable => list(&mut self.cell, "unreadable".to_owned(), held),
            Wait::BudgetSpent => {
                let bounds = match held {
                    true => self.bounds.clone().spent(),
                    false => self.bounds.clone(),
                };
                (self.cell.bounds, self.cell.zone.bounds) = (bounds.clone(), bounds);
            }
            Wait::WriteUnanswered => {
                let mut faults = self.cell.faults.borrow_mut();
                faults.unwritten.clear();
                if held {
                    faults.unwritten.push(Key::Volume(volume(1)));
                }
            }
            Wait::AnotherHostTakesNoMark => plant_volume(&self.cell, 1, |record| {
                record.events.retain(|entry| entry.host != planted(79));
                record.forced = false;
                if held {
                    record.push(EventKind::Force, planted(79), ERA).unwrap();
                }
            }),
            Wait::DetachLingers => {
                world.faults.detach.clear();
                if held {
                    (world.faults.detach).extend(vec![DetachFault::Lingers; 4 * TICKS]);
                }
            }
            Wait::PointListingOmits | Wait::PointListingUnreadable => {
                let answers = world.faults.answers.entry(volume(1)).or_default();
                answers.clear();
                if held {
                    let rows = match wait {
                        Wait::PointListingOmits => vec![row(standby)],
                        _ => vec![row(standby), row(host), "unreadable".to_owned()],
                    };
                    answers.extend(vec![Ok(rows); 4 * TICKS]);
                }
            }
        }
    }
}

#[test]
fn every_wait_of_the_fence_alarms_fence_by_its_host_at_the_bound_and_ends_with_its_cause() {
    let live = LIVE.map(|wait| (false, wait));
    let ended = ENDED.map(|wait| (true, wait));
    for second in [false, true] {
        for (ended, wait) in live.into_iter().chain(ended) {
            let row = format!("{wait:?}, ended {ended}, second host {second}");
            let mut case = Case::new(second, ended);
            let (host, standby) = (case.host, case.standby);
            let (fence_us, tick_us) = (case.bounds.fence_us(), case.bounds.config().tick_us);
            case.hold(wait, true);
            let from = case.cell.now_us;
            let past = from + fence_us + 4 * tick_us;
            let seen = run(&mut case.cell, Some(standby), TICKS, |cell| {
                cell.now_us > past
            });
            assert!(!case.cell.volume(1).fenced(host), "{row}: fenced");
            let alarm = first_at(&seen, alarmed(host, Reason::Fence));
            let alarm = alarm.unwrap_or_else(|| panic!("{row}: no alarm: {:?}", seen.last()));
            assert!(
                alarm + tick_us >= from + fence_us && alarm <= from + fence_us + 2 * tick_us,
                "{row}: the alarm at {alarm}, the wait from {from}"
            );
            let rows = |outcomes: &Vec<Outcome>| {
                let fence = outcomes
                    .iter()
                    .filter(|of| alarmed(host, Reason::Fence)(of));
                fence.count()
            };
            assert!(
                seen.iter()
                    .all(|(at, outcomes)| rows(outcomes) == usize::from(*at >= alarm)),
                "{row}: one Fence row a survey from the alarm on"
            );
            let sends = [
                Wait::DetachLingers,
                Wait::WriteUnanswered,
                Wait::ListingLate,
                Wait::StandbyUnlisted,
            ];
            let sends = sends.contains(&wait);
            assert_eq!(
                detach_calls(&case.cell, host) > 0,
                ended && sends,
                "{row}: the detaches"
            );
            if ended && wait == Wait::StandbyUnlisted {
                let release = Step::ReleaseAttach {
                    shard: shard(1),
                    host,
                };
                let unlisted = Verdict::Wait(Reason::Unlisted);
                let waits = |of: &Outcome| of.step == release && of.verdict == unlisted;
                assert!(
                    first_at(&seen, waits).is_some(),
                    "{row}: the release waits on the survey's listing, ahead of the mark's write"
                );
            }
            case.hold(wait, false);
            let fenced = |cell: &Cell| cell.volume(1).fenced(host);
            let seen = run(&mut case.cell, Some(standby), TICKS, fenced);
            assert!(
                fenced(&case.cell),
                "{row}: no mark behind it: {:?}",
                seen.last()
            );
            case.cell.clean();
        }
    }
}

#[test]
fn the_gone_mark_of_a_second_host_with_no_pair_waits_for_a_listing_that_shows_the_standby() {
    let mut case = Case::new(true, true);
    let (host, standby) = (case.host, case.standby);
    plant_volume(&case.cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != host)
    });
    let (fence_us, tick_us) = (case.bounds.fence_us(), case.bounds.config().tick_us);
    case.hold(Wait::StandbyUnlisted, true);
    let past = case.cell.now_us + fence_us + 4 * tick_us;
    let seen = run(&mut case.cell, Some(standby), TICKS, |cell| {
        cell.now_us > past
    });
    let gone = |cell: &Cell| cell.volume(1).fenced(host);
    assert!(
        !gone(&case.cell),
        "the entry reads gone under a listing that omits the standby: {:?}",
        seen.last()
    );
    let release = Step::ReleaseAttach {
        shard: shard(1),
        host,
    };
    let unlisted = Verdict::Wait(Reason::Unlisted);
    let waits = |of: &Outcome| of.step == release && of.verdict == unlisted;
    assert!(first_at(&seen, waits).is_some(), "{:?}", seen.first());
    let alarm = first_at(&seen, alarmed(host, Reason::Fence));
    assert!(alarm.is_some(), "no alarm at the bound: {:?}", seen.last());
    case.hold(Wait::StandbyUnlisted, false);
    let seen = run(&mut case.cell, Some(standby), TICKS, gone);
    assert!(
        gone(&case.cell),
        "no gone mark behind the standby's row: {:?}",
        seen.last()
    );
    case.cell.clean();
}

#[test]
fn a_lost_standby_s_missing_row_holds_back_no_gone_mark_and_the_one_candidate_takes_the_shard() {
    let mut case = Case::new(true, true);
    let (third, lost) = (case.host, case.standby);
    let cell = &mut case.cell;
    plant_volume(cell, 1, |held| held.pairs.retain(|pair| pair.host != third));
    let row = instance(lost.get()).as_str().to_owned();
    attachments(cell).retain(|listed| *listed != row);
    cell.lose(lost.get());
    let roles = [cell.shard(1).owner, lost, third];
    let hosts = (1..=6).filter_map(Host::new);
    for other in hosts.filter(|host| !roles.contains(host)) {
        cell.drain(other);
    }
    let held = cell.volume(1);
    let bound = held.live(lost).and_then(|seq| held.event(seq)?.instance);
    assert_eq!(bound, Some(instance(lost.get())), "the standby's entry");
    assert!(held.ended(third) && !held.records_pair_of(third));
    let named = |cell: &Cell| cell.shard(1).standby == Some(third);
    let seen = run(cell, None, TICKS, named);
    assert!(
        named(cell),
        "the one candidate is not named: {:?}",
        seen.last()
    );
    let kinds = cell.volume(1);
    let mut kinds = kinds.events.iter().filter(|entry| entry.host == third);
    assert!(kinds.any(|entry| entry.kind == EventKind::Gone), "no mark");
    let fenced = |cell: &Cell| cell.volume(1).fenced_beside(third).is_ok();
    let seen = run(cell, Some(third), TICKS, fenced);
    assert!(fenced(cell), "the lost standby unfenced: {:?}", seen.last());
    assert_eq!(take_over(cell, 1), third);
    cell.clean();
}

#[test]
fn the_fleet_s_judge_derives_each_overdue_line_that_the_loop_adds_for_each_displaced_host() {
    let live = LIVE.map(|wait| (false, wait));
    let ended = ENDED.map(|wait| (true, wait));
    for second in [false, true] {
        let mut lines = 0;
        for (ended, wait) in live.into_iter().chain(ended) {
            let row = format!("{wait:?}, ended {ended}, second host {second}");
            let mut case = Case::new(second, ended);
            case.hold(wait, true);
            case.cell.restart();
            let mut judge = Deadlines::default();
            let config = case.bounds.config();
            let periods = (
                config.tick_us,
                case.bounds.fence_us(),
                case.bounds.silent_us(),
            );
            let past = case.cell.now_us + periods.1 + 4 * periods.0;
            while case.cell.now_us <= past {
                let at = case.cell.now_us;
                let (survey, outcomes) = nominated_tick(&mut case.cell, case.standby, FRESH_US);
                let rows: Vec<Stepped> = (outcomes.iter())
                    .map(|of| Stepped {
                        round: 0,
                        actor: 0,
                        step: of.step,
                        verdict: of.verdict,
                        sent: sent(of),
                    })
                    .collect();
                let planned = survey.plan().steps.len() + survey.plan().unrun().count();
                let added: Vec<Step> = outcomes[planned..].iter().map(|of| of.step).collect();
                let due = judge.overdue(&survey, &rows[..planned], at, periods);
                assert_eq!(due, added, "{row}, at {at}");
                let own = outcomes[planned..]
                    .iter()
                    .filter(|of| owner_step(case.host)(of));
                lines += own.count();
            }
        }
        assert!(lines > 0, "second host {second}: no added line");
    }
}

fn alarm_within(seen: &[(u64, Vec<Outcome>)], host: Host, (from, case): (u64, &Case)) {
    let (fence_us, tick_us) = (case.bounds.fence_us(), case.bounds.config().tick_us);
    let alarm = first_at(seen, alarmed(host, Reason::Fence));
    let alarm = alarm.unwrap_or_else(|| panic!("no alarm of {host:?}: {:?}", seen.last()));
    assert!(
        alarm + tick_us >= from + fence_us && alarm <= from + fence_us + 3 * tick_us,
        "{host:?}: the alarm at {alarm}, the wait from {from}"
    );
}

fn past_the_bound(case: &mut Case, nominated: bool) -> (u64, Vec<(u64, Vec<Outcome>)>) {
    let from = case.cell.now_us;
    let past = from + case.bounds.fence_us() + 4 * case.bounds.config().tick_us;
    let standby = nominated.then_some(case.standby);
    let seen = run(&mut case.cell, standby, TICKS, |cell| cell.now_us > past);
    (from, seen)
}

#[test]
fn a_displaced_host_with_no_pair_whose_detach_lingers_alarms_fence_and_goes_gone_behind_it() {
    a_late_write_of_the_fence_ends_the_alarm_on_its_tick(false, EventKind::Gone);
}

#[test]
fn a_mark_that_lands_past_the_bound_alarms_no_fence_on_its_tick() {
    a_late_write_of_the_fence_ends_the_alarm_on_its_tick(true, EventKind::Detach);
}

fn a_late_write_of_the_fence_ends_the_alarm_on_its_tick(paired: bool, closes: EventKind) {
    let mut case = Case::new(true, false);
    let host = case.host;
    plant_volume(&case.cell, 1, |held| {
        held.pairs.retain(|pair| paired || pair.host != host);
        let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
        entry.unwrap().kind = EventKind::Ended;
    });
    case.hold(Wait::DetachLingers, true);
    let (from, seen) = past_the_bound(&mut case, true);
    alarm_within(&seen, host, (from, &case));
    case.hold(Wait::DetachLingers, false);
    let seen = run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.volume(1).fenced(host)
    });
    let (written, before) = seen.split_last().expect("a tick");
    let fence =
        |(_, outcomes): &(u64, Vec<Outcome>)| outcomes.iter().any(alarmed(host, Reason::Fence));
    let waits = |(_, outcomes): &(u64, Vec<Outcome>)| {
        let release =
            |of: &&Outcome| matches!(of.step, Step::ReleaseAttach { host: of, .. } if of == host);
        let mut releases = outcomes.iter().filter(release);
        releases.any(|of| of.verdict != Verdict::Alarm(Reason::Fence))
    };
    assert!(before.iter().all(fence), "the wait alarms until the write");
    assert!(!before.iter().any(waits), "a release waits past the bound");
    assert!(!fence(written), "the tick of the write alarms");
    let held = case.cell.volume(1);
    let latest = held.latest(host).map(|(_, entry)| entry.kind);
    assert_eq!(latest, Some(closes));
    case.cell.clean();
}

#[test]
fn an_ended_owner_with_no_host_left_to_name_standby_alarms_fence_at_the_bound() {
    let mut case = Case::new(false, true);
    case.cell.lose(case.standby.get());
    case.cell.unenrolled.push(case.standby.get());
    for n in 1..=6 {
        if ![case.host, case.standby].contains(&planted(n)) {
            case.cell.drain(planted(n));
        }
    }
    plant_volume(&case.cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != case.standby);
    });
    let (from, seen) = past_the_bound(&mut case, false);
    assert!(case.cell.volume(1).enrolled(case.standby).is_none());
    assert!(!case.cell.volume(1).fenced(case.host));
    alarm_within(&seen, case.host, (from, &case));
}

#[test]
fn a_loop_that_starts_in_a_listing_outage_alarms_fence_for_an_ended_owner_while_it_warms_up() {
    let mut case = Case::new(false, true);
    case.hold(Wait::ListingUnread, true);
    case.cell.restart();
    let from = case.cell.now_us;
    let past = from + case.bounds.fence_us() + 4 * case.bounds.config().tick_us;
    let mut seen = Vec::new();
    while case.cell.now_us <= past {
        let at = case.cell.now_us;
        let (survey, outcomes) = nominated_tick(&mut case.cell, case.standby, FRESH_US);
        assert!(
            survey.status().holds.warm_up,
            "the loop left its warm-up at {at}"
        );
        assert!(survey.plan().steps.is_empty(), "a step at {at}");
        seen.push((at, outcomes));
    }
    alarm_within(&seen, case.host, (from, &case));
    case.hold(Wait::ListingUnread, false);
    run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.volume(1).fenced(case.host)
    });
    assert!(case.cell.volume(1).fenced(case.host));
    case.cell.clean();
}

#[test]
fn an_unanswered_report_read_of_the_standby_restarts_no_clock_of_its_nomination() {
    let mut case = Case::new(false, false);
    case.hold(Wait::NoRoom, true);
    let from = case.cell.now_us;
    let half = from + case.bounds.fence_us() / 2;
    run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.now_us >= half
    });
    case.cell.fixture.world.faults.reports.insert(case.standby);
    let (survey, _) = nominated_tick(&mut case.cell, case.standby, FRESH_US);
    let end = |step: &Step| matches!(step, Step::End { .. });
    assert!(
        !survey.plan().capped.iter().any(end),
        "the nomination is unread"
    );
    case.cell.fixture.world.faults.reports.clear();
    let past = from + case.bounds.fence_us() + 4 * case.bounds.config().tick_us;
    let seen = run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.now_us > past
    });
    alarm_within(&seen, case.host, (from, &case));
}

#[test]
fn a_second_nominated_span_counts_an_ended_host_s_bound_from_its_own_start() {
    let mut case = Case::new(false, false);
    let owner = case.host;
    let third = free_host(&case.cell, &[]);
    attach(&mut case.cell, third);
    plant_volume(&case.cell, 1, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
        entry.unwrap().kind = EventKind::Ended;
    });
    case.hold(Wait::NoRoom, true);
    case.hold(Wait::DetachLingers, true);
    let half = case.cell.now_us + case.bounds.fence_us() / 2;
    let first = run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.now_us >= half
    });
    assert_eq!(first_at(&first, alarmed(third, Reason::Fence)), None);
    assert!(detach_calls(&case.cell, third) > 0);
    let (_, quiet) = past_the_bound(&mut case, false);
    assert_eq!(first_at(&quiet, alarmed(third, Reason::Fence)), None);
    assert!(case.cell.volume(1).live(owner).is_some());
    let (from, seen) = past_the_bound(&mut case, true);
    alarm_within(&seen, third, (from, &case));
}

#[test]
fn an_overdue_owner_holds_back_no_step_of_a_second_displaced_host() {
    let mut case = Case::new(false, false);
    let (owner, standby) = (case.host, case.standby);
    let third = free_host(&case.cell, &[]);
    attach(&mut case.cell, third);
    case.hold(Wait::DetachLingers, true);
    let (_, seen) = past_the_bound(&mut case, true);
    assert!(first_at(&seen, alarmed(owner, Reason::Fence)).is_some());
    assert!(case.cell.volume(1).ended(third) && !case.cell.volume(1).fenced(third));
    case.cell
        .fixture
        .world
        .detach(volume(1), instance(third.get()));
    let landed = case.cell.now_us;
    let settle = case.bounds.config().detach_settle_us;
    let tick_us = case.bounds.config().tick_us;
    let seen = run(&mut case.cell, Some(standby), TICKS, |cell| {
        cell.volume(1).fenced(third)
    });
    assert!(
        case.cell.volume(1).fenced(third),
        "no mark of the second host"
    );
    let listed = case.cell.listed(1);
    assert!(listed.contains(&instance(owner.get()).as_str().to_owned()));
    let alarms =
        |(_, outcomes): &(u64, Vec<Outcome>)| outcomes.iter().any(alarmed(owner, Reason::Fence));
    assert!(seen.iter().all(alarms), "the owner alarms on every survey");
    assert!(
        case.cell.now_us <= landed + 2 * settle + 4 * tick_us,
        "the mark at {}, the instance gone from {landed}",
        case.cell.now_us
    );
}

#[test]
fn an_overdue_detach_of_the_owner_holds_back_no_reservation_of_a_new_standby() {
    let mut case = Case::new(false, true);
    let owner = case.host;
    case.hold(Wait::DetachLingers, true);
    let (_, seen) = past_the_bound(&mut case, true);
    assert!(first_at(&seen, alarmed(owner, Reason::Fence)).is_some());
    case.cell.lose(case.standby.get());
    let reserves = |of: &&Outcome| matches!(of.step, Step::Reserve { .. });
    let reserved = (0..TICKS).find_map(|_| {
        let (_, outcomes) = case.cell.tick();
        let step = outcomes.iter().find(reserves)?;
        let detach = outcomes.iter().find(|of| alarmed(owner, Reason::Fence)(of));
        Some((step.verdict, detach.is_some()))
    });
    assert_eq!(reserved, Some((Verdict::Advance, true)));
}

#[test]
fn an_owner_whose_live_attach_no_pair_pins_is_not_ended_and_alarms_fence_at_the_bound() {
    use crate::failover::records::attachment_key;
    let mut case = Case::new(false, false);
    let owner = case.host;
    plant_volume(&case.cell, 1, |held| {
        let earlier = held.live(owner).unwrap();
        let bound = held.event(earlier).unwrap().instance;
        let entry = held.events.iter_mut().find(|entry| entry.seq == earlier);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(planted(80).get())));
        held.push(EventKind::Attach, owner, ERA).unwrap();
        held.events.last_mut().unwrap().instance = bound;
    });
    let held = case.cell.volume(1);
    assert!(held.records_pair_of(owner) && held.enrolled(owner).is_none());
    let (from, seen) = past_the_bound(&mut case, true);
    alarm_within(&seen, owner, (from, &case));
    assert_eq!(case.cell.volume(1), held, "a write");
    plant_volume(&case.cell, 1, |held| {
        let seq = held.live(owner).unwrap();
        let pair = held
            .pairs
            .iter_mut()
            .find(|pair| pair.host == owner)
            .unwrap();
        (pair.attach, pair.pair.key) = (seq, attachment_key(seq).unwrap());
        held.events
            .retain(|entry| entry.host != owner || entry.seq == seq);
    });
    run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.volume(1).fenced(owner)
    });
    assert!(
        case.cell.volume(1).fenced(owner),
        "no mark once the pair pins it"
    );
}

#[test]
fn a_marked_host_that_lists_again_alarms_fence_also_where_its_detach_finds_no_budget() {
    let mut case = Case::new(false, false);
    let owner = case.host;
    run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.volume(1).fenced(owner)
    });
    assert!(case.cell.volume(1).fenced(owner));
    attachments(&mut case.cell).push(instance(owner.get()).as_str().to_owned());
    case.hold(Wait::BudgetSpent, true);
    let seen = run(&mut case.cell, Some(case.standby), 3, |_| false);
    for (at, outcomes) in &seen {
        let lines = outcomes
            .iter()
            .filter(|of| alarmed(owner, Reason::Fence)(of));
        assert_eq!(lines.count(), 1, "at {at}: {outcomes:?}");
    }
    assert_eq!(seen.len(), 3);
}

#[test]
fn a_marked_host_that_lists_again_alarms_fence_while_the_loop_warms_up() {
    let mut case = Case::new(false, false);
    let owner = case.host;
    run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.volume(1).fenced(owner)
    });
    assert!(case.cell.volume(1).fenced(owner));
    attachments(&mut case.cell).push(instance(owner.get()).as_str().to_owned());
    case.cell.restart();
    let (survey, outcomes) = nominated_tick(&mut case.cell, case.standby, FRESH_US);
    assert!(survey.status().holds.warm_up && survey.plan().steps.is_empty());
    let lines = outcomes
        .iter()
        .filter(|of| alarmed(owner, Reason::Fence)(of));
    assert_eq!(lines.count(), 1, "{outcomes:?}");
}

#[test]
fn a_new_tenure_of_the_owner_on_the_same_attach_starts_the_held_end_s_clock_anew() {
    use crate::failover::records::ShardRecord;
    let mut case = Case::new(false, false);
    case.hold(Wait::NoRoom, true);
    let near = case.cell.now_us + case.bounds.fence_us() - 2 * case.bounds.config().tick_us;
    let seen = run(&mut case.cell, Some(case.standby), TICKS, |cell| {
        cell.now_us >= near
    });
    assert_eq!(first_at(&seen, alarmed(case.host, Reason::Fence)), None);
    let seq = case.cell.volume(1).live(case.host);
    let mut client = super::actuate::owner(case.cell.store());
    let key = Key::Shard(super::actuate::shard(1));
    let read = client.read::<ShardRecord>(key).unwrap();
    client.bump(&read).unwrap();
    let (from, seen) = past_the_bound(&mut case, true);
    assert_eq!(case.cell.volume(1).live(case.host), seq, "the same attach");
    alarm_within(&seen, case.host, (from, &case));
}

#[test]
fn an_overdue_end_that_a_transfer_makes_stale_counts_no_fence_for_the_former_owner() {
    use crate::failover::records::ShardRecord;
    let mut case = Case::new(false, false);
    let (owner, standby) = (case.host, case.standby);
    case.hold(Wait::StandbyUnlisted, true);
    let (_, seen) = past_the_bound(&mut case, true);
    assert!(first_at(&seen, alarmed(owner, Reason::Fence)).is_some());
    case.hold(Wait::StandbyUnlisted, false);
    let entry = nomination(&case.cell, FRESH_US);
    let survey = case.cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    let end = |step: &Step| matches!(*step, Step::End { host, .. } if host == owner);
    assert!(survey.plan().steps.iter().any(end));
    super::takeover_fence::plant_shard(&case.cell, |record: &mut ShardRecord| {
        (record.owner, record.standby) = (standby, None);
        record.attempts += 1;
    });
    let outcomes = case.cell.actuate(&survey);
    let run = outcomes.iter().find(|of| end(&of.step)).unwrap();
    assert!(matches!(run.verdict, Verdict::Wait(_)), "{run:?}");
    assert!(
        !outcomes.iter().any(alarmed(owner, Reason::Fence)),
        "{outcomes:?}"
    );
}

#[test]
fn an_overdue_end_whose_volume_write_landed_unanswered_counts_no_fence_on_that_tick() {
    use crate::storage::store::sim::Arm;
    let mut case = Case::new(false, false);
    let owner = case.host;
    case.hold(Wait::StandbyUnlisted, true);
    past_the_bound(&mut case, true);
    case.hold(Wait::StandbyUnlisted, false);
    let effects = case.cell.faults.borrow().effects();
    case.cell.faults.borrow_mut().at = Some((effects, Arm::Timeout { commit: true }));
    let shards = case.cell.store().0.borrow().commit_count(&shard_key());
    let (_, outcomes) = nominated_tick(&mut case.cell, case.standby, FRESH_US);
    assert!(
        case.cell.volume(1).ended(owner),
        "the End's volume write landed"
    );
    let after = case.cell.store().0.borrow().commit_count(&shard_key());
    assert_eq!(after, shards, "the shard record's write-back never ran");
    let end = |of: &&Outcome| matches!(of.step, Step::End { host, .. } if host == owner);
    let ends: Vec<Verdict> = outcomes.iter().filter(end).map(|of| of.verdict).collect();
    assert_eq!(ends, [Verdict::Wait(Reason::Unknown)], "{outcomes:?}");
    assert!(
        !outcomes.iter().any(alarmed(owner, Reason::Fence)),
        "{outcomes:?}"
    );
}

fn shard_key() -> Key {
    Key::Shard(super::actuate::shard(1))
}

fn judged_ticks(
    case: &mut Case,
    judge: &mut Deadlines,
    ticks: std::ops::Range<u64>,
    mut before: impl FnMut(&mut Case, u64),
) -> usize {
    let mut lines = 0;
    for tick in ticks {
        before(case, tick);
        let entry = nomination(&case.cell, FRESH_US);
        lines += judged_tick(case, judge, entry);
    }
    lines
}

fn judged_tick(case: &mut Case, judge: &mut Deadlines, entry: VolumeEntry) -> usize {
    let tick_us = case.bounds.config().tick_us;
    let periods = (tick_us, case.bounds.fence_us(), case.bounds.silent_us());
    let (at, standby) = (case.cell.now_us, case.standby);
    let survey = case.cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    let outcomes = case.cell.actuate(&survey);
    case.cell.after_actuate();
    let stepped = |of: &Outcome| Stepped {
        round: 0,
        actor: 0,
        step: of.step,
        verdict: of.verdict,
        sent: sent(of),
    };
    let rows: Vec<Stepped> = outcomes.iter().map(stepped).collect();
    let planned = survey.plan().steps.len() + survey.plan().unrun().count();
    let added: Vec<Step> = rows[planned..].iter().map(|of| of.step).collect();
    let due = judge.overdue(&survey, &rows[..planned], at, periods);
    assert_eq!(due, added, "at {at}");
    added.len()
}

#[test]
fn the_fleet_s_judge_starts_no_request_clock_at_a_detach_that_found_the_instance_gone() {
    let mut case = Case::new(false, false);
    case.hold(Wait::NoRoom, true);
    case.cell.restart();
    let mut judge = Deadlines::default();
    judged_ticks(&mut case, &mut judge, 0..4, |_, _| {});
    case.hold(Wait::NoRoom, false);
    case.hold(Wait::PointListingOmits, true);
    let bound = case.bounds.fence_us() / case.bounds.config().tick_us;
    let lines = judged_ticks(&mut case, &mut judge, 4..bound + 8, |_, _| {});
    assert!(case.cell.volume(1).ended(case.host));
    assert!(lines > 0 && detach_calls(&case.cell, case.host) == 0);
}

#[test]
fn an_ended_host_s_wait_starts_at_its_first_detach_s_return_whether_or_not_a_pair_pins_its_entry() {
    let first_alarm = |paired: bool| {
        let mut case = Case::new(true, false);
        let host = case.host;
        plant_volume(&case.cell, 1, |held| {
            if !paired {
                held.pairs.retain(|pair| pair.host != host);
            }
            let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
            entry.unwrap().kind = EventKind::Ended;
        });
        case.hold(Wait::DetachLingers, true);
        let (from, seen) = past_the_bound(&mut case, true);
        first_at(&seen, alarmed(host, Reason::Fence)).expect("an alarm") - from
    };
    let case = Case::new(true, false);
    let bound = case.bounds.fence_us() + case.bounds.config().tick_us;
    assert_eq!([true, false].map(first_alarm), [bound; 2]);
}

#[test]
fn the_fleet_s_judge_reads_an_unpaired_host_s_wait_to_the_tick_that_writes_its_gone_entry() {
    let mut case = Case::new(true, false);
    let host = case.host;
    case.cell.restart();
    let mut judge = Deadlines::default();
    judged_ticks(&mut case, &mut judge, 0..4, |case, tick| {
        case.hold(Wait::NoRoom, tick < 3);
    });
    plant_volume(&case.cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != host);
        let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
        entry.unwrap().kind = EventKind::Ended;
    });
    case.hold(Wait::DetachLingers, true);
    let config = case.bounds.config();
    let bound = case.bounds.fence_us() / config.tick_us;
    let settle = config.detach_settle_us / config.tick_us;
    let last = bound + 8 + 3 * settle;
    let lines = judged_ticks(&mut case, &mut judge, 4..last, |case, tick| {
        if tick == bound + 8 {
            case.hold(Wait::DetachLingers, false);
        }
    });
    assert!(lines > 0);
    let latest = case
        .cell
        .volume(1)
        .latest(host)
        .map(|(_, entry)| entry.kind);
    assert_eq!(latest, Some(EventKind::Gone));
}

#[test]
fn a_fenced_end_behind_a_late_listing_waits_unlisted_and_stops_no_later_step_of_its_shard() {
    let mut case = Case::new(false, false);
    let owner = case.host;
    let third = free_host(&case.cell, &[]);
    attach(&mut case.cell, third);
    case.hold(Wait::ListingLate, true);
    let before = case.cell.volume(1);
    let (survey, outcomes) = nominated_tick(&mut case.cell, case.standby, FRESH_US);
    let planned = |host: Host| Step::End {
        shard: super::actuate::shard(1),
        host,
        fenced: true,
    };
    assert_eq!(survey.plan().steps, [owner, third].map(planned));
    let verdicts: Vec<Verdict> = outcomes.iter().map(|of| of.verdict).collect();
    assert_eq!(verdicts, [Verdict::Wait(Reason::Unlisted); 2]);
    assert_eq!(case.cell.volume(1), before);
}

#[test]
fn the_fleet_s_judge_drops_each_clock_with_the_loop_while_the_directory_omits_the_shard() {
    for ended in [false, true] {
        let mut case = Case::new(false, ended);
        case.hold(Wait::ListingUnread, true);
        case.cell.restart();
        let mut judge = Deadlines::default();
        let bound = case.bounds.fence_us() / case.bounds.config().tick_us;
        let mut omitted = Vec::new();
        let lines = judged_ticks(&mut case, &mut judge, 0..2 * bound, |case, tick| {
            super::actuate::relist(&mut case.cell, |shards| match tick {
                at if at == bound / 2 => omitted = std::mem::take(shards),
                at if at == bound / 2 + 2 => *shards = std::mem::take(&mut omitted),
                _ => {}
            });
        });
        let expected = 2 * bound - (bound / 2 + 2) - bound;
        assert!(
            lines > 0 && lines as u64 <= expected + 2,
            "ended {ended}: {lines} lines, {expected} behind the return"
        );
    }
}

#[test]
fn a_report_that_serves_beside_the_refused_attempt_nominates_for_neither_the_loop_nor_the_judge() {
    use crate::failover::serving::State;
    for serving in [None, Some(State::Serving)] {
        let mut case = Case::new(false, false);
        case.hold(Wait::NoRoom, true);
        case.cell.restart();
        let mut entry = nomination(&case.cell, FRESH_US);
        entry.serving = serving;
        let config = case.bounds.config();
        let periods = (
            config.tick_us,
            case.bounds.fence_us(),
            case.bounds.silent_us(),
        );
        let (mut judge, mut due) = (Deadlines::default(), 0);
        let past = case.cell.now_us + periods.1 + 4 * periods.0;
        while case.cell.now_us <= past {
            let at = case.cell.now_us;
            let standby = case.standby;
            let survey = case.cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            let awaited = !survey.plan().awaited.is_empty();
            assert_eq!(awaited, serving.is_none(), "{serving:?} at {at}");
            due += judge.overdue(&survey, &[], at, periods).len();
            case.cell.actuate(&survey);
            case.cell.after_actuate();
        }
        assert_eq!(due > 0, serving.is_none(), "{serving:?}: {due} lines");
    }
}

#[test]
fn a_report_that_names_its_host_no_more_at_the_bound_ends_the_wait_for_the_loop_and_the_judge() {
    for named in [Some(true), Some(false), None] {
        let mut case = Case::new(false, false);
        case.hold(Wait::NoRoom, true);
        case.cell.restart();
        let mut judge = Deadlines::default();
        let first = 1 + case.bounds.fence_us() / case.bounds.config().tick_us;
        for tick in 0..first + 4 {
            let mut entry = nomination(&case.cell, FRESH_US);
            if tick >= first {
                entry.named = named;
            }
            let lines = judged_tick(&mut case, &mut judge, entry);
            let expected = usize::from(tick >= first && named == Some(true));
            assert_eq!(lines, expected, "{named:?} at tick {tick}");
        }
        assert!(case.cell.volume(1).live(case.host).is_some(), "{named:?}");
    }
}

#[test]
fn a_live_host_behind_the_owner_s_mark_alarms_fence_at_the_bound_though_the_standby_reports_no_more()
 {
    let mut case = Case::new(true, false);
    let (host, standby) = (case.host, case.standby);
    let owner = case.cell.shard(1).owner;
    assert!(case.cell.volume(1).deposed(owner).is_some());
    assert!(case.cell.volume(1).enrolled(host).is_some());
    let mut judge = Deadlines::default();
    let config = case.bounds.config();
    let periods = (
        config.tick_us,
        case.bounds.fence_us(),
        case.bounds.silent_us(),
    );
    case.cell.restart();
    let from = case.cell.now_us;
    let mut seen = Vec::new();
    while case.cell.now_us <= from + periods.1 + 4 * periods.0 {
        let at = case.cell.now_us;
        case.cell.silent.push(standby.get());
        let (survey, outcomes) = case.cell.tick();
        assert_eq!(case.cell.shard(1).standby, Some(standby), "at {at}");
        let stepped = |of: &Outcome| Stepped {
            round: 0,
            actor: 0,
            step: of.step,
            verdict: of.verdict,
            sent: sent(of),
        };
        let rows: Vec<Stepped> = outcomes.iter().map(stepped).collect();
        let planned = survey.plan().steps.len() + survey.plan().unrun().count();
        let added: Vec<Step> = rows[planned..].iter().map(|of| of.step).collect();
        let due = judge.overdue(&survey, &rows[..planned], at, periods);
        assert_eq!(due, added, "at {at}");
        seen.push((at, outcomes));
    }
    alarm_within(&seen, host, (from, &case));
    assert!(case.cell.volume(1).enrolled(host).is_some(), "no End");
}

#[test]
fn no_further_mark_lands_while_a_marked_host_of_the_set_lists_again() {
    for owner_marked in [true, false] {
        let row = format!("the owner marked first {owner_marked}");
        let mut case = Case::new(owner_marked, owner_marked);
        let owner = case.cell.shard(1).owner;
        let standby = case.standby;
        let (marked, due) = match owner_marked {
            true => (owner, case.host),
            false => {
                let third = free_host(&case.cell, &[]);
                attach(&mut case.cell, third);
                case.hold(Wait::DetachLingers, true);
                let both = |cell: &Cell| cell.volume(1).ended(owner) && cell.volume(1).ended(third);
                run(&mut case.cell, Some(standby), TICKS, both);
                (case.cell.fixture.world).detach(volume(1), instance(third.get()));
                run(&mut case.cell, Some(standby), TICKS, |cell| {
                    cell.volume(1).fenced(third)
                });
                (third, owner)
            }
        };
        assert!(case.cell.volume(1).deposed(marked).is_some(), "{row}");
        case.hold(Wait::DetachLingers, true);
        (case.cell.fixture.world).detach(volume(1), instance(due.get()));
        let seq = case.cell.volume(1).latest_entry(due).unwrap().0;
        let entry = (shard(1), volume(1), seq);
        run(&mut case.cell, Some(standby), TICKS, |cell| {
            cell.zone.clean.contains_key(&entry)
        });
        assert!(case.cell.zone.clean.contains_key(&entry), "{row}");
        let settle = case.bounds.config().detach_settle_us;
        attachments(&mut case.cell).push(instance(marked.get()).as_str().to_owned());
        let asked = detach_calls(&case.cell, marked);
        let until = case.cell.now_us + 2 * settle;
        let seen = run(&mut case.cell, Some(standby), TICKS, |cell| {
            cell.now_us > until
        });
        assert!(!case.cell.volume(1).fenced(due), "{row}: a mark");
        let again = detach_calls(&case.cell, marked);
        assert!(again > asked, "{row}: no detach of the relisted host");
        for (at, outcomes) in &seen {
            let relisted = outcomes.iter().any(alarmed(marked, Reason::Fence));
            assert!(relisted, "{row} at {at}: {outcomes:?}");
        }
        let id = instance(marked.get()).as_str().to_owned();
        attachments(&mut case.cell).retain(|listed| *listed != id);
        let from = case.cell.now_us;
        let seen = run(&mut case.cell, Some(standby), TICKS, |cell| {
            cell.volume(1).fenced(due)
        });
        assert!(case.cell.volume(1).fenced(due), "{row}: no mark behind it");
        assert!(seen.last().unwrap().0 >= from + settle, "{row}");
    }
}

#[test]
fn a_nomination_of_age_zero_ends_the_held_end_s_wait_once_the_standby_falls_silent() {
    let mut case = Case::new(false, false);
    case.hold(Wait::NoRoom, true);
    let from = case.cell.now_us;
    let (survey, _) = nominated_tick(&mut case.cell, case.standby, Some(0));
    assert_eq!(survey.plan().awaited.len(), 1);
    case.cell.silent.push(case.standby.get());
    let mut seen = Vec::new();
    while case.cell.now_us <= from + case.bounds.silent_us() + case.bounds.config().tick_us {
        let at = case.cell.now_us - from;
        let (survey, _) = case.cell.tick();
        seen.push((at <= case.bounds.silent_us(), survey.plan().awaited.len()));
    }
    let waits = |&(inside, waits): &(bool, usize)| waits == usize::from(inside);
    assert!(seen.iter().all(waits), "{seen:?}");
    assert!(seen.iter().any(|(inside, _)| !inside), "{seen:?}");
}

#[test]
fn an_ended_entry_s_clock_goes_with_the_tenure_it_was_counted_under() {
    use crate::failover::records::ShardRecord;
    let mut case = Case::new(false, true);
    case.hold(Wait::DetachLingers, true);
    let key = shard_key();
    for _ in 0..4 {
        nominated_tick(&mut case.cell, case.standby, FRESH_US);
        let mut client = super::actuate::owner(case.cell.store());
        let read = client.read::<ShardRecord>(key).unwrap();
        client.bump(&read).unwrap();
    }
    nominated_tick(&mut case.cell, case.standby, FRESH_US);
    let target = crate::failover::retire::Target::of(&case.cell.shard(1));
    let kept: Vec<_> = case.cell.zone.deposing.keys().map(|key| key.1).collect();
    assert_eq!(kept, [target]);
}

#[test]
fn a_kept_listing_of_another_attempt_starts_the_mark_s_pair_again() {
    use crate::failover::records::ShardRecord;
    for moved in ["the target", "the standby"] {
        let mut case = Case::new(false, true);
        let owner = case.host;
        let seq = case.cell.volume(1).latest_entry(owner).unwrap().0;
        let entry = (shard(1), volume(1), seq);
        run(&mut case.cell, Some(case.standby), TICKS, |cell| {
            cell.zone.clean.contains_key(&entry)
        });
        assert!(case.cell.zone.clean.contains_key(&entry), "{moved}");
        assert!(!case.cell.volume(1).fenced(owner), "{moved}");
        let second = free_host(&case.cell, &[]);
        attach(&mut case.cell, second);
        super::takeover_fence::plant_shard(&case.cell, |record: &mut ShardRecord| match moved {
            "the target" => record.attempts += 1,
            _ => record.standby = Some(second),
        });
        let from = case.cell.now_us;
        let seen = run(&mut case.cell, None, TICKS, |cell| {
            cell.volume(1).deposed(owner).is_some()
        });
        assert!(case.cell.volume(1).deposed(owner).is_some(), "{moved}");
        let (mark, settle) = (
            seen.last().unwrap().0,
            case.bounds.config().detach_settle_us,
        );
        assert!(
            mark >= from + settle,
            "{moved}: the mark at {mark}, the new attempt from {from}"
        );
    }
}

#[test]
fn a_marked_host_that_lists_again_behind_the_drop_of_its_pair_alarms_fence() {
    let mut case = Case::new(false, false);
    let (owner, standby) = (case.host, case.standby);
    run(&mut case.cell, Some(standby), TICKS, |cell| {
        cell.volume(1).fenced(owner)
    });
    super::takeover_fence::plant_shard(&case.cell, |record| {
        (record.owner, record.standby) = (standby, None);
        record.attempts += 1;
    });
    plant_volume(&case.cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != owner);
    });
    let held = case.cell.volume(1);
    assert!(held.fenced(owner) && held.deposed(owner).is_none());
    assert_eq!(held.latest_entry(owner).unwrap().1.kind, EventKind::Ended);
    attachments(&mut case.cell).push(instance(owner.get()).as_str().to_owned());
    let (_, outcomes) = case.cell.tick();
    assert!(
        outcomes.iter().any(alarmed(owner, Reason::Fence)),
        "{outcomes:?}"
    );
}

#[test]
fn a_second_shard_that_names_the_volume_counts_its_own_bound() {
    use super::takeover_fence::nominating;
    use crate::failover::records::ShardRecord;
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    let mut cell = Cell::new(6, 2);
    cell.run_until(80, |cell| {
        let named = cell.shard(1).standby;
        named.is_some_and(|host| cell.volume(1).enrolled(host).is_some())
    });
    cell.fixture.owners_serve = false;
    let record = cell.shard(1);
    let owner = record.owner;
    cell.drops = false;
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    plant_volume(&cell, 1, |held| {
        held.shard = None;
        while held.events.len() < MAX_EVENTS {
            held.push(EventKind::Detach, planted(77), ERA).unwrap();
        }
    });
    let (fence_us, tick_us) = (cell.bounds.fence_us(), cell.bounds.config().tick_us);
    let tick = |cell: &mut Cell, records: &[ShardRecord]| {
        let survey = cell.survey_of(|number| {
            let own = records.iter().filter(|record| {
                record
                    .standby
                    .is_some_and(|standby| standby.get() == number)
            });
            own.map(|record| nominating(record, FRESH_US)).collect()
        });
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        outcomes
    };
    let alarmed = |outcomes: &[Outcome], number: u32| {
        let of = |held: &Outcome| {
            held.verdict == Verdict::Alarm(Reason::Fence)
                && matches!(held.step, Step::End { shard: at, host, .. } if (at, host) == (shard(number), owner))
        };
        outcomes.iter().any(of)
    };
    let near = cell.now_us + fence_us - 4 * tick_us;
    while cell.now_us < near {
        assert!(!alarmed(&tick(&mut cell, &[record]), 1));
    }
    let key = Key::Shard(shard(2));
    let mut store = cell.store().clone();
    let expect = store.0.borrow().current(&key).unwrap().version;
    let second = ShardRecord {
        shard: shard(2),
        standby: Some(third),
        ..record
    };
    let value = second.encoded(&key).unwrap();
    let written = store.write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Written::Committed(_)), "{written:?}");
    let from = cell.now_us;
    let (mut first, mut own) = (None, None);
    while cell.now_us <= from + fence_us + 2 * tick_us {
        let at = cell.now_us;
        let outcomes = tick(&mut cell, &[record, second]);
        first = first.or(alarmed(&outcomes, 1).then_some(at));
        own = own.or(alarmed(&outcomes, 2).then_some(at));
    }
    assert!(
        first.is_some_and(|at| at <= from + 6 * tick_us),
        "{first:?}"
    );
    assert_eq!(own, Some(from + fence_us), "the second shard, from {from}");
}

#[test]
fn an_owner_s_entry_that_takes_no_mark_alarms_fence_by_the_owner_with_no_nomination() {
    for kind in [EventKind::Ended, EventKind::Detach, EventKind::Force] {
        let mut case = Case::new(false, false);
        let owner = case.host;
        plant_volume(&case.cell, 1, |held| {
            let entry = held.events.iter_mut().rfind(|entry| entry.host == owner);
            let entry = entry.unwrap();
            entry.instance = None;
            match kind {
                EventKind::Ended => entry.kind = kind,
                _ => {
                    held.push(kind, owner, ERA).unwrap();
                }
            }
        });
        let before = case.cell.volume(1);
        let seen = run(&mut case.cell, None, 3, |_| false);
        for (at, outcomes) in &seen {
            assert!(
                outcomes.iter().any(alarmed(owner, Reason::Fence)),
                "{kind:?} at {at}: {outcomes:?}"
            );
        }
        assert_eq!(detach_calls(&case.cell, owner), 0, "{kind:?}");
        assert_eq!(case.cell.volume(1), before, "{kind:?}: no write");
    }
}

#[test]
fn an_owner_whose_entry_can_take_no_mark_keeps_a_second_host_attached_and_alarms_fence_by_the_owner()
 {
    type Plant = fn(&mut crate::failover::records::VolumeRecord, Host);
    let unpaired: Plant = |held, owner| held.pairs.retain(|pair| pair.host != owner);
    let marked: Plant = |held, owner| {
        held.pairs.retain(|pair| pair.host != owner);
        held.push(EventKind::Detach, owner, ERA).unwrap();
    };
    let gone: Plant = |held, owner| {
        held.push(EventKind::Gone, owner, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(instance(planted(81).get()));
    };
    let rows = [
        ("an ended entry with no pair", unpaired),
        ("a mark behind an entry with no pair", marked),
        ("a gone entry behind a pinned ended one", gone),
    ];
    for (row, plant) in rows {
        let mut case = Case::new(false, true);
        let (owner, standby) = (case.host, case.standby);
        let second = free_host(&case.cell, &[]);
        attach(&mut case.cell, second);
        plant_volume(&case.cell, 1, |held| plant(held, owner));
        let before = case.cell.volume(1);
        assert!(before.deposed(owner).is_none(), "{row}");
        assert!(before.enrolled(second).is_some(), "{row}");
        let from = case.cell.now_us;
        let past = from + case.bounds.fence_us() + 4 * case.bounds.config().tick_us;
        let seen = run(&mut case.cell, Some(standby), TICKS, |cell| {
            cell.now_us > past
        });
        assert_eq!(case.cell.volume(1), before, "{row}: a write");
        assert_eq!(detach_calls(&case.cell, second), 0, "{row}");
        for (at, outcomes) in &seen {
            assert!(
                outcomes.iter().any(alarmed(owner, Reason::Fence)),
                "{row} at {at}: {outcomes:?}"
            );
        }
    }
}

#[test]
fn a_second_host_s_refused_detach_alarms_fence_at_the_bound_once_the_nomination_has_lapsed() {
    let mut case = Case::new(true, true);
    let (host, fence_us) = (case.host, case.bounds.fence_us());
    let tick_us = case.bounds.config().tick_us;
    case.hold(Wait::SharedInstance, true);
    let from = case.cell.now_us;
    let past = from + fence_us + 3 * tick_us;
    let seen = run(&mut case.cell, None, TICKS, |cell| cell.now_us > past);
    let detach = |outcome: &Outcome, reason: Reason| {
        matches!(outcome.step, Step::Detach { host: of, .. } if of == host)
            && outcome.verdict == Verdict::Alarm(reason)
    };
    let alarm = first_at(&seen, |outcome| detach(outcome, Reason::Fence));
    assert!(
        alarm.is_some_and(
            |at| at + tick_us >= from + fence_us && at <= from + fence_us + 2 * tick_us
        ),
        "{alarm:?}, the wait from {from}"
    );
    for (at, outcomes) in &seen {
        let refused = outcomes.iter().any(|of| detach(of, Reason::Binding));
        assert!(
            refused,
            "the refusal keeps its own row at {at}: {outcomes:?}"
        );
    }
    assert_eq!(detach_calls(&case.cell, host), 0);
}

#[test]
fn an_end_behind_a_long_refusal_leaves_the_detach_a_whole_bound_of_its_own() {
    for second in [false, true] {
        let mut case = Case::new(second, false);
        let (host, standby) = (case.host, case.standby);
        let (fence_us, tick_us) = (case.bounds.fence_us(), case.bounds.config().tick_us);
        case.hold(Wait::SharedInstance, true);
        let near = case.cell.now_us + fence_us - 3 * tick_us;
        let held = run(&mut case.cell, Some(standby), TICKS, |cell| {
            cell.now_us >= near
        });
        let fence = |seen: &[(u64, Vec<Outcome>)]| first_at(seen, alarmed(host, Reason::Fence));
        assert_eq!(
            fence(&held),
            None,
            "second host {second}: ahead of the bound"
        );
        case.hold(Wait::SharedInstance, false);
        case.hold(Wait::DetachLingers, true);
        let past = case.cell.now_us + fence_us + 6 * tick_us;
        let seen = run(&mut case.cell, Some(standby), TICKS, |cell| {
            cell.now_us > past
        });
        let sent = first_at(&seen, super::takeover_fence::requested(host));
        let (sent, alarm) = (sent.expect("a detach"), fence(&seen).expect("an alarm"));
        assert!(
            alarm >= sent + fence_us && alarm <= sent + fence_us + 2 * tick_us,
            "second host {second}: the alarm at {alarm}, the first request at {sent}"
        );
    }
}

#[test]
fn a_listing_that_reads_on_every_second_survey_restarts_no_bound() {
    for (second, ended) in [(false, false), (false, true), (true, false), (true, true)] {
        let row = format!("ended {ended}, second host {second}");
        let mut case = Case::new(second, ended);
        let (host, standby) = (case.host, case.standby);
        let (fence_us, tick_us) = (case.bounds.fence_us(), case.bounds.config().tick_us);
        let cause = match ended {
            true => Wait::DetachLingers,
            false => Wait::StandbyUnlisted,
        };
        case.hold(cause, true);
        let from = case.cell.now_us;
        let mut seen = Vec::new();
        while case.cell.now_us <= from + fence_us + 6 * tick_us {
            case.hold(Wait::ListingUnread, seen.len() % 2 == 1);
            let at = case.cell.now_us;
            let (_, outcomes) = nominated_tick(&mut case.cell, standby, FRESH_US);
            seen.push((at, outcomes));
        }
        let first = first_at(&seen, alarmed(host, Reason::Fence));
        let first = first.unwrap_or_else(|| panic!("{row}: no alarm"));
        assert!(
            first + tick_us >= from + fence_us && first <= from + fence_us + 2 * tick_us,
            "{row}: the alarm at {first}, the wait from {from}"
        );
        for (at, outcomes) in &seen {
            let stands = outcomes.iter().any(alarmed(host, Reason::Fence));
            assert_eq!(stands, *at >= first, "{row}: at {at}");
        }
    }
}

#[test]
fn a_survey_that_cannot_read_the_shard_keeps_each_wait_s_clock_and_counts_no_line() {
    use super::actuate::shard;
    for (second, ended) in [(false, false), (false, true), (true, false), (true, true)] {
        let row = format!("ended {ended}, second host {second}");
        let mut case = Case::new(second, ended);
        let (host, standby) = (case.host, case.standby);
        let (fence_us, tick_us) = (case.bounds.fence_us(), case.bounds.config().tick_us);
        let cause = match ended {
            true => Wait::DetachLingers,
            false => Wait::StandbyUnlisted,
        };
        case.hold(cause, true);
        let from = case.cell.now_us;
        let (half, past) = (from + fence_us / 2, from + fence_us + 3 * tick_us);
        let mut seen = Vec::new();
        while case.cell.now_us <= past + 2 * tick_us {
            let at = case.cell.now_us;
            let unread = [half, past].iter().any(|&of| at <= of && of < at + tick_us);
            let key = unread.then_some(Key::Shard(shard(1)));
            case.cell.faults.borrow_mut().unread = key;
            let (_, outcomes) = nominated_tick(&mut case.cell, standby, FRESH_US);
            seen.push((at, unread, outcomes));
        }
        assert_eq!(
            seen.iter().filter(|(_, unread, _)| *unread).count(),
            2,
            "{row}"
        );
        for (at, unread, outcomes) in &seen {
            let stands = outcomes.iter().any(alarmed(host, Reason::Fence));
            if at + tick_us < from + fence_us {
                assert!(!stands, "{row}: ahead of the bound at {at}");
            } else if *at >= from + fence_us + 2 * tick_us {
                assert_eq!(stands, !unread, "{row}: at {at}");
            }
        }
    }
}

#[test]
fn an_end_waits_where_a_listing_of_the_same_tick_holds_an_identifier_that_is_no_instance_id() {
    let mut case = Case::new(false, true);
    let (owner, standby) = (case.host, case.standby);
    let third = free_host(&case.cell, &[]);
    attach(&mut case.cell, third);
    let row = |host: Host| instance(host.get()).as_str().to_owned();
    let rows = vec![
        row(owner),
        row(standby),
        row(third),
        "unreadable".to_owned(),
    ];
    let answers = &mut case.cell.fixture.world.faults.answers;
    answers.entry(volume(1)).or_default().push_back(Ok(rows));
    let (survey, outcomes) = nominated_tick(&mut case.cell, standby, FRESH_US);
    let steps = &survey.plan().steps;
    let of = |host: Host, end: bool| {
        steps.iter().position(|step| match *step {
            Step::Detach { host: of, .. } => !end && of == host,
            Step::End { host: of, .. } => end && of == host,
            _ => false,
        })
    };
    let (detach, end) = (of(owner, false), of(third, true));
    assert!(detach.is_some() && detach < end, "{steps:?}");
    let run = outcomes
        .iter()
        .find(|of| Some(of.step) == end.map(|at| steps[at]));
    assert_eq!(
        run.unwrap().verdict,
        Verdict::Wait(Reason::Unlisted),
        "{outcomes:?}"
    );
    assert!(case.cell.volume(1).live(third).is_some());
    let (_, outcomes) = nominated_tick(&mut case.cell, standby, FRESH_US);
    assert!(case.cell.volume(1).ended(third), "{outcomes:?}");
    assert_eq!(detach_calls(&case.cell, owner), 1);
}

#[test]
fn an_owner_with_no_entry_alarms_fence_by_the_owner_and_the_fleet_s_judge_derives_the_same_line() {
    for (enrolled, gone) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut case = Case::new(false, false);
        let (owner, standby) = (case.host, case.standby);
        plant_volume(&case.cell, 1, |held| {
            held.events.retain(|entry| entry.host != owner);
            held.pairs.retain(|pair| pair.host != owner);
            if gone {
                held.push(EventKind::Gone, owner, ERA).unwrap();
                held.events.last_mut().unwrap().instance = Some(instance(owner.get()));
            }
            if !enrolled {
                held.pairs.clear();
            }
        });
        case.cell.unenrolled.extend((1..=6).filter(|_| !enrolled));
        if !enrolled {
            for host in (1..=6).filter_map(Host::new) {
                case.cell.drain(host);
            }
        }
        let before = case.cell.volume(1);
        assert_eq!(before.latest(owner).is_some(), gone);
        let own = instance(owner.get()).as_str().to_owned();
        attachments(&mut case.cell).retain(|id| *id != own);
        case.cell.restart();
        let mut judge = Deadlines::default();
        let config = case.bounds.config();
        let (tick_us, fence_us) = (config.tick_us, case.bounds.fence_us());
        let periods = (tick_us, fence_us, case.bounds.silent_us());
        let from = case.cell.now_us;
        let (mut seen, mut added) = (Vec::new(), 0);
        while case.cell.now_us <= from + fence_us + 4 * tick_us {
            let at = case.cell.now_us;
            let (survey, outcomes) = nominated_tick(&mut case.cell, standby, FRESH_US);
            let rows = outcomes.iter().map(|of| Stepped {
                round: 0,
                actor: 0,
                step: of.step,
                verdict: of.verdict,
                sent: sent(of),
            });
            let rows: Vec<Stepped> = rows.collect();
            let planned = survey.plan().steps.len() + survey.plan().unrun().count();
            let lines: Vec<Step> = outcomes[planned..].iter().map(|of| of.step).collect();
            let due = judge.overdue(&survey, &rows[..planned], at, periods);
            assert_eq!(due, lines, "enrolled {enrolled}, at {at}");
            let awaited = Step::ReleaseAttach {
                shard: shard(1),
                host: owner,
            };
            assert!(
                survey.plan().awaited.contains(&awaited),
                "enrolled {enrolled}"
            );
            added += lines.len();
            seen.push((at, outcomes));
        }
        let alarm = first_at(&seen, alarmed(owner, Reason::Fence)).expect("an alarm of the owner");
        assert!(
            alarm <= from + fence_us + 2 * tick_us,
            "enrolled {enrolled}: {alarm}"
        );
        assert_eq!(
            added > 0,
            !enrolled,
            "enrolled {enrolled}: {added} added lines"
        );
        assert_eq!(case.cell.volume(1), before, "enrolled {enrolled}: a write");
    }
}

fn two_shards_on_one_volume(
    apart: bool,
) -> (Cell, Host, [crate::failover::records::ShardRecord; 2]) {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    let mut cell = Cell::new(6, 2);
    cell.run_until(80, |cell| {
        let named = cell.shard(1).standby;
        named.is_some_and(|host| cell.volume(1).enrolled(host).is_some())
    });
    cell.fixture.owners_serve = false;
    cell.drops = false;
    let record = cell.shard(1);
    let (owner, third) = (record.owner, free_host(&cell, &[]));
    attach(&mut cell, third);
    plant_volume(&cell, 1, |held| {
        held.shard = None;
        for host in [owner, third] {
            let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
            let entry = entry.unwrap();
            entry.instance = Some(instance(host.get()));
            if host == owner {
                entry.kind = EventKind::Ended;
            }
        }
    });
    let key = Key::Shard(shard(2));
    let mut store = cell.store().clone();
    let expect = store.0.borrow().current(&key).unwrap().version;
    let second = ShardRecord {
        shard: shard(2),
        standby: if apart { Some(third) } else { record.standby },
        ..record
    };
    let value = second.encoded(&key).unwrap();
    let written = store.write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Written::Committed(_)), "{written:?}");
    (cell, owner, [record, second])
}

fn nominated_for(cell: &mut Cell, records: &[crate::failover::records::ShardRecord]) {
    use super::takeover_fence::nominating;
    let survey = cell.survey_of(|number| {
        let own = records
            .iter()
            .filter(|record| (record.standby).is_some_and(|standby| standby.get() == number));
        own.map(|record| nominating(record, FRESH_US)).collect()
    });
    cell.actuate(&survey);
    cell.after_actuate();
}

#[test]
fn two_shards_that_name_one_volume_each_keep_their_own_first_listing_and_the_mark_lands() {
    let (mut cell, owner, records) = two_shards_on_one_volume(true);
    let gone = instance(owner.get()).as_str().to_owned();
    attachments(&mut cell).retain(|id| *id != gone);
    let until = cell.now_us + 6 * cell.bounds.config().detach_settle_us;
    while cell.now_us < until && cell.volume(1).deposed(owner).is_none() {
        nominated_for(&mut cell, &records);
    }
    assert!(
        cell.volume(1).deposed(owner).is_some(),
        "no mark within six settle times"
    );
}

#[test]
fn a_shard_s_detach_writes_its_own_record_back_where_another_shard_confirmed_the_end() {
    let (mut cell, owner, [first, _]) = two_shards_on_one_volume(false);
    let lingers = vec![DetachFault::Lingers; TICKS];
    cell.fixture.world.faults.detach.extend(lingers);
    let commits = |cell: &Cell| {
        let store = cell.store().0.borrow();
        [1, 2].map(|number| store.commit_count(&Key::Shard(shard(number))))
    };
    let before = commits(&cell);
    nominated_for(&mut cell, &[first]);
    let confirmed = commits(&cell);
    assert_eq!(detach_calls(&cell, owner), 1, "the first shard's request");
    assert!(confirmed[0] > before[0] && confirmed[1] == before[1]);
    super::takeover_fence::plant_shard(&cell, |record| record.standby = None);
    let planted = commits(&cell);
    let until = cell.now_us + 2 * cell.bounds.config().detach_settle_us;
    while cell.now_us < until && detach_calls(&cell, owner) == 1 {
        nominated_for(&mut cell, &[]);
    }
    assert_eq!(detach_calls(&cell, owner), 2, "the second shard's request");
    assert_eq!(commits(&cell)[1], planted[1] + 1, "its own write-back");
}
