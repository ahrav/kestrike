use std::rc::Rc;

use super::{Serving, World, key, shard_now, start_up, tenure_over, turn};
use crate::failover::records::{Ancestry, Label, LabelState, Reach, ShardRecord};
use crate::failover::retire::Target;
use crate::host::fallback::{self, Fallback, fall_back};
use crate::host::renewal::Renewal;
use crate::host::serve::tests::{Wire, attachment, endpoint, inline, warm_volume_with};
use crate::host::serve::{Custody, Rising, Unbrought};
use crate::host::{Exit, HostGate};
use crate::net::owner_tests::Mux;
use crate::storage::device::sim::{Media, SimDisk, sim_attached};
use crate::storage::gate_fixture::arena_with;
use crate::storage::store::Read;
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, config_for, facts};
use crate::storage::warm_sim::storage;
use crate::storage::{EngineBudget, Labeled, LoadRefusal, MetadataOutcome, Operation, Readiness};

fn incarnation<R>(
    (world, media): (&World, &Media),
    label: Labeled,
    then: impl FnOnce(&mut Held<'_, '_, '_>, &Read<ShardRecord>, usize) -> R,
) -> Result<(Readiness, usize, usize), R> {
    let arena = arena_with(16, 9);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(media), facts(BUFFER));
    let own =
        crate::host::recover_tests::role_pair(crate::host::recover::Role::Restart, &world.store);
    let warm = shard_now(&world.store).1.checkpoint.is_some();
    let mut tenure = tenure_over(world, &arena, disk, &control, own, warm);
    tenure.authority = tenure.authority.labeled(label);
    let committed = client(&world.store)
        .read::<ShardRecord>(key())
        .expect("the bumped record");
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    let rising = inline(|| {
        for _ in 0..4_000 {
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), world);
            if rising != Rising::Initializing {
                return rising;
            }
        }
        panic!("the bring-up never ended");
    });
    let writes = control.accepted(Operation::Write);
    match rising {
        Rising::Short(exit) => {
            let mut held = Unbrought {
                exit,
                custody: Custody::Owner(Box::new(owner)),
                named: Some(committed.clone()),
            };
            Err(then(&mut held, &committed, writes))
        }
        _ => Ok((
            owner.readiness(),
            crate::storage::owner_fixture::residents(&storage),
            writes,
        )),
    }
}

type Held<'s, 'a, 'm> = Unbrought<'s, 'a, 'm, TestPlatform, SimDisk, Mux<'a>>;

fn owner<'u, 's, 'a, 'm>(held: &'u Held<'s, 'a, 'm>) -> &'u Serving<'s, 'a, 'm> {
    let Custody::Owner(owner) = &held.custody else {
        panic!("the bring-up returns its owner");
    };
    owner
}

fn labeled(world: &World, label: Option<Label>) {
    crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
        label,
        ..record
    });
}

#[test]
fn a_single_reach_restart_over_a_damaged_suffix_drops_once_and_the_next_incarnation_opens_cold() {
    let (store, media, _) = warm_volume_with(true);
    let world = World::over(store);
    assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
    let gate = HostGate::qualified();
    let id = incarnation((&world, &media), Labeled::Shared, |held, _, _| {
        owner(held)
            .volume_format_id()
            .expect("the roots' format ID")
    })
    .expect_err("the damaged load ends short of Live");
    let committed = Some(Label {
        state: LabelState::Committed,
        id,
    });

    labeled(&world, None);
    let before = shard_now(&world.store).1;
    let held = incarnation((&world, &media), Labeled::Committed(id), |held, _, _| {
        assert_eq!(
            owner(held).volume_metadata_outcome(),
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)
        );
        fall_back(&gate, held, &mut client(&world.store))
    });
    assert_eq!(held, Err(Fallback::Held(fallback::Held::Identity)));
    let unlabeled = shard_now(&world.store).1;
    assert_eq!(
        unlabeled,
        ShardRecord {
            attempts: before.attempts + 1,
            ..before
        },
        "a record with no committed label keeps its checkpoint"
    );

    labeled(&world, committed);
    let before = shard_now(&world.store).1;
    let named = before.checkpoint.expect("the record names a checkpoint");
    let dropped = incarnation(
        (&world, &media),
        Labeled::Committed(id),
        |held, read, writes| {
            assert_eq!(read.value().checkpoint, Some(named));
            let target = Target::of(read.value());
            assert_eq!(held.exit, Exit::Held { recovery: target });
            assert_eq!(
                owner(held).open_reason().to_string(),
                "LoadRefusal::StaleWrite cause=Saved"
            );
            assert_eq!(writes, 0, "the refused load wrote nothing");
            let fallen = fall_back(&gate, held, &mut client(&world.store));
            let Fallback::Dropped(dropped) = fallen else {
                panic!("the fallback ended {fallen:?}");
            };
            *dropped.value()
        },
    )
    .expect_err("the damaged load ends short of Live");
    assert_eq!(
        dropped,
        ShardRecord {
            attempts: before.attempts + 1,
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..before
        }
    );
    assert_eq!(shard_now(&world.store).1, dropped);

    let cold = incarnation((&world, &media), Labeled::Committed(id), |held, _, _| {
        panic!(
            "the cold incarnation ended {:?} at {:?}",
            held.exit,
            owner(held).volume_metadata_outcome()
        )
    });
    let Ok((readiness, residents, writes)) = cold;
    assert_eq!((readiness, residents), (Readiness::Live, 0));
    assert!(writes > 0, "a cold open writes its roots");
    let after = shard_now(&world.store).1;
    assert_eq!(
        after,
        ShardRecord {
            attempts: before.attempts + 2,
            ..dropped
        },
        "the same generation and label, E two higher, no checkpoint"
    );
}

