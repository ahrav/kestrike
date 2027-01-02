//! Takeover requires fence marks for every displaced host of the active volume: the owner, a host whose attach
//! ended with its pair recorded, and an attached host distinct from the standby named in the shard record.

use std::cell::RefCell;

use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::Pair;
use crate::failover::fresh::tests::registrant;
use crate::failover::identity::Exhid;
use crate::failover::records::{ERA, EventKind, Host, Unmarked};
use crate::failover::restart::{Driver, Failed};
use crate::failover::retire::Target;
use crate::failover::takeover::{self, Check, Takeover};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::storage::LineagePreempt;
use crate::storage::store::Client;
use crate::storage::store::sim::MemLog;

use super::actuate::{Cell, plant_volume, shard};
use super::directory::instance;
use super::takeover_detach::{
    Roles, Table, invalidate, lands, lists, local_of, plane, restart_of, seeded, take_over,
};
use super::takeover_fence::{
    FRESH_US, TICKS, advanced_end, alarmed, attachments, detach_calls, fenced_cell, fill_to,
    first_at, free_host, nominated_tick, nomination, owner_step, requested, run, ticks_to,
    waiting_end,
};
use super::world::DetachFault;

pub(super) fn attach(cell: &mut Cell, host: Host) -> Pair {
    let bound = instance(host.get());
    plant_volume(cell, 1, |held| {
        let seq = held.push(EventKind::Attach, host, ERA);
        let entry = held.events.iter_mut().find(|entry| Some(entry.seq) == seq);
        entry.unwrap().instance = Some(bound);
    });
    attachments(cell).push(bound.as_str().to_owned());
    cell.enroll_listed();
    cell.volume(1).enrolled(host).expect("the planted pair")
}

fn end(cell: &Cell, host: Host) {
    plant_volume(cell, 1, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
        entry.unwrap().kind = EventKind::Ended;
    });
}

fn holders(table: &RefCell<Table>) -> Vec<Pair> {
    let table = table.borrow();
    let holding = table.entries.iter().filter(|entry| entry.holder);
    holding.map(|entry| entry.pair).collect()
}

#[test]
fn the_fence_marks_the_owner_an_ended_holder_and_an_attached_standby_before_the_successor_s_cas() {
    let (mut cell, roles, table, local) = seeded();
    let Roles {
        record,
        owner,
        standby,
        volume,
        a_pair,
        c_pair,
    } = roles;
    let settle = cell.bounds.config().detach_settle_us;
    let earlier = free_host(&cell, &[]);
    let other = free_host(&cell, &[earlier]);
    let x_pair = attach(&mut cell, earlier);
    end(&cell, earlier);
    let y_pair = attach(&mut cell, other);
    *table.borrow_mut() = Table {
        entries: vec![
            registrant(x_pair, 1, true),
            registrant(a_pair, 2, false),
            registrant(c_pair, 3, false),
            registrant(y_pair, 4, false),
        ],
        rtype: 2,
    };
    cell.drops = false;
    cell.lose(owner.get());
    let lingers = vec![DetachFault::Lingers; 64];
    cell.fixture.world.faults.detach.extend(lingers);
    let displaced = [owner, earlier, other];
    let fenced = |cell: &Cell| displaced.map(|host| cell.volume(1).fenced(host));
    let mut seen = Vec::new();
    let mut marks = [None; 3];
    let mut behind = 0;
    for _ in 0..TICKS {
        let now = fenced(&cell);
        if now == [true; 3] {
            break;
        }
        let refused = take_over(&cell, &table, (standby, c_pair), &local).unwrap_err();
        assert_eq!(
            (refused.check, refused.recovery),
            (Check::Unfenced, None),
            "{now:?}"
        );
        assert_eq!(cell.shard(1), record, "no compare-and-swap at {now:?}");
        behind += usize::from(now == [true, true, false]);
        let landed = match behind {
            0..3 => vec![owner, earlier],
            _ => displaced.to_vec(),
        };
        for host in landed {
            if detach_calls(&cell, host) > 0 && lists(&cell, volume, host) {
                cell.fixture.world.detach(volume, instance(host.get()));
            }
        }
        let at = cell.now_us;
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        seen.push((at, outcomes));
        let marked = fenced(&cell);
        for (mark, _) in marks.iter_mut().zip(marked).filter(|(_, fenced)| *fenced) {
            mark.get_or_insert(at);
        }
    }
    assert_eq!(fenced(&cell), [true; 3], "no fence within {TICKS} ticks");
    assert!(behind >= 3, "Y stayed attached behind A's and X's marks");
    for (host, mark) in displaced.into_iter().zip(marks) {
        let mark = mark.expect("a mark");
        let requests = seen
            .iter()
            .filter(|(at, outcomes)| *at < mark && outcomes.iter().any(requested(host)));
        let last = requests.map(|(at, _)| *at).max().expect("a detach request");
        assert!(
            mark >= last + 2 * settle,
            "{host:?}: the mark at {mark}, its last detach request at {last}"
        );
        assert!(!lists(&cell, volume, host), "{host:?} is listed");
    }
    let repeats = seen
        .iter()
        .filter(|(_, outcomes)| outcomes.iter().any(requested(other)));
    assert!(repeats.count() > 1, "Y's detach was requested once");
    for host in [owner, other] {
        let end = first_at(&seen, advanced_end(host)).expect("an End");
        let detach = first_at(&seen, requested(host)).unwrap();
        assert!(
            end < detach,
            "{host:?}: the End at {end}, the detach at {detach}"
        );
    }
    let done = take_over(&cell, &table, (standby, c_pair), &local).expect("C's takeover");
    assert_eq!(cell.shard(1).owner, standby);
    assert_eq!(holders(&table), [c_pair], "the preempt named X's key");
    let registered: Vec<Pair> = table.borrow().entries.iter().map(|e| e.pair).collect();
    assert_eq!(
        registered,
        [a_pair, c_pair, y_pair],
        "the preempt removed X's registration alone"
    );
    assert!(invalidate(&cell, done), "C's INVALIDATE is acknowledged");
    table
        .borrow_mut()
        .entries
        .retain(|entry| entry.pair != c_pair);
    table.borrow_mut().rtype = 0;
    assert!(
        !lands(&cell, &table.borrow(), volume, (earlier, x_pair)),
        "X's medium command lands with no reservation standing"
    );
    cell.clean();
}

struct Stopped;

impl takeover::Device for Stopped {
    fn start(&mut self) -> Result<(), Driver> {
        Err(Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        unreachable!("the start refused")
    }

    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        unreachable!("the start refused")
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        unreachable!("the start refused")
    }

    fn register(&mut self, _: Pair) -> Result<(), Failed> {
        unreachable!("the start refused")
    }

    fn preempt(&mut self, _: LineagePreempt) -> Result<(), Failed> {
        unreachable!("the start refused")
    }
}

#[test]
fn behind_a_successor_that_stops_after_its_cas_the_loop_designates_a_fresh_host_whose_takeover_serves()
 {
    let (mut cell, roles, table, local) = seeded();
    let Roles {
        owner,
        standby,
        volume,
        c_pair,
        ..
    } = roles;
    let third = free_host(&cell, &[]);
    let b_pair = attach(&mut cell, third);
    table
        .borrow_mut()
        .entries
        .push(registrant(b_pair, 3, false));
    cell.drops = false;
    cell.lose(owner.get());
    let both = |cell: &Cell| cell.volume(1).fenced(owner) && cell.volume(1).fenced(third);
    run(&mut cell, Some(standby), TICKS, both);
    assert!(both(&cell), "no fence within {TICKS} ticks");
    let witness = Revalidated {
        shard: shard(1),
        target: Target::of(&cell.shard(1)),
        until_us: u64::MAX,
    };
    let mut client = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    let stopping = Takeover::nominated(
        restart_of(&cell, standby),
        &witness,
        0,
        takeover::tests::UNREAD,
    )
    .unwrap();
    let refused = stopping.run(&mut client, &local, &mut Stopped).unwrap_err();
    assert_eq!(refused.check, Check::Driver(Driver::LiveQueues));
    assert_eq!(
        cell.shard(1).owner,
        standby,
        "C's compare-and-swap committed"
    );
    cell.lose(standby.get());
    let attached = [owner, standby, third];
    let designated = |cell: &Cell| {
        let named = cell.shard(1).standby;
        named.is_some_and(|named| cell.volume(1).enrolled(named).is_some())
    };
    cell.run_until(TICKS, designated);
    let fresh = cell.shard(1).standby.unwrap();
    assert!(!attached.contains(&fresh), "{fresh:?} held an entry");
    let d_pair = cell.volume(1).enrolled(fresh).unwrap();
    let local = local_of(fresh, volume, d_pair);
    run(&mut cell, Some(fresh), TICKS, |cell| {
        cell.volume(1).fenced(standby)
    });
    let done =
        take_over(&cell, &table, (fresh, d_pair), &local).expect("the fresh host's takeover");
    assert_eq!(cell.shard(1).owner, fresh);
    assert_eq!(holders(&table), [d_pair], "the preempt named A's key");
    let registered: Vec<Pair> = table.borrow().entries.iter().map(|e| e.pair).collect();
    assert_eq!(
        registered,
        [c_pair, b_pair, d_pair],
        "the preempt removed A's registration alone"
    );
    assert!(
        invalidate(&cell, done),
        "the fresh host's INVALIDATE is acknowledged"
    );
    cell.clean();
}

