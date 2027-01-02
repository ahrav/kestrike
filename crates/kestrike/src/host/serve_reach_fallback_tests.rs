use std::rc::Rc;

use super::{Serving, World, key, rewrite, shard_now, start_up, tenure_over, turn, turn_up};
use crate::failover::records::{
    Ancestry, Host, Label, LabelState, NamedCheckpoint, Reach, ShardRecord, Suffix,
};
use crate::failover::retire::Target;
use crate::host::fallback::{self, Fallback, fall_back, fall_back_owner};
use crate::host::recover_reach_tests::{recovered, tenure};
use crate::host::recover_tests::{own_holds, role_pair};
use crate::host::renewal::Renewal;
use crate::host::serve::tests::{
    Wire, attachment, bound_unit, content, endpoint, inline, release, restarted, turns,
    warm_volume_holding, warm_volume_with,
};
use crate::host::serve::{Custody, Rising, bring_up};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Role};
use crate::storage::device::sim::{Fault, Media, Stage, sim_attached};
use crate::storage::gate_fixture::{Ticking, arena_with};
use crate::storage::owner_fixture::residents;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Read, Refusal, StoreError};
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::{BUFFER, config_for, facts, read_back};
use crate::storage::warm_sim::{block_unit, object_key, storage};
use crate::storage::{
    DeviceStatus, EngineBudget, FormatId, Labeled, LoadRefusal, MetadataOutcome, Operation,
    ReadStatus, Readiness, Slot, WarmSource, WorkBudget,
};

fn decided_fall_back<'a, P, D, T, S, L>(
    gate: &HostGate,
    owner: &mut crate::net::Owner<'_, 'a, '_, P, D, T>,
    exit: &Exit,
    client: &mut crate::storage::store::Client<S, L>,
    given: Option<NamedCheckpoint>,
) -> Fallback
where
    P: crate::storage::Platform,
    D: crate::storage::Disk,
    T: crate::net::Datagrams<'a>,
    S: crate::storage::store::Store,
    L: crate::storage::store::WatermarkLog,
{
    let verdict = fallback::decided(owner, exit);
    let recovery = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
    fall_back_owner(gate, owner, exit, verdict, given, (client, recovery))
}

thread_local! {
    static BUDGET: std::cell::Cell<usize> = const { std::cell::Cell::new(1 << 26) };
}

fn under<R>(budget: usize, case: impl FnOnce() -> R) -> R {
    let before = BUDGET.replace(budget);
    let result = case();
    BUDGET.set(before);
    result
}

fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&key())
}

fn requests(store: &Shared) -> u64 {
    store.0.borrow().requests(&key())
}

fn hand_built<R>(
    (world, media): (&World, &Media),
    label: Labeled,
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
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(BUDGET.get());
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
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
        panic!("the refused load ended {rising:?}");
    };
    then(&mut owner, &exit, given)
}

fn format_id(world: &World, media: &Media) -> FormatId {
    hand_built((world, media), Labeled::Shared, |owner, _, _| {
        owner.volume_format_id().expect("the roots' format ID")
    })
}

pub(super) fn labeled(world: &World, label: Option<Label>) {
    crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
        label,
        ..record
    });
}

pub(super) fn committed(id: FormatId) -> Option<Label> {
    Some(Label {
        state: LabelState::Committed,
        id,
    })
}

type Opened = (Readiness, usize, usize, Option<Second>);

/// The device unit that object 2's key binds, and the bytes that a read of the object through the volume returned.
type Second = (u64, Vec<u8>);

fn incarnation<R>(
    world: (&World, &Media),
    then: impl FnOnce(
        &mut Serving<'_, '_, '_>,
        &Exit,
        &Read<ShardRecord>,
        usize,
        Option<NamedCheckpoint>,
    ) -> R,
) -> Result<Opened, R> {
    incarnation_failing(world, None, then)
}

fn incarnation_failing<R>(
    world: (&World, &Media),
    failing: Option<u32>,
    then: impl FnOnce(
        &mut Serving<'_, '_, '_>,
        &Exit,
        &Read<ShardRecord>,
        usize,
        Option<NamedCheckpoint>,
    ) -> R,
) -> Result<Opened, R> {
    risen(world, failing, |owner, rising, risen| match rising {
        Rising::Short(exit) => {
            let named = risen.named.as_ref().expect("the restart's read");
            Err(then(owner, &exit, named, risen.writes, risen.given))
        }
        _ => {
            assert!(risen.named.is_some(), "the restart's committed read");
            let readiness = owner.readiness();
            Ok((readiness, risen.residents, risen.writes, risen.bound))
        }
    })
}

/// What one incarnation's recovery and bring-up left beside its owner: the restart's committed read, the
/// checkpoint its warm source named, the storage's residents and the device's accepted writes.
struct Risen {
    named: Option<Read<ShardRecord>>,
    given: Option<NamedCheckpoint>,
    residents: usize,
    writes: usize,
    bound: Option<Second>,
}

/// Runs one incarnation over `world`'s store and `media`: the recovery of the role the store's records give, the
/// start and the bring-up's turns, and hands `then` the owner with what the bring-up rose to.
fn risen<R>(
    (world, media): (&World, &Media),
    failing: Option<u32>,
    then: impl FnOnce(&mut Serving<'_, '_, '_>, Rising, Risen) -> R,
) -> R {
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&world.store, (media, true), &arena);
    let tenure = tenure(recovery);
    let named = tenure.named().cloned();
    let given = tenure.warm().map(WarmSource::named);
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(BUDGET.get());
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    let mut ticks = turns(&control);
    let mut now = || {
        let ready = control.ready(Stage::Execute);
        let candidates = control.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            let [.., high, mid, low] = candidate.0;
            let start = u32::from_be_bytes([0, high, mid, low]);
            if candidate.0[10] == 0 && Some(start) == failing {
                let status = DeviceStatus::Nvme(0x02 << 1);
                let _ = control.try_fault(token, Fault::Status(status));
            }
        }
        ticks()
    };
    let rising = inline(|| {
        loop {
            match turn_up(&gate, &mut owner, Some(&mut renewal), &mut now) {
                Rising::Initializing => {}
                rising => break rising,
            }
        }
    });
    let bound = match rising {
        Rising::Short(_) => None,
        _ => bound_unit(&storage, &object_key(2)).map(|unit| {
            let mut reader = storage.register().expect("a registration");
            let lease = reader.lookup(&object_key(2), 4, &mut WorkBudget::new(1 << 16));
            let lease = lease.expect("the bound object");
            let read = read_back(owner.volume_mut(), &control, &lease);
            assert_eq!(
                read.status,
                ReadStatus::Complete,
                "the read of object 2 at unit {unit}"
            );
            (unit, read.bytes)
        }),
    };
    let risen = Risen {
        named,
        given,
        residents: residents(&storage),
        writes: control.accepted(Operation::Write),
        bound,
    };
    then(&mut owner, rising, risen)
}

