use super::*;

use crate::failover::zone_loop::actuate::Outcome;
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::plan::{Step, Survey};

use super::super::super::super::super::actuate::{Loop, census_of, plant_stored};
use super::super::super::super::super::config::{bounds, config_of};
use super::super::super::super::super::takeover_fence::plant_gone;

const SPAN_US: u64 = TICK_US + SETTLE_US;

#[derive(Debug, Clone, Copy)]
struct Late {
    due_us: u64,
    host: Host,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Road {
    Takeover,
    Transfer,
}

const ROADS: [Road; 2] = [Road::Takeover, Road::Transfer];

fn holds_device(cell: &Cell, host: Host) -> bool {
    lists(cell, cell.shard(1).active, host)
}

fn takes_device(cell: &mut Cell, host: Host) {
    let active = cell.shard(1).active;
    cell.fixture.world.detach(active, instance(host.get()));
}

fn in_role(cell: &Cell, host: Host) -> bool {
    let record = cell.shard(1);
    record.owner == host || record.standby == Some(host)
}

fn step(cell: &mut Cell, late: &mut Option<Late>, case: &str) {
    if let Some(late) = late.take_if(|late| late.due_us < cell.now_us) {
        let taken = holds_device(cell, late.host) && in_role(cell, late.host);
        assert!(!taken, "{case}: the late request takes a role's device");
        takes_device(cell, late.host);
    }
    round(cell);
}

fn detach_of(host: Host) -> impl Fn(&Step) -> bool {
    move |step| matches!(step, Step::Detach { host: at, .. } if *at == host)
}

fn entry_of(host: Host) -> impl Fn(&Step) -> bool {
    move |step| matches!(step, Step::RecordAttach { host: at, .. } if *at == host)
}

fn detach_due() -> (Cell, Host, Survey) {
    detach_due_in(bounds())
}

fn detach_due_with_a_slot_that_keeps() -> (Cell, Host, Survey) {
    let mut config = config_of(6);
    config.attach_stuck_us *= 4;
    detach_due_in(config.validate().unwrap())
}

fn detach_due_in(zone: ZoneBounds) -> (Cell, Host, Survey) {
    let mut cell = Cell::with(6, 1, true, zone);
    cell.fixture.waiting = true;
    let owner = cell.shard(1).owner;
    let survey = cell.planned(|step| matches!(step, Step::RecordAttach { .. }));
    let candidate = survey.plan().steps.iter().find_map(|step| match *step {
        Step::RecordAttach { host, .. } => Some(host),
        _ => None,
    });
    let host = candidate.expect("a candidate");
    let others = (1..=6).filter_map(Host::new);
    let others = others.filter(|other| ![owner, host].contains(other));
    others.for_each(|other| cell.drain(other));
    cell.unenrolled.push(host.get());
    cell.run_until(9, |cell| holds_device(cell, host));
    cell.drain(host);
    let survey = cell.planned(detach_of(host));
    assert_eq!(latest(&cell.volume(1), host), Some(EventKind::Ended));
    (cell, host, survey)
}

fn returns(cell: &mut Cell, host: Host) {
    cell.unenrolled.clear();
    cell.list(host, DirectoryState::Active);
}

fn is_gone(cell: &Cell, host: Host) -> bool {
    latest(&cell.volume(1), host) == Some(EventKind::Gone)
}

fn second_of(cell: &Cell) -> Loop {
    let (faults, hook, after) = (&cell.faults, &cell.hook, &cell.after);
    Cell::open(&cell.fixture, faults, hook, after, &cell.bounds)
}

fn beside(cell: &mut Cell, second: &mut Loop) -> Survey {
    std::mem::swap(&mut cell.zone, second);
    let survey = cell.survey();
    std::mem::swap(&mut cell.zone, second);
    survey
}

fn detaches(cell: &mut Cell, mut survey: Survey, host: Host) -> (Outcome, usize) {
    survey.edit().plan.steps.retain(detach_of(host));
    let from = cell.fixture.world.events().len();
    let outcomes = cell.actuate(&survey);
    cell.fixture.world.faults.detach.clear();
    cell.stall_us = Some(0);
    let own = outcomes.into_iter().find(|of| detach_of(host)(&of.step));
    (
        own.expect("the detach step"),
        detached_since(cell, from).len(),
    )
}

fn detaches_beside(cell: &mut Cell, second: &mut Loop, reply: DetachFault, host: Host) -> Late {
    let survey = beside(cell, second);
    assert!(survey.plan().steps.iter().any(detach_of(host)));
    cell.stall_us = Some(TICK_US - 1);
    cell.fixture.world.faults.detach.push_back(reply);
    std::mem::swap(&mut cell.zone, second);
    let (_, sent) = detaches(cell, survey, host);
    std::mem::swap(&mut cell.zone, second);
    assert_eq!(sent, 1, "the second loop's request");
    let due_us = cell.now_us + TICK_US - 1 + SETTLE_US;
    Late { due_us, host }
}

fn becomes_owner(cell: &mut Cell, host: Host, road: Road, mut late: Option<Late>, case: &str) {
    let owner = cell.shard(1).owner;
    for _ in 0..ROUNDS {
        if cell.shard(1).standby == Some(host) && holds_device(cell, host) {
            break;
        }
        step(cell, &mut late, case);
    }
    assert_eq!(cell.shard(1).standby, Some(host), "{case}: no designation");
    match road {
        Road::Transfer => {
            let mut transfer = Transfer::of(cell, host);
            let read = transfer.reads();
            assert_eq!(transfer.writes(read), Ok(()), "{case}");
        }
        Road::Takeover => cell.lose(owner.get()),
    }
    for _ in 0..ROUNDS {
        if cell.shard(1).owner == host && late.is_none() {
            break;
        }
        step(cell, &mut late, case);
    }
    assert_eq!(cell.shard(1).owner, host, "{case}: no new owner");
    assert!(holds_device(cell, host), "{case}: the new owner's device");
}

#[test]
fn a_loop_that_stood_still_behind_its_witness_takes_no_device_of_the_next_owner() {
    for road in ROADS {
        let case = format!("{road:?}");
        let (mut cell, host, survey) = detach_due();
        let mut second = second_of(&cell);
        beside(&mut cell, &mut second);
        cell.stall_us = Some(9 * SETTLE_US);
        let faults = &mut cell.fixture.world.faults;
        faults.detach.push_back(DetachFault::Lingers);
        let (own, sent) = detaches(&mut cell, survey, host);
        cell.zone = second;
        returns(&mut cell, host);
        becomes_owner(&mut cell, host, road, None, &case);
        (0..sent).for_each(|_| takes_device(&mut cell, host));
        assert!(holds_device(&cell, host), "{case}: the new owner's device");
        assert_eq!(own.verdict, Verdict::Wait(Reason::Overrun), "{case}");
        cell.clean();
    }
}

fn ticks_until(cell: &mut Cell, done: impl Fn(&Cell) -> bool) -> usize {
    let mut ticks = 0;
    while !done(cell) {
        assert!(ticks < ROUNDS, "no end in {ROUNDS} ticks");
        round(cell);
        ticks += 1;
    }
    ticks
}

fn lists_late(cell: &mut Cell, host: Host) {
    let active = cell.shard(1).active;
    let bound = instance(host.get()).as_str().to_owned();
    let mut rows = cell.fixture.world.volumes.clone();
    let row = rows.iter_mut().find(|row| row.volume == active);
    let row = row.expect("the active volume's row");
    row.attachments.push(bound);
    let ids = row.attachments.clone();
    let faults = &mut cell.fixture.world.faults;
    faults.surveys.push_back(rows);
    faults.answers.entry(active).or_default().push_back(Ok(ids));
}

const REPLIES: [DetachFault; 2] = [
    DetachFault::Lingers,
    DetachFault::Unknown { detached: false },
];

#[test]
fn a_request_that_acts_at_the_end_of_its_bound_finds_no_new_attachment_of_its_instance() {
    let (mut control, host, _) = detach_due();
    let ticks = ticks_until(&mut control, |cell| is_gone(cell, host));
    for road in ROADS {
        for reply in REPLIES {
            for restarts in [false, true] {
                let case = format!("{road:?} {reply:?} restarts {restarts}");
                let (mut cell, host, _) = detach_due();
                let mut second = second_of(&cell);
                for _ in 1..ticks {
                    beside(&mut cell, &mut second);
                    round(&mut cell);
                }
                assert!(!is_gone(&cell, host), "{case}");
                lists_late(&mut cell, host);
                let late = detaches_beside(&mut cell, &mut second, reply, host);
                round(&mut cell);
                assert!(is_gone(&cell, host), "{case}: on the tick of the request");
                if restarts {
                    cell.restart();
                }
                returns(&mut cell, host);
                becomes_owner(&mut cell, host, road, Some(late), &case);
                cell.clean();
            }
        }
    }
}

fn entry_us(cell: &mut Cell, host: Host) -> u64 {
    ticks_until(cell, |cell| cell.volume(1).live(host).is_some());
    cell.now_us - TICK_US
}

#[test]
fn an_entry_behind_a_second_listing_of_the_instance_waits_from_the_last_one() {
    type Unread = fn(&mut Cell, bool);
    let unread: [Option<Unread>; 3] = [
        None,
        Some(|cell, on| cell.fixture.world.faults.volumes = on),
        Some(|cell, on| {
            let key = Key::Shard(shard(1));
            cell.faults.borrow_mut().unread = on.then_some(key);
        }),
    ];
    for (at, unread) in (0..).zip(unread) {
        let case = format!("unread {at}");
        let (mut cell, host, _) = detach_due_with_a_slot_that_keeps();
        ticks_until(&mut cell, |cell| is_gone(cell, host));
        let mut second = second_of(&cell);
        for _ in 0..2 * SPAN_US / TICK_US {
            beside(&mut cell, &mut second);
            round(&mut cell);
        }
        let active = cell.shard(1).active;
        cell.fixture.world.attach(active, instance(host.get()));
        let lingers = DetachFault::Lingers;
        cell.fixture.world.faults.detach.push_back(lingers);
        for _ in 0..SETTLE_US / TICK_US - 1 {
            round(&mut cell);
        }
        let shown_us = cell.now_us;
        let mut late = Some(detaches_beside(&mut cell, &mut second, lingers, host));
        returns(&mut cell, host);
        round(&mut cell);
        takes_device(&mut cell, host);
        if let Some(unread) = unread {
            unread(&mut cell, true);
            round(&mut cell);
            unread(&mut cell, false);
        }
        while cell.volume(1).live(host).is_none() {
            assert!(cell.now_us < shown_us + 3 * SPAN_US, "{case}: no entry");
            step(&mut cell, &mut late, &case);
        }
        let dated_us = shown_us + (1 + u64::from(unread.is_some())) * TICK_US;
        let recorded_us = cell.now_us - TICK_US;
        assert_eq!(recorded_us, dated_us + SPAN_US, "{case}");
        becomes_owner(&mut cell, host, Road::Transfer, late, &case);
    }
}

#[test]
fn a_listing_of_the_instance_beside_an_unread_shard_record_starts_the_entry_s_wait_again() {
    for (road, listed) in [
        (Road::Takeover, true),
        (Road::Transfer, true),
        (Road::Transfer, false),
    ] {
        let case = format!("{road:?} listed {listed}");
        let (mut cell, host, _) = detach_due_with_a_slot_that_keeps();
        ticks_until(&mut cell, |cell| is_gone(cell, host));
        let mut second = second_of(&cell);
        for _ in 0..2 * SPAN_US / TICK_US {
            beside(&mut cell, &mut second);
            round(&mut cell);
        }
        let unread_us = cell.now_us;
        let mut late = listed.then(|| {
            let active = cell.shard(1).active;
            cell.fixture.world.attach(active, instance(host.get()));
            detaches_beside(&mut cell, &mut second, DetachFault::Lingers, host)
        });
        returns(&mut cell, host);
        cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
        round(&mut cell);
        cell.faults.borrow_mut().unread = None;
        takes_device(&mut cell, host);
        while cell.volume(1).live(host).is_none() {
            assert!(cell.now_us < unread_us + 3 * SPAN_US, "{case}: no entry");
            step(&mut cell, &mut late, &case);
        }
        let recorded_us = cell.now_us - TICK_US;
        becomes_owner(&mut cell, host, road, late, &case);
        let wait_us = if listed { SPAN_US } else { 0 };
        assert_eq!(recorded_us, unread_us + TICK_US + wait_us, "{case}");
    }
}

fn entry_due_on_this_tick() -> (Cell, Loop, Host) {
    let returning = || {
        let (mut cell, host, _) = detach_due();
        ticks_until(&mut cell, |cell| is_gone(cell, host));
        returns(&mut cell, host);
        (cell, host)
    };
    let (mut control, host) = returning();
    let live = |cell: &Cell| cell.volume(1).live(host).is_some();
    let ticks = ticks_until(&mut control, live);
    let (mut cell, host) = returning();
    let mut second = second_of(&cell);
    for _ in 1..ticks {
        beside(&mut cell, &mut second);
        round(&mut cell);
    }
    (cell, second, host)
}

/// Fills shard 1's volume record up to one free row with entries that no attach may remove.
fn fills(cell: &Cell) {
    plant_record(cell, cell.shard(1).active, |held| {
        for n in 40.. {
            for kind in [EventKind::Ended, EventKind::Gone] {
                if held.events.len() == MAX_EVENTS - 1 {
                    return;
                }
                let host = crate::failover::sim::host(n);
                let seq = held.push(EventKind::Attach, host, ERA).unwrap();
                let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
                let entry = entry.unwrap();
                (entry.kind, entry.instance) = (kind, Some(instance(n)));
            }
        }
    });
}

#[test]
fn a_host_whose_instance_listed_ahead_of_its_attach_request_takes_no_role_inside_the_settle() {
    let each = [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, false, true),
    ];
    for road in ROADS {
        for (restarts, unread, full) in each {
            let case = format!("{road:?} restarts {restarts} unread {unread} full {full}");
            let (mut cell, mut second, host) = entry_due_on_this_tick();
            if full {
                fills(&cell);
            }
            let survey = cell.survey();
            assert!(survey.plan().steps.iter().any(entry_of(host)), "{case}");
            let active = cell.shard(1).active;
            cell.fixture.world.attach(active, instance(host.get()));
            let lingers = DetachFault::Lingers;
            let late = detaches_beside(&mut cell, &mut second, lingers, host);
            cell.actuate(&survey);
            assert!(cell.volume(1).live(host).is_some(), "{case}: the entry");
            let held = cell.volume(1);
            let mut own = held.events.iter().filter(|entry| entry.host == host);
            let kept = own.any(|entry| entry.kind == EventKind::Gone);
            assert_eq!(kept, !full, "{case}: the entry of the attachment before");
            cell.after_actuate();
            assert!(cell.volume(1).enrolled(host).is_some(), "{case}");
            if restarts {
                cell.restart();
            }
            if unread {
                cell.fixture.world.faults.volumes = true;
                round(&mut cell);
                cell.fixture.world.faults.volumes = false;
            }
            becomes_owner(&mut cell, host, road, Some(late), &case);
        }
    }
}