fn planted(cell: &Cell, host: Host, kind: EventKind, bound: Option<Host>) -> u32 {
    let mut planted = None;
    plant_volume(cell, 1, |held| {
        let seq = held.push(EventKind::Attach, host, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (kind, bound.map(|bound| instance(bound.get())));
        planted = Some(seq);
    });
    planted.unwrap()
}

fn past_the_bound(cell: &mut Cell, standby: Host) -> Vec<(u64, Vec<Outcome>)> {
    let until = cell.now_us + 2 * cell.bounds.fence_us();
    run(cell, Some(standby), TICKS, |cell| cell.now_us > until)
}

fn binding_then_fence(cell: &Cell, seen: &[(u64, Vec<Outcome>)], host: Host) {
    let (fence_us, tick) = (cell.bounds.fence_us(), cell.bounds.config().tick_us);
    let binding = first_at(seen, alarmed(host, Reason::Binding)).expect("the Binding alarm");
    let fence = first_at(seen, alarmed(host, Reason::Fence)).expect("the Fence alarm");
    assert!(
        fence >= binding + fence_us && fence <= binding + fence_us + 2 * tick,
        "Fence at {fence}, Binding at {binding}"
    );
    let both = |outcomes: &Vec<Outcome>| {
        let of = |reason| outcomes.iter().any(alarmed(host, reason));
        !of(Reason::Fence) || of(Reason::Binding)
    };
    assert!(seen.iter().all(|(_, outcomes)| both(outcomes)));
    let lines = |outcomes: &[Outcome]| {
        let of = outcomes
            .iter()
            .filter(|held| alarmed(host, Reason::Binding)(held));
        of.count()
    };
    assert!(seen.iter().all(|(_, outcomes)| lines(outcomes) <= 1));
    assert!(!cell.volume(1).fenced(host));
}

#[test]
fn a_displaced_host_on_the_standby_s_instance_alarms_binding_and_fence_from_the_bound() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    let seq = planted(&cell, third, EventKind::Attach, Some(standby));
    let seen = past_the_bound(&mut cell, standby);
    binding_then_fence(&cell, &seen, third);
    assert_eq!(cell.volume(1).live(third), Some(seq));
    assert_eq!(detach_calls(&cell, standby), 0);
    assert!(
        cell.volume(1).live(owner).is_some() && detach_calls(&cell, owner) == 0,
        "the owner stays attached beside a host the fence cannot end"
    );
    plant_volume(&cell, 1, |held| {
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = Some(instance(third.get()));
    });
    attachments(&mut cell).push(instance(third.get()).as_str().to_owned());
    let both = |cell: &Cell| cell.volume(1).fenced(owner) && cell.volume(1).fenced(third);
    run(&mut cell, Some(standby), TICKS, both);
    assert!(both(&cell), "the fence ends both once the binding is clear");
    cell.clean();
}

#[test]
fn a_displaced_host_whose_end_has_no_instance_to_bind_alarms_binding_and_fence_from_the_bound() {
    let (mut cell, _) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    let fourth = free_host(&cell, &[third]);
    let seq = planted(&cell, third, EventKind::Attach, None);
    planted(&cell, fourth, EventKind::Ended, Some(third));
    let owner = cell.shard(1).owner;
    let seen = past_the_bound(&mut cell, standby);
    binding_then_fence(&cell, &seen, third);
    assert_eq!(cell.volume(1).live(third), Some(seq));
    assert_eq!(detach_calls(&cell, third), 0);
    assert!(cell.volume(1).live(owner).is_some() && detach_calls(&cell, owner) == 0);
    cell.clean();
}

#[test]
fn a_displaced_host_whose_row_its_report_contradicts_keeps_the_owner_attached_under_the_fence_s_alarm()
 {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    let seq = planted(&cell, third, EventKind::Attach, None);
    cell.fixture.stated.insert(third.get(), instance(99));
    let end = |host: Host| Step::End {
        shard: shard(1),
        host,
        fenced: true,
    };
    let own = cell.volume(1).live(owner);
    let (start, bound) = (cell.now_us, cell.bounds.fence_us());
    let tick = cell.bounds.config().tick_us;
    let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
    let plan = survey.plan();
    assert!(!plan.steps.contains(&end(owner)), "{:?}", plan.steps);
    assert!(!plan.steps.contains(&end(third)), "{:?}", plan.steps);
    assert!(plan.awaited.contains(&end(owner)), "{:?}", plan.awaited);
    assert!(
        plan.mismatched.contains(&end(third)),
        "{:?}",
        plan.mismatched
    );
    let seen = past_the_bound(&mut cell, standby);
    let outcomes = || seen.iter().flat_map(|(_, outcomes)| outcomes);
    assert!(!outcomes().any(advanced_end(owner)));
    assert!(!outcomes().any(advanced_end(third)));
    let named =
        |of: &Outcome| of.step == end(third) && of.verdict == Verdict::Alarm(Reason::RowMismatch);
    assert!(outcomes().any(named), "no line names the third host's End");
    let fence = first_at(&seen, alarmed(owner, Reason::Fence));
    let fence = fence.expect("the owner's Fence alarm");
    assert!(fence + tick >= start + bound, "{fence} from {start}");
    assert!(fence <= start + bound + 3 * tick, "{fence} from {start}");
    let held = cell.volume(1);
    assert_eq!((held.live(owner), held.live(third)), (own, Some(seq)));
    assert_eq!(held.event(seq).unwrap().instance, None);
    assert_eq!(detach_calls(&cell, owner), 0);
    cell.fixture
        .stated
        .insert(third.get(), instance(third.get()));
    let ended = |cell: &Cell| cell.volume(1).live(owner).is_none();
    let seen = run(&mut cell, Some(standby), TICKS, ended);
    assert!(first_at(&seen, advanced_end(owner)).is_some());
}

#[test]
fn a_standby_that_states_a_marked_host_s_listed_instance_keeps_the_owner_attached_until_the_listing_omits_it()
 {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    planted(&cell, third, EventKind::Ended, Some(third));
    plant_volume(&cell, 1, |held| {
        held.push(EventKind::Detach, third, ERA).unwrap();
    });
    let shown = instance(third.get());
    let marked = cell.volume(1).marked(third).map(|(_, bound)| bound);
    assert_eq!(marked, Some(shown));
    attachments(&mut cell).push(shown.as_str().to_owned());
    cell.fixture.stated.insert(standby.get(), shown);
    let end = Step::End {
        shard: shard(1),
        host: owner,
        fenced: true,
    };
    let (own, mut awaited) = (cell.volume(1).live(owner), 0);
    for _ in 0..40 {
        let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        let plan = survey.plan();
        assert!(!plan.steps.contains(&end), "{:?}", plan.steps);
        assert!(!outcomes.iter().any(advanced_end(owner)), "{outcomes:?}");
        awaited += usize::from(plan.awaited.contains(&end));
    }
    assert!(awaited >= 30, "{awaited} surveys name the owner's wait");
    assert_eq!(cell.volume(1).live(owner), own);
    assert_eq!(detach_calls(&cell, owner), 0);
    let listed = cell.listed(1);
    assert!(listed.iter().any(|id| id == shown.as_str()), "{listed:?}");
    attachments(&mut cell).retain(|id| id != shown.as_str());
    let ended = |cell: &Cell| cell.volume(1).live(owner).is_none();
    let seen = run(&mut cell, Some(standby), TICKS, ended);
    assert!(first_at(&seen, advanced_end(owner)).is_some());
}

#[test]
fn an_entry_that_takes_no_mark_alarms_fence_by_its_host_while_the_fence_runs() {
    for row in [
        "an ended entry with no instance",
        "a detach after a pinned attach",
        "a force-detach after a pinned attach",
    ] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        plant_volume(&cell, 1, |held| {
            let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
            let entry = entry.unwrap();
            entry.instance = None;
            match row {
                "an ended entry with no instance" => entry.kind = EventKind::Ended,
                "a detach after a pinned attach" => {
                    held.push(EventKind::Detach, third, ERA).unwrap();
                }
                _ => {
                    held.push(EventKind::Force, third, ERA).unwrap();
                }
            }
        });
        let before = cell.volume(1);
        let quiet = run(&mut cell, None, 20, |_| false);
        let stepped = first_at(&quiet, owner_step(third));
        assert_eq!(stepped, None, "{row}: {quiet:?}");
        let seen = run(&mut cell, Some(standby), 40, |_| false);
        assert!(
            cell.volume(1).live(owner).is_some() && detach_calls(&cell, owner) == 0,
            "{row}: the owner stays attached beside an entry that takes no mark"
        );
        let release = |outcome: &Outcome| {
            matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == third)
                && outcome.verdict == Verdict::Alarm(Reason::Fence)
        };
        let nominated = seen.iter().filter(|(_, outcomes)| !outcomes.is_empty());
        assert!(
            nominated.clone().count() > 0
                && nominated
                    .clone()
                    .all(|(_, outcomes)| outcomes.iter().any(release)),
            "{row}: {seen:?}"
        );
        let held = cell.volume(1);
        let own = |record: &crate::failover::records::VolumeRecord| {
            let events = record.events.iter().filter(|event| event.host == third);
            events.copied().collect::<Vec<_>>()
        };
        assert_eq!(own(&held), own(&before), "{row}");
        assert_eq!(detach_calls(&cell, third), 0, "{row}");
        assert!(!held.fenced(third), "{row}");
        assert_eq!(
            held.fenced_beside(standby),
            Err(Unmarked::Host(owner)),
            "{row}"
        );
        cell.clean();
    }
}

