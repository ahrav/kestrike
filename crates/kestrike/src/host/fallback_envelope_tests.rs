//! Cold fallback follows a warm load's `LoadRefusal::Memory` refusal with cause `LoadCause::Limit`.

use super::*;
use crate::failover::retire::{Stale, Target};
use crate::storage::OpenReason;
use crate::storage::device::BlockWrite;
use crate::storage::store::sim::Arm;
use crate::storage::volume_fixture::OneBlock;
use crate::storage::warm_sim::{acknowledged_invalidation, object_key};

type Fixture = fn() -> (Shared, Media);
type Given = fn(Option<NamedCheckpoint>) -> Option<NamedCheckpoint>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Open {
    Refused,
    Unfit,
    Loads,
}

fn open(volume: Fixture, budget: usize) -> Open {
    let (store, media) = volume();
    let world = (&store, &own_holds(), &media);
    under(budget, || {
        incarnation(world, |brought, _, _, _| match brought {
            Ok(_) => Open::Loads,
            Err(unbrought) => match &unbrought.custody {
                Custody::Owner(owner) if owner.open_reason() == OpenReason::Unfit => Open::Unfit,
                Custody::Owner(_) => Open::Loads,
                Custody::Driver { .. } | Custody::Volume { .. } => Open::Refused,
            },
        })
    })
}

fn least(volume: Fixture, reaching: Open) -> usize {
    let (mut below, mut at) = (0, 1 << 26);
    while at - below > 1 {
        let middle = below + (at - below) / 2;
        match open(volume, middle) >= reaching {
            true => at = middle,
            false => below = middle,
        }
    }
    at
}

fn band() -> (usize, usize) {
    (
        least(warm_volume, Open::Unfit),
        least(warm_volume, Open::Loads),
    )
}

fn sealed(area: BlockWrite) -> Option<OneBlock> {
    (area == BlockWrite::Sealed).then(|| OneBlock::hold(area))
}

fn fallen(
    world: (&Shared, &Control, &Media),
    run: Run<'_>,
    ahead: impl FnOnce(),
    given: impl FnOnce(Option<NamedCheckpoint>) -> Option<NamedCheckpoint>,
) -> Fallback {
    let gate = HostGate::qualified();
    let mut restarting = client(world.0);
    incarnation_through(world, &mut restarting, run, |brought, read, _, _, named| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        let read = read.expect("a restart returns its committed read");
        let target = Target::of(read.value());
        assert_eq!(unbrought.exit, Exit::Held { recovery: target });
        let load = unbrought.refused_load().expect("a refused load");
        let pair = (Some(LoadRefusal::Memory), Some(LoadCause::Limit));
        assert_eq!((load.refusal, load.cause), pair);
        assert!(
            load.retention.is_none(),
            "a load that read nothing has no account"
        );
        ahead();
        fall_back(&gate, unbrought, &mut client(world.0), given(named))
    })
}

fn bumped(before: ShardRecord) -> ShardRecord {
    ShardRecord {
        attempts: before.attempts + 1,
        ..before
    }
}

#[test]
fn a_warm_plan_past_the_budget_drops_once_and_the_next_incarnation_opens_cold() {
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = sealed(area);
        let (cold, warm) = band();
        assert!(cold < warm, "{area:?}: {cold} {warm}");
        assert_eq!(open(warm_volume, warm), Open::Loads, "{area:?}");
        for budget in [cold, warm - 1] {
            let (store, media) = warm_volume();
            let world = (&store, &own_holds(), &media);
            let (before, reads) = (shard_now(&store), std::cell::Cell::new(0));
            let run = Run {
                root_reads: Some(&reads),
                ..Run::owner()
            };
            under(budget, || {
                let at = commits(&store);
                let dropped = fallen(world, run, || {}, |named| named);
                let row = format!("{area:?}, {budget}: {dropped:?}");
                assert!(matches!(dropped, Fallback::Dropped(_)), "{row}");
                assert_eq!(commits(&store), at + 2, "{row}: the bump and one drop");
                let confirmed = area == BlockWrite::Sealed;
                assert_eq!(reads.get() > 2, confirmed, "{row}: the root reads");
                let opened = the_next_incarnation_opens_cold(world, &row);
                assert_eq!(
                    opened,
                    cleared(
                        before,
                        before.attempts + 2,
                        "LoadRefusal::Memory cause=Limit"
                    ),
                    "{row}"
                );
            });
        }
    }
}