#[test]
fn a_candidate_on_a_full_record_takes_its_role_on_the_next_tick_and_behind_a_start_once_the_settle_ends()
 {
    for restarts in [false, true] {
        let (mut cell, _, host) = entry_due_on_this_tick();
        fills(&cell);
        for _ in 0..2 {
            round(&mut cell);
        }
        assert!(cell.volume(1).enrolled(host).is_some());
        assert_eq!(cell.shard(1).standby, None);
        if restarts {
            cell.restart();
        }
        let from = cell.now_us;
        ticks_until(&mut cell, |cell| cell.shard(1).standby == Some(host));
        let waited = cell.now_us - TICK_US - from;
        let wait = if restarts { TICK_US + SPAN_US } else { 0 };
        assert_eq!(waited, wait, "restarts {restarts}");
        cell.clean();
    }
}

#[test]
fn a_restarted_loop_names_no_enrolled_host_that_returned_before_the_settle_behind_its_surveys() {
    let (mut cell, _, host) = entry_due_on_this_tick();
    for _ in 0..2 {
        round(&mut cell);
    }
    assert!(cell.volume(1).enrolled(host).is_some());
    assert_eq!(cell.shard(1).standby, None);
    let mut running = cell;
    round(&mut running);
    assert_eq!(
        running.shard(1).standby,
        Some(host),
        "the loop that wrote it"
    );
    let (mut cell, _, host) = entry_due_on_this_tick();
    for _ in 0..2 {
        round(&mut cell);
    }
    cell.restart();
    let started_us = cell.now_us;
    ticks_until(&mut cell, |cell| cell.shard(1).standby == Some(host));
    assert_eq!(cell.now_us - TICK_US, started_us + TICK_US + SPAN_US);
}

