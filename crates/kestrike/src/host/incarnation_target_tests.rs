use super::standby::{c_holder, nominated, witness_of};
use super::*;
use crate::failover::takeover::tests::taken;
use crate::host::Inbound;
use crate::host::supervise::{Core, Event as Supervised, Output, Policy, Terms, Unpublished};

const S: u64 = 1_000_000;

struct Supervisor {
    core: Core,
    keeper: Unpublished,
    now_us: u64,
}

struct Started {
    run: Run,
    ended: Option<Label>,
    unsettled: bool,
}

impl Supervisor {
    fn new() -> Self {
        let terms = Terms {
            backoff_us: S,
            cap_us: 8 * S,
            run_behind_us: 12 * S,
            start_us: 40 * S,
            tries: 3,
        };
        Self {
            core: Core::new(
                Policy::new(terms, None).unwrap(),
                None,
                &crate::host::time_namespace::Source::INITIAL,
            )
            .unwrap(),
            keeper: Unpublished::new(),
            now_us: 5 * S,
        }
    }

    fn start(&mut self) -> Started {
        let now_us = self.now_us;
        let Some(Output::Start {
            incarnation,
            ended,
            unsettled,
        }) = self.core.step(Supervised::Tick { now_us })
        else {
            panic!("the tick at {now_us} starts no run");
        };
        Started {
            run: (7, incarnation),
            ended,
            unsettled,
        }
    }

    fn saw(&mut self, statuses: &[Status]) {
        for status in statuses {
            let _ = self.core.step(Supervised::status(status));
        }
    }