#[test]
fn a_budget_no_plan_fits_faults_each_restart_and_keeps_the_checkpoint() {
    let (cold, _) = band();
    let (store, media) = warm_volume();
    let world = (&store, &own_holds(), &media);
    let before = shard_now(&store);
    let gate = HostGate::qualified();
    for restart in 1..=2 {
        let kept = under(cold - 1, || {
            incarnation(world, |brought, _, _, given| {
                let Err(unbrought) = brought else {
                    panic!("the load reached Live");
                };
                assert!(
                    matches!(unbrought.exit, Exit::Fault(_)),
                    "{:?}",
                    unbrought.exit
                );
                fall_back(&gate, unbrought, &mut client(&store), given)
            })
        });
        assert_eq!(kept, Fallback::Kept, "restart {restart}");
        let bumped = ShardRecord {
            attempts: before.attempts + restart,
            ..before
        };
        assert_eq!(shard_now(&store), bumped, "restart {restart}");
    }
}

#[test]
fn an_absent_or_another_target_makes_no_request_and_keeps_the_checkpoint() {
    let other = |named: Option<NamedCheckpoint>| {
        named.map(|named| NamedCheckpoint {
            capture: named.capture + 1,
            ..named
        })
    };
    let targets: [(&str, Given); 2] = [("absent", |_| None), ("another", other)];
    for (row, target) in targets {
        let (store, media) = warm_volume();
        let world = (&store, &own_holds(), &media);
        let named = shard_now(&store).checkpoint;
        under(band().0, || {
            let key = Key::Shard(crate::storage::store_tests::shard());
            let asked = || store.0.borrow().requests(&key);
            let (at, ahead) = (commits(&store), std::cell::Cell::new(0));
            let refused = fallen(world, Run::owner(), || ahead.set(asked()), target);
            assert_eq!(
                refused,
                Fallback::Refused(StoreError::Stale(Stale::Target)),
                "{row}"
            );
            assert_eq!(asked(), ahead.get(), "{row}: no request of the fallback");
            assert_eq!(commits(&store), at + 1, "{row}: the restart's bump alone");
        });
        assert_eq!(shard_now(&store).checkpoint, named, "{row}");
    }
}

#[test]
fn a_failed_read_of_either_root_slot_holds_with_the_checkpoint_named() {
    for (area, unit) in [BlockWrite::Atomic, BlockWrite::Sealed]
        .into_iter()
        .flat_map(|area| [0, 1].map(|unit| (area, unit)))
    {
        let _facts = sealed(area);
        let (store, media) = warm_volume();
        let world = (&store, &own_holds(), &media);
        let before = shard_now(&store);
        let run = Run {
            faults: &[(unit, STATUS)],
            ..Run::owner()
        };
        let held = under(band().0, || fallen(world, run, || {}, |named| named));
        assert_eq!(held, Fallback::Held(Held::Root), "{area:?}, unit {unit}");
        assert_eq!(shard_now(&store), bumped(before), "{area:?}, unit {unit}");
    }
}

#[test]
fn a_device_loss_or_a_close_behind_the_refusal_keeps_the_checkpoint_named() {
    let gates = [(Behind::Met, Held::Root), (Behind::Closed, Held::Authority)];
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = sealed(area);
        let (cold, warm) = band();
        let budget = cold + (warm - cold) / 2;
        for (behind, gate) in gates {
            let (store, media) = warm_volume();
            let world = (&store, &own_holds(), &media);
            let before = shard_now(&store);
            let run = Run {
                gone_behind: Some(behind),
                ..Run::owner()
            };
            let held = under(budget, || fallen(world, run, || {}, |named| named));
            assert_eq!(held, Fallback::Held(gate), "{area:?} {behind:?}");
            assert_eq!(shard_now(&store), bumped(before), "{area:?} {behind:?}");
        }
    }
}