fn plants_gone(cell: &Cell, host: Host) {
    let bound = instance(host.get());
    plant_record(cell, cell.shard(1).active, |held| {
        plant_gone(held, host, bound);
    });
}

fn sheds(cell: &Cell, host: Host) {
    plant_record(cell, cell.shard(1).active, |held| {
        held.events.retain(|event| event.host != host);
    });
    assert_eq!(cell.volume(1).latest(host), None);
}

#[test]
fn an_entry_that_the_record_sheds_between_two_surveys_holds_its_host_back() {
    for known in [true, false] {
        let case = format!("the entry read by the survey before {known}");
        let (mut cell, host) = match known {
            true => {
                let (mut cell, host, _) = detach_due();
                takes_device(&mut cell, host);
                round(&mut cell);
                assert_eq!(latest(&cell.volume(1), host), Some(EventKind::Ended));
                (cell, host)
            }
            false => {
                let mut cell = Cell::new(6, 1);
                let host = free_host(&cell, &[]);
                for _ in 0..2 * SPAN_US / TICK_US {
                    cell.survey();
                    cell.now_us += TICK_US;
                }
                plants_gone(&cell, host);
                (cell, host)
            }
        };
        sheds(&cell, host);
        assert!(!cell.volume(1).uncompacted(), "{case}");
        returns(&mut cell, host);
        let found_us = cell.now_us;
        let recorded_us = entry_us(&mut cell, host);
        assert_eq!(recorded_us, found_us + TICK_US + SPAN_US, "{case}");
    }
}