pub(super) fn marked_owner() -> (Cell, Host, Host) {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.drops = false;
    cell.lose(owner.get());
    run(&mut cell, Some(standby), TICKS, |cell| {
        cell.volume(1).fenced(owner)
    });
    assert!(cell.volume(1).fenced(owner), "no mark within {TICKS} ticks");
    (cell, owner, standby)
}

#[test]
fn a_stray_attachment_keeps_a_second_displaced_host_live_under_its_end_s_foreign_alarm() {
    let (mut cell, _, standby) = marked_owner();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    let stray = instance(9).as_str().to_owned();
    attachments(&mut cell).push(stray.clone());
    let seen = run(&mut cell, Some(standby), 20, |_| false);
    let outcomes: Vec<&Outcome> = seen.iter().flat_map(|(_, outcomes)| outcomes).collect();
    assert!(
        !outcomes.iter().any(|outcome| advanced_end(third)(outcome)),
        "{outcomes:?}"
    );
    let stopped = |outcome: &&Outcome| {
        matches!(outcome.step, Step::End { host, .. } if host == third)
            && outcome.verdict == Verdict::Alarm(Reason::Foreign)
    };
    assert!(outcomes.iter().any(stopped), "{outcomes:?}");
    assert!(cell.volume(1).live(third).is_some());
    assert_eq!(detach_calls(&cell, third), 0);
    attachments(&mut cell).retain(|id| *id != stray);
    let seen = run(&mut cell, Some(standby), TICKS, |cell| {
        cell.volume(1).fenced(third)
    });
    assert!(cell.volume(1).fenced(third), "no mark within {TICKS} ticks");
    let end = first_at(&seen, advanced_end(third)).unwrap();
    let detach = first_at(&seen, requested(third)).unwrap();
    assert!(end < detach, "the End at {end}, the detach at {detach}");
    cell.clean();
}

#[test]
fn a_listed_instance_no_entry_binds_holds_a_second_displaced_host_s_mark_under_foreign() {
    for paired in [true, false] {
        let (mut cell, _, standby) = marked_owner();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        if !paired {
            cell.unenrolled.push(third.get());
            plant_volume(&cell, 1, |held| {
                held.pairs.retain(|pair| pair.host != third)
            });
        }
        let volume = cell.shard(1).active;
        let detached = |cell: &Cell| detach_calls(cell, third) > 0 && !lists(cell, volume, third);
        run(&mut cell, Some(standby), TICKS, detached);
        assert!(detached(&cell), "no detach within {TICKS} ticks");
        let stray = instance(9).as_str().to_owned();
        attachments(&mut cell).push(stray.clone());
        let config = cell.bounds.config();
        let until = cell.now_us + 2 * config.detach_settle_us + 3 * config.tick_us;
        let seen = run(&mut cell, Some(standby), TICKS, |cell| cell.now_us > until);
        let foreign = |outcome: &Outcome| {
            matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == third)
                && outcome.verdict == Verdict::Alarm(Reason::Foreign)
        };
        assert!(first_at(&seen, foreign).is_some(), "{seen:?}");
        assert!(!cell.volume(1).fenced(third), "a mark beside the stray");
        attachments(&mut cell).retain(|id| *id != stray);
        run(&mut cell, Some(standby), TICKS, |cell| {
            cell.volume(1).fenced(third)
        });
        assert!(cell.volume(1).fenced(third), "no mark within {TICKS} ticks");
        assert_eq!(detach_calls(&cell, third), 1);
        cell.clean();
    }
}

#[test]
fn a_record_with_room_for_one_mark_ends_neither_of_two_displaced_hosts() {
    use crate::failover::records::MAX_EVENTS;
    for (free, room) in [(1, false), (2, true)] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        fill_to(&cell, free_host(&cell, &[third]), MAX_EVENTS - free);
        let ticks = if room { TICKS } else { 20 };
        let seen = run(&mut cell, Some(standby), ticks, |cell| {
            room && cell.volume(1).fenced(owner) && cell.volume(1).fenced(third)
        });
        let held = cell.volume(1);
        for host in [owner, third] {
            let capped = first_at(&seen, alarmed(host, Reason::EntryCap)).is_some();
            let ended = first_at(&seen, advanced_end(host)).is_some();
            assert_eq!((capped, ended), (!room, room), "{free} free: {host:?}");
            assert_eq!(held.live(host).is_some(), !room, "{free} free: {host:?}");
            assert_eq!(held.fenced(host), room, "{free} free: {host:?}");
            assert_eq!(detach_calls(&cell, host), usize::from(room), "{free} free");
        }
        cell.clean();
    }
}

#[test]
fn an_unenrolled_displaced_host_ends_under_the_fence_and_is_released_to_gone() {
    let (mut cell, _, standby) = marked_owner();
    let third = free_host(&cell, &[]);
    cell.unenrolled.push(third.get());
    let seq = planted(&cell, third, EventKind::Attach, Some(third));
    attachments(&mut cell).push(instance(third.get()).as_str().to_owned());
    let gone = |cell: &Cell| {
        let held = cell.volume(1);
        held.latest(third).map(|(_, entry)| entry.kind) == Some(EventKind::Gone)
    };
    let (start, tick) = (cell.now_us, cell.bounds.config().tick_us);
    let seen = run(&mut cell, Some(standby), TICKS, gone);
    assert!(gone(&cell), "no release within {TICKS} ticks");
    let held = cell.volume(1);
    assert_eq!(held.latest(third).map(|(at, _)| at), Some(seq), "no mark");
    assert!(!held.records_pair_of(third));
    let end = first_at(&seen, advanced_end(third)).expect("the End");
    assert!(
        end < start + 2 * tick,
        "the End at {end} follows the nomination at {start} by more than two ticks"
    );
    let detach = first_at(&seen, requested(third)).expect("the detach");
    let settle = cell.bounds.config().detach_settle_us;
    assert!(end < detach && cell.now_us >= detach + 2 * settle);
    assert_eq!(detach_calls(&cell, third), 1);
    assert_eq!(held.fenced_beside(standby), Ok(()));
    cell.clean();
}