#[test]
fn a_spent_manifest_keeps_its_checkpoint() {
    let volume: Fixture = crate::host::duties::spent_tests::spent_volume;
    let budget = least(volume, Open::Unfit);
    let (store, media) = volume();
    let world = (&store, &own_holds(), &media);
    let before = shard_now(&store);
    let held = under(budget, || fallen(world, Run::owner(), || {}, |named| named));
    assert_eq!(held, Fallback::Held(Held::Spent));
    assert_eq!(shard_now(&store), bumped(before));
}

#[test]
fn a_record_another_writer_moved_since_the_read_keeps_its_checkpoint() {
    let (store, media) = warm_volume();
    let world = (&store, &own_holds(), &media);
    let named = shard_now(&store).checkpoint;
    let moving = || {
        crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
            standby: None,
            ..record
        });
    };
    let refused = under(band().0, || {
        fallen(world, Run::owner(), moving, |named| named)
    });
    let condition = StoreError::Refused(Refusal::Condition);
    assert_eq!(refused, Fallback::Refused(condition));
    assert_eq!(shard_now(&store).checkpoint, named);
}

#[test]
fn a_lost_reply_is_unknown_and_the_next_incarnation_decides_from_its_own_read() {
    for commit in [false, true] {
        let (store, media) = warm_volume();
        let world = (&store, &own_holds(), &media);
        under(band().0, || {
            let losing = || store.schedule(Arm::Timeout { commit });
            let lost = fallen(world, Run::owner(), losing, |named| named);
            assert_eq!(lost, Fallback::Refused(StoreError::Unknown), "{commit}");
            assert!(StoreError::Unknown.may_commit());
            assert_eq!(shard_now(&store).checkpoint.is_none(), commit);
            if !commit {
                let again = fallen(world, Run::owner(), || {}, |named| named);
                assert!(matches!(again, Fallback::Dropped(_)), "{again:?}");
            }
            let opened = the_next_incarnation_opens_cold(world, "behind the lost reply");
            assert_eq!(opened.checkpoint, None, "{commit}");
        });
    }
}

#[test]
fn an_acknowledged_invalidation_bars_a_late_fill_behind_the_clear() {
    let fenced = under(band().0, || {
        a_prior_invalidation_blocks_a_later_fill(warm_volume(), ColdCoverage::Fenced)
    });
    assert_eq!(fenced, Ok(()));
}

#[test]
fn negative_control_an_empty_coverage_behind_the_clear_admits_the_covered_fill() {
    let emptied = under(band().0, || {
        a_prior_invalidation_blocks_a_later_fill(warm_volume(), ColdCoverage::Empty)
    });
    let admitted = "the cold incarnation admits a fill the invalidation covers";
    assert_eq!(emptied, Err(admitted.to_owned()));
}

#[test]
fn a_restart_over_64_acknowledged_invalidations_loads_warm_at_the_least_budget_of_an_empty_coverage()
 {
    let volume: Fixture = warm_volume;
    let warm = least(volume, Open::Loads);
    assert_eq!(open(volume, warm), Open::Loads, "an empty coverage");
    let (store, media) = volume();
    for n in 5..=68 {
        acknowledged_invalidation(&store, object_key(n));
    }
    let named = shard_now(&store).checkpoint;
    let world = (&store, &own_holds(), &media);
    let (installed, excluded) = under(warm, || {
        incarnation(world, |brought, _, _, _| {
            let Ok(owner) = brought else {
                panic!("the restart over the invalidations ended short of Live");
            };
            let installed = owner.recovery_report().warm.installed;
            let fencing = owner.coverage_mut().expect("the installed fencing");
            assert!(fencing.admits(&object_key(3), CacheVersion(0)));
            let refused = |n: &u8| !fencing.admits(&object_key(*n), CacheVersion(0));
            (installed, (5..=68u8).filter(refused).count())
        })
    });
    assert!(installed > 0, "the load installs the checkpoint's entries");
    assert_eq!(excluded, 64, "each acknowledged invalidation bars its fill");
    assert!(named.is_some() && shard_now(&store).checkpoint == named);
}

