use super::{first_start, head, inputs, other_layouts, vet};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::identity::Split;
use crate::failover::records::{
    Label, LabelState, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::host::plan::Plan;
use crate::host::plan::tests::{configured, cpus, shared_by};
use crate::host::recover::Role;
use crate::host::recover_reach_tests::mapped;
use crate::net::ownership::Shard;
use crate::storage::store::Key;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store_tests::{client, seed_shard};
use crate::storage::{FormatId, Head, HeadSlots, Labeled};

const DRIVE: &str = "vol-0123456789abcde";
const FIRST: &str = "vol-0123456789abcde20";
const LAST: &str = "vol-0123456789abcde21";
const ID: FormatId = FormatId([0x44; 16]);

fn entry(kind: DeviceKind, name: &str) -> NvmeBinding {
    NvmeBinding {
        volume: name.to_owned(),
        capacity: 5_625_000_000_000,
        ..mapped(kind)
    }
}

fn ranged(name: &str) -> Plan {
    let (_, split) = Split::of(name).expect("a range's name");
    let config = shared_by(split.count());
    Plan::of_range(&config, cpus(), &entry(DeviceKind::Nvme, name)).unwrap()
}

fn whole(kind: DeviceKind, name: &str) -> Plan {
    Plan::of(&configured(), cpus(), Some(&entry(kind, name))).unwrap()
}

fn volume(name: &str, state: VolumeState) -> VolumeRecord {
    VolumeRecord {
        volume: VolumeId::new(name).unwrap(),
        state,
        shard: None,
        ..fresh_tests::volume_record()
    }
}

fn stored(records: &[VolumeRecord]) -> Shared {
    let store = Shared::new();
    let mut seed = client(&store);
    for record in records {
        seed.create(Key::Volume(record.volume), record.clone())
            .unwrap();
    }
    store
}

fn asked(store: &Shared) -> u64 {
    store.0.borrow().asked()
}

#[test]
fn a_range_names_its_drive_and_the_ranges_of_the_two_other_counts_and_a_whole_drive_its_nine_ranges()
 {
    let eight = [
        "vol-0123456789abcde",
        "vol-0123456789abcde30",
        "vol-0123456789abcde31",
        "vol-0123456789abcde32",
        "vol-0123456789abcde40",
        "vol-0123456789abcde41",
        "vol-0123456789abcde42",
        "vol-0123456789abcde43",
    ];
    assert_eq!(other_layouts(&ranged(LAST), LAST), eight);
    assert_eq!(other_layouts(&ranged(FIRST), FIRST), eight);
    let seven = other_layouts(&ranged("vol-0123456789abcde31"), "vol-0123456789abcde31");
    let six = other_layouts(&ranged("vol-0123456789abcde43"), "vol-0123456789abcde43");
    assert_eq!((seven.len(), six.len()), (7, 6));
    assert!(
        seven
            .iter()
            .all(|name| !name.ends_with("30") && !name.ends_with("32")),
        "{seven:?}"
    );
    assert!(
        six.iter()
            .all(|name| name.len() == 19 || !name[19..].starts_with('4')),
        "{six:?}"
    );
    let nine = [
        "vol-0123456789abcde20",
        "vol-0123456789abcde21",
        "vol-0123456789abcde30",
        "vol-0123456789abcde31",
        "vol-0123456789abcde32",
        "vol-0123456789abcde40",
        "vol-0123456789abcde41",
        "vol-0123456789abcde42",
        "vol-0123456789abcde43",
    ];
    assert_eq!(other_layouts(&whole(DeviceKind::Nvme, DRIVE), DRIVE), nine);
    let none: [&str; 0] = [];
    for name in ["vol-0a", "vol-0123456789abcde99", "vol-0123456789abcdef"] {
        assert_eq!(
            other_layouts(&whole(DeviceKind::Nvme, name), name),
            none,
            "{name}"
        );
    }
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        assert_eq!(other_layouts(&whole(kind, DRIVE), DRIVE), none, "{kind:?}");
    }
}