#[test]
fn a_gone_mark_refused_at_its_newest_listing_under_a_statement_returns_its_write_and_keeps_its_first_listing()
 {
    let scene = || {
        let (cell, _, standby) = marked_owner();
        let third = free_host(&cell, &[]);
        let fourth = free_host(&cell, &[third]);
        let seq = planted(&cell, third, EventKind::Ended, Some(third));
        planted(&cell, fourth, EventKind::Ended, None);
        (cell, standby, third, fourth, seq)
    };
    let (mut twin, standby, third, fourth, seq) = scene();
    twin.fixture.stated.insert(fourth.get(), instance(99));
    let active = twin.shard(1).active;
    let kept = (shard(1), active, seq);
    let release = Step::ReleaseAttach {
        shard: shard(1),
        host: third,
    };
    let read = |outcomes: &[Outcome]| {
        let mut found = outcomes.iter().filter(|of| of.step == release);
        found.next().map(|of| of.verdict)
    };
    let mut waits = 0;
    loop {
        let (_, outcomes) = nominated_tick(&mut twin, standby, FRESH_US);
        if read(&outcomes) == Some(Verdict::Advance) {
            break;
        }
        waits += 1;
        assert!(waits < TICKS, "the twin writes no gone mark");
    }
    let (mut cell, ..) = scene();
    cell.fixture.stated.insert(fourth.get(), instance(99));
    for _ in 0..waits {
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        assert_ne!(read(&outcomes), Some(Verdict::Advance));
    }
    assert!(cell.zone.clean.contains_key(&kept), "no first listing");
    let entry = nomination(&cell, FRESH_US);
    let survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    let view = survey.observation().zone.as_ref().ok().unwrap();
    let stating = view.hosts.iter().find(|view| view.entry.host == fourth);
    assert_eq!(stating.unwrap().stated, Some(instance(99)));
    let plan = survey.plan();
    assert!(plan.steps.contains(&release), "{:?}", plan.steps);
    assert!(!plan.mismatched.contains(&release), "{:?}", plan.mismatched);
    cell.fixture.world.attach(active, instance(fourth.get()));
    let before = cell.volume(1);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let refused = Some(Verdict::Alarm(Reason::RowMismatch));
    assert_eq!(read(&outcomes), refused, "{outcomes:?}");
    assert_eq!(cell.volume(1), before, "a write under the statement");
    let tried = cell.zone.tried.iter().any(|(step, ..)| *step == release);
    assert!(!tried, "the refused step kept its write");
    assert!(cell.zone.clean.contains_key(&kept), "the first listing");
    let (held, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(!held.plan().steps.contains(&release));
    assert!(held.plan().mismatched.contains(&release));
    assert_eq!(read(&outcomes), refused, "{outcomes:?}");
    assert_eq!(cell.volume(1), before);
    assert!(cell.zone.clean.contains_key(&kept));
    cell.fixture
        .stated
        .insert(fourth.get(), instance(fourth.get()));
    let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(read(&outcomes), Some(Verdict::Advance), "{outcomes:?}");
    let held = cell.volume(1);
    let latest = held.latest_entry(third).map(|(at, entry)| (at, entry.kind));
    assert_eq!(latest, Some((seq, EventKind::Gone)));
}

/// The first listing shows the instance that the directory lists for an entry that binds none. The host then states
/// another instance, and every later listing omits it.
#[test]
fn a_first_listing_that_a_later_statement_contradicts_is_taken_again_for_the_gone_mark() {
    let (mut cell, _, standby) = marked_owner();
    let third = free_host(&cell, &[]);
    let fourth = free_host(&cell, &[third]);
    let seq = planted(&cell, third, EventKind::Ended, Some(third));
    planted(&cell, fourth, EventKind::Ended, None);
    let active = cell.shard(1).active;
    cell.fixture.world.attach(active, instance(fourth.get()));
    let kept = (shard(1), active, seq);
    run(&mut cell, Some(standby), TICKS, |cell| {
        cell.zone.clean.contains_key(&kept)
    });
    let shown = instance(fourth.get()).as_str().to_owned();
    assert!(cell.zone.clean[&kept].ids().contains(&shown));
    cell.fixture.world.detach(active, instance(fourth.get()));
    cell.fixture.stated.insert(fourth.get(), instance(99));
    let from = cell.now_us;
    let config = cell.bounds.config();
    let due = from + config.tick_us + config.detach_settle_us;
    let gone = |cell: &Cell| cell.volume(1).fenced(third);
    let seen = run(&mut cell, Some(standby), 80, gone);
    assert!(gone(&cell), "no gone mark: {:?}", seen.last());
    assert_eq!(seen.last().unwrap().0, due, "stated from {from}");
    cell.clean();
}

#[test]
fn a_restarted_loop_resumes_two_displaced_hosts_from_their_ended_entries() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.drops = false;
    cell.lose(owner.get());
    let volume = cell.shard(1).active;
    let displaced = [owner, third];
    let detached = |cell: &Cell| {
        let gone = |host: Host| detach_calls(cell, host) > 0 && !lists(cell, volume, host);
        displaced.into_iter().all(gone)
    };
    run(&mut cell, Some(standby), TICKS, detached);
    assert!(detached(&cell), "no detach within {TICKS} ticks");
    let held = cell.volume(1);
    assert!(displaced.iter().all(|&host| !held.fenced(host)));
    cell.restart();
    let restarted = cell.now_us;
    let both = |cell: &Cell| displaced.iter().all(|&host| cell.volume(1).fenced(host));
    let seen = run(&mut cell, Some(standby), TICKS, both);
    assert!(both(&cell), "no mark within {TICKS} ticks");
    let settle = cell.bounds.config().detach_settle_us;
    assert!(
        cell.now_us >= restarted + 2 * settle,
        "a mark on a listing of the earlier run"
    );
    for host in displaced {
        assert!(
            first_at(&seen, advanced_end(host)).is_none(),
            "{host:?}: a second End"
        );
        assert_eq!(detach_calls(&cell, host), 1, "{host:?}");
    }
    cell.clean();
}

#[test]
fn only_a_takeover_refused_unfenced_ends_a_second_displaced_host() {
    use crate::failover::report::{RecordedRole, RecoveryKind, RecoveryOutcome, VolumeEntry};
    use crate::failover::zone_loop::evidence::waits;
    let changes: [fn(&mut VolumeEntry); 4] = [
        |entry| entry.recovery.kind = Some(RecoveryKind::Restart),
        |entry| {
            (entry.recovery.outcome, entry.recovery.check) =
                (Some(RecoveryOutcome::Completed), None);
        },
        |entry| (entry.recovery.outcome, entry.recovery.check) = (None, None),
        |entry| entry.role = Some(RecordedRole::Unrecorded),
    ];
    for (row, change) in changes.into_iter().enumerate() {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        let entry = |cell: &Cell| {
            let mut entry = nomination(cell, FRESH_US);
            change(&mut entry);
            entry
        };
        let silent = cell.bounds.standby_silent_us() / cell.bounds.config().tick_us;
        let ticks = match waits(&entry(&cell)) {
            true => 40,
            false => usize::try_from(silent).unwrap(),
        };
        let outcomes = ticks_to(&mut cell, standby, entry, ticks);
        assert_eq!(cell.shard(1).standby, Some(standby), "row {row}");
        for host in [owner, third] {
            assert!(
                !outcomes.iter().any(owner_step(host)),
                "row {row}: {outcomes:?}"
            );
            assert!(cell.volume(1).live(host).is_some(), "row {row}");
        }
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        for host in [owner, third] {
            assert!(
                outcomes.iter().any(advanced_end(host)),
                "row {row}: {outcomes:?}"
            );
        }
        cell.clean();
    }
}

#[test]
fn a_volume_record_that_names_another_shard_takes_no_step_of_two_displaced_hosts() {
    let other = crate::net::ownership::Shard::new(2).unwrap();
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    plant_volume(&cell, 1, |held| held.shard = Some(other));
    let before = cell.volume(1);
    let mut lines = Vec::new();
    for _ in 0..20 {
        let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
        let plan = survey.plan();
        let unrun = plan.unrun().map(|(step, _)| step);
        let of = |step: &Step| match *step {
            Step::End { host, .. }
            | Step::Detach { host, .. }
            | Step::ReleaseAttach { host, .. } => host == owner || host == third,
            _ => false,
        };
        lines.extend(plan.steps.iter().copied().chain(unrun).filter(of));
    }
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(cell.volume(1), before, "no volume write");
    assert_eq!(detach_calls(&cell, owner) + detach_calls(&cell, third), 0);
}

#[test]
fn a_shard_name_that_lands_between_an_end_s_two_volume_reads_ends_no_displaced_host() {
    use super::actuate::plant_stored;
    use crate::storage::store::Key;
    let other = crate::net::ownership::Shard::new(2).unwrap();
    for second in [false, true] {
        let (mut cell, owner, standby) = match second {
            true => marked_owner(),
            false => {
                let (cell, owner) = fenced_cell();
                let standby = cell.shard(1).standby.unwrap();
                (cell, owner, standby)
            }
        };
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        let host = if second { third } else { owner };
        let entry = nomination(&cell, FRESH_US);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        let end = Step::End {
            shard: shard(1),
            host,
            fenced: true,
        };
        assert!(survey.plan().steps.contains(&end), "second {second}");
        let volume = cell.shard(1).active;
        let key = Key::Volume(volume);
        let (faults, store) = (cell.faults.clone(), cell.store().clone());
        let name: Box<dyn FnOnce()> = Box::new(move || {
            plant_stored(&store, volume, |held| held.shard = Some(other));
        });
        let first: Box<dyn FnOnce()> = Box::new(move || {
            faults.borrow_mut().before = Some((key, name));
        });
        cell.faults.borrow_mut().before = Some((key, first));
        let mut named = cell.volume(1);
        named.shard = Some(other);
        let calls = detach_calls(&cell, host);
        let outcomes = cell.actuate(&survey);
        assert!(
            cell.faults.borrow().before.is_none(),
            "second {second}: one volume read"
        );
        assert_eq!(
            cell.volume(1),
            named,
            "second {second}: no volume write but the name"
        );
        let advanced =
            |outcome: &Outcome| owner_step(host)(outcome) && outcome.verdict == Verdict::Advance;
        assert!(
            !outcomes.iter().any(advanced),
            "second {second}: {outcomes:?}"
        );
        assert_eq!(detach_calls(&cell, host), calls, "second {second}");
    }
}