    fn ended(&mut self, run: Run, label: Option<Label>) {
        let ended_us = self.now_us + S;
        let woken = (self.keeper).end(&mut self.core, run.1, ended_us, label, None);
        let Some(Output::Wake { at_us }) = woken else {
            panic!("the end of {run:?} is answered {woken:?}");
        };
        self.now_us = at_us;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    Nothing,
    UnchangedReads,
    OwnerWrite,
}

fn waits(
    world: &World,
    link: &'static Link,
    started: &Started,
    ahead: Ahead,
) -> (Exit, Vec<Status>) {
    let seen = RefCell::new(Vec::new());
    let mut calls = 0;
    let mut park = || {
        calls += 1;
        seen.borrow_mut().extend(link.status.take());
        match (ahead, calls) {
            (Ahead::OwnerWrite, 2) => rewrite(&world.store, |record| ShardRecord {
                standby: None,
                ..record
            }),
            (Ahead::OwnerWrite | Ahead::UnchangedReads, 3) | (Ahead::Nothing, 1) => {
                rewrite(&world.store, |record| taken(&record, c_host()));
            }
            _ => {}
        }
    };
    let drive = Drive {
        holder: c_holder(),
        run: started.run,
        ended: started.ended,
        unsettled: started.unsettled,
        park: &mut park,
        park_periods: 6,
        ..Drive::plain()
    };
    let ran = incarnation(world, link, drive);
    let exit = ran.ending.expect("the wait ends").exit;
    seen.borrow_mut().extend(link.status.take());
    (exit, seen.into_inner())
}

fn serves(world: &World, link: &'static Link, started: &Started) -> (Exit, Status) {
    let drive = Drive {
        holder: c_holder(),
        run: started.run,
        entered: true,
        ended: started.ended,
        unsettled: started.unsettled,
        ..Drive::plain()
    };
    let ran = incarnation(world, link, drive);
    let exit = ran.ending.expect("a restart role ends").exit;
    (exit, link.status.take().expect("the tenure's last status"))
}

fn label_of(last: &Status) -> (Option<Label>, Option<RecoveryKind>) {
    let entry = last.entry.expect("the tenure's entry");
    (last.ended, entry.recovery.kind)
}

#[test]
fn a_wait_that_began_unsettled_ends_role_changed_only_behind_a_write_of_the_owner() {
    let rows = [
        (false, Ahead::Nothing, Rerun::RoleChanged),
        (true, Ahead::Nothing, Rerun::RoleUnsettled),
        (true, Ahead::UnchangedReads, Rerun::RoleUnsettled),
        (true, Ahead::OwnerWrite, Rerun::RoleChanged),
    ];
    for (unsettled, ahead, rerun) in rows {
        let world = World::standby();
        let link: &'static Link = Box::leak(Box::default());
        let started = Started {
            run: run(5),
            ended: None,
            unsettled,
        };
        let (exit, _) = waits(&world, link, &started, ahead);
        assert_eq!(exit, Exit::Rerun(rerun), "{unsettled} {ahead:?}");
    }
}

#[test]
fn the_target_of_a_handoff_serves_under_role_changed_behind_a_settled_wait() {
    let world = World::standby();
    let link: &'static Link = Box::leak(Box::default());
    let mut supervisor = Supervisor::new();
    let first = supervisor.start();
    assert!(first.unsettled, "a supervisor's start is unsettled");
    let (waited, statuses) = waits(&world, link, &first, Ahead::OwnerWrite);
    assert_eq!(waited, Exit::Rerun(Rerun::RoleChanged));
    supervisor.saw(&statuses);
    supervisor.ended(first.run, Some(Label::from(&waited)));
    let second = supervisor.start();
    assert_eq!(
        (second.ended, second.unsettled),
        (Some(Label::RoleChanged), false)
    );
    let (exit, last) = serves(&world, link, &second);
    assert_eq!(exit, Exit::Stopped);
    let lineage = Some(RecoveryKind::Lineage);
    assert_eq!(label_of(&last), (Some(Label::RoleChanged), lineage));
}

#[test]
fn the_target_of_a_handoff_behind_a_supervisor_s_start_serves_under_rerun() {
    let world = World::standby();
    let link: &'static Link = Box::leak(Box::default());
    let mut supervisor = Supervisor::new();
    let first = supervisor.start();
    let (waited, statuses) = waits(&world, link, &first, Ahead::Nothing);
    assert_eq!(waited, Exit::Rerun(Rerun::RoleUnsettled));
    supervisor.saw(&statuses);
    supervisor.ended(first.run, Some(Label::from(&waited)));
    let second = supervisor.start();
    assert_eq!((second.ended, second.unsettled), (Some(Label::Rerun), true));
    let (exit, last) = serves(&world, link, &second);
    assert_eq!(exit, Exit::Stopped);
    let lineage = Some(RecoveryKind::Lineage);
    assert_eq!(label_of(&last), (Some(Label::Rerun), lineage));
    supervisor.saw(&[last]);
    supervisor.ended(second.run, Some(Label::Stopped));
    let third = supervisor.start();
    assert_eq!(
        (third.ended, third.unsettled),
        (Some(Label::Stopped), false)
    );
}

fn reads_behind_the_nomination() -> usize {
    let world = World::fenced();
    let link: &'static Link = Box::leak(Box::default());
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..nominated(&mut deliver)
    };
    let ran = incarnation(&world, link, drive);
    let requests = [ran.before_stop, ran.recorder.take()].concat();
    let kinds: Vec<&str> = (requests.iter())
        .map(|request| match request {
            Request::Read(Key::Volume(_)) => "volume",
            Request::Read(Key::Shard(_)) => "shard",
            Request::Write(Key::Shard(_), _) => "write",
            _ => "other",
        })
        .take_while(|kind| *kind != "other")
        .collect();
    let begun = ["volume", "shard"];
    let behind = ["volume", "shard", "shard", "volume"];
    assert_eq!(kinds, [&begun[..], &behind[..], &["write"][..]].concat());
    behind.len()
}

