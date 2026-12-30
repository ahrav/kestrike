use super::acts::plant_receipt;
use super::*;
use crate::failover::acts::Act;
use crate::failover::loss::{Cause, HoldId, JudgedTenure};
use crate::failover::reconcile::Written;
use crate::failover::release::{declare_loss, release_hold};

fn versions(store: &Shared) -> Vec<(Key, crate::storage::store::Version)> {
    let store = store.0.borrow();
    let at = |key: &Key| (*key, store.current(key).unwrap().version);
    store.keys().map(at).collect()
}

fn released_by(store: &Shared, hold: HoldId) -> (Result<Receipt, ReconcileError>, usize) {
    let (client, requests) = counting(store);
    let release = OperatorRelease::diagnosed();
    let answer = release_hold(&mut Reconciler::new(client), &release, hold);
    (answer.map(Read::into_value), requests.seen().1)
}

fn held_world() -> (Shared, Receipt) {
    let store = world();
    bump(&store);
    let held = receipt_after(&store, 1).into_value();
    assert!(held.held);
    (store, held)
}

fn move_shard(store: &Shared, edit: impl FnOnce(ShardRecord) -> ShardRecord) {
    let (expect, record) = stored(store);
    let write = crate::storage::store::Write::Exact {
        expect,
        value: edit(record).encode(),
    };
    let key = Key::Shard(sid());
    let written = crate::storage::store::Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

#[test]
fn a_release_clears_the_hold_it_names_once() {
    let (store, held) = held_world();
    let hold = HoldId::from(&held);
    let released = Receipt {
        held: false,
        released: true,
        ..held
    };
    assert_eq!(released_by(&store, hold), (Ok(released.clone()), 1));
    assert_eq!(stored_receipt(&store), released);
    assert_eq!(released_by(&store, hold), (Ok(released), 0));
}

#[test]
fn a_release_over_single_reach_takes_a_receipt_whose_mark_reads_as_the_record() {
    let (store, _) = held_world();
    move_shard(&store, |record| ShardRecord {
        reach: Reach::Attached,
        ..record
    });
    let record = shard_held(&store);
    let mark = |attempts| JudgedTenure {
        owner: record.owner,
        attempts,
        committed: false,
    };
    for (attempts, answer) in [
        (record.attempts + 1, Err(ReconcileError::Stale)),
        (record.attempts, Ok(true)),
    ] {
        plant_receipt(&store, |held| Receipt {
            judged: Some(mark(attempts)),
            ..held
        });
        let hold = HoldId::from(&stored_receipt(&store));
        let released = released_by(&store, hold).0.map(|receipt| receipt.released);
        assert_eq!(released, answer, "{attempts}");
    }
}

#[test]
fn a_release_refuses_another_hold_and_a_receipt_its_shard_moved_past_before_any_write() {
    let (_, held) = held_world();
    let hold = HoldId::from(&held);
    let later = Request {
        generation: ShardGeneration::new(held.request.generation.get() + 1).unwrap(),
        ..held.request
    };
    let exit = Cause::OwnerLostUnfenced {
        owner: host(OWNER),
        attempts: 1,
        run: 1,
    };
    let at = |generation: u64| {
        move |record: ShardRecord| ShardRecord {
            generation: ShardGeneration::new(generation).unwrap(),
            ..record
        }
    };
    let single = |record: ShardRecord| ShardRecord {
        reach: Reach::Attached,
        ..record
    };
    let g = held.request.generation.get();
    type Edit<'a> = &'a dyn Fn(ShardRecord) -> ShardRecord;
    let rows: [(&str, HoldId, Option<Edit<'_>>); 8] = [
        (
            "generation",
            HoldId {
                request: later,
                ..hold
            },
            None,
        ),
        (
            "cause",
            HoldId {
                cause: exit,
                ..hold
            },
            None,
        ),
        (
            "attempt",
            HoldId {
                attempt: Some(2),
                ..hold
            },
            None,
        ),
        (
            "no attempt",
            HoldId {
                attempt: None,
                ..hold
            },
            None,
        ),
        ("flipped shard", hold, Some(&at(g))),
        ("later shard", hold, Some(&at(g + 1))),
        ("earlier shard", hold, Some(&at(g - 2))),
        ("unmarked single reach", hold, Some(&single)),
    ];
    for (row, hold, edit) in rows {
        let (store, held) = held_world();
        if let Some(edit) = edit {
            move_shard(&store, edit);
        }
        let before = versions(&store);
        let (answer, writes) = released_by(&store, hold);
        assert_eq!((answer, writes), (Err(ReconcileError::Stale), 0), "{row}");
        assert_eq!(versions(&store), before, "{row}");
        assert_eq!(stored_receipt(&store), held, "{row}");
    }
}

fn active_request(store: &Shared) -> Retirement {
    let record = shard_held(store);
    let target = Target::of(&record);
    let trigger = Trigger::Activation;
    Retirement::new(sid(), record.active, Role::Active, target, trigger).unwrap()
}

type Declared = Result<(Flip, Option<Act>), ReconcileError>;

fn declared_by(
    store: &Shared,
    request: &Retirement,
    approved: (VolumeId, Host),
) -> (Declared, usize) {
    let (client, requests) = counting(store);
    let release = OperatorRelease::diagnosed();
    let steps = &mut Reconciler::new(client);
    let declared = declare_loss(steps, &release, (sid(), request), approved);
    (declared, requests.seen().1)
}

#[test]
fn a_declared_loss_flips_to_the_approved_spare_and_retires_the_displaced_volume() {
    let (store, _) = spared();
    let request = active_request(&store);
    let approved = (vol("vol-0b"), host(SPARE));
    let (declared, _) = declared_by(&store, &request, approved);
    let (flip, act) = declared.unwrap();
    assert!(matches!(flip, Flip::Flipped(_)), "{flip:?}");
    let act = act.unwrap();
    assert_eq!(act.end, Ok(()));
    let written = [act.noted.volume, act.noted.shard].map(|touched| touched.unwrap().written);
    assert!(
        written.iter().all(|held| matches!(held, Written::At(_))),
        "{act:?}"
    );
    let after = shard_held(&store);
    assert_eq!((after.active, after.owner), approved);
    assert_eq!(
        stored_volume(&store, request.volume).state,
        VolumeState::Retired
    );

    let (again, writes) = declared_by(&store, &request, approved);
    assert_eq!((again, writes), (Ok((Flip::Past, None)), 0));
}

#[test]
fn a_declared_loss_over_another_spare_writes_nothing() {
    let another = [
        (vol("vol-0d"), host(SPARE)),
        (vol("vol-0b"), host(SPARE + 1)),
    ];
    for approved in another {
        let (store, _) = spared();
        let before = versions(&store);
        let (declared, writes) = declared_by(&store, &active_request(&store), approved);
        assert_eq!((declared, writes), (Err(ReconcileError::Conflict), 0));
        assert_eq!(versions(&store), before, "{approved:?}");
    }
}