#[test]
fn a_replacement_that_awaits_its_flip_defers_the_end_of_a_second_displaced_host() {
    use super::replace::{flipped, lost_zone, named};
    use super::takeover_fence::fence_steps;
    use super::turns::replace_of;
    use crate::failover::zone_loop::replace::Replaced;
    let (mut cell, lost) = lost_zone();
    let owner = cell.shard(1).owner;
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.drops = false;
    named(&mut cell);
    let unlisted = instance(lost.standby.unwrap().get());
    cell.fixture.world.detach(lost.active, unlisted);
    let spare = cell.shard(1).spare.map(|(_, host)| host).unwrap();
    let mut rows = Vec::new();
    while !flipped(&cell, &lost) && rows.len() < TICKS {
        let awaits = super::takeover_fence::awaits_flip(&cell);
        let standby = cell.shard(1).standby;
        let (survey, outcomes) = match standby {
            Some(standby) => nominated_tick(&mut cell, standby, FRESH_US),
            None => cell.tick(),
        };
        let replaced = replace_of(&outcomes, 1).and_then(|outcome| outcome.replaced);
        let asked = [owner, third].map(|host| outcomes.iter().any(waiting_end(host)));
        let steps = [owner, third].map(|host| fence_steps(&survey, host));
        rows.push((steps, awaits, replaced, asked));
        if matches!(replaced, Some(Replaced::Fenced(_))) && !cell.silent.contains(&spare.get()) {
            cell.lose(spare.get());
        }
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    let abandon = (rows.iter())
        .position(|row| row.2 == Some(Replaced::Abandoned))
        .expect("the abandon");
    for (at, row) in rows.iter().enumerate().filter(|(_, row)| row.1) {
        assert_eq!(row.0, [(false, false); 2], "survey {at}: {rows:?}");
    }
    assert!(rows[..=abandon].iter().all(|row| row.1), "{rows:?}");
    assert_eq!(
        (rows[abandon + 1].0, rows[abandon + 1].3),
        ([(true, false), (false, true)], [true, false]),
        "the survey behind the abandon asks the owner's end and releases the host the attempt ended: {rows:?}"
    );
    cell.clean();
}

#[test]
fn behind_the_owner_s_mark_a_named_spare_defers_no_mark_of_a_second_displaced_host() {
    use super::replace::{lost_zone, named};
    use super::takeover_fence::{awaits_flip, fence_steps};
    let (mut cell, _) = lost_zone();
    let owner = cell.shard(1).owner;
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.drops = false;
    named(&mut cell);
    for marked in [false, true] {
        plant_volume(&cell, 1, |held| {
            for host in [owner, third] {
                let entry = held
                    .events
                    .iter_mut()
                    .rfind(|entry| entry.host == host && entry.kind != EventKind::Detach);
                let entry = entry.unwrap();
                entry.kind = EventKind::Ended;
                entry.instance = Some(instance(host.get()));
            }
            if marked {
                held.push(EventKind::Detach, owner, ERA).unwrap();
            }
        });
        attachments(&mut cell).retain(|row| {
            row != instance(owner.get()).as_str() && row != instance(third.get()).as_str()
        });
        assert!(
            awaits_flip(&cell),
            "marked {marked}: the spare awaits its flip"
        );
        let entry = nomination(&cell, FRESH_US);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert_eq!(
            fence_steps(&survey, third),
            (false, marked),
            "marked {marked}: {:?}",
            survey.plan()
        );
        assert_eq!(
            fence_steps(&survey, owner),
            (false, false),
            "marked {marked}"
        );
    }
    cell.clean();
}

#[test]
fn a_second_displaced_host_is_detached_and_marked_after_the_nomination_lapses() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.drops = false;
    let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    for host in [owner, third] {
        assert!(outcomes.iter().any(advanced_end(host)), "{outcomes:?}");
        assert_eq!(detach_calls(&cell, host), 0, "{host:?}");
    }
    let lapsed = cell.now_us;
    let both = |cell: &Cell| cell.volume(1).fenced(owner) && cell.volume(1).fenced(third);
    let seen = run(&mut cell, None, TICKS, both);
    assert!(
        both(&cell),
        "no fence within {TICKS} ticks with no nomination"
    );
    let detach = first_at(&seen, requested(third)).expect("the second host's detach");
    assert!(
        detach >= lapsed,
        "the detach at {detach}, the last nomination at {lapsed}"
    );
    let held = cell.volume(1);
    assert!(
        held.deposed(third).is_some(),
        "a mark with the pair recorded"
    );
    assert_eq!(detach_calls(&cell, third), 1);
    cell.clean();
}

#[test]
fn behind_the_owner_s_mark_a_named_spare_lets_the_second_mark_then_the_takeover_then_the_flip_land()
{
    use super::replace::{FLIP_TICKS, flipped, lost_zone, named};
    let _writer_held = crate::failover::loss::WriterHeld::set();
    let (mut cell, lost) = lost_zone();
    let owner = cell.shard(1).owner;
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.drops = false;
    named(&mut cell);
    let volume = cell.shard(1).active;
    plant_volume(&cell, 1, |held| {
        for host in [owner, third] {
            let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
            let entry = entry.unwrap();
            entry.kind = EventKind::Ended;
            entry.instance = Some(instance(host.get()));
        }
        held.push(EventKind::Detach, owner, ERA).unwrap();
    });
    attachments(&mut cell).retain(|row| row != instance(owner.get()).as_str());
    let held = cell.volume(1);
    assert!(held.fenced(owner) && !held.fenced(third));
    let seen = run(&mut cell, Some(standby), TICKS, |cell| {
        flipped(cell, &lost) || cell.volume(1).fenced(third)
    });
    assert!(
        cell.volume(1).fenced(third) && !flipped(&cell, &lost),
        "neither the second mark nor a flip within {} ticks: {:?}",
        seen.len(),
        seen.last()
    );
    let held = cell.volume(1);
    let pair = |host: Host| {
        let own = held.pairs.iter().find(|entry| entry.host == host);
        own.expect("a recorded pair").pair
    };
    let (a_pair, c_pair) = (pair(owner), pair(standby));
    let table = RefCell::new(Table {
        entries: vec![registrant(a_pair, 1, true), registrant(c_pair, 2, false)],
        rtype: 2,
    });
    let local = local_of(standby, volume, c_pair);
    take_over(&cell, &table, (standby, c_pair), &local).expect("C's takeover");
    assert_eq!(cell.shard(1).owner, standby);
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    assert_eq!(
        cell.store().0.borrow().flips,
        [lost.generation.get()],
        "one flip"
    );
    cell.clean();
}

fn ends(survey: &Survey) -> Vec<Step> {
    let steps = survey.plan().steps.iter().copied();
    steps
        .filter(|step| matches!(step, Step::End { .. }))
        .collect()
}

fn end_of(host: Host, fenced: bool) -> Step {
    Step::End {
        shard: shard(1),
        host,
        fenced,
    }
}

#[test]
fn a_draining_or_lost_third_host_ends_as_reclaim_where_the_fence_s_end_alarms_foreign() {
    for (row, drained, lost, paired) in [
        ("attached", false, false, true),
        ("draining, paired", true, false, true),
        ("lost, paired", false, true, true),
        ("draining", true, false, false),
        ("lost", false, true, false),
    ] {
        let (mut cell, _, standby) = marked_owner();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        if !paired {
            cell.unenrolled.push(third.get());
            plant_volume(&cell, 1, |held| {
                held.pairs.retain(|pair| pair.host != third)
            });
        }
        let stray = instance(9).as_str().to_owned();
        attachments(&mut cell).push(stray.clone());
        if drained {
            cell.drain(third);
        }
        if lost {
            cell.lose(third.get());
        }
        let mut seen = Vec::new();
        for _ in 0..40 {
            let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            for step in ends(&survey) {
                let run = outcomes.iter().find(|held| held.step == step).unwrap();
                seen.push((step, run.verdict));
            }
        }
        let fenced = (end_of(third, true), Verdict::Alarm(Reason::Foreign));
        let reclaimed = (end_of(third, false), Verdict::Advance);
        let split = seen.iter().position(|held| *held != fenced);
        match (drained && !paired, lost && !paired) {
            (false, false) => assert!(!seen.is_empty() && split.is_none(), "{row}: {seen:?}"),
            (true, _) => assert_eq!(seen, [reclaimed], "{row}"),
            (_, true) => {
                let split = split.expect("the lost host's End");
                assert!(split > 0, "{row}: {seen:?}");
                assert_eq!(seen[split..], [reclaimed], "{row}");
            }
        }
        assert_eq!(cell.volume(1).live(third).is_none(), !paired, "{row}");
        attachments(&mut cell).retain(|id| *id != stray);
        run(&mut cell, Some(standby), TICKS, |cell| {
            cell.volume(1).fenced(third)
        });
        assert!(cell.volume(1).fenced(third), "{row}: no mark");
        cell.clean();
    }
}

#[test]
fn a_draining_third_host_ends_on_a_record_with_no_room_for_both_marks_and_its_release_makes_the_room()
 {
    use crate::failover::records::MAX_EVENTS;
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    fill_to(&cell, free_host(&cell, &[third]), MAX_EVENTS - 1);
    cell.drain(third);
    let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(ends(&survey), [end_of(third, false)]);
    assert_eq!(survey.plan().capped, [end_of(owner, true)]);
    assert!(outcomes.iter().any(advanced_end(third)), "{outcomes:?}");
    assert!(cell.volume(1).live(owner).is_some());
    let both = |cell: &Cell| cell.volume(1).fenced(owner) && cell.volume(1).fenced(third);
    run(&mut cell, Some(standby), TICKS, both);
    assert!(both(&cell), "no fence within {TICKS} ticks");
    cell.clean();
}