#[test]
fn a_single_reach_cold_owner_reaches_live_admitting_the_layout_its_volume_record_carried() {
    use crate::failover::fresh::tests as fresh_tests;
    use crate::failover::records::VolumeRecord;
    use crate::failover::single_reach::tests::{created, first_generation, instance, single};
    use crate::storage::store::Key;
    let layout_of = |world: &World| {
        let record = shard_now(&world.store).1;
        client(&world.store)
            .read::<VolumeRecord>(Key::Volume(record.active))
            .expect("premise: the active volume's record")
            .value()
            .layout
    };
    let dropped = {
        let (store, media, _) = warm_volume_with(true);
        let world = World::over(store);
        let id = format_id(&world, &media);
        labeled(&world, committed(id));
        rewrite(&world.store, |record| {
            (record.checkpoint, record.cut, record.ancestry) = (None, 0, Ancestry::default());
        });
        (
            world,
            media,
            "a restart over a record that names no checkpoint",
        )
    };
    // The fresh volume's record holds the layout of the restart's, which spans the storage's metadata units.
    let spanning = layout_of(&dropped.0);
    let fresh = {
        let volume = VolumeRecord {
            layout: spanning,
            ..fresh_tests::volume_record()
        };
        let record = first_generation(single(fresh_tests::shard_record(0), instance()));
        let store = created(record, |shared| fresh_tests::store(shared, volume));
        let media = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
        (World::over(store), media, "a fresh activation")
    };
    for ((world, media, arm), expect_restart) in [(dropped, true), (fresh, false)] {
        let record = shard_now(&world.store).1;
        assert_eq!(
            (record.reach, record.checkpoint),
            (Reach::Instance, None),
            "{arm}: premise: a single-reach record that names no checkpoint"
        );
        let stored = layout_of(&world);
        assert_eq!(stored, spanning, "{arm}: premise");
        let other = crate::failover::records::Layout {
            entries: stored.entries - 1,
            ..stored
        };
        assert_eq!(other.check_floor(), Ok(()), "{arm}: premise");
        risen((&world, &media), None, |owner, rising, risen| {
            assert_eq!(
                risen.named.is_some(),
                expect_restart,
                "{arm}: recovery kind"
            );
            assert!(
                matches!(rising, Rising::Live) && risen.given.is_none(),
                "{arm}: premise: the cold bring-up reaches Live: {rising:?} at {:?}",
                owner.volume_metadata_outcome()
            );
            assert_eq!(owner.readiness(), Readiness::Live, "{arm}");
            assert!(
                owner.admits_layout(&stored),
                "{arm}: the volume record's layout"
            );
            assert!(
                !owner.admits_layout(&other),
                "{arm}: a layout of another entry cap over the same units"
            );
        });
    }
}

#[test]
fn a_single_reach_restart_over_a_damaged_suffix_drops_once_and_the_next_incarnation_opens_cold() {
    let (store, media, _) = warm_volume_with(true);
    let world = World::over(store);
    assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
    let gate = HostGate::qualified();
    let id = format_id(&world, &media);

    labeled(&world, None);
    let before = shard_now(&world.store).1;
    let label = Labeled::Committed(id);
    let held = hand_built((&world, &media), label, |owner, exit, given| {
        assert_eq!(
            owner.volume_metadata_outcome(),
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)
        );
        decided_fall_back(&gate, owner, exit, &mut client(&world.store), given)
    });
    assert_eq!(held, Fallback::Held(fallback::Held::Identity));
    assert_eq!(
        shard_now(&world.store).1,
        ShardRecord {
            attempts: before.attempts + 1,
            ..before
        },
        "a record with no committed label keeps its checkpoint"
    );

    labeled(&world, committed(id));
    let before = shard_now(&world.store).1;
    let named = before.checkpoint.expect("the record names a checkpoint");
    let dropped = incarnation((&world, &media), |owner, exit, read, writes, given| {
        let (version, bumped) = shard_now(&world.store);
        assert_eq!((read.version(), *read.value()), (version, bumped));
        assert_eq!(
            (bumped.checkpoint, bumped.attempts),
            (Some(named), before.attempts + 1)
        );
        let target = Target::of(&bumped);
        assert_eq!(*exit, Exit::Held { recovery: target });
        assert_eq!(
            owner.open_reason().to_string(),
            "LoadRefusal::StaleWrite cause=Saved"
        );
        assert_eq!(writes, 0, "the refused load wrote nothing");
        let at = commits(&world.store);
        let fallen = decided_fall_back(&gate, owner, exit, &mut client(&world.store), given);
        assert_eq!(commits(&world.store), at + 1, "the drop is one write");
        let Fallback::Dropped(dropped) = fallen else {
            panic!("the fallback ended {fallen:?}");
        };
        assert_eq!(dropped.version(), version.next().unwrap());
        let at = requests(&world.store);
        let again = decided_fall_back(&gate, owner, exit, &mut client(&world.store), given);
        assert_eq!((again, requests(&world.store)), (Fallback::Kept, at));
        (bumped, *dropped.value())
    })
    .expect_err("the damaged load ends short of Live");
    let (bumped, dropped) = dropped;
    assert!(
        bumped.binding.is_some(),
        "the restart's bump binds the tenure"
    );
    assert_eq!(
        bumped,
        ShardRecord {
            attempts: before.attempts + 1,
            binding: bumped.binding,
            ..before
        }
    );
    assert_eq!(
        dropped,
        ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..bumped
        }
    );
    assert_eq!(shard_now(&world.store).1, dropped);

    let cold = incarnation((&world, &media), |owner, exit, _, _, _| {
        panic!(
            "the cold incarnation ended {exit:?} at {:?}",
            owner.volume_metadata_outcome()
        )
    });
    let Ok((readiness, residents, writes, _)) = cold;
    assert_eq!((readiness, residents), (Readiness::Live, 0));
    assert!(writes > 0, "a cold open writes its roots");
    assert_eq!(
        shard_now(&world.store).1,
        ShardRecord {
            attempts: before.attempts + 2,
            ..dropped
        },
        "the same generation and label, E two higher, no checkpoint"
    );
}