#[test]
fn a_takeover_over_64_acknowledged_invalidations_loads_warm_at_the_least_budget_of_an_empty_coverage()
 {
    let volume: Fixture = warm_volume;
    let warm = least(volume, Open::Loads);
    let (store, media) = volume();
    for n in 5..=68 {
        acknowledged_invalidation(&store, object_key(n));
    }
    let world = (&store, &own_holds(), &media);
    let seeded = shard_now(&store);
    let successor = seeded.standby.expect("the named standby");
    let mut standby = client(&store);
    let key = Key::Shard(seeded.shard);
    let current = standby.read::<ShardRecord>(key).expect("the record");
    let taken = standby.take_over(&current, Target::of(current.value()), successor);
    assert!(taken.is_ok(), "the takeover");
    let named = shard_now(&store).checkpoint;
    let taker = Run {
        identity: Identity::standby(),
        ..Run::owner()
    };
    let (installed, excluded) = under(warm, || {
        let restarting = &mut client(&store);
        incarnation_through(world, restarting, taker, |brought, _, _, _, _| {
            let Ok(owner) = brought else {
                panic!("the standby's incarnation ended short of Live");
            };
            let installed = owner.recovery_report().warm.installed;
            let fencing = owner.coverage_mut().expect("the installed fencing");
            let refused = |n: &u8| !fencing.admits(&object_key(*n), CacheVersion(0));
            (installed, (5..=68u8).filter(refused).count())
        })
    });
    assert!(installed > 0, "the load installs the checkpoint's entries");
    assert_eq!(excluded, 64, "each acknowledged invalidation bars its fill");
    assert!(named.is_some() && shard_now(&store).checkpoint == named);
}

#[test]
fn a_standby_that_took_the_volume_over_drops_once_and_its_next_incarnation_opens_cold() {
    let (store, media) = warm_volume();
    acknowledged_invalidation(&store, object_key(1));
    let world = (&store, &own_holds(), &media);
    let seeded = shard_now(&store);
    let successor = seeded.standby.expect("the named standby");
    let mut standby = client(&store);
    let key = Key::Shard(seeded.shard);
    let current = standby.read::<ShardRecord>(key).expect("the record");
    let taken = standby.take_over(&current, Target::of(current.value()), successor);
    assert!(taken.is_ok(), "the takeover");
    let before = shard_now(&store);
    let taker = || Run {
        identity: Identity::standby(),
        ..Run::owner()
    };
    under(band().0, || {
        let dropped = fallen(world, taker(), || {}, |named| named);
        assert!(matches!(dropped, Fallback::Dropped(_)), "{dropped:?}");
        let restarting = &mut client(&store);
        incarnation_through(world, restarting, taker(), |brought, read, _, _, _| {
            let read = read.expect("a restart returns its committed read");
            assert_eq!(
                *read.value(),
                cleared(
                    before,
                    before.attempts + 2,
                    "LoadRefusal::Memory cause=Limit"
                )
            );
            let Ok(owner) = brought else {
                panic!("the cold incarnation ended short of Live");
            };
            assert_eq!(owner.readiness(), Readiness::Live);
            assert_eq!(owner.recovery_report().warm.installed, 0);
            let fencing = owner.coverage_mut().expect("the installed fencing");
            let admits = [1, 3].map(|n| fencing.admits(&object_key(n), CacheVersion(0)));
            assert_eq!(
                admits,
                [false, true],
                "the invalidation bars its fill alone"
            );
        });
    });
}
