//! The store double supplies the reference versions for checking each act's `Touched` report.

use super::*;
use crate::failover::acts::{Act, abandon, retire};
use crate::failover::loss::Cause;
use crate::failover::poll::{Reads, Verdict};
use crate::failover::poll_tests::{owner, polled};
use crate::failover::reconcile::{Touched, Written};
use crate::storage::store::Version;

fn table(store: &Shared) -> Vec<(Key, Version)> {
    let store = store.0.borrow();
    let at = |key: &Key| (*key, store.current(key).unwrap().version);
    store.keys().map(at).collect()
}

fn version(store: &Shared, key: Key) -> Version {
    store.0.borrow().current(&key).unwrap().version
}

fn kept(read: Version) -> Option<Touched> {
    let written = Written::No;
    Some(Touched { read, written })
}

fn moved(read: Version, to: Version) -> Option<Touched> {
    assert_eq!(to.get(), read.get() + 1);
    let written = Written::At(to);
    Some(Touched { read, written })
}

fn open(read: Version) -> Option<Touched> {
    let written = Written::Unknown;
    Some(Touched { read, written })
}

fn retired_by(store: &Shared, shard: Shard, volume: VolumeId) -> (Act, usize) {
    let (client, requests) = counting(store);
    let act = retire(&mut Reconciler::new(client), shard, volume);
    (act, requests.seen().1)
}

fn abandoned_by(store: &Shared, others: usize) -> (Act, usize) {
    let (client, requests) = counting(store);
    let gate = StandbyGate::qualified();
    let act = abandon(&mut Reconciler::new(client), &gate, sid(), others);
    (act, requests.seen().1)
}

fn displaced() -> (Shared, VolumeId) {
    let (store, _) = spared();
    let target = Target::of(&shard_held(&store));
    let flipped = reconciler(&store).flip(&StandbyGate::qualified(), sid(), target);
    assert!(matches!(flipped, Ok(Flip::Flipped(_))), "{flipped:?}");
    (store, record().active)
}

fn made() -> (Shared, VolumeId) {
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    let made = create(&store, &mut Provisioner::default()).unwrap();
    (store, made.value().volume)
}

