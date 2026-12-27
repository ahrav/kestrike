use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use super::deadline_tests::beyond_root;
use super::tests::{Wire, attachment, bound_unit, endpoint, host_over, inline, release, unread};
use super::{Custody, bring_up, turn};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests::shard_now;
use crate::failover::serving::{Cause, State};
use crate::host::fallback::Verdict;
use crate::host::link::Link;
use crate::host::recover::Role;
use crate::host::recover_tests::{own_holds, recovered_on, role_pair, tenure};
use crate::host::serve::tests::warm_volume;
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::Owner;
use crate::net::owner_tests::Mux;
use crate::storage::device::sim::SimControl;
use crate::storage::gate_fixture::{Reserving, Ticking, arena_with};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{EngineBudget, Readiness, ServingClock};

const SECOND_US: u64 = 1_000_000;
const WARM_VOLUME_OBJECTS: [u8; 4] = [1, 2, 3, 4];
const FURTHER_POLLS: usize = 64;

#[derive(Default)]
struct Script {
    now_us: Cell<u64>,
    suspended: Cell<bool>,
}

struct Scripted(Rc<Script>);

impl ServingClock for Scripted {
    fn now_us(&self) -> Option<u64> {
        (!self.0.suspended.get()).then(|| self.0.now_us.get())
    }

    fn clear_suspend(&mut self) {
        self.0.suspended.set(false);
    }

    fn suspended(&self) -> bool {
        self.0.suspended.get()
    }
}

#[derive(Debug, Clone, Copy)]
enum Passes {
    Suspend(u64),
    Counted(u64),
}

impl Passes {
    fn apply(self, script: &Script) {
        let (Self::Suspend(us) | Self::Counted(us)) = self;
        script.now_us.set(script.now_us.get() + us);
        script.suspended.set(matches!(self, Self::Suspend(_)));
    }
}

fn granted(storage: &crate::storage::Storage<TestPlatform>) -> Vec<u8> {
    let bound = |n: &u8| bound_unit(storage, &object_key(*n)).is_some();
    WARM_VOLUME_OBJECTS.into_iter().filter(bound).collect()
}

#[derive(Debug, PartialEq)]
struct Served {
    exit_of_the_turn: Option<Exit>,
    cause: Option<Cause>,
    word: Readiness,
    granted: Vec<u8>,
    after_further_polls: (State, Vec<u8>),
}

type TestOwner<'s, 'a, 'm> = Owner<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>>;

fn turn_clock<'c>(control: &'c SimControl, script: &'c Script) -> impl Fn() -> u64 + 'c {
    let turns = Cell::new(0_u64);
    move || {
        turns.set(turns.get() + 1);
        assert!(turns.get() < 4_000, "the owner's turns never ended");
        control.tick(64);
        script.now_us.set(script.now_us.get() + 100);
        turns.get() * 100
    }
}

fn served_through(passes: Passes) -> Served {
    let (store, media) = warm_volume();
    let registry = own_holds();
    let (arena, fencing) = (arena_with(16, 9), Ticking::default());
    let (disk, control) = host_over(&registry, &media, role_pair(Role::Restart, &store));
    let script = Rc::new(Script::default());
    let serving = Box::new(Scripted(Rc::clone(&script)));
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut attempts, 0);
    let recovery = recovered_on(
        Role::Restart,
        &store,
        disk,
        &arena,
        &fencing,
        serving,
        marks,
    );
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let now_us = turn_clock(&control, &script);
    let gate = HostGate::qualified();
    let mut owner: TestOwner<'_, '_, '_> = inline(|| {
        bring_up(
            (&gate, &Source::INITIAL),
            tenure(recovery),
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            &now_us,
            unread(&Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("premise: the bring-up ended {:?}", unbrought.exit));
    let stop = AtomicBool::new(false);
    let mut recorded = false;
    let mut sink = std::io::sink();
    let mut duties = |_: &mut TestOwner<'_, '_, '_>, _: u64| None;
    let exit = turn(
        &gate,
        &mut owner,
        &stop,
        now_us(),
        &mut duties,
        (&mut recorded, &mut sink),
    );
    assert_eq!(exit, None, "premise: the tenure serves");
    assert_eq!(granted(&volume_storage), WARM_VOLUME_OBJECTS, "premise");
    passes.apply(&script);
    let exit_of_the_turn = turn(
        &gate,
        &mut owner,
        &stop,
        now_us(),
        &mut duties,
        (&mut recorded, &mut sink),
    );
    let cause = owner.authority_withdrawal();
    let word = owner.readiness();
    let granted_now = granted(&volume_storage);
    for _ in 0..FURTHER_POLLS {
        owner.poll(now_us());
    }
    let after_further_polls = (owner.authority_state(), granted(&volume_storage));
    drop(release(Custody::Owner(Box::new(owner)), &control));
    Served {
        exit_of_the_turn,
        cause,
        word,
        granted: granted_now,
        after_further_polls,
    }
}