#[test]
fn a_first_start_of_a_range_reads_each_other_layout_once_and_refuses_a_live_one_by_name() {
    let plan = ranged(LAST);
    let own = volume(LAST, VolumeState::Active);
    let names = other_layouts(&plan, LAST);
    let passing = [VolumeState::Retired, VolumeState::Deleted];
    let mut records = vec![own.clone(), volume(FIRST, VolumeState::Active)];
    records.extend(
        names
            .iter()
            .take(4)
            .zip(passing.iter().cycle())
            .map(|(name, state)| volume(name, *state)),
    );
    let store = stored(&records);
    let before = asked(&store);
    assert_eq!(
        first_start(&plan, &mut client(&store), Role::Fresh, &own),
        Ok(())
    );
    assert_eq!(asked(&store) - before, 8, "one read a name");
    for name in &names {
        let key = Key::Volume(VolumeId::new(name).unwrap());
        assert!(store.0.borrow().requests(&key) >= 1, "{name} was read");
    }
    for state in [
        VolumeState::Provisioning,
        VolumeState::Fresh,
        VolumeState::Active,
    ] {
        for name in &names {
            let store = stored(&[own.clone(), volume(name, state)]);
            let refused = first_start(&plan, &mut client(&store), Role::Fresh, &own);
            let words = format!(
                "the drive is live under another layout: the volume record of {name} is {state:?}"
            );
            assert_eq!(refused, Err(words), "{name} {state:?}");
        }
    }
}

#[test]
fn a_whole_drive_s_first_start_over_a_live_range_is_refused_with_the_other_range_never_formatted() {
    let plan = whole(DeviceKind::Nvme, DRIVE);
    let own = volume(DRIVE, VolumeState::Active);
    let store = stored(&[own.clone(), volume(LAST, VolumeState::Active)]);
    let refused = first_start(&plan, &mut client(&store), Role::Fresh, &own);
    let words = "the drive is live under another layout: the volume record of vol-0123456789abcde21 is Active";
    assert_eq!(refused, Err(words.to_owned()));
    let free = stored(&[own.clone(), volume(LAST, VolumeState::Retired)]);
    let before = asked(&free);
    assert_eq!(
        first_start(&plan, &mut client(&free), Role::Fresh, &own),
        Ok(())
    );
    assert_eq!(asked(&free) - before, 9);
}

#[test]
fn a_failed_read_refuses_the_first_start_and_the_next_start_reads_again() {
    let plan = ranged(LAST);
    let own = volume(LAST, VolumeState::Active);
    let store = stored(std::slice::from_ref(&own));
    let mut reader = client(&store);
    store.schedule(Arm::Unavailable);
    let refused = first_start(&plan, &mut reader, Role::Fresh, &own).unwrap_err();
    assert_eq!(
        refused,
        "the read of the volume record of vol-0123456789abcde failed: Unavailable"
    );
    let before = asked(&store);
    assert_eq!(first_start(&plan, &mut reader, Role::Fresh, &own), Ok(()));
    assert_eq!(asked(&store) - before, 8);
}

#[test]
fn a_start_that_is_no_first_start_and_a_start_of_another_kind_make_no_read() {
    let own = volume(LAST, VolumeState::Active);
    let store = stored(&[own.clone(), volume(DRIVE, VolumeState::Active)]);
    let before = asked(&store);
    let plan = ranged(LAST);
    let target = crate::failover::fresh::tests::shard_record(1);
    let roles = [
        Role::Restart,
        Role::Retired,
        Role::Unnamed,
        Role::Standby {
            target: crate::failover::retire::Target::of(&target),
        },
    ];
    for role in roles {
        assert_eq!(
            first_start(&plan, &mut client(&store), role, &own),
            Ok(()),
            "{role:?}"
        );
    }
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let kept = volume(DRIVE, VolumeState::Active);
        let plan = whole(kind, DRIVE);
        assert_eq!(
            first_start(&plan, &mut client(&store), Role::Fresh, &kept),
            Ok(()),
            "{kind:?}"
        );
    }
    for name in ["vol-0a", "vol-0123456789abcde99", "vol-0123456789abcdef"] {
        let kept = volume(name, VolumeState::Active);
        let plan = whole(DeviceKind::Nvme, name);
        assert_eq!(
            first_start(&plan, &mut client(&store), Role::Fresh, &kept),
            Ok(()),
            "{name}"
        );
    }
    assert_eq!(asked(&store), before);
}

fn first_shard(active: &str, label: Option<Label>) -> ShardRecord {
    ShardRecord {
        shard: Shard::new(77).unwrap(),
        active: VolumeId::new(active).unwrap(),
        reach: Reach::Instance,
        spare: None,
        standby: None,
        label,
        ..fresh_tests::shard_record(3)
    }
}

fn named(state: LabelState) -> Option<Label> {
    Some(Label { state, id: ID })
}

const SLOTS: HeadSlots = HeadSlots::Roots(ID, None);

fn handed(first: Labeled) -> Result<Option<Head>, String> {
    Ok(Some(Head {
        slots: SLOTS,
        first,
    }))
}

