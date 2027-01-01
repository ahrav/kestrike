//! The end of a paired attach waits for the service of the record's owner, over production steps: the transfer's
//! store write, the zone loop's surveys and actuations, and the target's restart on the volume's reservation table.

use std::cell::RefCell;

use crate::failover::evidence::Pair;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{EventKind, Host, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::restart::tests::Stored;
use crate::failover::restart::{Refused, Restarted};
use crate::failover::sim::on_threads;
use crate::failover::takeover::tests::shard_record;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::Step;
use crate::host::duties::tests::rewrite;
use crate::storage::Session;
use crate::storage::store::sim::MemLog;
use crate::storage::store::{Client, Key, Outgoing, Refusal, StoreError};

use super::actuate::{Cell, owner, shard};
use super::takeover_detach::{Table, lists, local_of, plane, restart_of, seeded, take_over};
use super::takeover_fence::{
    FRESH_US, TICKS, advanced_end, detach_calls, marked, nominated_tick, requested, verdict_of,
};
use super::unserved_page::{BOUND_TICKS, SERVED_TICKS, UNSERVED, fires_first_at};

type Transfer = Box<dyn FnOnce() -> Result<(), StoreError>>;

struct Handed {
    cell: Cell,
    table: RefCell<Table>,
    local: Stored,
    volume: VolumeId,
    former: (Host, Pair),
    target: (Host, Pair),
}

impl Handed {
    fn over(ahead: impl FnOnce(&mut Cell, Host)) -> Self {
        let (mut cell, ..) = seeded();
        let former = cell.shard(1).owner;
        ahead(&mut cell, former);
        Self::transferred(cell, |_, transfer| {
            transfer().unwrap();
        })
        .owned()
    }

    fn fenced_inside(cell: Cell) -> Self {
        let (former, standby) = (cell.shard(1).owner, cell.shard(1).standby.unwrap());
        Self::transferred(cell, |cell, transfer| {
            let volume = Key::Volume(cell.shard(1).active);
            let behind = move || {
                transfer().unwrap();
            };
            *cell.after.borrow_mut() = Some((volume, Box::new(behind)));
            let (_, outcomes) = nominated_tick(cell, standby, FRESH_US);
            let end = |outcome: &&Outcome| matches!(outcome.step, Step::End { .. });
            let moved = Verdict::Wait(Reason::Moved);
            let verdict = outcomes.iter().find(end).map(|outcome| outcome.verdict);
            assert_eq!(verdict, Some(moved), "the End's write-back");
            let held = cell.volume(1);
            assert!(held.ended(former) && held.deposed(former).is_none());
        })
        .owned()
    }

    fn transferred(mut cell: Cell, inside: impl FnOnce(&mut Cell, Transfer)) -> Self {
        cell.drops = false;
        let record = cell.shard(1);
        let (former, target) = (record.owner, record.standby.unwrap());
        let volume = record.active;
        let held = cell.volume(1);
        let pair_of = |host| held.enrolled(host).unwrap();
        let (former, target) = ((former, pair_of(former)), (target, pair_of(target)));
        let registrant = crate::failover::fresh::tests::registrant;
        let table = RefCell::new(Table {
            entries: vec![
                registrant(former.1, 1, true),
                registrant(target.1, 2, false),
            ],
            rtype: 2,
        });
        let local = local_of(target.0, volume, target.1);
        let key = Key::Shard(shard(1));
        let checkpoint = shard_record().checkpoint;
        rewrite::<ShardRecord>(cell.store(), key, |record| ShardRecord {
            checkpoint,
            ..record
        });
        let mut client = owner(cell.store());
        let read = client.read::<ShardRecord>(key).unwrap();
        let session = Session::activate(client.bump(&read).unwrap()).unwrap();
        cell.tick();
        let read = client.read::<ShardRecord>(key).unwrap();
        let judged = client.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
        assert!(crate::host::lane::transferable(
            read.value(),
            judged.value(),
            target.0
        ));
        let to = target.0;
        let transfer = move || {
            let gate = StandbyGate::qualified();
            let outgoing = Outgoing::of(&session);
            client.transfer(&gate, &read, &outgoing, to).map(drop)
        };
        inside(&mut cell, Box::new(transfer));
        cell.fixture.owners_serve = false;
        Self {
            cell,
            table,
            local,
            volume,
            former,
            target,
        }
    }

    fn owned(self) -> Self {
        assert_eq!(self.cell.shard(1).owner, self.target.0);
        self
    }

    fn restart(&self) -> Result<Restarted, Refused> {
        let mut client = Client::open(self.cell.store().clone(), MemLog::default()).unwrap();
        let mut device = plane(&self.cell, &self.table, self.target);
        restart_of(&self.cell, self.target.0).run(&mut client, &self.local, &mut device)
    }

    fn holder(&self) -> Pair {
        let table = self.table.borrow();
        let mut holders = table.entries.iter().filter(|entry| entry.holder);
        holders.next().unwrap().pair
    }

    fn drops_the_former_pair(&self, done: &Restarted) {
        let mut client = owner(self.cell.store());
        let read = client
            .read::<VolumeRecord>(Key::Volume(self.volume))
            .unwrap();
        let session = done.session().get();
        let next = read.value().dropped(&[self.former.1], session).unwrap();
        client.replace(&read, next).unwrap();
    }
}

#[test]
fn a_former_owner_s_attach_stays_live_until_the_transfer_s_target_serves_and_is_detached_behind_it()
{
    for lost in [false, true] {
        let case = if lost { "lost" } else { "draining" };
        let mut handed = Handed::over(|cell, former| {
            if !lost {
                cell.drain(former);
            }
        });
        let (former, pair) = handed.former;
        if lost {
            handed.cell.lose(former.get());
        }
        let mut read_lost = false;
        for _ in 0..40 {
            let (survey, outcomes) = handed.cell.tick();
            read_lost |= verdict_of(&survey, former) == HostEvidence::Lost;
            assert!(
                !outcomes.iter().any(advanced_end(former)),
                "{case}: the loop ended the holder's attach ahead of the target's restart"
            );
        }
        assert_eq!(read_lost, lost, "{case}");
        assert_eq!(handed.holder(), pair, "{case}");

        let done = handed.restart().expect("the target's late restart");
        assert!(done.lineage(), "{case}");
        assert_eq!(handed.holder(), handed.target.1, "{case}");
        assert!(lists(&handed.cell, handed.volume, former), "{case}");

        handed.cell.fixture.owners_serve = true;
        let cell = &mut handed.cell;
        cell.run_until(10, |cell| cell.volume(1).ended(former));
        for _ in 0..10 {
            cell.tick();
        }
        assert_eq!(detach_calls(cell, former), 0, "{case}: the pair stands");
        handed.drops_the_former_pair(&done);
        let gone = |cell: &Cell| {
            let latest = cell.volume(1).latest(former).map(|(_, event)| event.kind);
            latest.is_none_or(|kind| kind == EventKind::Gone)
        };
        handed.cell.run_until(TICKS, gone);
        assert!(detach_calls(&handed.cell, former) > 0, "{case}");
        assert!(!lists(&handed.cell, handed.volume, former), "{case}");
        handed.cell.clean();
    }
}

fn fired_rows(parts: &[crate::failover::report::status::ZonePart]) -> Vec<(String, String)> {
    use crate::failover::report::alarm_tests::{catalog, fired_on_parts};
    let catalog = catalog();
    let text = |row: &serde_json::Value, field: &str| row[field].as_str().unwrap().to_owned();
    (catalog["rows"].as_array().unwrap().iter())
        .filter(|row| row["source"] == "status" && row["condition"]["op"] != "absent")
        .filter(|row| row["window"]["reports"].is_u64())
        .map(|row| (text(row, "id"), text(row, "severity")))
        .filter(|(id, _)| fired_on_parts(id, parts) > 0)
        .collect()
}

#[test]
fn with_two_hosts_a_fence_end_inside_the_transfer_leaves_the_shard_down_and_pages_at_the_unserved_bound()
 {
    use crate::failover::report::{RecoveryKind, RecoveryRefusal, RecoveryStatus, VolumeEntry};
    use crate::failover::restart::Check;
    use crate::host::recover::held_status;
    on_threads(2, |at| {
        let reported = at == 0;
        let mut cell = Cell::new(2, 1);
        cell.fixture.waiting = true;
        cell.run_until(80, |cell| {
            let standby = cell.shard(1).standby;
            standby.is_some_and(|standby| cell.volume(1).enrolled(standby).is_some())
        });
        let mut handed = Handed::fenced_inside(cell);
        let refused = handed.restart().unwrap_err();
        assert_eq!((&refused.check, refused.flip), (&Check::Unfenced, None));
        let target = refused.recovery.unwrap();
        let mut recovery = RecoveryStatus::NO_ATTEMPT;
        recovery.start(RecoveryKind::Restart, handed.cell.now_us);
        recovery.refuse(RecoveryRefusal::from(&refused));
        let holder = crate::failover::poll::Holder {
            volume: handed.volume,
            ..crate::failover::takeover::tests::holder_of(handed.target.0)
        };
        let exit = crate::host::Exit::Held { recovery: target };
        let run = crate::host::link::tests::run(2);
        let mut parts = Vec::new();
        for _ in 0..200 {
            let last = held_status(
                (&holder, shard(1), run),
                &exit,
                &recovery,
                handed.cell.now_us,
            );
            let entry = last.and_then(|status| status.entry).unwrap();
            let entries = [entry];
            let sealed: &[VolumeEntry] = if reported { &entries } else { &[] };
            let publisher = Some((handed.target.0, sealed));
            let tick = super::slot_host::publishing_tick(&mut handed.cell, publisher);
            handed.cell.actuate(&tick.survey);
            handed.cell.after_actuate();
            let again = handed.restart().unwrap_err();
            assert_eq!(again, refused, "every rerun refuses");
            parts.push(tick.part);
        }
        assert_eq!(handed.holder(), handed.former.1);
        assert_eq!(handed.cell.shard(1).standby, None);
        let classed: &[&str] = match reported {
            true => &["shard-blocked", "blocked-stuck"],
            false => &["shard-silent"],
        };
        let ticket = |id: &&str| ((*id).to_owned(), "ticket".to_owned());
        let tickets = [&["no-standby-past-target", "attach-closed"], classed].concat();
        let tickets: Vec<_> = tickets.iter().map(ticket).collect();
        let page = (UNSERVED.to_owned(), "page".to_owned());
        assert_eq!(fired_rows(&parts), [&tickets[..], &[page]].concat());
        fires_first_at(UNSERVED, &parts, BOUND_TICKS);
        handed.cell.clean();
    });
}

#[test]
fn a_fence_end_whole_ahead_of_the_transfer_s_write_refuses_it_and_the_standby_takes_over() {
    let (cell, roles, ..) = seeded();
    let (former, standby) = (roles.owner, roles.standby);
    let mut handed = Handed::transferred(cell, |cell, transfer| {
        let (_, outcomes) = nominated_tick(cell, standby, FRESH_US);
        assert!(outcomes.iter().any(advanced_end(former)), "{outcomes:?}");
        let moved = StoreError::Refused(Refusal::Condition);
        assert_eq!(transfer(), Err(moved));
    });
    let record = handed.cell.shard(1);
    assert_eq!((record.owner, record.standby), (former, Some(standby)));
    for _ in 0..TICKS {
        if marked(&handed.cell.volume(1), former) {
            break;
        }
        nominated_tick(&mut handed.cell, standby, FRESH_US);
    }
    let taken = take_over(&handed.cell, &handed.table, handed.target, &handed.local);
    let taken = taken.expect("the standby's takeover behind the mark");
    assert_eq!(taken.session().target().owner, standby);
    assert_eq!(handed.holder(), handed.target.1);
    handed.cell.clean();
}

#[test]
fn a_fence_end_inside_the_transfer_is_ended_by_a_third_host_s_takeover_behind_the_target_s_fence() {
    use crate::failover::restart::Check;
    let (cell, ..) = seeded();
    let mut handed = Handed::fenced_inside(cell);
    let (former, target) = (handed.former, handed.target);
    let refused = handed.restart().unwrap_err();
    assert_eq!((&refused.check, refused.flip), (&Check::Unfenced, None));
    let started = handed.cell.now_us;
    let named = |cell: &Cell| {
        let standby = cell.shard(1).standby;
        standby.is_some_and(|standby| cell.volume(1).enrolled(standby).is_some())
    };
    handed.cell.run_until(TICKS, named);
    let third = handed.cell.shard(1).standby.unwrap();
    assert!(third != former.0 && third != target.0);
    let designated = handed.cell.now_us;
    let (mut ended, mut detached) = (None, None);
    for _ in 0..TICKS {
        let at = handed.cell.now_us;
        let (_, outcomes) = nominated_tick(&mut handed.cell, third, FRESH_US);
        let first = |seen: Option<u64>, now: bool| seen.or(now.then_some(at));
        ended = first(ended, outcomes.iter().any(advanced_end(target.0)));
        detached = first(detached, outcomes.iter().any(requested(target.0)));
        if marked(&handed.cell.volume(1), target.0) {
            break;
        }
    }
    assert!(marked(&handed.cell.volume(1), target.0));
    assert!(handed.restart().is_err(), "the held owner stays refused");
    let pair = handed.cell.volume(1).enrolled(third).unwrap();
    let local = local_of(third, handed.volume, pair);
    let done = take_over(&handed.cell, &handed.table, (third, pair), &local);
    let done = done.expect("the third host's takeover preempts the former owner's pair");
    assert_eq!(
        (handed.holder(), done.session().target().owner),
        (pair, third)
    );
    let settle = handed.cell.bounds.config().detach_settle_us;
    let ticks = |from: u64, to: u64| (to - from) / handed.cell.bounds.config().tick_us;
    let at = |step: Option<u64>| ticks(started, step.unwrap());
    assert_eq!(
        (ticks(started, designated), at(ended), at(detached)),
        (4, 4, 5),
        "the rounds from the refusal to the third host's designation, the target's End and its detach"
    );
    let settled = 2 * settle / handed.cell.bounds.config().tick_us;
    assert_eq!(
        ticks(started, handed.cell.now_us),
        5 + settled + 3,
        "the mark"
    );
    handed.cell.clean();
}

#[test]
fn a_pair_cap_beside_an_owner_that_does_not_serve_ends_nothing_and_pages_at_the_unserved_bound() {
    use crate::failover::records::ERA;
    use crate::failover::zone_loop::status::{Blocker, ShardState};
    let run = |serves: bool| {
        let mut bounds = super::config::config_of(8);
        bounds.owner.registrant_max = 3;
        let mut cell = Cell::with(12, 1, true, bounds.validate().unwrap());
        cell.drops = false;
        let record = cell.shard(1);
        let others: Vec<Host> = (1..=12)
            .map(crate::failover::sim::host)
            .filter(|&host| host != record.owner)
            .take(2)
            .collect();
        super::actuate::plant_volume(&cell, 1, |volume| {
            let owned = volume.live(record.owner).unwrap();
            let entry = volume.events.iter_mut().find(|event| event.seq == owned);
            entry.unwrap().instance = Some(super::directory::instance(record.owner.get()));
            for &host in &others {
                let seq = volume.push(EventKind::Attach, host, ERA).unwrap();
                let entry = volume.events.iter_mut().find(|event| event.seq == seq);
                entry.unwrap().instance = Some(super::directory::instance(host.get()));
                let pair = Pair {
                    key: volume.attach_key(host).unwrap(),
                    ..crate::failover::evidence_tests::pair(host.get() as u8, 1, 1)
                };
                let bounds = *cell.bounds.bounds();
                *volume = volume.enroll(host, pair, &bounds).unwrap().unwrap();
            }
        });
        for &host in &others {
            let instance = super::directory::instance(host.get());
            cell.fixture.world.attach(record.active, instance);
            cell.drain(host);
        }
        cell.fixture.owners_serve = serves;
        let (mut parts, mut ends, mut states) = (Vec::new(), 0, Vec::new());
        for _ in 0..BOUND_TICKS + 10 {
            let tick = super::slot_host::part_tick(&mut cell);
            let outcomes = cell.actuate(&tick.survey);
            cell.after_actuate();
            let ending = |step: &Step| matches!(step, Step::End { .. });
            ends += outcomes
                .iter()
                .filter(|outcome| ending(&outcome.step))
                .count();
            states.push(super::survey::state_of(tick.survey.plan(), 1));
            parts.push(tick.part);
        }
        cell.clean();
        (ends, states, parts)
    };
    let (ends, states, parts) = run(false);
    let closed = (ShardState::Closed, Some(Blocker::AttachClosed));
    assert_eq!(states.last(), Some(&closed), "{states:?}");
    assert_eq!(ends, 0, "an owner that does not serve drops no pair");
    let ticket = |id: &str| (id.to_owned(), "ticket".to_owned());
    let tickets = ["no-standby-past-target", "attach-closed", "shard-silent"].map(ticket);
    let page = (UNSERVED.to_owned(), "page".to_owned());
    assert_eq!(fired_rows(&parts), [&tickets[..], &[page]].concat());
    let warmed = parts.iter().position(|part| !part.flags.warm_up).unwrap();
    fires_first_at(UNSERVED, &parts, warmed + BOUND_TICKS);
    let (ends, ..) = run(true);
    assert_eq!(ends, 2, "the same attaches end once the owner serves");
}

#[test]
fn two_planned_handoffs_in_a_row_each_inside_the_bound_never_add_up_to_a_page() {
    const DOWN: usize = 60;
    const { assert!(DOWN < BOUND_TICKS && 2 * DOWN > BOUND_TICKS) };
    let acted = |cell: &mut Cell| {
        let tick = super::slot_host::part_tick(cell);
        cell.actuate(&tick.survey);
        cell.after_actuate();
        (tick.survey.status().shards[0].unserved, tick.part)
    };
    let (mut cell, ..) = seeded();
    let mut parts = Vec::new();
    for handoff in ["first", "second"] {
        let transferred = Handed::transferred(cell, |_, transfer| transfer().unwrap());
        let mut handed = transferred.owned();
        for down in 0..DOWN {
            let (unserved, part) = acted(&mut handed.cell);
            let counted = unserved.map(|held| held.counted_us);
            let ticks = down as u64 * handed.cell.bounds.config().tick_us;
            assert_eq!(counted, Some(ticks), "{handoff}: {down}");
            parts.push(part);
        }
        handed.restart().expect("the target's restart");
        handed.cell.fixture.owners_serve = true;
        let named = |cell: &Cell| {
            let standby = cell.shard(1).standby;
            standby.is_some_and(|standby| cell.volume(1).enrolled(standby).is_some())
        };
        for served in 1..=SERVED_TICKS {
            let (unserved, part) = acted(&mut handed.cell);
            assert_eq!(unserved.is_none(), served == SERVED_TICKS, "{handoff}");
            parts.push(part);
        }
        assert!(named(&handed.cell), "{handoff}: a standby for the next");
        cell = handed.cell;
    }
    assert_eq!(fired_on_parts(UNSERVED, &parts), 0);
}
