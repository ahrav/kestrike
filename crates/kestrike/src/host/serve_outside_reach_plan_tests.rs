//! A shard record of `Instance` reach under a committed label restarts over a storage whose plan holds less than the pool. Each row records the load's refusal, the drop's seven conditions, the fallback, and the restart under the fixture plan.

use super::*;
use crate::failover::report::RecoveryStatus;
use crate::host::serve::tests::warm_volume;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{PREFIX, storage_changed, storage_of};
use crate::storage::{IO_UNIT, LoadCause, Storage, work_bound};

type Made = fn() -> Storage<TestPlatform>;

fn sized(payload: u64) -> Storage<TestPlatform> {
    storage_changed(|config| {
        let total = usize::try_from(payload + PREFIX).expect("the plan's units");
        config.volume.raw_bytes = total.checked_mul(IO_UNIT).expect("the plan's bytes");
        config.volume.alloc_search_words = work_bound(payload, 64, 1);
    })
}

/// `refused_over` runs one hand-built bring-up over `storage` under `label` and requires its load to end refused.
fn refused_over<R>(
    (world, media): (&World, &Media),
    (storage, label): (&Storage<TestPlatform>, Labeled),
    then: impl FnOnce(&mut Serving<'_, '_, '_>, &Exit, Option<NamedCheckpoint>) -> R,
) -> R {
    let arena = arena_with(16, 9);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(media), facts(BUFFER));
    let own = role_pair(Role::Restart, &world.store);
    let mut tenure = tenure_over(world, &arena, disk, &control, own, true);
    tenure.authority = tenure.authority.labeled(label);
    let bumped = client(&world.store).read::<ShardRecord>(key());
    let bumped = bumped.expect("the bumped record");
    tenure.enrolled = Some(crate::host::recover::Enrollment::planted(bumped.clone()));
    tenure.named = Some(bumped);
    let given = tenure.warm().map(WarmSource::named);
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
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
    let Rising::Short(exit) = rising else {
        panic!("the load under the smaller plan ended {rising:?}");
    };
    then(&mut owner, &exit, given)
}

/// `restarted_over` runs the fixtures' single-reach restart and bring-up over `storage`.
fn restarted_over<R>(
    (world, media): (&World, &Media),
    storage: &Storage<TestPlatform>,
    then: impl FnOnce(&mut Serving<'_, '_, '_>, &Exit, Option<NamedCheckpoint>) -> R,
) -> Result<(Readiness, usize), R> {
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&world.store, (media, true), &arena);
    let tenure = tenure(recovery);
    let given = tenure.warm().map(WarmSource::named);
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    let mut now = turns(&control);
    let rising = inline(|| {
        loop {
            match turn_up(&gate, &mut owner, Some(&mut renewal), &mut now) {
                Rising::Initializing => {}
                rising => break rising,
            }
        }
    });
    match rising {
        Rising::Short(exit) => Err(then(&mut owner, &exit, given)),
        _ => Ok((owner.readiness(), residents(storage))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Dropped {
    reason: String,
    exit: String,
    outcome: MetadataOutcome,
    cause: Option<LoadCause>,
    unread: (u32, u64),
    authority: String,
    identity: bool,
    covered: bool,
    cold_root: bool,
    fallen: String,
    status: String,
    named: bool,
}

fn committed_world(smaller: Made) -> (World, Media) {
    let (store, media) = warm_volume();
    let world = World::over(store);
    assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
    let id = refused_over(
        (&world, &media),
        (&smaller(), Labeled::Shared),
        |owner, _, _| owner.volume_format_id().expect("the roots' format ID"),
    );
    labeled(&world, committed(id));
    (world, media)
}

fn dropped(smaller: Made) -> (Dropped, Result<(Readiness, usize), String>) {
    let (world, media) = committed_world(smaller);
    let gate = HostGate::qualified();
    let fallen = restarted_over((&world, &media), &smaller(), |owner, exit, given| {
        let warm = owner.recovery_report().warm;
        let record = shard_now(&world.store).1;
        let identity = fallback::identity(&record, owner.volume_format_id());
        let verdict = fallback::decided(owner, exit);
        let mut recovery = RecoveryStatus::NO_ATTEMPT;
        let stores = (&mut client(&world.store), &mut recovery);
        let fallen = fall_back_owner(&gate, owner, exit, verdict, given, stores);
        Dropped {
            reason: owner.open_reason().to_string(),
            exit: format!("{exit:?}").chars().take(24).collect(),
            outcome: owner.volume_metadata_outcome(),
            cause: warm.cause,
            unread: (warm.unread_units, warm.suffix_missed),
            authority: format!("{:?}", owner.authority_state()),
            identity,
            covered: owner.covered(),
            cold_root: warm.cold_root,
            fallen: match &fallen {
                Fallback::Dropped(_) => "Dropped".to_owned(),
                other => format!("{other:?}"),
            },
            status: format!("{recovery:?}"),
            named: shard_now(&world.store).1.checkpoint.is_some(),
        }
    });
    let Err(fallen) = fallen else {
        panic!("the smaller plan reached {fallen:?}");
    };
    let first = restarted_over((&world, &media), &storage(1), |owner, exit, _| {
        format!("{exit:?} {:?}", owner.volume_metadata_outcome())
    });
    (fallen, first)
}

const ROWS: [(&str, Made, LoadRefusal); 3] = [
    (
        "slots 64 to 32",
        || storage_of(32, [16, 16]),
        LoadRefusal::Slot,
    ),
    ("payload 65 to 3 units", || sized(3), LoadRefusal::Bounds),
    (
        "reserve 1 to 62 units",
        || storage_changed(|config| config.volume.reserve_units = 62),
        LoadRefusal::Units,
    ),
];

#[test]
fn on_single_reach_a_plan_below_the_pool_drops_the_checkpoint_and_the_first_plan_opens_empty() {
    for (name, smaller, refusal) in ROWS {
        let (fallen, first) = dropped(smaller);
        println!("{name} | {fallen:?} | first plan {first:?}");
        let conditions = (
            fallen.outcome,
            fallen.cause,
            fallen.unread,
            fallen.authority.as_str(),
        );
        let refused = MetadataOutcome::Unloadable(refusal);
        let held = (refused, Some(LoadCause::Limit), (0, 0), "Recovering");
        assert_eq!(conditions, held, "{name}");
        let rest = (fallen.identity, fallen.covered, fallen.cold_root);
        assert_eq!(rest, (true, true, true), "{name}");
        assert_eq!(
            (fallen.fallen.as_str(), fallen.named),
            ("Dropped", false),
            "{name}"
        );
        assert_eq!(first, Ok((Readiness::Live, 0)), "{name}");
    }
}

#[test]
fn on_single_reach_the_first_plan_opens_the_pool_whole_behind_a_start_that_made_no_drop() {
    let (world, media) = committed_world(ROWS[0].1);
    let first = restarted_over((&world, &media), &storage(1), |owner, exit, _| {
        format!("{exit:?} {:?}", owner.volume_metadata_outcome())
    });
    assert_eq!(first, Ok((Readiness::Live, 4)));
}
