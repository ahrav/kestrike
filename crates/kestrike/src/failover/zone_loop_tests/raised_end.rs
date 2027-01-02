//! An owner that raises `attempts` between the shard read and the volume write of its own end: the end commits, its
//! write-back refuses, and the owner of the raised attempt holds an ended entry.

use std::cell::RefCell;

use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::ZonePart;
use crate::failover::restart::{Check as Restarts, Local, Refused};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::storage::store::sim::{Arm, MemLog};
use crate::storage::store::{Client, Key};

use super::actuate::{Cell, owner, shard};
use super::confirmed_ends::comes_back;
use super::slot_host::publishing_tick;
use super::takeover_detach::{Table, local_of, plane, restart_of, take_over};
use super::takeover_fence::{FRESH_US, detach_calls, enrolled, marked, nomination};
use super::unserved_page::{BOUND_TICKS, UNSERVED, fires_first_at};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Relief {
    /// The nominated standby lives.
    Standby,
    /// The standby is lost behind the end, in a zone with further hosts.
    Third,
    /// The standby is lost behind the end and the zone has no further host. It comes back on this tick.
    Returns(usize),
}

struct Road {
    mark: usize,
    takeover: usize,
    parts: Vec<ZonePart>,
}

fn restarts(cell: &Cell, table: &RefCell<Table>, of: (Host, VolumeId)) -> Refused {
    let pair = table.borrow().entries[0].pair;
    let local = local_of(of.0, of.1, pair);
    let mut client = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    let mut device = plane(cell, table, (of.0, pair));
    let refused = restart_of(cell, of.0).run(&mut client, &local, &mut device);
    assert_eq!(device.log, [""; 0], "a device command of the ended owner");
    refused.expect_err("the ended owner acquires nothing")
}

/// Ends the silent owner of a fenced cell at its standby's nomination, with the raise or without it. The owner's host
/// reports again from the next tick on. A loop that `stops` ends right behind the volume write, and a new one starts
/// on the next tick.
fn road((raised, stops): (bool, bool), relief: Relief) -> Road {
    let hosts = if let Relief::Returns(_) = relief {
        2
    } else {
        6
    };
    let mut cell = Cell::new(hosts, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, enrolled);
    (cell.drops, cell.fixture.owners_serve) = (false, false);
    let (record, held) = (cell.shard(1), cell.volume(1));
    let (former, standby, volume) = (record.owner, record.standby.unwrap(), record.active);
    let registrant = crate::failover::fresh::tests::registrant;
    let table = RefCell::new(Table {
        entries: vec![
            registrant(held.enrolled(former).unwrap(), 1, true),
            registrant(held.enrolled(standby).unwrap(), 2, false),
        ],
        rtype: 2,
    });
    cell.silent.push(former.get());
    let (store, faults) = (cell.store().clone(), cell.faults.clone());
    let crosses = move || {
        if raised {
            let mut client = owner(&store);
            let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
            client.bump(&read).unwrap();
        }
        if stops {
            let next = faults.borrow().effects();
            faults.borrow_mut().at = Some((next, Arm::Pass));
        }
    };
    *cell.hook.borrow_mut() = Some((Key::Volume(volume), Box::new(crosses)));

    let (mut parts, mut mark) = (Vec::new(), None);
    for tick in 0..400 {
        if relief == Relief::Returns(tick) {
            comes_back(&mut cell, standby);
        }
        let named = cell.shard(1).standby.unwrap();
        let sealed = [nomination(&cell, FRESH_US)];
        let nominates = enrolled(&cell).then_some((named, &sealed[..]));
        let surveyed = publishing_tick(&mut cell, nominates);
        let outcomes = cell.actuate(&surveyed.survey);
        cell.after_actuate();
        parts.push(surveyed.part);
        if tick == 0 {
            let end = |of: &&Outcome| matches!(of.step, Step::End { host, .. } if host == former);
            let verdict = outcomes.iter().find(end).map(|end| end.verdict);
            let crossed = match (raised, stops) {
                (_, true) => Verdict::Wait(Reason::Unknown),
                (true, false) => Verdict::Wait(Reason::Moved),
                (false, false) => Verdict::Advance,
            };
            assert_eq!(verdict, Some(crossed));
            assert!(cell.volume(1).ended(former));
            cell.silent.retain(|silent| *silent != former.get());
            if relief != Relief::Standby {
                cell.lose(standby.get());
            }
        }
        assert_eq!(cell.shard(1).owner, former);
        assert_eq!(
            cell.shard(1).attempts,
            record.attempts + u32::from(raised),
            "tick {tick}"
        );
        let refused = restarts(&cell, &table, (former, volume));
        assert_eq!(refused.check, Restarts::Local(Local::Ended), "tick {tick}");
        if mark.is_none() && marked(&cell.volume(1), former) {
            mark = Some(tick);
        }
        let named = cell.shard(1).standby.unwrap();
        if cell.silent.contains(&named.get()) || !enrolled(&cell) {
            continue;
        }
        let pair = cell.volume(1).enrolled(named).unwrap();
        let local = local_of(named, volume, pair);
        let Ok(done) = take_over(&cell, &table, (named, pair), &local) else {
            continue;
        };
        assert_eq!(done.session().target().owner, named);
        let refused = restarts(&cell, &table, (former, volume));
        assert_eq!(refused.check, Restarts::Deposed);
        assert_eq!(detach_calls(&cell, former), 1);
        cell.clean();
        return Road {
            mark: mark.expect("a takeover ahead of the mark"),
            takeover: tick,
            parts,
        };
    }
    panic!("no takeover in 400 ticks");
}

/// An owner that raises its attempt inside its end is replaced on the ticks of the same owner without the raise. It
/// acquires nothing at its ended entry and sends its device no command. The loop detaches it on the tick behind the
/// end and marks it two settle times later; a loop that starts behind the end comes three ticks later, its warm-up.
/// Where the standby is lost as well, a third host is named and takes over behind the second mark. In a zone of two
/// hosts none is left: the page fires at its bound, and the standby takes over on the tick of its return. A loop that
/// waits for a nomination of the ended attempt, or for the end's own write-back, never marks the raised owner.
#[test]
fn an_owner_that_raises_its_attempt_inside_its_end_is_replaced_on_the_plain_road_s_ticks() {
    const RETURN: usize = 180;
    /// The ticks of a new loop that plan nothing.
    const WARM_UP: usize = 3;
    for (stops, relief, mark, takeover) in [
        (false, Relief::Standby, 63, 63),
        (true, Relief::Standby, 66, 66),
        (false, Relief::Third, 63, 74),
        (true, Relief::Third, 66, 75),
        (false, Relief::Returns(RETURN), 63, RETURN),
        (true, Relief::Returns(RETURN), 66, RETURN),
    ] {
        for raised in [false, true] {
            let row = format!("raised {raised}, the loop stops {stops}, {relief:?}");
            let road = road((raised, stops), relief);
            assert_eq!((road.mark, road.takeover), (mark, takeover), "{row}");
            if let Relief::Returns(_) = relief {
                let counted = if stops { 1 + WARM_UP } else { 1 };
                fires_first_at(UNSERVED, &road.parts, counted + BOUND_TICKS);
            } else {
                assert_eq!(fired_on_parts(UNSERVED, &road.parts), 0, "{row}");
            }
        }
    }
}
