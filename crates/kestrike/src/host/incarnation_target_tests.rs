//! Each history runs C, the named standby, through its wait and then through its next incarnation.
//! In the first history the wait's park writes the record a committed transfer leaves.
//! In the second history a nomination starts the takeover. The takeover writes the shard record before connect
//! returns `SpdkAttachError::Connect`.

use super::*;
use crate::failover::report::VolumeEntry;
use crate::failover::rollout::grade::graded;
use crate::failover::rollout::tests as gate;
use crate::failover::rollout::{Action, ActionKind, Grade, Reason};

struct Reached {
    waited: Exit,
    parked: Vec<Status>,
    left: Option<Status>,
    written: ShardRecord,
    starting: Option<Status>,
    restarted: Exit,
    kind: Option<RecoveryKind>,
    last: Option<Status>,
    bumped: ShardRecord,
}

fn reached(takeover: bool) -> Reached {
    let world = World::standby();
    let link: &'static Link = Box::leak(Box::default());
    let before = shard_now(&world.store);
    let parked = RefCell::new(Vec::new());
    let witness = witness_of(&world.store);
    let mut transfer = || {
        parked.borrow_mut().extend(link.status.take());
        rewrite(&world.store, |record| taken(&record, c_host()));
    };
    let mut nominate = || {
        parked.borrow_mut().extend(link.status.take());
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let drive = match takeover {
        false => Drive {
            holder: c_holder(),
            park: &mut transfer,
            ..Drive::plain()
        },
        true => Drive {
            refused: Some(SpdkAttachError::Connect),
            ..nominated(&mut nominate)
        },
    };
    let ran = incarnation(&world, link, drive);
    let waited = ran.ending.expect("the wait ends").exit;
    let written = shard_now(&world.store);
    assert_eq!(written, taken(&before, c_host()));
    assert!(commands(&world.registry).is_empty());
    let left = link.status.take();
    let served = restarts(&world, link, (7, &waited), true);
    Reached {
        waited,
        parked: parked.into_inner(),
        left,
        written,
        starting: served.starting,
        restarted: served.exit,
        kind: served.part.kind,
        last: served.last,
        bumped: shard_now(&world.store),
    }
}

struct Restarted {
    exit: Exit,
    starting: Option<Status>,
    last: Option<Status>,
    part: Part,
    requests: Vec<Request>,
}

fn restarts(
    world: &World,
    link: &'static Link,
    (number, ended): (u32, &Exit),
    entered: bool,
) -> Restarted {
    let starting = Rc::new(RefCell::new(None));
    let taking = Rc::clone(&starting);
    let drive = Drive {
        holder: c_holder(),
        run: run(number),
        entered,
        ended: Some(Label::from(ended)),
        connecting: Box::new(move || *taking.borrow_mut() = link.status.take()),
        ..Drive::plain()
    };
    let ran = incarnation(world, link, drive);
    Restarted {
        exit: ran.ending.expect("a restart role ends").exit,
        starting: starting.borrow_mut().take(),
        last: link.status.take(),
        part: ran.status.recovery(0),
        requests: ran.before_stop,
    }
}

fn differing(left: &VolumeEntry, right: &VolumeEntry) -> Vec<String> {
    let (left, right) = (format!("{left:#?}"), format!("{right:#?}"));
    (left.lines().zip(right.lines()))
        .filter(|(left, right)| left != right)
        .map(|(left, right)| format!("{} | {}", left.trim(), right.trim()))
        .collect()
}

#[test]
fn a_target_serves_with_one_entry_after_a_transfer_and_after_its_own_unfinished_takeover() {
    let (handed, took) = (reached(false), reached(true));
    assert_eq!(handed.waited, Exit::Rerun(Rerun::RoleChanged));
    assert_eq!(took.waited, Exit::Rerun(Rerun::Takeover));
    assert_eq!(handed.written, took.written);
    for (name, history) in [("transfer", &handed), ("takeover", &took)] {
        for status in history.parked.iter().chain(&history.left) {
            let role = status.entry.and_then(|entry| entry.role);
            println!(
                "{name}\twait\t{:?}\t{:?}\t{role:?}",
                status.phase, status.ended
            );
        }
        let starting = history.starting.as_ref().expect("a starting status");
        println!(
            "{name}\tstarting\t{:?}\t{:?}\t{}",
            starting.phase,
            starting.ended,
            starting.entry.is_some()
        );
        let last = history.last.as_ref().expect("the tenure's last status");
        let entry = last.entry.as_ref().expect("the tenure's entry");
        println!(
            "{name}\tlast\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}",
            last.phase,
            last.ended,
            entry.tenure,
            entry.recovery.kind,
            entry.recovery.outcome,
            entry.recovery.attempts,
            entry.served
        );
        assert_eq!(history.restarted, Exit::Stopped, "{name}");
        assert_eq!(history.kind, Some(RecoveryKind::Lineage), "{name}");
        assert_eq!(history.bumped, taken(&history.written, c_host()), "{name}");
        assert_eq!(
            (starting.ended, last.ended),
            (Some(Label::Rerun), Some(Label::Rerun))
        );
    }
    let entries = [&handed, &took].map(|history| {
        let last = history.last.as_ref().expect("the tenure's last status");
        last.entry.expect("the tenure's entry")
    });
    let differs = differing(&entries[0], &entries[1]);
    println!("differing\t{}\t{differs:?}", differs.len());
    assert_eq!(differs, Vec::<String>::new());
}

fn handed_to_c(world: &World, link: &'static Link) -> Exit {
    let mut transfer = || rewrite(&world.store, |record| taken(&record, c_host()));
    let drive = Drive {
        holder: c_holder(),
        park: &mut transfer,
        ..Drive::plain()
    };
    let ran = incarnation(world, link, drive);
    let waited = ran.ending.expect("the wait ends").exit;
    assert_eq!(waited, Exit::Rerun(Rerun::RoleChanged));
    let _ = link.status.take();
    waited
}

struct Held {
    held: Restarted,
    held_record: ShardRecord,
    issued: String,
    served: Restarted,
    record: ShardRecord,
}

fn held_then_served(budget: usize) -> Held {
    let world = World::standby();
    let link: &'static Link = Box::leak(Box::default());
    let waited = handed_to_c(&world, link);
    world.registry.borrow_mut().budget = Some(budget);
    let held = restarts(&world, link, (7, &waited), false);
    world.registry.borrow_mut().budget = None;
    let held_record = shard_now(&world.store);
    let issued = format!("{:?}", commands(&world.registry));
    let served = restarts(&world, link, (8, &held.exit), true);
    Held {
        held,
        held_record,
        issued,
        served,
        record: shard_now(&world.store),
    }
}

#[test]
fn a_target_held_ahead_of_its_bump_serves_at_that_bump_and_one_held_behind_it_serves_one_above() {
    use RecoveryKind::{Lineage, Restart};
    let rows = [
        ("first-command", 0, 5, 12, Lineage),
        ("second-command", 1, 6, 14, Lineage),
        ("third-command", 2, 6, 14, Restart),
    ];
    for (name, budget, held_at, epoch, kind) in rows {
        let ran = held_then_served(budget);
        let held = ran.held;
        let handed = held
            .last
            .map(|status| (status.phase, status.entry.is_some()));
        println!(
            "{name}\theld\t{:?}\t{}\t{:?}\t{:?}\t{:?}\t{handed:?}\t{}",
            held.exit,
            ran.held_record.attempts,
            held.part.kind,
            held.part.outcome,
            held.part.check,
            ran.issued
        );
        assert!(matches!(held.exit, Exit::Held { .. }), "{name}");
        assert_eq!(ran.held_record.attempts, held_at, "{name}");
        assert!(handed.is_none_or(|(_, entry)| !entry), "{name}");
        let last = ran.served.last.expect("the tenure's last status");
        let entry = last.entry.expect("the tenure's entry");
        let recovery = entry.recovery;
        println!(
            "{name}\tserved\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}",
            last.phase,
            last.ended,
            entry.tenure,
            recovery.kind,
            recovery.outcome,
            recovery.attempts
        );
        assert_eq!(ran.served.exit, Exit::Stopped, "{name}");
        assert_eq!(entry.tenure.map(|(_, at)| at.get()), Some(epoch), "{name}");
        assert_eq!(
            (recovery.kind, recovery.outcome),
            (Some(kind), Some(RecoveryOutcome::Completed)),
            "{name}"
        );
    }
}

fn held_on_a_lost_bump_reply() -> (Restarted, ShardRecord, usize) {
    let dry = World::standby();
    let dry_link: &'static Link = Box::leak(Box::default());
    let waited = handed_to_c(&dry, dry_link);
    let requests = restarts(&dry, dry_link, (7, &waited), true).requests;
    let ahead = requests
        .iter()
        .take_while(|request| !matches!(request, Request::Write(..)));
    let reads = ahead
        .filter(|request| matches!(request, Request::Read(_)))
        .count();
    let world = World::standby();
    let link: &'static Link = Box::leak(Box::default());
    let waited = handed_to_c(&world, link);
    for _ in 0..reads {
        world.store.schedule(Arm::Pass);
    }
    world.store.schedule(Arm::Timeout { commit: false });
    let held = restarts(&world, link, (7, &waited), false);
    (held, shard_now(&world.store), reads)
}

#[test]
fn a_target_held_on_a_lost_bump_reply_hands_over_the_held_entry_at_the_tenure_it_read() {
    let (held, record, reads) = held_on_a_lost_bump_reply();
    println!(
        "bump\theld\t{:?}\t{}\t{:?}\t{:?}\t{:?}\t{:?}\t{reads}",
        held.exit,
        record.attempts,
        held.part.kind,
        held.part.outcome,
        held.part.check,
        held.part.store
    );
    let last = held.last.expect("the held restart's final status");
    let entry = last.entry.expect("the final status's entry");
    println!(
        "bump\thanded\t{:?}\t{:?}\t{:?}\t{}",
        last.phase,
        last.ended,
        entry.tenure,
        entry.held_restart()
    );
    assert!(matches!(held.exit, Exit::Held { .. }));
    assert_eq!(record.attempts, 5);
    assert!(entry.held_restart());
    assert_eq!(entry.tenure.map(|(_, at)| at.get()), Some(10));
    assert_eq!((last.phase, last.ended), (Phase::Held, Some(Label::Held)));
}

fn sealed(status: &Status) -> VolumeEntry {
    let entry = status.entry.expect("a status with an entry");
    VolumeEntry {
        phase: Some(status.phase),
        ended: status.ended,
        ..entry
    }
}

fn graded_at_the_gate(
    entry: VolumeEntry,
    record: ShardRecord,
    (former, admitted): (crate::failover::records::Host, u32),
    enrolled: bool,
) -> (Grade, bool) {
    let mut world = gate::World::new();
    world.records.clear();
    world.entries.clear();
    world.states.clear();
    let hosted = world.hosts[&host(1)].clone();
    world.hosts.insert(record.owner, hosted);
    let record = ShardRecord {
        standby: enrolled.then(|| host(2)),
        ..record
    };
    world.put(record);
    world.entries.insert(record.shard, entry);
    let report = world.report(record.owner);
    let action = Action {
        id: gate::operation(7),
        host: former,
        shard: (record.shard, record.generation, admitted),
        volume: record.active,
        kind: ActionKind::Transfer {
            target: record.owner,
        },
        seen: Some((report.writer.boot, report.sequence)),
        admitted_us: world.now_us,
        retry: 0,
    };
    world.later(20);
    graded(&action, &world.observation(), &gate::bounds())
}

#[test]
fn the_gate_grades_the_entries_these_runs_handed_over_as_the_key_states() {
    use Grade::{Healthy, Inconclusive, Unhealthy};
    let before = shard_now(&World::standby().store);
    let admitted = (before.owner, before.attempts);
    let mut rows = Vec::new();
    for (name, takeover) in [("transfer", false), ("takeover", true)] {
        let history = reached(takeover);
        let last = history.last.expect("the tenure's last status");
        rows.push((name, sealed(&last), history.bumped));
    }
    let budgets = [
        ("first-command", 0),
        ("second-command", 1),
        ("third-command", 2),
    ];
    for (name, budget) in budgets {
        let ran = held_then_served(budget);
        let last = ran.served.last.expect("the tenure's last status");
        rows.push((name, sealed(&last), ran.record));
    }
    let (held, record, _) = held_on_a_lost_bump_reply();
    let last = held.last.expect("the held restart's final status");
    rows.push(("bump", sealed(&last), record));
    let read: Vec<_> = (rows.into_iter())
        .map(|(name, entry, record)| {
            let as_run = graded_at_the_gate(entry, record, admitted, false);
            let served = VolumeEntry {
                served: Some(1),
                ..entry
            };
            let enrolled = graded_at_the_gate(served, record, admitted, true);
            println!("{name}\tgrade\t{as_run:?}\t{enrolled:?}");
            (name, as_run, enrolled)
        })
        .collect();
    let healthy = Healthy { full: false };
    let refused = Unhealthy(Reason::RestartRefused);
    let expected = [
        ("transfer", (Inconclusive, true), (healthy, true)),
        ("takeover", (Inconclusive, true), (healthy, true)),
        ("first-command", (Inconclusive, true), (healthy, true)),
        ("second-command", (Inconclusive, false), (healthy, false)),
        ("third-command", (Inconclusive, false), (healthy, false)),
        ("bump", (refused, false), (refused, false)),
    ];
    assert_eq!(read, expected);
}

#[test]
fn the_gate_grades_a_target_behind_its_own_unfinished_takeover_apart_from_one_behind_a_transfer() {
    let before = shard_now(&World::standby().store);
    let admitted = (before.owner, before.attempts);
    let grades = [false, true].map(|takeover| {
        let history = reached(takeover);
        let last = history.last.expect("the tenure's last status");
        let served = VolumeEntry {
            served: Some(1),
            ..sealed(&last)
        };
        graded_at_the_gate(served, history.bumped, admitted, true)
    });
    assert_ne!(
        grades[0], grades[1],
        "a healthy grade with the lineage reading kept releases both beside the former owner's exit"
    );
}