#[test]
fn a_draining_third_host_ends_as_reclaim_while_a_named_spare_defers_the_fence_s_end() {
    use super::replace::{lost_zone, named};
    use super::takeover_fence::awaits_flip;
    use super::turns::replace_of;
    let (mut cell, _) = lost_zone();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    named(&mut cell);
    cell.drain(third);
    assert!(awaits_flip(&cell), "the spare awaits its flip");
    let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(ends(&survey), [end_of(third, false)]);
    assert!(outcomes.iter().any(advanced_end(third)), "{outcomes:?}");
    let replaced = replace_of(&outcomes, 1).expect("the Replace step").verdict;
    assert_ne!(replaced, Verdict::Wait(Reason::Moved));
    cell.clean();
}

#[test]
fn a_stuck_host_with_no_instance_to_bind_alarms_binding_and_fence_while_no_standby_starts_the_fence()
 {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = free_host(&cell, &[]);
    let fourth = free_host(&cell, &[third]);
    for host in 1..=6 {
        let host = crate::failover::sim::host(host);
        if ![owner, standby].contains(&host) {
            cell.drain(host);
        }
    }
    cell.unenrolled.push(standby.get());
    plant_volume(&cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != standby);
    });
    end(&cell, owner);
    planted(&cell, third, EventKind::Attach, None);
    planted(&cell, fourth, EventKind::Ended, Some(third));
    let from = cell.now_us;
    let until = from + 3 * cell.bounds.fence_us();
    let seen = run(&mut cell, None, TICKS, |cell| cell.now_us > until);
    assert_eq!(cell.shard(1).standby, Some(standby));
    assert!(cell.volume(1).enrolled(standby).is_none());
    let binding = first_at(&seen, alarmed(third, Reason::Binding)).expect("the Binding alarm");
    let fence = first_at(&seen, alarmed(third, Reason::Fence)).expect("the Fence alarm");
    let bound = from + cell.bounds.fence_us();
    let tick_us = cell.bounds.config().tick_us;
    assert!(fence + tick_us >= bound && fence <= bound + 3 * tick_us);
    assert!(until > binding + cell.bounds.fence_us());
}

#[test]
fn a_lost_third_host_that_reclaim_ended_keeps_its_pair_and_holds_the_takeover_until_its_mark() {
    let (mut cell, roles, table, local) = seeded();
    let Roles {
        record,
        owner,
        standby,
        c_pair,
        ..
    } = roles;
    let third = free_host(&cell, &[]);
    let b_pair = attach(&mut cell, third);
    table
        .borrow_mut()
        .entries
        .push(registrant(b_pair, 3, false));
    cell.drops = false;
    cell.lose(third.get());
    let stray = instance(9).as_str().to_owned();
    attachments(&mut cell).push(stray.clone());
    let mut reclaimed = Vec::new();
    for _ in 0..TICKS {
        let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        if ends(&survey).contains(&end_of(third, false)) {
            reclaimed = outcomes;
            break;
        }
    }
    assert!(
        reclaimed.iter().any(advanced_end(third)),
        "no reclaim's End within {TICKS} ticks: {reclaimed:?}"
    );
    attachments(&mut cell).retain(|id| *id != stray);
    let held = cell.volume(1);
    let ended = held.latest(third).map(|(_, entry)| entry.kind);
    assert_eq!(ended, Some(EventKind::Ended));
    assert!(held.records_pair_of(third) && !held.fenced(third));
    assert!(held.live(owner).is_some());
    let mut behind_owner = 0;
    for _ in 0..TICKS {
        if cell.volume(1).fenced(third) {
            break;
        }
        behind_owner += usize::from(cell.volume(1).fenced(owner));
        let refused = take_over(&cell, &table, (standby, c_pair), &local).unwrap_err();
        assert_eq!((refused.check, refused.recovery), (Check::Unfenced, None));
        assert_eq!(cell.shard(1), record, "no compare-and-swap");
        if !cell.volume(1).fenced(owner) {
            attachments(&mut cell).retain(|id| id != instance(third.get()).as_str());
            attachments(&mut cell).push(instance(third.get()).as_str().to_owned());
        }
        nominated_tick(&mut cell, standby, FRESH_US);
    }
    assert!(behind_owner > 0, "the owner's mark never stood alone");
    assert!(
        cell.volume(1).deposed(third).is_some(),
        "a mark, its pair kept"
    );
    take_over(&cell, &table, (standby, c_pair), &local).expect("C's takeover");
    assert_eq!(cell.shard(1).owner, standby);
    cell.clean();
}

#[test]
fn an_attach_that_would_take_the_row_of_an_owed_mark_is_refused_until_every_displaced_host_is_marked()
 {
    use super::actuate::reconciler_client;
    use crate::failover::reconcile::{Binding, ReconcileError, Reconciler, StandbyGate};
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::standbys::Attach;
    for (free, first) in [(3, true), (2, false), (3, false), (4, true), (4, false)] {
        let row = format!("{free} free rows, ahead of the first mark {first}");
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        let fresh = free_host(&cell, &[third]);
        attach(&mut cell, third);
        fill_to(&cell, crate::failover::sim::host(77), MAX_EVENTS - free);
        cell.drops = false;
        cell.lose(owner.get());
        let volume = cell.shard(1).active;
        let ended =
            |cell: &Cell| [owner, third].map(|host| cell.volume(1).ended(host)) == [true; 2];
        let lingers = vec![DetachFault::Lingers; 64];
        cell.fixture.world.faults.detach.extend(lingers);
        run(&mut cell, Some(standby), TICKS, ended);
        assert!(ended(&cell), "{row}: no End within {TICKS} ticks");
        cell.fixture.world.detach(volume, instance(owner.get()));
        if !first {
            run(&mut cell, Some(standby), TICKS, |cell| {
                cell.volume(1).fenced(owner)
            });
            assert!(cell.volume(1).fenced(owner), "{row}: no mark of the owner");
        }
        let before = cell.volume(1);
        assert!(!before.fenced(third), "{row}");
        let bounds = *cell.bounds.bounds();
        let candidate = (fresh, Some(instance(fresh.get())));
        let open = Attach::reserving(&before, &cell.shard(1), candidate, &bounds) == Attach::Open;
        assert_eq!(open, free > 3, "{row}");
        let peers = cell.fixture.directory().peers();
        let listing = cell.listed(1);
        let binding = Binding {
            instance: instance(fresh.get()),
            unbound: &peers,
            listing: Some(&listing),
            stated: &[],
        };
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(cell.store()));
        let recorded = peer.record_standby(&gate, shard(1), volume, fresh, ERA, &bounds, &binding);
        let refused = (free < 4).then_some(ReconcileError::Conflict);
        assert_eq!(recorded.err(), refused, "{row}");
        assert_eq!(cell.volume(1) == before, free < 4, "{row}");
        cell.fixture.world.detach(volume, instance(third.get()));
        let both = |cell: &Cell| cell.volume(1).fenced(owner) && cell.volume(1).fenced(third);
        run(&mut cell, Some(standby), TICKS, both);
        assert!(both(&cell), "{row}: no marks within {TICKS} ticks");
        cell.clean();
    }
}