fn takes_over(
    world: &World,
    link: &'static Link,
    started: &Started,
    parked: bool,
) -> (Exit, Vec<Status>) {
    let reads = reads_behind_the_nomination();
    let witness = witness_of(&world.store);
    let seen = RefCell::new(Vec::new());
    let mut calls = 0;
    let mut deliver = || {
        calls += 1;
        seen.borrow_mut().extend(link.status.take());
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
        if parked && calls == 1 {
            for _ in 0..reads {
                world.store.schedule(Arm::Pass);
            }
            world.store.schedule(Arm::Hold);
        }
    };
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        run: started.run,
        ended: started.ended,
        unsettled: started.unsettled,
        ..nominated(&mut deliver)
    };
    let ran = incarnation(world, link, drive);
    let exit = ran.ending.expect("the takeover ends the wait").exit;
    seen.borrow_mut().extend(link.status.take());
    (exit, seen.into_inner())
}

fn waits_while_the_write_applies(
    world: &World,
    link: &'static Link,
    started: &Started,
) -> (Exit, Vec<Status>) {
    let seen = RefCell::new(Vec::new());
    let mut calls = 0;
    let mut park = || {
        calls += 1;
        seen.borrow_mut().extend(link.status.take());
        if calls == 1 {
            assert_eq!(world.store.release().len(), 1, "the parked write");
        }
    };
    let drive = Drive {
        holder: c_holder(),
        run: started.run,
        ended: started.ended,
        unsettled: started.unsettled,
        park: &mut park,
        park_periods: 6,
        ..Drive::plain()
    };
    let ran = incarnation(world, link, drive);
    let exit = ran.ending.expect("the wait ends").exit;
    seen.borrow_mut().extend(link.status.take());
    (exit, seen.into_inner())
}

#[test]
fn the_target_behind_its_own_committed_takeover_serves_under_takeover() {
    let world = World::fenced();
    let link: &'static Link = Box::leak(Box::default());
    let before = shard_now(&world.store);
    let mut supervisor = Supervisor::new();
    let first = supervisor.start();
    let (took, statuses) = takes_over(&world, link, &first, false);
    assert_eq!(took, Exit::Rerun(Rerun::Takeover));
    assert_eq!(shard_now(&world.store), taken(&before, c_host()));
    supervisor.saw(&statuses);
    supervisor.ended(first.run, Some(Label::from(&took)));
    let second = supervisor.start();
    assert_eq!(
        (second.ended, second.unsettled),
        (Some(Label::Takeover), true)
    );
    let (exit, last) = serves(&world, link, &second);
    assert_eq!(exit, Exit::Stopped);
    let lineage = Some(RecoveryKind::Lineage);
    assert_eq!(label_of(&last), (Some(Label::Takeover), lineage));
    assert_eq!(last.phase, Phase::Serving);
    supervisor.saw(&[last]);
    supervisor.ended(second.run, Some(Label::from(&exit)));
    let third = supervisor.start();
    assert_eq!(
        (third.ended, third.unsettled),
        (Some(Label::Stopped), false)
    );
}

#[test]
fn a_takeover_write_that_applies_in_the_next_wait_keeps_the_label_takeover() {
    for told in [true, false] {
        let world = World::fenced();
        let link: &'static Link = Box::leak(Box::default());
        let before = shard_now(&world.store);
        let mut supervisor = Supervisor::new();
        let first = supervisor.start();
        let (took, statuses) = takes_over(&world, link, &first, true);
        assert_eq!(took, Exit::Rerun(Rerun::Takeover));
        assert_eq!(shard_now(&world.store), before, "the write is parked");
        supervisor.saw(&statuses);
        supervisor.ended(first.run, Some(Label::from(&took)));
        let second = Started {
            unsettled: told,
            ..supervisor.start()
        };
        assert_eq!(second.ended, Some(Label::Takeover));
        let (waited, statuses) = waits_while_the_write_applies(&world, link, &second);
        assert_eq!(shard_now(&world.store), taken(&before, c_host()));
        let expected = match told {
            true => Rerun::RoleUnsettled,
            false => Rerun::RoleChanged,
        };
        assert_eq!(waited, Exit::Rerun(expected), "told {told}");
        supervisor.saw(&statuses);
        supervisor.ended(second.run, Some(Label::from(&waited)));
        let third = supervisor.start();
        let (exit, last) = serves(&world, link, &third);
        assert_eq!(exit, Exit::Stopped);
        let label = match told {
            true => Label::Takeover,
            false => Label::RoleChanged,
        };
        let lineage = Some(RecoveryKind::Lineage);
        assert_eq!(label_of(&last), (Some(label), lineage), "told {told}");
    }
}