#[test]
fn a_host_that_came_and_went_behind_the_survey_takes_no_entry_from_its_plan() {
    let (mut cell, _, host) = entry_due_on_this_tick();
    let survey = cell.survey();
    assert!(survey.plan().steps.iter().any(entry_of(host)));
    let before = cell.volume(1).next;
    plants_gone(&cell, host);
    let outcomes = cell.actuate(&survey);
    let own = outcomes.iter().find(|of| entry_of(host)(&of.step)).unwrap();
    assert_eq!(own.verdict, Verdict::Wait(Reason::Moved));
    assert_eq!(cell.volume(1).live(host), None);
    assert_eq!(cell.volume(1).next, before + 1);
    cell.after_actuate();
    let found_us = cell.now_us;
    let recorded_us = entry_us(&mut cell, host);
    assert_eq!(recorded_us, found_us + TICK_US + SPAN_US);
}

#[test]
fn a_gone_write_inside_a_survey_that_stands_still_counts_from_the_next_survey() {
    let (mut cell, host, _) = detach_due();
    takes_device(&mut cell, host);
    round(&mut cell);
    let store = cell.store().clone();
    let active = cell.shard(1).active;
    let writes: Peer = Box::new(move || {
        plant_stored(&store, active, |held| {
            let entry = held.events.iter_mut().find(|event| event.host == host);
            entry.unwrap().kind = EventKind::Gone;
        });
    });
    cell.faults.borrow_mut().before = Some((Key::Volume(active), writes));
    returns(&mut cell, host);
    cell.survey();
    assert!(is_gone(&cell, host), "inside the survey");
    cell.now_us += SPAN_US;
    let next_us = cell.now_us;
    assert_eq!(entry_us(&mut cell, host), next_us + SPAN_US);
}