#[test]
fn a_new_attach_is_admitted_exactly_where_each_owed_mark_keeps_a_row_behind_it() {
    use super::actuate::reconciler_client;
    use crate::failover::reconcile::{Binding, ReconcileError, Reconciler, StandbyGate};
    use crate::failover::records::VolumeRecord;
    use crate::failover::standbys::{Attach, Population, Refusal};
    #[derive(Clone, Copy)]
    enum Row {
        StandbyHasItsOwn,
        GoneOn(fn(Host, Host) -> Host),
        MarkedBefore,
    }
    let rows = [
        (
            "the named standby alone has a gone entry of its own",
            Row::StandbyHasItsOwn,
            14,
            false,
        ),
        (
            "a gone entry on the marked owner's instance",
            Row::GoneOn(|owner, _| owner),
            15,
            true,
        ),
        (
            "a gone entry on the attaching host's instance",
            Row::GoneOn(|_, fresh| fresh),
            15,
            true,
        ),
        (
            "the attaching host's own gone entry behind its mark",
            Row::MarkedBefore,
            15,
            true,
        ),
    ];
    for (name, row, len, admitted) in rows {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        let fresh = free_host(&cell, &[third]);
        let entry = |held: &mut VolumeRecord, kind: EventKind, host: Host, bound: Option<Host>| {
            let seq = held.push(kind, host, ERA).unwrap();
            let bound = bound.map(|bound| instance(bound.get()));
            held.events.last_mut().unwrap().instance = bound;
            seq
        };
        if !matches!(row, Row::StandbyHasItsOwn) {
            attach(&mut cell, third);
            end(&cell, third);
        }
        end(&cell, owner);
        plant_volume(&cell, 1, |held| {
            let own = held.events.iter_mut().find(|entry| entry.host == owner);
            own.unwrap().instance = Some(instance(owner.get()));
            match row {
                Row::StandbyHasItsOwn => {
                    let older = held.events.iter_mut().find(|entry| entry.host == standby);
                    older.unwrap().instance = None;
                    entry(held, EventKind::Gone, standby, Some(standby));
                    let seq = entry(held, EventKind::Attach, standby, Some(standby));
                    let pair = held.pairs.iter_mut().find(|pair| pair.host == standby);
                    pair.unwrap().attach = seq;
                }
                Row::GoneOn(_) | Row::MarkedBefore => {
                    held.events.retain(|entry| entry.host != standby);
                    held.pairs.retain(|pair| pair.host != standby);
                    entry(held, EventKind::Detach, owner, None);
                }
            }
            match row {
                Row::StandbyHasItsOwn => {}
                Row::GoneOn(host) => {
                    let gone = crate::failover::sim::host(78);
                    entry(held, EventKind::Gone, gone, Some(host(owner, fresh)));
                }
                Row::MarkedBefore => {
                    entry(held, EventKind::Gone, fresh, Some(fresh));
                    entry(held, EventKind::Detach, fresh, None);
                }
            }
        });
        fill_to(&cell, crate::failover::sim::host(77), len);
        let before = cell.volume(1);
        let bounds = *cell.bounds.bounds();
        let candidate = (fresh, Some(instance(fresh.get())));
        let planned = Attach::reserving(&before, &cell.shard(1), candidate, &bounds);
        assert_eq!(planned == Attach::Open, admitted, "{name}: the plan");
        let peers = cell.fixture.directory().peers();
        let binding = Binding {
            instance: instance(fresh.get()),
            unbound: &peers,
            listing: Some(&[]),
            stated: &[],
        };
        let gate = StandbyGate::qualified();
        let mut steps = Reconciler::new(reconciler_client(cell.store()));
        let active = cell.shard(1).active;
        if !admitted {
            let reserved = steps.reserve(
                &gate,
                &Population { cap: 8 },
                &bounds,
                super::observe::ZONE,
                shard(1),
                Target::of(&cell.shard(1)),
                &crate::failover::standbys::tests::roomy(fresh),
                |_| None,
                |_, _, _| true,
            );
            let closed = Err(ReconcileError::Population(Refusal::Closed));
            assert_eq!(reserved, closed, "{name}: the reservation");
        }
        let recorded = steps.record_standby(&gate, shard(1), active, fresh, ERA, &bounds, &binding);
        let refused = (!admitted).then_some(ReconcileError::Conflict);
        assert_eq!(recorded.err(), refused, "{name}");
        assert_eq!(cell.volume(1) == before, !admitted, "{name}");
    }
}

#[test]
fn a_former_owner_that_a_transfer_left_ended_and_unmarked_holds_the_next_takeover_until_its_mark() {
    use super::actuate::owner as host_client;
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::records::ShardRecord;
    use crate::failover::restart;
    use crate::storage::Session;
    use crate::storage::store::{Key, Outgoing};
    let (mut cell, roles, table, _) = seeded();
    let Roles {
        owner: a,
        standby: b,
        volume,
        a_pair,
        c_pair: b_pair,
        ..
    } = roles;
    cell.drops = false;
    super::takeover_fence::plant_shard(&cell, |record| {
        record.checkpoint = crate::failover::takeover::tests::shard_record().checkpoint;
        assert!(record.checkpoint.is_some());
    });
    let key = Key::Shard(shard(1));
    let mut writer = host_client(cell.store());
    let read = writer.read::<ShardRecord>(key).unwrap();
    let session = Session::activate(writer.bump(&read).unwrap()).unwrap();
    cell.tick();
    let read = writer.read::<ShardRecord>(key).unwrap();
    let transfer = move || {
        let outgoing = Outgoing::of(&session);
        let sent = writer.transfer(&StandbyGate::qualified(), &read, &outgoing, b);
        sent.map(drop).expect("the transfer commits");
    };
    *cell.hook.borrow_mut() = Some((key, Box::new(transfer)));
    let (survey, outcomes) = nominated_tick(&mut cell, b, FRESH_US);
    assert_eq!(ends(&survey), [end_of(a, true)]);
    assert!(
        cell.hook.borrow().is_none(),
        "the transfer ran inside the End"
    );
    assert!(!outcomes.iter().any(advanced_end(a)), "{outcomes:?}");
    let record = cell.shard(1);
    assert_eq!((record.owner, record.standby), (b, None));
    let held = cell.volume(1);
    assert!(held.ended(a) && held.records_pair_of(a) && !held.fenced(a));
    let mut client = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    let local = local_of(b, volume, b_pair);
    let refused = (restart_of(&cell, b))
        .run(&mut client, &local, &mut plane(&cell, &table, (b, b_pair)))
        .unwrap_err();
    assert_eq!(refused.check, restart::Check::Unfenced);
    assert!(refused.flip.is_none());
    let named = |cell: &Cell| {
        let standby = cell.shard(1).standby;
        standby.is_some_and(|host| cell.volume(1).enrolled(host).is_some())
    };
    run(&mut cell, None, TICKS, named);
    let c = cell.shard(1).standby.expect("a standby of B's tenure");
    assert!(![a, b].contains(&c));
    assert_eq!(
        detach_calls(&cell, a),
        0,
        "no nomination names B's tenure yet"
    );
    let record = cell.shard(1);
    let c_pair = cell.volume(1).enrolled(c).unwrap();
    let local = local_of(c, volume, c_pair);
    cell.lose(b.get());
    let lingers = vec![DetachFault::Lingers; 64];
    cell.fixture.world.faults.detach.extend(lingers);
    let mut alone = 0;
    for _ in 0..TICKS {
        let held = cell.volume(1);
        if held.fenced(a) && held.fenced(b) {
            break;
        }
        let refused = take_over(&cell, &table, (c, c_pair), &local).unwrap_err();
        assert_eq!((refused.check, refused.recovery), (Check::Unfenced, None));
        assert_eq!(cell.shard(1), record, "no compare-and-swap");
        assert_eq!(holders(&table), [a_pair], "no preempt");
        alone += usize::from(held.fenced(b));
        for host in [a, b] {
            if detach_calls(&cell, host) > 0 && (host == b || alone > 3) {
                cell.fixture.world.detach(volume, instance(host.get()));
            }
        }
        nominated_tick(&mut cell, c, FRESH_US);
    }
    assert!(alone > 3, "B's mark never stood alone");
    assert!(
        cell.volume(1).deposed(a).is_some(),
        "A is marked with its pair"
    );
    let done = take_over(&cell, &table, (c, c_pair), &local).expect("C's takeover");
    assert_eq!((cell.shard(1).owner, holders(&table)), (c, vec![c_pair]));
    assert!(invalidate(&cell, done), "C's INVALIDATE is acknowledged");
    table.borrow_mut().rtype = 0;
    assert!(
        lands(&cell, &table.borrow(), volume, (c, c_pair)),
        "no reservation refuses an attached host"
    );
    assert!(
        !lands(&cell, &table.borrow(), volume, (a, a_pair)),
        "A's medium command lands with no reservation held"
    );
    cell.clean();
}

#[test]
fn an_end_parked_between_its_reads_keeps_the_entry_of_a_host_that_takes_over_meanwhile() {
    use super::actuate::{owner as host_client, plant_stored};
    use crate::failover::records::ShardRecord;
    use crate::storage::store::Key;
    for shard_read in [false, true] {
        let (mut cell, owner) = fenced_cell();
        let former = cell.shard(1).standby.unwrap();
        let next = free_host(&cell, &[]);
        cell.unenrolled.push(next.get());
        let seq = planted(&cell, next, EventKind::Attach, Some(next));
        attachments(&mut cell).push(instance(next.get()).as_str().to_owned());
        cell.drain(next);
        let survey = cell.survey();
        assert!(ends(&survey).contains(&end_of(next, false)), "{survey:?}");
        let volume = cell.shard(1).active;
        let (tenure, active) = (Key::Shard(shard(1)), Key::Volume(volume));
        let pair = Pair {
            key: cell.volume(1).attach_key(next).unwrap(),
            ..crate::failover::evidence_tests::pair(next.get() as u8, 7, 7)
        };
        let bounds = *cell.bounds.bounds();
        let (store, mut client) = (cell.store().clone(), host_client(cell.store()));
        let takes_over = move || {
            plant_stored(&store, volume, |held| {
                for host in [owner, former] {
                    let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
                    let entry = entry.unwrap();
                    (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(host.get())));
                    held.push(EventKind::Detach, host, ERA).unwrap();
                }
                *held = held.enroll(next, pair, &bounds).unwrap().unwrap();
                assert_eq!(held.fenced_beside(next), Ok(()));
            });
            let read = client.read::<ShardRecord>(tenure).unwrap();
            let target = Target::of(read.value());
            let named = client.designate(&read, target, next).unwrap();
            client.take_over(&named, target, next).unwrap();
        };
        let key = if shard_read { tenure } else { active };
        cell.faults.borrow_mut().before = Some((key, Box::new(takes_over)));
        let outcomes = cell.actuate(&survey);
        assert!(
            cell.faults.borrow().before.is_none(),
            "shard read {shard_read}"
        );
        assert_eq!(cell.shard(1).owner, next, "shard read {shard_read}");
        let held = cell.volume(1);
        assert_eq!(
            held.live(next),
            Some(seq),
            "shard read {shard_read}: {outcomes:?}"
        );
        assert!(held.enrolled(next).is_some());
    }
}