#[test]
fn a_range_above_the_first_reads_the_first_range_s_label_from_the_shard_record_that_names_it_active()
 {
    let plan = ranged(LAST);
    let naming = |state: VolumeState, shard: Option<ShardRecord>| {
        let record = VolumeRecord {
            shard: shard.map(|shard| shard.shard),
            ..volume(FIRST, state)
        };
        let store = stored(&[record]);
        if let Some(shard) = shard {
            seed_shard(&store, shard);
        }
        store
    };
    let read = |store: &Shared| head(&plan, &mut client(store), LAST, SLOTS);
    let unrecorded = handed(Labeled::Unlabeled);
    assert_eq!(
        read(&stored(&[])),
        unrecorded,
        "no record of the first range"
    );
    assert_eq!(
        read(&naming(VolumeState::Active, None)),
        unrecorded,
        "a record that names no shard"
    );
    let live = |label| naming(VolumeState::Active, Some(first_shard(FIRST, label)));
    assert_eq!(
        read(&live(named(LabelState::Pending))),
        handed(Labeled::Pending(ID))
    );
    assert_eq!(
        read(&live(named(LabelState::Committed))),
        handed(Labeled::Committed(ID))
    );
    assert_eq!(read(&live(None)), unrecorded, "no label");
    let elsewhere = first_shard("vol-0123456789abcde30", named(LabelState::Committed));
    assert_eq!(
        read(&naming(VolumeState::Active, Some(elsewhere))),
        Ok(None),
        "the first range's shard moved to another volume, and the roots it left are recorded ones"
    );
    for retired in [VolumeState::Retired, VolumeState::Deleted] {
        let kept = first_shard(FIRST, named(LabelState::Committed));
        assert_eq!(
            read(&naming(retired, Some(kept))),
            Ok(None),
            "{retired:?}: a retired first range hands on no head"
        );
    }
    let store = live(named(LabelState::Committed));
    for nth in 0..2 {
        let mut reader = client(&store);
        (0..nth).for_each(|_| store.schedule(Arm::Pass));
        store.schedule(Arm::Unavailable);
        let refused = head(&plan, &mut reader, LAST, SLOTS).unwrap_err();
        assert!(
            refused.ends_with("failed: Unavailable"),
            "read {nth}: {refused}"
        );
        assert_eq!(
            head(&plan, &mut reader, LAST, SLOTS),
            handed(Labeled::Committed(ID)),
            "read {nth}"
        );
    }
}

#[test]
fn the_first_range_and_a_whole_drive_read_no_label() {
    let store = stored(&[volume(FIRST, VolumeState::Active)]);
    let before = asked(&store);
    assert_eq!(
        head(&ranged(FIRST), &mut client(&store), FIRST, SLOTS),
        Ok(None)
    );
    let drive = whole(DeviceKind::Nvme, DRIVE);
    assert_eq!(head(&drive, &mut client(&store), DRIVE, SLOTS), Ok(None));
    assert_eq!(head(&drive, &mut client(&store), LAST, SLOTS), Ok(None));
    assert_eq!(asked(&store), before);
}

#[test]
fn the_vetting_step_holds_the_records_check_and_the_read_of_the_drive_s_other_layouts() {
    let plan = whole(DeviceKind::Nvme, DRIVE);
    let own = VolumeRecord {
        layout: plan.layout(),
        ..volume(DRIVE, VolumeState::Active)
    };
    let shard = ShardRecord {
        reach: Reach::Instance,
        ..fresh_tests::shard_record(0)
    };
    let store = stored(&[own.clone(), volume(LAST, VolumeState::Active)]);
    assert_eq!(
        plan.vet(&own, &shard),
        Ok(()),
        "premise: the plan's own records admit a whole drive over a live range"
    );
    let words = "the drive is live under another layout: the volume record of vol-0123456789abcde21 is Active";
    assert_eq!(
        vet(&plan, &mut client(&store), Role::Fresh, &own, &shard),
        Err(words.to_owned())
    );
    let before = asked(&store);
    let misnamed = VolumeRecord {
        layout: plan.layout(),
        ..volume(LAST, VolumeState::Active)
    };
    let refused = vet(&plan, &mut client(&store), Role::Fresh, &misnamed, &shard);
    assert_eq!(
        refused,
        plan.vet(&misnamed, &shard),
        "the records' refusal comes first"
    );
    assert!(refused.is_err());
    assert_eq!(asked(&store), before, "and no read follows it");
}