/// The restart uses the committed label read by its own bump. When that label matches the higher root and the record names a checkpoint, the restart reaches `Live` with the same resident count as a clean warm open and zero device writes, whichever slot holds the lower root. When the label matches the lower root, the restart ends held with zero device writes. When the record names no checkpoint, the restart reaches `Live` with zero residents and both slots hold the label's ID.
#[test]
fn a_single_reach_restart_over_a_lower_root_of_another_id_reaches_live_warm_and_cold_under_its_committed_label()
 {
    use crate::storage::Slot;
    use crate::storage::volume_fixture::root_formats;
    const LOWER: FormatId = FormatId([0x5c; 16]);
    let warm_single_reach = || {
        let (store, media, _) = warm_volume_with(false);
        let world = World::over(store);
        assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
        let [Some(id), Some(in_b)] = root_formats(&media, 4096) else {
            panic!("premise: both nominal slots hold a root");
        };
        assert_eq!(in_b, id, "premise: one format ID");
        assert_ne!(id, LOWER, "premise: another format ID");
        labeled(&world, committed(id));
        (world, media, id)
    };
    let unheld = |owner: &mut Serving<'_, '_, '_>, exit: &Exit| -> ! {
        panic!(
            "the restart ended {exit:?} at {:?}",
            owner.volume_metadata_outcome()
        )
    };
    let (clean_world, clean_media, _) = warm_single_reach();
    let clean = incarnation((&clean_world, &clean_media), |owner, exit, _, _, _| {
        unheld(owner, exit)
    });
    let Ok((Readiness::Live, restored, 0, bound)) = clean else {
        panic!("premise: the clean volume opens warm with no write: {clean:?}");
    };
    assert!(
        restored > 0,
        "premise: the clean warm open restores entries"
    );
    for stale in [Slot::A, Slot::B] {
        let (world, media, id) = warm_single_reach();
        crate::storage::place_lower_root(&media, LOWER, stale);
        let mut formats = [Some(id); 2];
        formats[stale.block() as usize] = Some(LOWER);
        assert_eq!(
            root_formats(&media, 4096),
            formats,
            "premise: {stale:?} holds the lower root of another ID"
        );
        let planted = media.borrow().clone();
        let label = risen((&world, &media), None, |owner, rising, risen| {
            let named = risen.named.expect("the restart's committed read");
            let (version, stored) = shard_now(&world.store);
            assert_eq!(
                (named.version(), *named.value()),
                (version, stored),
                "{stale:?}: the restart's read is the record its own bump committed"
            );
            assert_eq!(
                (rising, owner.readiness()),
                (Rising::Live, Readiness::Live),
                "{stale:?}: the warm restart ended at {:?}",
                owner.volume_metadata_outcome()
            );
            assert_eq!(
                (risen.residents, risen.writes, risen.bound),
                (restored, 0, bound.clone()),
                "{stale:?}: the entries of the clean warm open, and no device write"
            );
            assert_eq!(owner.volume_format_id(), Some(id), "{stale:?}");
            (owner.volume_label(), stored.label)
        });
        assert_eq!(
            label,
            (Labeled::Committed(id), committed(id)),
            "{stale:?}: the open's label is the read record's"
        );
        assert!(
            *media.borrow() == planted,
            "{stale:?}: a warm open leaves the media as it stood"
        );

        labeled(&world, committed(LOWER));
        let before = shard_now(&world.store).1;
        let held = incarnation((&world, &media), |owner, exit, _, writes, _| {
            (exit.clone(), owner.volume_metadata_outcome(), writes)
        });
        let target = Target::of(&shard_now(&world.store).1);
        assert_eq!(
            held,
            Err((
                Exit::Held { recovery: target },
                MetadataOutcome::FormatMismatch,
                0
            )),
            "{stale:?}: a committed label of the lower root's ID"
        );
        assert_eq!(
            shard_now(&world.store).1,
            ShardRecord {
                attempts: before.attempts + 1,
                binding: shard_now(&world.store).1.binding,
                ..before
            },
            "{stale:?}: the held restart keeps the label and the checkpoint"
        );
        assert!(*media.borrow() == planted, "{stale:?}: the media unchanged");

        labeled(&world, committed(id));
        rewrite(&world.store, |record| {
            (record.checkpoint, record.cut, record.ancestry) = (None, 0, Ancestry::default());
        });
        let cold = incarnation((&world, &media), |owner, exit, _, _, _| unheld(owner, exit));
        let Ok((readiness, residents, writes, _)) = cold;
        assert_eq!(
            (readiness, residents),
            (Readiness::Live, 0),
            "{stale:?}: the cold restart"
        );
        assert!(writes >= 2, "{stale:?}: a cold open writes both roots");
        assert_eq!(
            root_formats(&media, 4096),
            [Some(id); 2],
            "{stale:?}: both slots hold the label's ID"
        );
    }
}

/// On a damaged suffix, the warm load reports the committed label's format ID on `StaleWrite`, even when either slot holds a root one generation older with a different format ID.
#[test]
fn a_refused_warm_load_over_a_lower_root_of_another_id_drops_once_and_the_next_incarnation_opens_cold()
 {
    use crate::storage::Slot;
    use crate::storage::volume_fixture::root_formats;
    const LOWER: FormatId = FormatId([0x5c; 16]);
    let gate = HostGate::qualified();
    for stale in [Slot::A, Slot::B] {
        let (store, media, _) = warm_volume_with(true);
        let world = World::over(store);
        assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
        let [Some(id), Some(in_b)] = root_formats(&media, 4096) else {
            panic!("premise: both nominal slots hold a root");
        };
        assert_eq!(in_b, id, "premise: one format ID");
        labeled(&world, committed(id));
        crate::storage::place_lower_root(&media, LOWER, stale);
        let fallen = incarnation((&world, &media), |owner, exit, _, writes, given| {
            assert_eq!(
                owner.volume_metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
                "{stale:?}"
            );
            assert_eq!(writes, 0, "{stale:?}: the refused load wrote nothing");
            assert_eq!(owner.volume_format_id(), Some(id), "{stale:?}");
            decided_fall_back(&gate, owner, exit, &mut client(&world.store), given)
        })
        .expect_err("the damaged load ends short of Live");
        assert!(
            matches!(fallen, Fallback::Dropped(_)),
            "{stale:?}: {fallen:?}"
        );
        let cold = incarnation((&world, &media), |owner, exit, _, _, _| {
            panic!(
                "{stale:?}: the cold incarnation ended {exit:?} at {:?}",
                owner.volume_metadata_outcome()
            )
        });
        let Ok((readiness, residents, _, _)) = cold;
        assert_eq!((readiness, residents), (Readiness::Live, 0), "{stale:?}");
        assert_eq!(
            root_formats(&media, 4096),
            [Some(id); 2],
            "{stale:?}: both slots hold the label's ID"
        );
    }
}

#[test]
fn a_single_reach_restart_behind_a_later_suffix_opens_warm_without_the_replacement_at_the_closed_end()
 {
    let mut first = None;
    let (store, media, replaced) = warm_volume_holding((0, 1), false, |replace, entries| {
        let captured = entries.iter().find(|entry| entry.key == object_key(2));
        first = captured.map(crate::storage::warm_sim::payload_unit);
        vec![replace]
    });
    let first = first.expect("premise: the checkpoint holds object 2");
    assert_ne!(
        first, replaced,
        "premise: the replacement took another unit"
    );
    let world = World::over(store);
    assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
    let (twin, twin_media, _) = warm_volume_with(true);
    let id = format_id(&World::over(twin), &twin_media);
    labeled(&world, committed(id));
    let written = shard_now(&world.store).1.ancestry.as_slice()[0];
    assert_eq!(
        (written.certified, written.end),
        (written.start, written.start + 1),
        "the suffix's one block, a REPLACE, stands at its certified end"
    );
    let following = Suffix {
        session: crate::storage::session_at(3, 1).get(),
        start: written.end,
        certified: written.end,
        end: written.end + 1,
    };
    let followed = Ancestry::new(&[written, following]).expect("two suffixes");
    crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
        ancestry: followed,
        ..record
    });
    let before = shard_now(&world.store).1;
    let block = block_unit(written.start);
    for (start, failing) in [(1, Some(block)), (2, Some(block)), (3, None)] {
        let opened = incarnation_failing((&world, &media), failing, |owner, exit, _, _, _| {
            panic!(
                "start {start}: the restart behind the later suffix ended {exit:?} at {:?}",
                owner.volume_metadata_outcome()
            )
        });
        let Ok((readiness, residents, writes, bound)) = opened;
        assert_eq!(
            (readiness, residents, bound),
            (Readiness::Live, 4, Some((u64::from(first), content(2, 2)))),
            "start {start}, the block failing {}: the load opens warm and object 2 answers its first publication",
            failing.is_some()
        );
        assert_eq!(
            writes, 0,
            "start {start}: the warm open wrote no device unit"
        );
        let after = shard_now(&world.store).1;
        assert_eq!(
            after,
            ShardRecord {
                attempts: before.attempts + start,
                binding: after.binding,
                ..before
            },
            "start {start}: the restart keeps the checkpoint, the cut and both suffixes with their ends"
        );
    }
}

