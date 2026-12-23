//! Takeover requires fence marks for every displaced host of the active volume: the owner, a host whose attach
//! ended with its pair recorded, and an attached host distinct from the standby named in the shard record.

use std::cell::RefCell;

use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::Pair;
use crate::failover::identity::Exhid;
use crate::failover::records::{ERA, EventKind, Host, Unmarked};
use crate::failover::restart::{Driver, Failed};
use crate::failover::retire::Target;
use crate::failover::takeover::{self, Check, Takeover};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::storage::LineagePreempt;
use crate::storage::store::Client;
use crate::storage::store::sim::MemLog;

use super::actuate::{Cell, plant_volume, shard};
use super::directory::instance;
use super::takeover_detach::{
    Roles, Table, invalidate, lands, lists, local_of, restart_of, seeded, take_over,
};
use super::takeover_fence::{
    FRESH_US, TICKS, advanced_end, alarmed, attachments, detach_calls, fenced_cell, first_at,
    free_host, nominated_tick, requested, run,
};
use super::world::DetachFault;

fn registrant(pair: Pair, cntlid: u16, holder: bool) -> crate::failover::evidence::Registrant {
    crate::failover::fresh::tests::registrant(pair, cntlid, holder)
}

fn attach(cell: &mut Cell, host: Host) -> Pair {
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
        for (mark, _) in marks.iter_mut().zip(now).filter(|(_, fenced)| *fenced) {
            mark.get_or_insert(cell.now_us);
        }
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
    }
    assert_eq!(fenced(&cell), [true; 3], "no fence within {TICKS} ticks");
    assert!(behind >= 3, "Y stayed attached behind A's and X's marks");
    for (host, mark) in displaced.into_iter().zip(marks) {
        let detach = first_at(&seen, requested(host)).expect("a detach request");
        let mark = mark.expect("a mark");
        assert!(
            mark >= detach + 2 * settle,
            "{host:?}: the mark at {mark}, the detach at {detach}"
        );
        assert!(!lists(&cell, volume, host), "{host:?} is listed");
    }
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
    let stopping = Takeover::nominated(restart_of(&cell, standby), &witness, 0).unwrap();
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
        cell.volume(1).fenced(owner),
        "the owner's fence ran beside it"
    );
    let unmarked = cell.volume(1).fenced_beside(standby);
    assert_eq!(unmarked, Err(Unmarked::Host(third)));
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
    let seen = past_the_bound(&mut cell, standby);
    binding_then_fence(&cell, &seen, third);
    assert_eq!(cell.volume(1).live(third), Some(seq));
    assert_eq!(detach_calls(&cell, third), 0);
    cell.clean();
}

#[test]
fn an_entry_that_takes_no_mark_alarms_fence_by_its_host_while_the_fence_runs() {
    for row in [
        "an ended entry with no instance",
        "a detach after a pinned attach",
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
                _ => drop(held.push(EventKind::Detach, third, ERA)),
            }
        });
        let before = cell.volume(1);
        let quiet = run(&mut cell, None, 20, |_| false);
        let stepped = |seen: &[(u64, Vec<Outcome>)]| {
            let of = |outcome: &Outcome| match outcome.step {
                Step::End { host, .. }
                | Step::Detach { host, .. }
                | Step::ReleaseAttach { host, .. } => host == third,
                _ => false,
            };
            seen.iter().any(|(_, outcomes)| outcomes.iter().any(of))
        };
        assert!(!stepped(&quiet), "{row}: {quiet:?}");
        let seen = run(&mut cell, Some(standby), TICKS, |cell| {
            cell.volume(1).fenced(owner)
        });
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
        assert_eq!(
            held.fenced_beside(standby),
            Err(Unmarked::Host(third)),
            "{row}"
        );
        cell.clean();
    }
}
