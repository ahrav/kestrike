use std::path::{Path, PathBuf};

use super::{head, inputs, one_layout, other_layouts, vet};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::identity::Split;
use crate::failover::record::{Binding, LocalRecord};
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

const DRIVE: &str = "vol-0123456789abcd";
const FIRST: &str = "vol-0123456789abcd20";
const LAST: &str = "vol-0123456789abcd21";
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

/// The two digits of each range of each count, in the order in which a start reads the layouts.
const DIGITS: &str = "20 21 30 31 32 40 41 42 43 50 51 52 53 54 60 61 62 63 64 65 70 71 72 73 74 75 76 \
                      80 81 82 83 84 85 86 87";

#[test]
fn a_range_names_its_drive_and_the_ranges_of_the_six_other_counts_and_a_whole_drive_its_35_ranges()
{
    let ranges = |but: &str| -> Vec<String> {
        let digits = DIGITS.split(' ').filter(|digits| !digits.starts_with(but));
        digits.map(|digits| format!("{DRIVE}{digits}")).collect()
    };
    for (count, index, others) in [
        ("2", "0", 34),
        ("2", "1", 34),
        ("3", "1", 33),
        ("8", "7", 28),
    ] {
        let own = format!("{DRIVE}{count}{index}");
        let mut names = vec![DRIVE.to_owned()];
        names.extend(ranges(count));
        assert_eq!(names.len(), others, "{own}");
        assert_eq!(other_layouts(&ranged(&own), &own), names, "{own}");
    }
    let whole_drive = other_layouts(&whole(DeviceKind::Nvme, DRIVE), DRIVE);
    assert_eq!((whole_drive.len(), &whole_drive), (35, &ranges("9")));
    let none: [&str; 0] = [];
    for name in ["vol-0a", "vol-0123456789abcd99", "vol-0123456789abcdef"] {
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
fn a_start_of_a_range_reads_each_other_layout_once_and_refuses_a_live_one_by_name() {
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
        one_layout(&plan, &mut client(&store), first_start(), &own),
        Ok(())
    );
    assert_eq!(asked(&store) - before, 34, "one read a name");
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
            let refused = one_layout(&plan, &mut client(&store), first_start(), &own);
            let words = format!(
                "the drive is live under another layout: the volume record of {name} is {state:?}"
            );
            assert_eq!(refused, Err(words), "{name} {state:?}");
        }
    }
}

#[test]
fn a_whole_drive_s_start_over_a_live_range_is_refused_with_the_other_range_never_formatted() {
    let plan = whole(DeviceKind::Nvme, DRIVE);
    let own = volume(DRIVE, VolumeState::Active);
    let store = stored(&[own.clone(), volume(LAST, VolumeState::Active)]);
    let refused = one_layout(&plan, &mut client(&store), first_start(), &own);
    let words = "the drive is live under another layout: the volume record of vol-0123456789abcd21 is Active";
    assert_eq!(refused, Err(words.to_owned()));
    let free = stored(&[own.clone(), volume(LAST, VolumeState::Retired)]);
    let before = asked(&free);
    assert_eq!(
        one_layout(&plan, &mut client(&free), first_start(), &own),
        Ok(())
    );
    assert_eq!(asked(&free) - before, 35);
}

#[test]
fn a_failed_read_refuses_the_start_and_the_next_start_reads_again() {
    let plan = ranged(LAST);
    let own = volume(LAST, VolumeState::Active);
    let store = stored(std::slice::from_ref(&own));
    let mut reader = client(&store);
    store.schedule(Arm::Unavailable);
    let refused = one_layout(&plan, &mut reader, first_start(), &own).unwrap_err();
    assert_eq!(
        refused,
        "the read of the volume record of vol-0123456789abcd failed: Unavailable"
    );
    let before = asked(&store);
    assert_eq!(one_layout(&plan, &mut reader, first_start(), &own), Ok(()));
    assert_eq!(asked(&store) - before, 34);
}

/// A first start asks the store whatever its directory shows.
fn first_start() -> (Role, &'static Path) {
    (Role::Fresh, Path::new("/nonexistent"))
}

/// A drive's root directory in which `records` stand: each the directory below the root, or none for the root
/// itself, and the volume that its local record names, or none for a record that does not decode.
pub(crate) fn drive_root(case: &str, records: &[(&str, Option<&str>)]) -> PathBuf {
    let root = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), case, 0o700);
    for (below, volume) in records {
        let directory = root.join(below);
        std::fs::create_dir_all(&directory).unwrap();
        let bytes = volume.map_or(vec![0; 512], |volume| {
            let binding = Binding {
                instance: "i-0123456789abcdef0".to_owned(),
                volume: volume.to_owned(),
                attachment: "attachment".to_owned(),
            };
            let key = crate::failover::identity::Key::decode((1 << 32) | 1).unwrap();
            let record = LocalRecord::fresh(binding, key, || Some([7; 16])).unwrap();
            record.encode().unwrap().to_vec()
        });
        std::fs::write(directory.join("authority"), bytes).unwrap();
    }
    root
}