#[test]
fn each_limit_class_on_single_reach_drops_once_and_the_next_incarnation_opens_cold() {
    let rows = crate::host::fallback::tests::LIMIT_ROWS;
    for (at, (volume, reason)) in rows.into_iter().enumerate() {
        let reason = &format!("row {at}: {reason}")[..];
        let (store, media) = volume();
        let world = World::over(store);
        assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
        let gate = HostGate::qualified();
        let id = format_id(&world, &media);
        labeled(&world, committed(id));
        let before = shard_now(&world.store).1;
        let fallen = incarnation((&world, &media), |owner, exit, _, _, given| {
            let opened = owner.open_reason().to_string();
            assert_eq!(format!("row {at}: {opened}"), reason);
            let at = commits(&world.store);
            let fallen = decided_fall_back(&gate, owner, exit, &mut client(&world.store), given);
            assert_eq!(commits(&world.store), at + 1, "{reason}");
            (fallen, shard_now(&world.store).1.binding)
        });
        let Err((Fallback::Dropped(_), binding)) = fallen else {
            panic!("{reason}: {fallen:?}");
        };
        let cold = incarnation((&world, &media), |_, exit, _, _, _| {
            panic!("{reason}: the cold incarnation ended {exit:?}")
        });
        let Ok((readiness, residents, ..)) = cold;
        assert_eq!((readiness, residents), (Readiness::Live, 0), "{reason}");
        assert_eq!(
            shard_now(&world.store).1,
            ShardRecord {
                attempts: before.attempts + 2,
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                binding,
                ..before
            },
            "{reason}"
        );
    }
}