#[test]
fn a_takeover_run_that_ends_with_no_label_leaves_no_role_changed_in_either_order() {
    let rows = [
        (false, true, None),
        (true, true, None),
        (false, false, None),
        (true, false, None),
        (false, false, Some(Label::Rerun)),
        (true, false, Some(Label::Rerun)),
    ];
    for (within, seen, ended) in rows {
        let row = format!("within {within}, seen {seen}, ended {ended:?}");
        let world = World::fenced();
        let link: &'static Link = Box::leak(Box::default());
        let before = shard_now(&world.store);
        let mut supervisor = Supervisor::new();
        let settling = supervisor.start();
        let tenure = (
            crate::net::ownership::ShardGeneration::new(1).unwrap(),
            crate::net::ownership::ActivatedEpoch::new(2).unwrap(),
        );
        let served = Status {
            tenure: Some(tenure),
            ..Status::idle(shard(), c_holder().volume, settling.run, Phase::Serving)
        };
        supervisor.saw(&[served]);
        supervisor.ended(settling.run, Some(Label::Stopped));
        let first = supervisor.start();
        assert!(!first.unsettled, "a run that served settles the state");
        let (took, statuses) = takes_over(&world, link, &first, true);
        assert_eq!(took, Exit::Rerun(Rerun::Takeover));
        assert_eq!(shard_now(&world.store), before, "the write is parked");
        if seen {
            supervisor.saw(&statuses);
        }
        supervisor.ended(first.run, ended);
        let mut next = supervisor.start();
        assert_eq!((next.ended, next.unsettled), (ended, true), "{row}");
        if within {
            let (waited, statuses) = waits_while_the_write_applies(&world, link, &next);
            assert_eq!(waited, Exit::Rerun(Rerun::RoleUnsettled), "{row}");
            supervisor.saw(&statuses);
            supervisor.ended(next.run, Some(Label::from(&waited)));
            next = supervisor.start();
        } else {
            assert_eq!(world.store.release().len(), 1, "the parked write");
        }
        assert_eq!(shard_now(&world.store), taken(&before, c_host()));
        let (exit, last) = serves(&world, link, &next);
        assert_eq!(exit, Exit::Stopped);
        let label = match within {
            true => Some(Label::Rerun),
            false => ended,
        };
        let lineage = Some(RecoveryKind::Lineage);
        assert_eq!(label_of(&last), (label, lineage), "{row}");
    }
}

#[test]
fn a_park_that_began_unsettled_leaves_unsettled_at_its_role_change() {
    for (unsettled, left) in [(false, Rerun::RoleChanged), (true, Rerun::RoleUnsettled)] {
        let (world, link) = (World::fresh(), Link::default());
        for _ in 0..5 {
            world.store.schedule(Arm::Pass);
        }
        world.store.schedule(Arm::Timeout { commit: false });
        let late = world.store.clone();
        let mut lands = move || {
            rewrite(&late, |record| ShardRecord {
                attempts: 1,
                ..record
            });
        };
        let drive = Drive {
            unsettled,
            park: &mut lands,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a fresh role runs its sequence");
        assert_eq!(ending.left, Some(Exit::Rerun(left)), "{unsettled}");
    }
}