#[test]
fn a_restart_reads_the_other_layouts_only_where_its_drive_s_root_shows_another_or_does_not_read() {
    const THIRD: &str = "vol-0123456789abcd32";
    let both = [("owner.0", Some(FIRST)), ("owner.1", Some(LAST))];
    let beside = |more| [&both[..], &[more]].concat();
    let (own, whole_own) = (LAST, DRIVE);
    let rows = [
        ("both ranges of two", own, both.to_vec(), 0),
        ("its own alone", own, vec![("owner.1", Some(LAST))], 0),
        ("the whole drive too", own, beside(("", Some(DRIVE))), 34),
        (
            "a range of three",
            own,
            beside(("owner.2", Some(THIRD))),
            34,
        ),
        ("a damaged record", own, beside(("owner.7", None)), 34),
        (
            "no record of its own",
            own,
            vec![("owner.0", Some(FIRST))],
            34,
        ),
        (
            "the whole drive alone",
            whole_own,
            vec![("", Some(DRIVE))],
            0,
        ),
        (
            "a range below it",
            whole_own,
            vec![("", Some(DRIVE)), ("owner.0", Some(FIRST))],
            35,
        ),
        ("nothing", whole_own, vec![], 35),
    ];
    for (row, (shown, name, records, reads)) in rows.into_iter().enumerate() {
        let root = drive_root(&format!("layouts-{row}"), &records);
        let (plan, state) = match name == DRIVE {
            true => (whole(DeviceKind::Nvme, DRIVE), root.clone()),
            false => (ranged(name), root.join("owner.1")),
        };
        let volume = volume(name, VolumeState::Active);
        for (role, reads) in [
            (Role::Restart, reads),
            (Role::Fresh, if name == DRIVE { 35 } else { 34 }),
        ] {
            let store = stored(std::slice::from_ref(&volume));
            let before = asked(&store);
            let start = (role, state.as_path());
            assert_eq!(
                one_layout(&plan, &mut client(&store), start, &volume),
                Ok(())
            );
            assert_eq!(
                asked(&store) - before,
                reads,
                "{role:?} over a root that shows {shown}"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    let root = drive_root("layouts-live", &beside(("", Some(DRIVE))));
    let live = stored(&[
        volume(LAST, VolumeState::Active),
        volume(DRIVE, VolumeState::Active),
    ]);
    let state = root.join("owner.1");
    let start = (Role::Restart, state.as_path());
    let refused = one_layout(
        &ranged(LAST),
        &mut client(&live),
        start,
        &volume(LAST, VolumeState::Active),
    );
    let words =
        format!("the drive is live under another layout: the volume record of {DRIVE} is Active");
    assert_eq!(refused, Err(words));
    std::fs::remove_dir_all(root).unwrap();
}

/// OWN-DIRECTORY: a restart's look at its drive's root takes each owner's directory through the checked opener.
/// The root shows both ranges of two and, at the spare name `owner.2`, an empty directory. Where that directory
/// reads another mount than the root's, as a mount over a record of a layout of three shows it, the root does not
/// read as showing the start's layout alone: the restart asks the store, which refuses the drive that is live
/// under the other layout. The same directory of the root's own mount asks the store nothing. Rejects a look that
/// opens each owner's directory by its path, finds no record at the spare name and asks the store nothing.
#[test]
fn a_restart_asks_the_store_where_an_owner_s_directory_of_its_root_stands_on_another_mount() {
    const THIRD: &str = "vol-0123456789abcd32";
    let both = [("owner.0", Some(FIRST)), ("owner.1", Some(LAST))];
    let root = drive_root("layouts-mounted", &both);
    std::fs::create_dir(root.join("owner.2")).unwrap();
    let own = volume(LAST, VolumeState::Active);
    let live = stored(&[own.clone(), volume(THIRD, VolumeState::Active)]);
    let state = root.join("owner.1");
    let vetted = |mounted: bool| {
        crate::bind::STAND_IN_READ.set(Some(Box::new(move |read, opened| {
            if mounted && read == "statx" && opened.to_string() == "owner.2" {
                crate::bind::MOUNTED.set(Some((7, 3)));
            }
            None
        })));
        let before = asked(&live);
        let start = (Role::Restart, state.as_path());
        let vetted = one_layout(&ranged(LAST), &mut client(&live), start, &own);
        crate::bind::STAND_IN_READ.set(None);
        let unspent = crate::bind::MOUNTED.take().is_some();
        (vetted, asked(&live) - before, unspent)
    };
    let (plain, covered) = (vetted(false), vetted(true));
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(
        plain,
        (Ok(()), 0, false),
        "an empty directory of the root's mount"
    );
    let words =
        format!("the drive is live under another layout: the volume record of {THIRD} is Active");
    assert_eq!((covered.0, covered.2), (Err(words), false));
    assert!(covered.1 > 0, "the store is asked: {} reads", covered.1);
}

#[test]
fn a_start_of_another_kind_or_under_a_name_that_no_range_takes_makes_no_read() {
    let own = volume(LAST, VolumeState::Active);
    let store = stored(&[own.clone(), volume(DRIVE, VolumeState::Active)]);
    let before = asked(&store);
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let kept = volume(DRIVE, VolumeState::Active);
        let plan = whole(kind, DRIVE);
        assert_eq!(
            one_layout(&plan, &mut client(&store), first_start(), &kept),
            Ok(()),
            "{kind:?}"
        );
    }
    for name in ["vol-0a", "vol-0123456789abcd99", "vol-0123456789abcdef"] {
        let kept = volume(name, VolumeState::Active);
        let plan = whole(DeviceKind::Nvme, name);
        assert_eq!(
            one_layout(&plan, &mut client(&store), first_start(), &kept),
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
    let elsewhere = first_shard("vol-0123456789abcd30", named(LabelState::Committed));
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
    let words = "the drive is live under another layout: the volume record of vol-0123456789abcd21 is Active";
    assert_eq!(
        vet(&plan, &mut client(&store), first_start(), &own, &shard),
        Err(words.to_owned())
    );
    let before = asked(&store);
    let misnamed = VolumeRecord {
        layout: plan.layout(),
        ..volume(LAST, VolumeState::Active)
    };
    let refused = vet(&plan, &mut client(&store), first_start(), &misnamed, &shard);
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