#[test]
fn a_first_entry_goes_out_on_the_tick_behind_its_slot_and_a_returning_host_s_behind_the_settle() {
    let mut cell = Cell::new(6, 1);
    let survey = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    let reserved_us = cell.now_us;
    cell.actuate(&survey);
    cell.after_actuate();
    let slot = census_of(cell.store()).unwrap().slot(shard(1)).unwrap();
    let first_us = entry_us(&mut cell, slot.host);
    assert_eq!(first_us, reserved_us + TICK_US, "a first attach");
    let (mut cell, host, _) = detach_due();
    ticks_until(&mut cell, |cell| is_gone(cell, host));
    let gone_us = cell.now_us - TICK_US;
    returns(&mut cell, host);
    let again_us = entry_us(&mut cell, host);
    assert_eq!(
        again_us,
        gone_us + 2 * TICK_US + SPAN_US,
        "a returning host"
    );
    let (mut cell, host, _) = detach_due_with_a_slot_that_keeps();
    ticks_until(&mut cell, |cell| is_gone(cell, host));
    for _ in 0..SPAN_US / TICK_US + 1 {
        round(&mut cell);
    }
    returns(&mut cell, host);
    let back_us = cell.now_us;
    let kept = census_of(cell.store()).unwrap().slot(shard(1)).unwrap();
    assert_eq!(kept.host, host, "its slot stands");
    let later_us = entry_us(&mut cell, host);
    assert_eq!(later_us, back_us, "a host that was away longer");
}