#[test]
fn an_end_judged_over_an_unpaired_attach_keeps_an_entry_that_enrolls_ahead_of_its_reads() {
    use super::actuate::owner as host_client;
    use crate::failover::records::{ShardRecord, VolumeRecord};
    use crate::storage::store::Key;
    for (serves, bumped) in [(false, false), (true, false), (true, true)] {
        let row = format!("the owner serves {serves}, its tenure moves {bumped}");
        let (mut cell, owner) = fenced_cell();
        let third = free_host(&cell, &[]);
        cell.unenrolled.push(third.get());
        let seq = planted(&cell, third, EventKind::Attach, Some(third));
        attachments(&mut cell).push(instance(third.get()).as_str().to_owned());
        cell.drain(third);
        cell.fixture.owners_serve = serves;
        let survey = cell.survey();
        assert!(ends(&survey).contains(&end_of(third, false)), "{row}");
        let active = Key::Volume(cell.shard(1).active);
        let pair = Pair {
            key: cell.volume(1).attach_key(third).unwrap(),
            ..crate::failover::evidence_tests::pair(third.get() as u8, 7, 7)
        };
        let bounds = *cell.bounds.bounds();
        let mut client = host_client(cell.store());
        let enrolls = move || {
            let read = client.read::<VolumeRecord>(active).unwrap();
            let enrolled = read.value().enroll(third, pair, &bounds).unwrap().unwrap();
            client.replace(&read, enrolled).unwrap();
            let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
            if bumped {
                client.bump(&read).unwrap();
            } else {
                client.replace(&read, *read.value()).unwrap();
            }
        };
        cell.faults.borrow_mut().before = Some((active, Box::new(enrolls)));
        let outcomes = cell.actuate(&survey);
        assert!(cell.faults.borrow().before.is_none(), "{row}");
        let held = cell.volume(1);
        let kept = !serves || bumped;
        assert_eq!(held.live(third), kept.then_some(seq), "{row}: {outcomes:?}");
        assert!(held.pinned(third, seq).is_some(), "{row}");
        assert_eq!(cell.shard(1).owner, owner, "{row}");
    }
}

#[test]
fn a_new_attach_leaves_room_behind_each_live_host_that_a_designation_would_take() {
    for (len, admitted) in [(13, false), (12, true)] {
        let (mut cell, owner) = fenced_cell();
        let third = free_host(&cell, &[]);
        let fresh = free_host(&cell, &[third]);
        attach(&mut cell, third);
        end(&cell, owner);
        plant_volume(&cell, 1, |held| {
            let own = held.events.iter_mut().find(|entry| entry.host == owner);
            own.unwrap().instance = Some(instance(owner.get()));
            let older = held.events.iter_mut().find(|entry| entry.host == third);
            older.unwrap().instance = None;
            for kind in [EventKind::Gone, EventKind::Attach] {
                let seq = held.push(kind, third, ERA).unwrap();
                held.events.last_mut().unwrap().instance = Some(instance(third.get()));
                let pair = held.pairs.iter_mut().find(|pair| pair.host == third);
                pair.unwrap().attach = seq;
            }
        });
        fill_to(&cell, crate::failover::sim::host(77), len);
        attaches(&cell, fresh, admitted, &format!("{len} events"));
    }
}

fn attaches(cell: &Cell, fresh: Host, admitted: bool, name: &str) {
    use super::actuate::reconciler_client;
    use crate::failover::reconcile::{Binding, ReconcileError, Reconciler, StandbyGate};
    use crate::failover::standbys::Attach;
    let before = cell.volume(1);
    let bounds = *cell.bounds.bounds();
    let candidate = (fresh, Some(instance(fresh.get())));
    let planned = Attach::reserving(&before, &cell.shard(1), candidate, &bounds);
    assert_eq!(planned == Attach::Open, admitted, "{name}: the plan");
    let peers = cell.fixture.directory().peers();
    let binding = Binding {
        instance: instance(fresh.get()),
        unbound: &peers,
        listing: Some(&[]),
        stated: &[],
    };
    let mut steps = Reconciler::new(reconciler_client(cell.store()));
    let (gate, active) = (StandbyGate::qualified(), cell.shard(1).active);
    let recorded = steps.record_standby(&gate, shard(1), active, fresh, ERA, &bounds, &binding);
    let refused = (!admitted).then_some(ReconcileError::Conflict);
    assert_eq!(recorded.err(), refused, "{name}");
    assert_eq!(cell.volume(1) == before, !admitted, "{name}");
}

#[test]
fn an_attach_at_the_cap_sheds_the_gone_entry_that_leaves_the_owed_mark_its_row() {
    use crate::failover::records::MAX_EVENTS;
    let far = crate::failover::sim::host(78);
    type Row<'a> = (&'a str, &'a [Option<Host>], Option<&'a [Host]>);
    let rows: [Row<'_>; 4] = [
        ("the second entry", &[Some(far), None], Some(&[far])),
        ("the first entry", &[None, Some(far)], Some(&[far])),
        ("both entries", &[None, None], Some(&[])),
        ("one entry alone", &[None], None),
    ];
    for (name, bound, kept) in rows {
        let (cell, owner) = fenced_cell();
        let fresh = free_host(&cell, &[]);
        end(&cell, owner);
        plant_volume(&cell, 1, |held| {
            let own = held.events.iter_mut().find(|entry| entry.host == owner);
            own.unwrap().instance = Some(instance(owner.get()));
            held.push(EventKind::Detach, owner, ERA).unwrap();
            for (bound, host) in bound.iter().zip(79..) {
                let host = crate::failover::sim::host(host);
                held.push(EventKind::Gone, host, ERA).unwrap();
                let bound = instance(bound.unwrap_or(fresh).get());
                held.events.last_mut().unwrap().instance = Some(bound);
            }
        });
        fill_to(&cell, crate::failover::sim::host(77), MAX_EVENTS);
        attaches(&cell, fresh, kept.is_some(), name);
        let held = cell.volume(1);
        let gone = held
            .events
            .iter()
            .filter(|entry| entry.kind == EventKind::Gone);
        let gone: Vec<_> = gone.map(|entry| entry.instance).collect();
        if let Some(kept) = kept {
            let kept: Vec<_> = (kept.iter().map(|kept| Some(instance(kept.get())))).collect();
            assert_eq!(gone, kept, "{name}");
        }
    }
}

#[test]
fn a_designation_behind_the_owner_s_end_takes_a_live_host_only_where_the_owed_marks_have_room() {
    use super::actuate::reconciler_client;
    use super::observe::ZONE;
    use crate::failover::reconcile::{ReconcileError, Reconciler, StandbyGate};
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::standbys::{Attach, Population};
    for (free, owner_live, named, admitted) in [
        (1, false, false, false),
        (2, false, false, true),
        (1, true, false, true),
        (1, false, true, true),
    ] {
        let name = format!("{free} free, owner live {owner_live}, named {named}");
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        let candidate = if named { standby } else { third };
        plant_volume(&cell, 1, |held| {
            let own = held.events.iter_mut().find(|entry| entry.host == owner);
            own.unwrap().instance = Some(instance(owner.get()));
        });
        if !owner_live {
            end(&cell, owner);
        }
        fill_to(&cell, crate::failover::sim::host(77), MAX_EVENTS - free);
        let bounds = *cell.bounds.bounds();
        let entry = (candidate, Some(instance(candidate.get())));
        let read = Attach::reserving(&cell.volume(1), &cell.shard(1), entry, &bounds);
        assert_eq!(read == Attach::Live, admitted, "{name}: the plan");
        let mut steps = Reconciler::new(reconciler_client(cell.store()));
        let gate = StandbyGate::qualified();
        if !owner_live {
            super::takeover_fence::plant_shard(&cell, |record| {
                record.standby = named.then_some(standby)
            });
        }
        let roomy = crate::failover::standbys::tests::roomy(candidate);
        let live = cell.volume(1);
        plant_volume(&cell, 1, |held| {
            held.events.retain(|entry| entry.host.get() != 77)
        });
        let target = Target::of(&cell.shard(1));
        let slot = steps.reserve(
            &gate,
            &Population { cap: 8 },
            &bounds,
            ZONE,
            shard(1),
            target,
            &roomy,
            |_| None,
            |_, _, _| true,
        );
        let slot = slot.unwrap_or_else(|error| panic!("{name}: {error:?}"));
        plant_volume(&cell, 1, |held| *held = live);
        let designated = steps
            .designate(&gate, &slot, cell.shard(1).active)
            .map(drop);
        let refused = (!admitted).then_some(ReconcileError::Conflict);
        assert_eq!(designated.err(), refused, "{name}");
        let now = cell.shard(1).standby;
        assert_eq!(now == Some(candidate), admitted, "{name}: {now:?}");
    }
}