/// The head that the inputs of the last of a drive's two ranges state for `slots`, over a store that holds
/// the first range's record and its shard's, labelled `first` under `id` or with no label.
pub(crate) fn stated(slots: HeadSlots, id: FormatId, first: Option<LabelState>) -> Option<Head> {
    given(slots, id, first).expect("the store answers")
}

pub(crate) fn given(
    slots: HeadSlots,
    id: FormatId,
    first: Option<LabelState>,
) -> Result<Option<Head>, String> {
    use crate::failover::takeover::tests::{c_host, holder_of};
    use crate::storage::test_platform::TestPlatform;
    let first = first_shard(FIRST, first.map(|state| Label { state, id }));
    let live = VolumeRecord {
        shard: Some(first.shard),
        ..volume(FIRST, VolumeState::Active)
    };
    let store = stored(&[live]);
    seed_shard(&store, first);
    let drive = entry(DeviceKind::Nvme, DRIVE);
    let plan = Plan::of_owner(&shared_by(2), cpus(), Some(&drive), 1).unwrap();
    let storage = plan.storage(TestPlatform::heap(4096)).unwrap();
    let range = entry(DeviceKind::Nvme, LAST);
    let own = (crate::storage::store_tests::shard(), holder_of(c_host()));
    let given = inputs(&plan, &mut client(&store), own, (&storage, &range), slots)?;
    Ok(given.expect("the plan's inputs").head())
}

#[test]
fn an_owner_of_a_later_range_takes_its_inputs_from_the_constructor_that_states_its_drive_s_head() {
    use crate::failover::takeover::tests::{c_host, holder_of};
    use crate::storage::test_platform::TestPlatform;
    let drive = entry(DeviceKind::Nvme, DRIVE);
    let shard = crate::storage::store_tests::shard();
    let first = first_shard(FIRST, named(LabelState::Committed));
    let live = VolumeRecord {
        shard: Some(first.shard),
        ..volume(FIRST, VolumeState::Active)
    };
    let store = stored(&[live]);
    seed_shard(&store, first);
    let committed = Head {
        slots: SLOTS,
        first: Labeled::Committed(ID),
    };
    for (owner, name, head) in [(0u8, FIRST, None), (1, LAST, Some(committed))] {
        let plan = Plan::of_owner(&shared_by(2), cpus(), Some(&drive), owner).unwrap();
        let storage = plan.storage(TestPlatform::heap(4096)).unwrap();
        let range = entry(DeviceKind::Nvme, name);
        let before = asked(&store);
        let holder = || holder_of(c_host());
        let places = (&storage, &range);
        let given = inputs(&plan, &mut client(&store), (shard, holder()), places, SLOTS);
        let given = given
            .expect("the store answers")
            .expect("the plan's inputs");
        assert_eq!(given.head(), head, "owner {owner}");
        assert_eq!(
            asked(&store) > before,
            owner > 0,
            "owner {owner}: only a later range reads the first range's records"
        );
        let plain = plan.inputs(shard, holder(), (&storage, Some(&range)));
        assert_eq!(
            plain.is_some(),
            owner == 0,
            "owner {owner}: the constructor that states no head gives a later range no inputs"
        );
    }
}

fn drive_of(capacity: u64, name: &str) -> NvmeBinding {
    NvmeBinding {
        capacity,
        ..entry(DeviceKind::Nvme, name)
    }
}

/// The name of owner `index`'s range of a drive of two owners and `capacity` bytes, and the base of the slice
/// that the owner's plan hands its driver.
pub(crate) fn owned(index: u8, capacity: u64) -> (String, u64) {
    let drive = drive_of(capacity, DRIVE);
    let plan = Plan::of_owner(&shared_by(2), cpus(), Some(&drive), index).unwrap();
    let name = plan.range().and_then(|range| range.name(DRIVE));
    let slice = plan.spdk().slice.expect("a range's slice");
    (name.expect("the range's name"), slice.base)
}

/// The active volume that a shard record of `name` names once a store kept it.
pub(crate) fn kept_name(name: &str) -> String {
    let record = first_shard(name, named(LabelState::Committed));
    let (store, shard) = (stored(&[]), record.shard);
    seed_shard(&store, record);
    let read = client(&store).read::<ShardRecord>(Key::Shard(shard));
    let record = read.expect("the kept record").into_value();
    record.active.as_str().to_owned()
}

/// The base that the plan of the range named `name` hands its driver on a drive of `capacity` bytes.
pub(crate) fn placed(name: &str, capacity: u64) -> u64 {
    let plan = Plan::of_range(&shared_by(2), cpus(), &drive_of(capacity, name)).unwrap();
    plan.spdk().slice.expect("a range's slice").base
}