pub(super) fn plant_receipt(store: &Shared, edit: impl FnOnce(Receipt) -> Receipt) {
    let key = Key::Replacement(sid());
    let write = crate::storage::store::Write::Exact {
        expect: version(store, key),
        value: edit(stored_receipt(store)).encode(),
    };
    let written = crate::storage::store::Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

#[test]
fn a_retire_commits_and_states_the_versions_it_read_and_wrote() {
    let (store, volume) = displaced();
    let keys = [Key::Volume(volume), Key::Shard(sid())];
    let before = keys.map(|key| version(&store, key));
    let named = shard_held(&store);
    let (first, writes) = retired_by(&store, sid(), volume);
    let after = keys.map(|key| version(&store, key));
    assert_eq!(
        first,
        Act {
            volume: moved(before[0], after[0]),
            shard: moved(before[1], after[1]),
            receipt: None,
            end: Ok(()),
        }
    );
    assert_eq!((writes, first.unknown()), (2, false));
    assert_eq!(stored_volume(&store, volume).state, VolumeState::Retired);
    assert_eq!(shard_held(&store), named);

    let (again, writes) = retired_by(&store, sid(), volume);
    let settled = version(&store, keys[1]);
    assert_eq!(
        again,
        Act {
            volume: kept(after[0]),
            shard: moved(after[1], settled),
            receipt: None,
            end: Ok(()),
        }
    );
    assert_eq!((writes, version(&store, keys[0])), (1, after[0]));
}

#[test]
fn a_retire_refuses_by_name_before_any_write() {
    let id = vol("vol-0e");
    let unnamed = |store: &Shared| {
        attach_unnamed(store, id, SPARE);
    };
    let foreign = |store: &Shared| {
        let other = second_shard(store);
        attach_for(&mut reconciler(store), other, id, SPARE);
    };
    let (creating, _) = create_in_flight();
    let rows = [
        ("active", world(), record().active, ReconcileError::Named),
        ("spare", spared().0, vol("vol-0b"), ReconcileError::Named),
        ("no shard", world(), id, ReconcileError::ForeignVolume),
        ("another shard", world(), id, ReconcileError::ForeignVolume),
        (
            "issued create",
            creating,
            first_created(),
            ReconcileError::Conflict,
        ),
        (
            "no record",
            world(),
            id,
            ReconcileError::Store(StoreError::Absent),
        ),
    ];
    for (row, store, volume, refusal) in rows {
        match row {
            "no shard" => unnamed(&store),
            "another shard" => foreign(&store),
            _ => {}
        }
        let before = table(&store);
        let (act, writes) = retired_by(&store, sid(), volume);
        assert_eq!((act.end, writes), (Err(refusal), 0), "{row}");
        assert!(!act.unknown(), "{row}");
        assert_eq!(table(&store), before, "{row}");
        let written = [act.volume, act.shard].map(|touched| touched.map(|held| held.written));
        assert!(
            written.iter().flatten().all(|held| *held == Written::No),
            "{row}: {act:?}"
        );
    }
}

#[test]
fn a_served_volume_is_refused_and_a_displaced_owner_reads_deposed_either_way() {
    let store = world();
    let before = table(&store);
    let (served, _) = retired_by(&store, sid(), record().active);
    assert_eq!(served.end, Err(ReconcileError::Named));
    assert_eq!(table(&store), before);

    let (store, volume) = displaced();
    let holder = crate::failover::poll::Holder { volume, ..owner() };
    let target = Target::of(&empty());
    let read = |with_shard: bool| {
        let (shard, held) = (shard_held(&store), stored_volume(&store, volume));
        let reads = Reads {
            shard: with_shard.then_some(&shard),
            volume: Some(&held),
            ..Reads::default()
        };
        polled(&holder, target, Ok(()), &reads)
    };
    assert_eq!(
        (read(true), read(false)),
        (Verdict::Deposed, Verdict::Unobserved)
    );
    assert_eq!(retired_by(&store, sid(), volume).0.end, Ok(()));
    assert_eq!(
        (read(true), read(false)),
        (Verdict::Deposed, Verdict::Deposed)
    );
}

const OPEN: [Arm; 6] = [
    UNKNOWN[0],
    UNKNOWN[1],
    UNKNOWN[2],
    UNKNOWN[3],
    Arm::Throttled { commit: true },
    Arm::Throttled { commit: false },
];

#[test]
fn an_open_outcome_of_a_retire_is_unknown_and_is_sent_once() {
    for arm in OPEN {
        for (requests, sent) in [(RETIRE_WRITE, 1), (RETIRE_SETTLE, 2)] {
            let (store, volume) = displaced();
            let read = [Key::Volume(volume), Key::Shard(sid())].map(|key| version(&store, key));
            park(&store, requests, arm);
            let (act, writes) = retired_by(&store, sid(), volume);
            let row = format!("{arm:?} at write {sent}");
            assert_eq!(
                (act.end, act.unknown(), writes),
                (Err(ReconcileError::Store(StoreError::Unknown)), true, sent),
                "{row}"
            );
            let expected = match sent {
                1 => (open(read[0]), kept(read[1])),
                _ => (
                    moved(read[0], version(&store, Key::Volume(volume))),
                    open(read[1]),
                ),
            };
            assert_eq!((act.volume, act.shard), expected, "{row}");
            assert_eq!(retired_by(&store, sid(), volume).0.end, Ok(()), "{row}");
        }
    }
}

#[test]
fn a_lost_condition_and_a_failed_read_are_no_open_outcome() {
    let condition = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    let (store, volume) = displaced();
    let read = version(&store, Key::Shard(sid()));
    let rival = store.clone();
    let hook = hooked(&store, Key::Shard(sid()), Point::BeforeWrite, move || {
        bump(&rival)
    });
    let raced = Client::open(hook, MemLog::default()).unwrap();
    let act = retire(&mut Reconciler::new(raced), sid(), volume);
    assert_eq!((act.end, act.unknown()), (Err(condition), false));
    assert!(matches!(
        act.volume.map(|held| held.written),
        Some(Written::At(_))
    ));
    assert_eq!(act.shard, kept(read));

    for requests in [0, 1] {
        let (store, volume) = displaced();
        park(&store, requests, Arm::Unavailable);
        let (act, writes) = retired_by(&store, sid(), volume);
        let unread = Err(ReconcileError::Store(StoreError::Unavailable));
        assert_eq!((act.end, act.unknown(), writes), (unread, false, 0));
    }
}

#[test]
fn a_failed_watermark_log_leaves_a_write_open_and_a_read_not() {
    for behind_a_write in [false, true] {
        let (store, volume) = displaced();
        let log = MemLog::default();
        let fail = log.fail.clone();
        let point = match behind_a_write {
            true => Point::AfterWrite,
            false => Point::AfterRead,
        };
        let hook = hooked(&store, Key::Shard(sid()), point, move || fail.set(true));
        let client = Client::open(hook, log).unwrap();
        let act = retire(&mut Reconciler::new(client), sid(), volume);
        let lost = Err(ReconcileError::Store(StoreError::Log));
        assert_eq!((act.end, act.unknown()), (lost, behind_a_write));
    }
}

const ABANDON_RETIRE: usize = 6;
const ABANDON_SETTLE: usize = 7;
const ABANDON_MOVE: usize = 10;

#[test]
fn an_abandon_commits_behind_a_retire_and_opens_the_next_attempt() {
    for (others, retired_first) in [(0, false), (1, false), (0, true)] {
        let (store, made) = made();
        if retired_first {
            retired(&store, made);
        }
        let keys = [
            Key::Volume(made),
            Key::Shard(sid()),
            Key::Replacement(sid()),
        ];
        let before = keys.map(|key| version(&store, key));
        let (act, writes) = abandoned_by(&store, others);
        let after = keys.map(|key| version(&store, key));
        let row = format!("beside {others}, retired {retired_first}");
        let volume = match retired_first {
            true => kept(before[0]),
            false => moved(before[0], after[0]),
        };
        assert_eq!(
            act,
            Act {
                volume,
                shard: moved(before[1], after[1]),
                receipt: moved(before[2], after[2]),
                end: Ok(()),
            },
            "{row}"
        );
        assert_eq!(writes, 3 - usize::from(retired_first), "{row}");
        assert_eq!(stored_volume(&store, made).state, VolumeState::Retired);
        let next = stored_receipt(&store);
        assert_eq!(
            (next.attempt, next.phase, next.held),
            (2, Phase::Open, others > 0),
            "{row}"
        );
    }
}

#[test]
fn an_abandon_refuses_by_name_before_any_write() {
    let held = |store: &Shared, _: VolumeId| {
        receipt_after(store, 1);
    };
    let moved_on = |store: &Shared, _: VolumeId| {
        let target = Target::of(&shard_held(store));
        let other = attach(&mut reconciler(store), vol("vol-0f"), SPARE + 1);
        let mut steps = reconciler(store);
        steps.add_spare(sid(), target, &other).unwrap();
        let gate = StandbyGate::qualified();
        steps.flip(&gate, sid(), target).unwrap();
    };
    let last = |store: &Shared, _: VolumeId| {
        plant_receipt(store, |held| Receipt {
            attempt: u32::MAX,
            ..held
        })
    };
    let open = |store: &Shared, _: VolumeId| {
        plant_receipt(store, |held| Receipt {
            phase: Phase::Open,
            ..held
        })
    };
    let foreign = |store: &Shared, made: VolumeId| {
        edit_volume(store, made, |held| VolumeRecord {
            shard: Shard::new(8),
            ..held.clone()
        })
    };
    let spare = |store: &Shared, made: VolumeId| {
        let target = Target::of(&shard_held(store));
        let attached = reconciler(store)
            .record_attach(made, host(SPARE), ERA)
            .unwrap();
        let named = reconciler(store).add_spare(sid(), target, &attached);
        assert!(named.is_ok(), "{named:?}");
    };
    let exit = |store: &Shared, made: VolumeId| {
        plant_receipt(store, |held| Receipt {
            cause: Cause::OwnerLostUnfenced {
                owner: host(OWNER),
                attempts: 1,
                run: 1,
            },
            ..held
        });
        foreign(store, made);
    };
    type Edit<'a> = &'a dyn Fn(&Shared, VolumeId);
    let rows: [(&str, Edit<'_>, usize, ReconcileError); 7] = [
        ("held", &held, 1, ReconcileError::Held),
        ("open", &open, 0, ReconcileError::Stale),
        ("moved on", &moved_on, 0, ReconcileError::Stale),
        ("last attempt", &last, 0, ReconcileError::Conflict),
        ("another shard", &foreign, 0, ReconcileError::ForeignVolume),
        ("named spare", &spare, 0, ReconcileError::Named),
        ("exit", &exit, 1, ReconcileError::ForeignVolume),
    ];
    for (row, edit, others, refusal) in rows {
        let (store, made) = made();
        edit(&store, made);
        let before = table(&store);
        let read = version(&store, Key::Replacement(sid()));
        let (act, writes) = abandoned_by(&store, others);
        assert_eq!((act.end, writes), (Err(refusal), 0), "{row}");
        assert_eq!((act.receipt, act.unknown()), (kept(read), false), "{row}");
        assert_eq!(table(&store), before, "{row}");
    }
    let (act, writes) = abandoned_by(&world(), 0);
    let absent = Err(ReconcileError::Store(StoreError::Absent));
    assert_eq!((act.end, act.receipt, writes), (absent, None, 0));
}

#[test]
fn a_hold_behind_the_retirement_refuses_the_move_and_the_act_states_the_retirement() {
    let (store, made) = made();
    let latching = store.clone();
    let hook = hooked(&store, Key::Shard(sid()), Point::AfterWrite, move || {
        receipt_after(&latching, 1);
    });
    let client = Client::open(hook, MemLog::default()).unwrap();
    let gate = StandbyGate::qualified();
    let act = abandon(&mut Reconciler::new(client), &gate, sid(), 0);
    assert_eq!((act.end, act.unknown()), (Err(ReconcileError::Held), false));
    let written = [act.volume, act.shard, act.receipt].map(|held| held.unwrap().written);
    assert!(
        matches!(written, [Written::At(_), Written::At(_), Written::No]),
        "{act:?}"
    );
    assert_eq!(stored_volume(&store, made).state, VolumeState::Retired);
}

#[test]
fn an_open_outcome_of_an_abandon_is_unknown_and_is_sent_once() {
    for arm in OPEN {
        for (requests, sent) in [(ABANDON_RETIRE, 1), (ABANDON_SETTLE, 2), (ABANDON_MOVE, 3)] {
            let (store, _) = made();
            park(&store, requests, arm);
            let (act, writes) = abandoned_by(&store, 0);
            let row = format!("{arm:?} at write {sent}");
            assert_eq!(
                (act.end, act.unknown(), writes),
                (Err(ReconcileError::Store(StoreError::Unknown)), true, sent),
                "{row}"
            );
            let touched = [act.volume, act.shard, act.receipt].map(|held| held.unwrap().written);
            for (at, written) in touched.into_iter().enumerate() {
                let expected = match (at + 1).cmp(&sent) {
                    std::cmp::Ordering::Less => matches!(written, Written::At(_)),
                    std::cmp::Ordering::Equal => written == Written::Unknown,
                    std::cmp::Ordering::Greater => written == Written::No,
                };
                assert!(expected, "{row}: {act:?}");
            }
        }
    }
}

#[test]
fn an_abandon_beside_others_holds_an_ended_exit_that_was_released() {
    for others in [0, 1] {
        let (store, _) = made();
        plant_receipt(&store, |held| Receipt {
            released: true,
            cause: Cause::OwnerLostUnfenced {
                owner: host(SPARE),
                attempts: 1,
                run: 1,
            },
            ..held
        });
        assert_eq!(abandoned_by(&store, others).0.end, Ok(()), "{others}");
        let next = stored_receipt(&store);
        assert_eq!(
            (next.attempt, next.cause, next.released, next.held),
            (2, Cause::Loss, false, others > 0),
            "{others}"
        );
    }
}
