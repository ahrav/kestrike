//! The guarded entries over a shard record of `Instance` or `Attached` reach, at `E = 0` and `E = 2`: each of
//! `reserve`, `designate`, `add_spare`, `replacement`, `enroll_standby`, `record_standby`, `flip` and `flip_for`
//! returns `SingleReach` with the store's commit count unchanged. The same fixture at `Shared` reach returns no
//! `SingleReach` from any of them, and its flip commits.

use super::*;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
use crate::failover::records::Reach;
use crate::storage::store::{Store, Write};

const SINGLE: [Reach; 2] = [Reach::Instance, Reach::Attached];

fn all_commits(store: &Shared) -> usize {
    let held = store.0.borrow();
    held.keys().map(|key| held.commit_count(key)).sum()
}

fn restate(store: &Shared, reach: Reach) {
    let key = Key::Shard(sid());
    let held = store.0.borrow().current(&key).cloned().unwrap();
    let read = ShardRecord::decode(&held.value).unwrap();
    let value = ShardRecord { reach, ..read }.encode();
    let write = Write::Exact {
        expect: held.version,
        value,
    };
    let mut raw = store.clone();
    assert!(matches!(raw.write(&key, &write), Outcome::Committed(_)));
}

struct Inputs {
    slot: Slot,
    attached: AttachRecorded,
    holder: Holder,
    request: Retirement,
}

fn fixture(reach: Reach, attempts: u32) -> (Shared, Inputs) {
    let reserved = activated();
    bump(&reserved);
    bump(&reserved);
    let slot = slot_for(&reserved, SPARE);
    let store = activated();
    for _ in 0..attempts {
        bump(&store);
    }
    let attached = attach(&mut reconciler(&store), vol("vol-0b"), SPARE);
    restate(&store, reach);
    let stored = shard_held(&store);
    assert_eq!((stored.reach, stored.attempts), (reach, attempts));
    let active = stored.active;
    let holder = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let request = Retirement::new(
        active,
        Role::Active,
        Target::of(&stored),
        Trigger::VolumeState,
    );
    let inputs = Inputs {
        slot,
        attached,
        holder,
        request: request.unwrap(),
    };
    (store, inputs)
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Step(Result<(), ReconcileError>),
    Standby(Result<(), StandbyRefusal>),
}

fn step<T>(result: Result<T, ReconcileError>) -> Answer {
    Answer::Step(result.map(drop))
}

fn answers(store: &Shared, inputs: &Inputs) -> Vec<(&'static str, Answer, usize, usize)> {
    let gate = StandbyGate::qualified();
    let release = OperatorRelease::diagnosed();
    let active = record().active;
    let target = || crate::storage::store_tests::target_now(store, sid());
    let mut seen = Vec::new();
    let mut run = |name: &'static str, entry: &mut dyn FnMut() -> Answer| {
        let before = all_commits(store);
        let answer = entry();
        seen.push((name, answer, before, all_commits(store)));
    };
    run("reserve", &mut || {
        step(reconciler(store).reserve(
            &gate,
            &Population { cap: 8 },
            &wide(),
            ZONE,
            sid(),
            target(),
            &roomy(host(SPARE)),
            |_| None,
            |_| false,
        ))
    });
    run("designate", &mut || {
        step(reconciler(store).designate(&gate, &inputs.slot, active))
    });
    run("add_spare", &mut || {
        step(reconciler(store).add_spare(sid(), target(), &inputs.attached))
    });
    run("replacement", &mut || {
        step(reconciler(store).replacement(&gate, sid(), (active, Health::Lost), 0, layout()))
    });
    run("enroll_standby", &mut || {
        let mut client = client(store);
        Answer::Standby(
            enroll_standby(&gate, sid(), &inputs.holder, &wide(), &mut client, |_| {
                panic!("a refused enrollment persists nothing")
            })
            .map(drop),
        )
    });
    run("record_standby", &mut || {
        step(reconciler(store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        ))
    });
    run("flip", &mut || {
        step(reconciler(store).flip(&gate, sid(), target()))
    });
    run("flip_for", &mut || {
        step(reconciler(store).flip_for(&release, sid(), &inputs.request))
    });
    drop(run);
    seen
}

#[test]
fn each_guarded_entry_refuses_a_single_reach_shard_with_no_commit() {
    for reach in SINGLE {
        for attempts in [0, 2] {
            let (store, inputs) = fixture(reach, attempts);
            let seen = answers(&store, &inputs);
            assert_eq!(seen.len(), 8);
            for (name, answer, before, after) in seen {
                let refused = match name {
                    "enroll_standby" => Answer::Standby(Err(StandbyRefusal::SingleReach)),
                    _ => Answer::Step(Err(ReconcileError::SingleReach)),
                };
                assert_eq!(answer, refused, "{name} at {reach:?}, E = {attempts}");
                assert_eq!(before, after, "{name} at {reach:?}, E = {attempts}");
            }
            let ready = reconciler(&store).standby_ready(sid(), record().active, host(SPARE));
            assert_eq!(ready, Ok(false), "{reach:?}, E = {attempts}");
        }
    }
}

#[test]
fn the_shared_fixture_passes_every_check_ahead_of_the_guard() {
    for attempts in [0, 2] {
        let (store, inputs) = fixture(Reach::Shared, attempts);
        for (name, answer, _, _) in answers(&store, &inputs) {
            let single = matches!(
                answer,
                Answer::Step(Err(ReconcileError::SingleReach))
                    | Answer::Standby(Err(StandbyRefusal::SingleReach))
            );
            assert!(!single, "{name} at E = {attempts}: {answer:?}");
            if name == "flip" {
                assert_eq!(
                    answer,
                    Answer::Step(Ok(())),
                    "the flip read commits the flip"
                );
            }
        }
    }
}

#[test]
fn create_shard_refuses_a_label_or_a_binding_and_compares_the_reach_it_finds() {
    use crate::failover::records::{Label, LabelState, TenureBinding};
    let label = Label {
        state: LabelState::Pending,
        id: [1; 16],
    };
    let binding = TenureBinding {
        instance: crate::failover::sim::instance_of_host(host(OWNER)),
        execution: [2; 8],
    };
    let single = ShardRecord {
        reach: Reach::Instance,
        ..empty()
    };
    for unclean in [
        ShardRecord {
            label: Some(label),
            ..single
        },
        ShardRecord {
            binding: Some(binding),
            ..single
        },
    ] {
        let store = Shared::new();
        assert_eq!(
            provisioner(&store).create_shard(unclean),
            Err(ReconcileError::Unclean)
        );
        assert_eq!(all_commits(&store), 0);
    }
    let store = Shared::new();
    let created = provisioner(&store).create_shard(single).unwrap();
    assert_eq!(created.value().reach, Reach::Instance);
    assert_eq!(
        provisioner(&store)
            .create_shard(single)
            .map(|read| read.value().reach),
        Ok(Reach::Instance)
    );
    for other in [Reach::Shared, Reach::Attached] {
        let before = all_commits(&store);
        assert_eq!(
            provisioner(&store).create_shard(ShardRecord {
                reach: other,
                ..single
            }),
            Err(ReconcileError::Conflict),
            "{other:?}"
        );
        assert_eq!(all_commits(&store), before);
    }
}