#[test]
fn a_suspend_ends_the_serving_tenure_as_a_rerun_and_no_recovered_entry_is_granted_after_it() {
    for seconds in [30, 90, 3_600] {
        let served = served_through(Passes::Suspend(seconds * SECOND_US));
        let ended = Served {
            exit_of_the_turn: Some(Exit::Rerun(Rerun::Withdrawn)),
            cause: Some(Cause::Suspend),
            word: Readiness::Withheld,
            granted: Vec::new(),
            after_further_polls: (State::Withdrawn, Vec::new()),
        };
        assert_eq!(served, ended, "a suspend of {seconds} s");
    }
}

#[test]
fn control_time_the_serving_clock_counts_ends_no_tenure_and_every_recovered_entry_stays_granted() {
    for seconds in [30, 90, 3_600] {
        let served = served_through(Passes::Counted(seconds * SECOND_US));
        assert_eq!(
            (served.exit_of_the_turn, served.cause, served.word),
            (None, None, Readiness::Live),
            "{seconds} s"
        );
        assert_eq!(served.granted, WARM_VOLUME_OBJECTS, "{seconds} s");
        assert_eq!(
            served.after_further_polls,
            (State::Serving, WARM_VOLUME_OBJECTS.to_vec()),
            "{seconds} s"
        );
    }
}

#[test]
fn a_suspend_inside_a_warm_load_ends_the_bring_up_held_with_the_checkpoint_named() {
    let (store, media) = warm_volume();
    let named = shard_now(&store).checkpoint;
    assert!(named.is_some(), "premise: the record names a checkpoint");
    let registry = own_holds();
    let (arena, fencing) = (arena_with(16, 9), Ticking::default());
    let (disk, control) = host_over(&registry, &media, role_pair(Role::Restart, &store));
    let script = Rc::new(Script::default());
    let serving = Box::new(Scripted(Rc::clone(&script)));
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut attempts, 0);
    let recovery = recovered_on(
        Role::Restart,
        &store,
        disk,
        &arena,
        &fencing,
        serving,
        marks,
    );
    let acquired = tenure(recovery);
    let target = acquired.authority.session().target();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let turns = turn_clock(&control, &script);
    let slept = Cell::new(false);
    let now_us = || {
        if !slept.get() && beyond_root(&control) > 0 {
            Passes::Suspend(3_600 * SECOND_US).apply(&script);
            slept.set(true);
        }
        turns()
    };
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            now_us,
            unread(&Link::default()),
        )
    });
    assert!(slept.get(), "premise: the load read past the root area");
    let Err(unbrought) = brought else {
        panic!("the bring-up reached Live behind a suspend inside its load");
    };
    let held = unbrought.verdict.as_ref().map(|decided| decided.verdict());
    let Custody::Owner(owner) = &unbrought.custody else {
        panic!("premise: the bring-up returned its owner");
    };
    assert_eq!(
        (
            unbrought.exit.clone(),
            owner.authority_withdrawal(),
            owner.readiness()
        ),
        (
            Exit::Held { recovery: target },
            Some(Cause::Suspend),
            Readiness::Withheld
        )
    );
    assert_eq!(granted(&volume_storage), [0u8; 0]);
    assert!(matches!(held, Some(Verdict::Hold(_))), "{held:?}");
    assert_eq!(shard_now(&store).checkpoint, named);
    drop(release(unbrought.custody, &control));
}

#[path = "outside_suspend_turn_tests.rs"]
mod outside_suspend_turn;