#[test]
fn a_single_reach_restart_hands_its_committed_read_to_the_bring_up_and_the_fallback_drops_on_it() {
    let (store, media, _) = warm_volume_with(true);
    let world = World::over(store);
    let gate = HostGate::qualified();
    let id = format_id(&world, &media);
    labeled(&world, committed(id));
    let before = shard_now(&world.store).1;
    let mut dropped = None;
    for cold in [false, true] {
        let arena = arena_with(16, 9);
        let (recovery, control) = recovered(&world.store, (&media, true), &arena);
        let tenure = tenure(recovery);
        let committed = tenure.named().cloned().expect("the restart's read");
        let given = tenure.warm().map(WarmSource::named);
        let (version, bumped) = shard_now(&world.store);
        assert_eq!(
            (committed.version(), *committed.value()),
            (version, bumped),
            "cold {cold}"
        );
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let mut records = world.client();
        let mut renewal = Renewal::new(&mut records);
        let brought = inline(|| {
            bring_up(
                (&gate, &Source::INITIAL),
                tenure,
                attachment(&storage),
                endpoint(&wire, &receive),
                &mut budget,
                Some(&mut renewal),
                turns(&control),
                crate::host::serve::tests::unread(&crate::host::link::Link::default()),
            )
        });
        if cold {
            let live = brought.unwrap_or_else(|held| panic!("the cold open ended {:?}", held.exit));
            assert_eq!(live.readiness(), Readiness::Live);
            assert_eq!(residents(&storage), 0);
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
        let Custody::Owner(owner) = &unbrought.custody else {
            panic!("the bring-up returns its owner");
        };
        assert_eq!(
            owner.open_reason().to_string(),
            "LoadRefusal::StaleWrite cause=Saved"
        );
        assert_eq!(
            control.accepted(Operation::Write),
            0,
            "the refused load wrote nothing"
        );
        let fallen = fall_back(
            &gate,
            &mut unbrought,
            &mut client(&world.store),
            given,
            &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
        );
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

#[test]
fn a_record_moved_behind_a_single_reach_restart_refuses_the_stepped_drop_and_keeps_its_checkpoint()
{
    let (store, media, _) = warm_volume_with(true);
    let world = World::over(store);
    let gate = HostGate::qualified();
    let id = format_id(&world, &media);
    labeled(&world, committed(id));
    let fallen = incarnation((&world, &media), |owner, exit, read, _, given| {
        rewrite(&world.store, |_| {});
        let (version, moved) = shard_now(&world.store);
        assert_eq!(
            (moved, version > read.version()),
            (*read.value(), true),
            "the moved record keeps the tenure and the checkpoint at a later version"
        );
        let at = commits(&world.store);
        let fallen = decided_fall_back(&gate, owner, exit, &mut client(&world.store), given);
        assert_eq!(
            (commits(&world.store), shard_now(&world.store)),
            (at, (version, moved))
        );
        let at = requests(&world.store);
        let again = decided_fall_back(&gate, owner, exit, &mut client(&world.store), given);
        assert_eq!((again, requests(&world.store)), (Fallback::Kept, at));
        fallen
    });
    assert_eq!(
        fallen,
        Err(Fallback::Refused(StoreError::Refused(Refusal::Condition)))
    );
}

#[test]
fn a_stepped_shared_restart_issues_one_drop_on_its_own_read_whatever_the_end_of_its_write() {
    for row in ["committed", "designated", "unanswered"] {
        let designates = row == "designated";
        let (store, media, _) = warm_volume_with(true);
        let registry = own_holds();
        let gate = HostGate::qualified();
        let (arena, clock) = (arena_with(16, 9), Ticking::default());
        let (tenure, control) = restarted((&store, &registry, &media), &arena, &clock);
        let target = tenure.target();
        let given = tenure.warm().map(WarmSource::named);
        let (version, bumped) = (store.0.borrow().current(&key()).cloned())
            .map(|item| (item.version, shard_now(&store).1))
            .expect("the shard record");
        assert_eq!(Target::of(&bumped), target);
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut owner =
            started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
        let designated = designates.then(|| {
            let mut reconciler = client(&store);
            let read = reconciler.read::<ShardRecord>(key()).expect("the record");
            assert_eq!(read.version(), version);
            let standby = Host::new(78).unwrap();
            let designated = reconciler.designate(&read, target, standby);
            *designated.expect("the designation").value()
        });
        let mut now = turns(&control);
        let rising = inline(|| {
            loop {
                match turn_up(&gate, &mut owner, None, &mut now) {
                    Rising::Initializing => {}
                    rising => break rising,
                }
            }
        });
        let exit = Exit::Held { recovery: target };
        assert_eq!(rising, Rising::Short(exit.clone()), "{row}");
        let at = commits(&store);
        if row == "unanswered" {
            store.schedule(crate::storage::store::sim::Arm::Timeout { commit: false });
        }
        let asked = requests(&store);
        let fallen = decided_fall_back(&gate, &mut owner, &exit, &mut client(&store), given);
        assert_eq!(requests(&store) - asked, 1, "{row}: one submission");
        match designated {
            Some(designated) => {
                assert_eq!(
                    (designated.checkpoint, Target::of(&designated)),
                    (bumped.checkpoint, target)
                );
                assert_ne!(designated, bumped);
                assert_eq!(
                    fallen,
                    Fallback::Refused(StoreError::Refused(Refusal::Condition))
                );
                assert_eq!((commits(&store), shard_now(&store).1), (at, designated));
            }
            None if row == "unanswered" => {
                assert_eq!(fallen, Fallback::Refused(StoreError::Unknown));
                assert_eq!((commits(&store), shard_now(&store).1), (at, bumped));
            }
            None => {
                let cleared = ShardRecord {
                    checkpoint: None,
                    cut: 0,
                    ancestry: Ancestry::default(),
                    ..bumped
                };
                assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
                assert_eq!((commits(&store), shard_now(&store).1), (at + 1, cleared));
            }
        }
        let at = requests(&store);
        let again = decided_fall_back(&gate, &mut owner, &exit, &mut client(&store), given);
        assert_eq!((again, requests(&store)), (Fallback::Kept, at));
        drop(release(Custody::Owner(Box::new(owner)), &control));
    }
}

fn crossed(detached: bool) -> (Fallback, Fallback, bool) {
    crossed_at(detached, false)
}

/// Two bring-ups held over two stores: a damaged suffix, whose verdict drops, and an intact one under an untrusted
/// clock, whose verdict holds for the clock. Their custodies are swapped before each fallback. With `equal`
/// false the second store's record stands one version above the first's; with `equal` true the two shard reads
/// compare equal in key, value and version. Returns the fallback over the custody of the damaged load, the
/// fallback over the custody of the clocked load, and whether the clocked load's store kept its record.
fn crossed_at(detached: bool, equal: bool) -> (Fallback, Fallback, bool) {
    crossed_then(detached, equal, false)
}

fn crossed_then(detached: bool, equal: bool, back: bool) -> (Fallback, Fallback, bool) {
    let gate = HostGate::qualified();
    let (damaged, damaged_media, _) = warm_volume_with(true);
    let (intact, intact_media, _) = warm_volume_with(false);
    if !equal {
        crate::failover::takeover::tests::rewrite(&intact, |record| record);
    }
    let registries = [own_holds(), own_holds()];
    let arenas = [arena_with(16, 9), arena_with(16, 9)];
    let clocks = [Ticking::default(), Ticking::default()];
    let storages = [storage(1), storage(1)];
    let wires = [Wire::new(), Wire::new()];
    let pools = [wires[0].pool(), wires[1].pool()];
    let worlds = [(&damaged, &damaged_media), (&intact, &intact_media)];
    let mut held = Vec::new();
    for (at, (store, media)) in worlds.into_iter().enumerate() {
        let (tenure, control) =
            restarted((store, &registries[at], media), &arenas[at], &clocks[at]);
        let given = tenure.warm().map(WarmSource::named);
        let mut budget = EngineBudget::new(1 << 26);
        let mut attachment = attachment(&storages[at]);
        if at == 1 {
            attachment.clock = crate::storage::portable::scripted::ScriptedClock::untrusted();
        }
        let brought = inline(|| {
            bring_up(
                (&gate, &Source::INITIAL),
                tenure,
                attachment,
                endpoint(&wires[at], &pools[at]),
                &mut budget,
                None,
                turns(&control),
                crate::host::serve::tests::unread(&crate::host::link::Link::default()),
            )
        });
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        held.push((unbrought, control, given));
    }
    let (mut clocked, clocked_control, given_clocked) = held.pop().expect("the second bring-up");
    let (mut saved, saved_control, given_saved) = held.pop().expect("the first bring-up");
    assert_eq!(saved.exit, clocked.exit);
    let reasons = [&saved, &clocked].map(|held| match &held.custody {
        Custody::Owner(owner) => owner.open_reason().to_string(),
        _ => panic!("the bring-up returns its owner"),
    });
    assert_eq!(
        reasons,
        [
            "LoadRefusal::StaleWrite cause=Saved",
            "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot"
        ]
    );
    let before = [shard_now(&damaged), shard_now(&intact)];
    assert_eq!(before[0].1, before[1].1);
    assert_eq!(
        before[0].0 == before[1].0,
        equal,
        "the two records' versions"
    );
    std::mem::swap(&mut saved.custody, &mut clocked.custody);
    if detached {
        let mut reads = [&mut saved, &mut clocked].map(|held| match &mut held.custody {
            Custody::Owner(owner) => crate::host::serve::take_named(owner).expect("a read"),
            _ => panic!("the bring-up returns its owner"),
        });
        reads.reverse();
        let [left, right] = reads;
        saved.name(left);
        clocked.name(right);
    }
    if back {
        let recovery = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
        let first = fall_back(
            &gate,
            &mut saved,
            &mut client(&damaged),
            given_saved,
            recovery,
        );
        assert!(
            saved.unpublished.is_some(),
            "no clear was issued, so the first call releases the retained status"
        );
        std::mem::swap(&mut saved.custody, &mut clocked.custody);
        let at = requests(&damaged);
        let second = fall_back(
            &gate,
            &mut saved,
            &mut client(&damaged),
            given_saved,
            recovery,
        );
        assert_eq!(requests(&damaged), at, "the second call issues no request");
        let kept = shard_now(&damaged) == before[0] && shard_now(&intact) == before[1];
        drop(release(saved.custody, &saved_control));
        drop(release(clocked.custody, &clocked_control));
        return (first, second, kept);
    }
    let recovery = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
    let over_saved = fall_back(
        &gate,
        &mut clocked,
        &mut client(&intact),
        given_clocked,
        recovery,
    );
    let recovery = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
    let over_clocked = fall_back(
        &gate,
        &mut saved,
        &mut client(&intact),
        given_saved,
        recovery,
    );
    assert_eq!(shard_now(&damaged), before[0]);
    let kept = shard_now(&intact) == before[1];
    drop(release(saved.custody, &clocked_control));
    drop(release(clocked.custody, &saved_control));
    (over_saved, over_clocked, kept)
}

#[test]
fn a_custody_crossed_between_two_held_bring_ups_takes_its_read_along_and_clears_nothing_of_the_other()
 {
    assert_eq!(crossed(false), (Fallback::Kept, Fallback::Kept, true));
}

#[test]
fn a_custody_exchanged_back_behind_a_kept_attempt_issues_no_clear_on_a_second_call() {
    assert_eq!(
        crossed_then(false, false, true),
        (Fallback::Kept, Fallback::Kept, true)
    );
}

#[test]
fn negative_control_a_read_left_behind_by_a_crossed_custody_clears_the_record_of_a_load_held_for_the_clock()
 {
    let condition = Fallback::Refused(StoreError::Refused(Refusal::Condition));
    let held = Fallback::Held(fallback::Held::Cause);
    assert_eq!(crossed(true), (held.clone(), condition, true));
    let plant = |plant| fallback::PLANT.with(|planted| planted.set(plant));
    plant(Some(fallback::Plant::DecidesAgain));
    let (over_saved, over_clocked, kept) = crossed(true);
    plant(None);
    assert!(matches!(over_saved, Fallback::Dropped(_)), "{over_saved:?}");
    assert_eq!((over_clocked, kept), (held, false));
}

/// What the binding of a verdict by its shard read does where two custodies hold reads equal in key, value and
/// version, which needs one tenure at two stores: the crossed custodies exchange their verdicts. The custody of the
/// load refused for a damaged suffix takes the clocked load's hold and its store keeps the checkpoint. The custody
/// of the load refused for the clock takes the damaged load's drop, and the clear commits in its store. The
/// unequal-version control beside it keeps both records.
#[test]
fn two_custodies_whose_shard_reads_compare_equal_exchange_their_verdicts_when_crossed() {
    let (over_saved, over_clocked, kept) = crossed_at(false, true);
    assert_eq!(
        over_saved,
        Fallback::Held(fallback::Held::Cause),
        "the custody of the damaged load takes the hold"
    );
    assert!(
        matches!(over_clocked, Fallback::Dropped(_)),
        "the custody of the clocked load takes the drop: {over_clocked:?}"
    );
    assert!(!kept, "the clocked load's store lost its checkpoint");
    assert_eq!(
        crossed_at(false, false),
        (Fallback::Kept, Fallback::Kept, true),
        "unequal versions keep both"
    );
}

#[derive(Clone)]
struct Moving {
    inner: Shared,
    reads: Rc<std::cell::Cell<usize>>,
    at: usize,
}

impl crate::storage::store::Store for Moving {
    fn read(
        &mut self,
        at: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        if matches!(at, crate::storage::store::Key::Shard(_)) {
            self.reads.set(self.reads.get() + 1);
            if self.reads.get() == self.at {
                crate::failover::takeover::tests::rewrite(&self.inner, |record| record);
            }
        }
        self.inner.read(at)
    }

    fn write(
        &mut self,
        at: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.inner.write(at, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[test]
fn a_lineage_restart_hands_the_host_the_read_of_its_last_tenure_check() {
    use crate::failover::restart::tests as restart_tests;
    use crate::failover::takeover::tests as takeover_tests;
    use crate::host::recover_tests::{Identity, driver, ended, reached_over, restarted_over};
    let unserved = restart_tests::shard_record(4);
    let named = NamedCheckpoint {
        slot: 1,
        session: crate::net::ownership::session_of(unserved.generation.get() as u32, 4),
        capture: 3,
        units: 2,
    };
    let served = ShardRecord {
        checkpoint: Some(named),
        cut: 5,
        ..unserved
    };
    let run = |record: ShardRecord, at: usize| {
        let store = restart_tests::store(record, takeover_tests::with_c());
        let registry = crate::host::fencer_tests::shared_table(vec![
            crate::failover::fresh::tests::registrant(restart_tests::own(), 1, false),
            crate::failover::fresh::tests::registrant(takeover_tests::c_pair(), 2, true),
        ]);
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let reads = Rc::new(std::cell::Cell::new(0));
        let moving = Moving {
            inner: store.clone(),
            reads: Rc::clone(&reads),
            at,
        };
        let recovery = restarted_over(
            Identity::owner(),
            (moving, reached_over(&store)),
            (driver(&registry).0, &arena, &clock),
            Box::new(crate::storage::gate_fixture::ZeroClock),
            &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
        );
        let carried = match recovery {
            crate::host::recover::Recovery::Tenure(tenure) => {
                assert!(tenure.lineage(), "at {at}");
                let named = tenure.named().cloned().expect("the restart's read");
                Ok((named.version(), *named.value()))
            }
            held => Err(ended(held).0),
        };
        (reads.get(), carried, shard_now(&store), commits(&store))
    };
    let (reads, carried, stored, plain) = run(served, 0);
    assert_eq!(carried, Ok(stored));
    let (again, carried, stored, moved) = run(served, reads);
    assert_eq!((again, moved), (reads, plain + 1));
    assert_eq!(
        carried,
        Ok(stored),
        "the tenure carries the read behind the move, one version past the bump's commit"
    );
    let planted = restart_tests::with_plant(restart_tests::Plant::NoFinalReread, || {
        run(served, reads - 1)
    });
    let (_, carried, stored, _) = planted;
    let carried = carried.unwrap();
    assert_eq!(
        (carried.1, carried.0.next()),
        (stored.1, Some(stored.0)),
        "negative control: a lineage arm with no final read carries the bump's read, one version behind"
    );

    let (reads, carried, stored, closed) = run(unserved, 0);
    assert_eq!(
        (carried, closed),
        (Ok(stored), plain + 1),
        "over a record with no checkpoint the tenure carries the read of its close"
    );
    let bumped = Target {
        attempts: unserved.attempts + 1,
        ..Target::of(&unserved)
    };
    let (_, carried, _, moved) = run(unserved, reads);
    assert_eq!(
        (carried, moved),
        (Err(Exit::Held { recovery: bumped }), closed),
        "a move behind the bump refuses the close, and the arm holds with no tenure"
    );
}

#[test]
fn a_start_whose_coverage_install_is_refused_returns_an_owner_that_holds_no_read() {
    let gate = HostGate::qualified();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (other_store, other_media, _) = warm_volume_with(true);
    let other_registry = own_holds();
    drop(restarted(
        (&other_store, &other_registry, &other_media),
        &arena,
        &clock,
    ));
    let (other, _) = restarted(
        (&other_store, &other_registry, &other_media),
        &arena,
        &clock,
    );
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let (own, control) = restarted((&store, &registry, &media), &arena, &clock);
    assert_ne!(own.target(), other.target());
    assert!(
        own.named().is_some(),
        "the restart's tenure carries its read"
    );
    let mismatched = crate::host::recover::Tenure {
        fencing: other.fencing,
        ..own
    };
    let given = mismatched.warm().map(WarmSource::named);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let started = start_up(
        &gate,
        mismatched,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let Err(mut unbrought) = started else {
        panic!("the owner took another tenure's fencing");
    };
    assert!(
        matches!(&unbrought.exit, Exit::Fault(text) if text.starts_with("coverage")),
        "{:?}",
        unbrought.exit
    );
    let at = requests(&store);
    let Custody::Owner(owner) = &mut unbrought.custody else {
        panic!("a refused coverage install returns the owner");
    };
    assert!(crate::host::serve::take_named(owner).is_none());
    unbrought.exit = Exit::Held {
        recovery: owner.tenure().target(),
    };
    let recovery = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
    let fallen = fall_back(&gate, &mut unbrought, &mut client(&store), given, recovery);
    assert_eq!((fallen, requests(&store)), (Fallback::Kept, at));
    drop(release(unbrought.custody, &control));
}

#[test]
fn a_takeover_returns_the_read_of_its_last_tenure_check() {
    use crate::failover::restart::tests as restart_tests;
    use crate::failover::takeover::tests as takeover_tests;
    use crate::storage::store::Client;
    use crate::storage::store::sim::MemLog;
    let run = |at: usize| {
        let store = restart_tests::store(takeover_tests::shard_record(), takeover_tests::with_c());
        takeover_tests::fence_owner(&store);
        let reads = Rc::new(std::cell::Cell::new(0));
        let moving = Moving {
            inner: store.clone(),
            reads: Rc::clone(&reads),
            at,
        };
        let mut client = Client::open(moving, MemLog::default()).expect("a client");
        let reservation = takeover_tests::a_holds_c_registered();
        let mut card = takeover_tests::Card::new(takeover_tests::c_pair(), &reservation);
        let taken = takeover_tests::takeover_of(&store, takeover_tests::c_host())
            .run(&mut client, &takeover_tests::stored_c(), &mut card)
            .expect("the takeover");
        let carried = (taken.read().version(), *taken.read().value());
        (reads.get(), carried, shard_now(&store), commits(&store))
    };
    let (reads, carried, stored, plain) = run(0);
    assert_eq!(carried, stored);
    let (again, carried, stored, moved) = run(reads);
    assert_eq!((again, moved), (reads, plain + 1));
    assert_eq!(
        carried, stored,
        "the takeover returns the read behind the move, one version past its own commit"
    );
}

#[test]
fn on_a_sealed_area_a_single_reach_restart_drops_under_the_roots_label_and_holds_beside_a_longer_root()
 {
    use crate::storage::IO_UNIT;
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let gate = HostGate::qualified();
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for wide in [true, false] {
        let (store, media, _) = warm_volume_with(true);
        if wide {
            let candidate = 2 * IO_UNIT;
            let whole = crate::storage::wide_root(candidate as u32, false, crate::storage::Slot::B);
            media.borrow_mut()[candidate..2 * candidate].copy_from_slice(&whole);
        }
        let world = World::over(store);
        assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
        let id = format_id(&world, &media);
        labeled(&world, committed(id));
        let before = shard_now(&world.store).1;
        let fallen = incarnation((&world, &media), |owner, exit, read, writes, given| {
            let target = Target::of(read.value());
            assert_eq!(*exit, Exit::Held { recovery: target });
            assert_eq!(
                owner.open_reason().to_string(),
                "LoadRefusal::StaleWrite cause=Saved",
                "a longer root {wide}"
            );
            let warm = owner.recovery_report().warm;
            assert_eq!(warm.cold_root, !wide, "a longer root {wide}");
            assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0));
            assert_eq!(writes, 0, "the refused load wrote nothing");
            decided_fall_back(&gate, owner, exit, &mut client(&world.store), given)
        });
        let now = shard_now(&world.store).1;
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            binding: now.binding,
            ..before
        };
        if wide {
            assert_eq!(fallen, Err(Fallback::Held(fallback::Held::Root)));
            assert_eq!(now, bumped);
            continue;
        }
        let cleared = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..bumped
        };
        assert!(matches!(fallen, Err(Fallback::Dropped(_))), "{fallen:?}");
        assert_eq!(now, cleared);
        let cold = incarnation((&world, &media), |owner, exit, _, _, _| {
            panic!(
                "the cold incarnation ended {exit:?} at {:?}",
                owner.volume_metadata_outcome()
            )
        });
        let Ok((readiness, residents, writes, _)) = cold;
        assert_eq!((readiness, residents), (Readiness::Live, 0));
        assert!(writes > 0, "a cold open writes its roots");
        let reopened = ShardRecord {
            attempts: before.attempts + 2,
            ..cleared
        };
        assert_eq!(shard_now(&world.store).1, reopened);
    }
}

#[test]
fn limit_on_a_sealed_area_a_single_reach_restart_drops_beside_a_nominal_root_of_a_unit_above_the_wider_read_s_bound_and_the_cold_successor_writes_over_it()
 {
    use crate::storage::IO_UNIT;
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    const ABOVE: u32 = 266_240;
    let gate = HostGate::qualified();
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, media, _) = warm_volume_with(true);
    let world = World::over(store);
    assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
    let id = format_id(&world, &media);
    labeled(&world, committed(id));
    let root = crate::storage::older_root(ABOVE, false, Slot::A);
    assert_eq!(root.len(), ABOVE as usize, "premise: the root's own length");
    let first = root[..IO_UNIT].to_vec();
    assert_eq!(
        first[12..16],
        ABOVE.to_le_bytes(),
        "premise: the root's first block records its unit"
    );
    media.borrow_mut()[..IO_UNIT].copy_from_slice(&first);
    let before = shard_now(&world.store).1;
    let fallen = incarnation((&world, &media), |owner, exit, read, writes, given| {
        let target = Target::of(read.value());
        assert_eq!(*exit, Exit::Held { recovery: target });
        assert_eq!(
            owner.open_reason().to_string(),
            "LoadRefusal::StaleWrite cause=Saved"
        );
        let warm = owner.recovery_report().warm;
        assert!(
            warm.cold_root,
            "the cold answer judges slot A on the one block read"
        );
        assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0));
        assert_eq!(writes, 0, "the refused load wrote nothing");
        decided_fall_back(&gate, owner, exit, &mut client(&world.store), given)
    });
    assert!(matches!(fallen, Err(Fallback::Dropped(_))), "{fallen:?}");
    let cleared = ShardRecord {
        attempts: before.attempts + 1,
        binding: shard_now(&world.store).1.binding,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..before
    };
    assert_eq!(shard_now(&world.store).1, cleared);
    assert!(
        media.borrow()[..IO_UNIT] == first[..],
        "the refused load and the drop left the root's first block"
    );
    let cold = incarnation((&world, &media), |owner, exit, _, _, _| {
        panic!(
            "the cold incarnation ended {exit:?} at {:?}",
            owner.volume_metadata_outcome()
        )
    });
    let Ok((readiness, residents, writes, _)) = cold;
    assert_eq!((readiness, residents), (Readiness::Live, 0));
    assert!(writes > 0, "a cold open writes its roots");
    assert!(
        media.borrow()[..IO_UNIT] != first[..],
        "the cold successor's root write replaced the root's first block"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoverageLost {
    Never,
    InFlight,
    BehindVerdict,
}

fn root_reads(control: &crate::storage::device::sim::SimControl) -> usize {
    use crate::storage::device::sim::Captured;
    let root = crate::failover::records::ROOT_UNITS * crate::storage::IO_UNIT as u64;
    let events = control.capture().events;
    let read = |event: &&Captured| match event {
        Captured::Submitted {
            operation: Operation::Read,
            device,
            ..
        } => device.start() < root,
        _ => false,
    };
    events.iter().filter(read).count()
}

fn a_later_fence_withdraws_the_coverage<'a>(
    owner: &mut crate::net::Owner<
        '_,
        'a,
        '_,
        crate::storage::test_platform::TestPlatform,
        crate::storage::gate_fixture::Reserving,
        crate::net::owner_tests::Mux<'a>,
    >,
    store: &Shared,
) {
    use crate::failover::records::CoveragePage;
    use crate::storage::page_coverage::{Interval, Withdraw, page_of};
    use crate::storage::store::Key;
    let record = shard_now(store).1;
    let key = crate::storage::warm_sim::object_key(3);
    let page = page_of(&key, record.pages);
    let fence = owner.tenure().get() + 2;
    let mut later = client(store);
    let current = later
        .read::<CoveragePage>(Key::Page(record.shard, page))
        .expect("the page");
    let fenced = CoveragePage {
        fence,
        ..current.value().clone()
    };
    later.replace(&current, fenced).expect("a later fence");
    let version = crate::storage::CacheVersion(0);
    let interval = Interval::new(version, version).unwrap();
    let fencing = owner.coverage_mut().expect("the installed fencing");
    let mut own = client(store);
    let withdrawn = (0..4).find_map(|_| fencing.cover_page(&mut own, &[(key, interval)]).err());
    assert_eq!(withdrawn, Some(Withdraw::NewerFence { page, fence }));
    assert!(!owner.covered(), "a withdrawn fencing holds no coverage");
}

#[test]
fn on_a_sealed_area_coverage_withdrawn_across_the_confirming_reads_completion_keeps_the_checkpoint_named()
 {
    use crate::host::fallback::{Held, Verdict};
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for lost in [
        CoverageLost::Never,
        CoverageLost::InFlight,
        CoverageLost::BehindVerdict,
    ] {
        let (store, media, _) = warm_volume_with(true);
        let registry = own_holds();
        let gate = HostGate::qualified();
        let (arena, clock) = (arena_with(16, 9), Ticking::default());
        let (tenure, control) = restarted((&store, &registry, &media), &arena, &clock);
        let target = tenure.target();
        let given = tenure.warm().map(WarmSource::named);
        let bumped = shard_now(&store).1;
        assert!(bumped.checkpoint.is_some(), "premise: a named checkpoint");
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut owner =
            started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
        assert!(owner.covered(), "premise: the start installed its coverage");
        let mut now = turns(&control);
        let mut in_flight = false;
        let rising = inline(|| {
            loop {
                if !in_flight && root_reads(&control) == 11 {
                    in_flight = true;
                    let warm = owner.recovery_report().warm;
                    assert_eq!(
                        (control.pending(), owner.readiness(), warm.cold_root),
                        (1, Readiness::Loading, false),
                        "premise: {lost:?}: the device holds the confirming read and no answer is stored"
                    );
                    if lost == CoverageLost::InFlight {
                        a_later_fence_withdraws_the_coverage(&mut owner, &store);
                    }
                }
                match turn_up(&gate, &mut owner, None, &mut now) {
                    Rising::Initializing => {}
                    rising => break rising,
                }
            }
        });
        let exit = Exit::Held { recovery: target };
        assert_eq!(rising, Rising::Short(exit.clone()), "{lost:?}");
        assert!(in_flight, "premise: {lost:?}: a confirming read");
        assert_eq!(root_reads(&control), 11, "{lost:?}: the root reads");
        assert!(
            owner.recovery_report().warm.cold_root,
            "{lost:?}: the volume stores its answer at the whole confirming read and reads no coverage"
        );
        let decided = fallback::decided(&mut owner, &exit);
        let verdict = decided.as_ref().map(fallback::Decided::verdict);
        let expected = match lost {
            CoverageLost::InFlight => Verdict::Hold(Held::Coverage),
            CoverageLost::Never | CoverageLost::BehindVerdict => Verdict::Drop,
        };
        assert_eq!(verdict, Some(expected), "{lost:?}: the verdict");
        if lost == CoverageLost::BehindVerdict {
            a_later_fence_withdraws_the_coverage(&mut owner, &store);
        }
        let (at, asked) = (commits(&store), requests(&store));
        let recovery = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
        let fallen = fall_back_owner(
            &gate,
            &mut owner,
            &exit,
            decided,
            given,
            (&mut client(&store), recovery),
        );
        let now = shard_now(&store).1;
        if lost == CoverageLost::Never {
            let cleared = ShardRecord {
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                ..bumped
            };
            assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
            assert_eq!((commits(&store), now), (at + 1, cleared), "{lost:?}");
        } else {
            assert_eq!(fallen, Fallback::Held(Held::Coverage), "{lost:?}");
            assert_eq!(
                (commits(&store), requests(&store), now),
                (at, asked, bumped),
                "{lost:?}: no shard request and the checkpoint stays named"
            );
        }
        drop(release(Custody::Owner(Box::new(owner)), &control));
    }
}

#[test]
fn a_single_reach_restart_whose_warm_plan_passes_the_budget_drops_under_a_committed_label_alone() {
    let (twin, damaged, _) = warm_volume_with(true);
    let id = format_id(&World::over(twin), &damaged);
    let labeled_volume = |label: bool| {
        let (store, media, _) = warm_volume_with(false);
        let world = World::over(store);
        assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
        labeled(&world, label.then(|| committed(id)).flatten());
        (world, media, id)
    };
    let warm = |budget: usize| {
        let (world, media, _) = labeled_volume(true);
        let run = || under(budget, || incarnation((&world, &media), |_, _, _, _, _| ()));
        let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        BUDGET.set(1 << 26);
        matches!(opened, Ok(Ok(_)))
    };
    let (mut below, mut least) = (0, 1 << 26);
    while least - below > 1 {
        let middle = below + (least - below) / 2;
        match warm(middle) {
            true => least = middle,
            false => below = middle,
        }
    }
    let (gate, budget) = (HostGate::qualified(), least - 1);
    let unfit = "OpenReason::Unfit warm plan past the engine budget, cold plan attached";

    let (world, media, id) = labeled_volume(false);
    let before = shard_now(&world.store).1;
    let label = Labeled::Committed(id);
    let held = under(budget, || {
        hand_built((&world, &media), label, |owner, exit, given| {
            assert_eq!(owner.open_reason().to_string(), unfit);
            decided_fall_back(&gate, owner, exit, &mut client(&world.store), given)
        })
    });
    assert_eq!(held, Fallback::Held(fallback::Held::Identity));
    let kept = ShardRecord {
        attempts: before.attempts + 1,
        ..before
    };
    assert_eq!(shard_now(&world.store).1, kept, "no committed label");

    let (world, media, _) = labeled_volume(true);
    let before = shard_now(&world.store).1;
    let dropped = under(budget, || {
        incarnation((&world, &media), |owner, exit, _, writes, given| {
            assert_eq!(
                (owner.open_reason().to_string(), writes),
                (unfit.to_owned(), 0)
            );
            decided_fall_back(&gate, owner, exit, &mut client(&world.store), given)
        })
    });
    let dropped = dropped.expect_err("the load ends short of Live");
    assert!(matches!(dropped, Fallback::Dropped(_)), "{dropped:?}");
    let cold = under(budget, || {
        incarnation((&world, &media), |owner, exit, _, _, _| {
            panic!(
                "the cold incarnation ended {exit:?} at {:?}",
                owner.volume_metadata_outcome()
            )
        })
    });
    let Ok((readiness, residents, writes, _)) = cold;
    assert_eq!(
        (readiness, residents, writes > 0),
        (Readiness::Live, 0, true)
    );
    let after = shard_now(&world.store).1;
    assert_eq!(
        (after.checkpoint, after.attempts),
        (None, before.attempts + 2)
    );

    let held = Fallback::Held(fallback::Held::Outcome);
    for (format, finding, end) in [
        (
            FormatId([0x5c; 16]),
            MetadataOutcome::OtherDevice,
            Fallback::Kept,
        ),
        (id, MetadataOutcome::FormatMismatch, held),
    ] {
        let (world, media, _) = labeled_volume(true);
        let root = crate::storage::volume_fixture::root_of_unit(16_384, format, 3, Slot::B);
        if finding == MetadataOutcome::OtherDevice {
            media.borrow_mut()[..16_384].fill(0);
        }
        media.borrow_mut()[16_384..32_768].copy_from_slice(&root);
        let before = shard_now(&world.store).1;
        let kept = under(budget, || {
            hand_built((&world, &media), label, |owner, exit, given| {
                assert_eq!(owner.volume_metadata_outcome(), finding);
                decided_fall_back(&gate, owner, exit, &mut client(&world.store), given)
            })
        });
        assert_eq!(kept, end, "{finding:?}");
        let kept = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        assert_eq!(shard_now(&world.store).1, kept, "{finding:?}");
    }
}

#[path = "serve_reach_other_position_tests.rs"]
mod other_position;
