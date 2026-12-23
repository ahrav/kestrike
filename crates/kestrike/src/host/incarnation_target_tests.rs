//! Each history runs C, the named standby, through its wait and then through its next incarnation.
//! In the first history the wait's park writes the record a committed transfer leaves.
//! In the second history a nomination starts the takeover. The takeover writes the shard record before connect
//! returns `SpdkAttachError::Connect`.

use super::*;
use crate::failover::report::VolumeEntry;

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

#[test]
fn a_target_held_ahead_of_its_bump_serves_at_that_bump_and_one_held_behind_it_serves_one_above() {
    use RecoveryKind::{Lineage, Restart};
    let rows = [
        ("first-command", 0, 5, 12, Lineage),
        ("second-command", 1, 6, 14, Lineage),
        ("third-command", 2, 6, 14, Restart),
    ];
    for (name, budget, held_at, epoch, kind) in rows {
        let world = World::standby();
        let link: &'static Link = Box::leak(Box::default());
        let waited = handed_to_c(&world, link);
        world.registry.borrow_mut().budget = Some(budget);
        let held = restarts(&world, link, (7, &waited), false);
        world.registry.borrow_mut().budget = None;
        let record = shard_now(&world.store);
        let handed = held
            .last
            .map(|status| (status.phase, status.entry.is_some()));
        println!(
            "{name}\theld\t{:?}\t{}\t{:?}\t{:?}\t{:?}\t{handed:?}\t{:?}",
            held.exit,
            record.attempts,
            held.part.kind,
            held.part.outcome,
            held.part.check,
            commands(&world.registry)
        );
        assert!(matches!(held.exit, Exit::Held { .. }), "{name}");
        assert_eq!(record.attempts, held_at, "{name}");
        assert!(handed.is_none_or(|(_, entry)| !entry), "{name}");
        let served = restarts(&world, link, (8, &held.exit), true);
        let last = served.last.expect("the tenure's last status");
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
        assert_eq!(served.exit, Exit::Stopped, "{name}");
        assert_eq!(entry.tenure.map(|(_, at)| at.get()), Some(epoch), "{name}");
        assert_eq!(
            (recovery.kind, recovery.outcome),
            (Some(kind), Some(RecoveryOutcome::Completed)),
            "{name}"
        );
    }
}

#[test]
fn a_target_held_on_a_lost_bump_reply_hands_over_the_held_entry_at_the_tenure_it_read() {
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
    let record = shard_now(&world.store);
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