#[test]
fn a_host_that_a_lost_volume_bound_takes_its_first_entry_on_the_next_volume_with_no_wait() {
    let (mut cell, lost, standby) = barrier_due();
    let next = cell.shard(1).spare.unwrap().1;
    let others = (1..=cell.fixture.hosts).filter_map(Host::new);
    let others = others.filter(|other| ![next, standby].contains(other));
    others.for_each(|other| cell.drain(other));
    ticks_until(&mut cell, |cell| flipped(cell, &lost));
    serves_first(&cell);
    let served_us = cell.now_us;
    assert_eq!(cell.volume(1).latest(standby), None, "no entry there");
    let first_us = entry_us(&mut cell, standby);
    assert_eq!(first_us, served_us + TICK_US, "behind its slot");
}

/// Each loss of an owner's host adds the next standby's entry and a mark, so seven losses fill the record.
#[test]
fn a_record_filled_by_the_losses_of_its_owners_hosts_still_takes_a_standby_a_mark_and_a_flip() {
    use crate::failover::zone_loop::evidence::InstanceState;
    for losses in [7, 24] {
        let mut cell = Cell::with(6, 1, true, bounds());
        cell.fixture.waiting = true;
        for loss in 1..=losses {
            let owner = cell.shard(1).owner;
            settles(&mut cell, &format!("ahead of loss {loss}"));
            cell.lose(owner.get());
            ticks_until(&mut cell, |cell| cell.shard(1).owner != owner);
            let mut instances = cell.fixture.world.instances.iter_mut();
            let own = instances.find(|listed| listed.instance == instance(owner.get()));
            own.unwrap().state = InstanceState::Running;
            cell.silent.retain(|&host| host != owner.get());
        }
        settles(&mut cell, "behind the losses");
        assert_eq!(cell.volume(1).events.len(), MAX_EVENTS, "{losses} losses");
        let lost = cell.shard(1);
        cell.fixture.world.volume(lost.active, error());
        ticks_until(&mut cell, |cell| flipped(cell, &lost));
        cell.clean();
    }
}