#[test]
fn each_limit_class_on_single_reach_drops_once_and_the_next_incarnation_opens_cold() {
    let rows = [
        (false, "LoadRefusal::StaleWrite cause=Limit"),
        (true, "LoadRefusal::Unrestorable cause=Limit"),
    ];
    for (several_extents, reason) in rows {
        let (store, media) = crate::host::fallback::tests::limit_volume(several_extents);
        let world = World::over(store);
        assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
        let gate = HostGate::qualified();
        let id = incarnation((&world, &media), Labeled::Shared, |held, _, _| {
            owner(held)
                .volume_format_id()
                .expect("the roots' format ID")
        })
        .expect_err("the refused load ends short of Live");
        labeled(
            &world,
            Some(Label {
                state: LabelState::Committed,
                id,
            }),
        );
        let before = shard_now(&world.store).1;
        let fallen = incarnation((&world, &media), Labeled::Committed(id), |held, _, _| {
            assert_eq!(owner(held).open_reason().to_string(), reason);
            fall_back(&gate, held, &mut client(&world.store))
        });
        assert!(
            matches!(fallen, Err(Fallback::Dropped(_))),
            "{reason}: {fallen:?}"
        );
        let cold = incarnation((&world, &media), Labeled::Committed(id), |held, _, _| {
            panic!("{reason}: the cold incarnation ended {:?}", held.exit)
        });
        let Ok((readiness, residents, _)) = cold;
        assert_eq!((readiness, residents), (Readiness::Live, 0), "{reason}");
        assert_eq!(
            shard_now(&world.store).1,
            ShardRecord {
                attempts: before.attempts + 2,
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                ..before
            },
            "{reason}"
        );
    }
}

#[test]
fn a_single_reach_restart_hands_its_committed_read_to_the_bring_up_and_the_fallback_drops_on_it() {
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::host::serve::bring_up;
    use crate::host::serve::tests::turns;
    let (store, media, _) = warm_volume_with(true);
    let world = World::over(store);
    let gate = HostGate::qualified();
    let id = incarnation((&world, &media), Labeled::Shared, |held, _, _| {
        owner(held)
            .volume_format_id()
            .expect("the roots' format ID")
    })
    .expect_err("the damaged load ends short of Live");
    labeled(
        &world,
        Some(Label {
            state: LabelState::Committed,
            id,
        }),
    );
    let before = shard_now(&world.store).1;
    let mut dropped = None;
    for cold in [false, true] {
        let arena = arena_with(16, 9);
        let (recovery, control) = recovered(&world.store, (&media, true), &arena);
        let tenure = tenure(recovery);
        let committed = tenure.named().cloned().expect("the restart's read");
        assert_eq!(*committed.value(), shard_now(&world.store).1, "cold {cold}");
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let mut records = world.client();
        let mut renewal = Renewal::new(&mut records);
        let brought = inline(|| {
            bring_up(
                &gate,
                tenure,
                attachment(&storage),
                endpoint(&wire, &receive),
                &mut budget,
                Some(&mut renewal),
                turns(&control),
            )
        });
        if cold {
            let live = brought.unwrap_or_else(|held| panic!("the cold open ended {:?}", held.exit));
            assert_eq!(live.readiness(), Readiness::Live);
            assert_eq!(crate::storage::owner_fixture::residents(&storage), 0);
            assert_eq!(
                Some(*committed.value()),
                dropped.map(|dropped| ShardRecord {
                    attempts: before.attempts + 2,
                    ..dropped
                })
            );
            continue;
        }
        let Err(mut unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let target = Target::of(committed.value());
        assert_eq!(unbrought.exit, Exit::Held { recovery: target });
        assert_eq!(
            owner(&unbrought).open_reason().to_string(),
            "LoadRefusal::StaleWrite cause=Saved"
        );
        assert_eq!(
            control.accepted(Operation::Write),
            0,
            "the refused load wrote nothing"
        );
        let fallen = fall_back(&gate, &mut unbrought, &mut client(&world.store));
        let Fallback::Dropped(cleared) = fallen else {
            panic!("the fallback ended {fallen:?}");
        };
        assert_eq!(cleared.version(), committed.version().next().unwrap());
        let expected = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..*committed.value()
        };
        assert_eq!(
            (*cleared.value(), shard_now(&world.store).1),
            (expected, expected)
        );
        assert_eq!(expected.attempts, before.attempts + 1);
        dropped = Some(expected);
    }
}
