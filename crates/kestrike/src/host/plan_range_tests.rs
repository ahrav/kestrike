use super::Plan;
use super::tests::{configured, cpus, shared_by};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::identity::Split;
use crate::failover::records::{ShardRecord, VolumeId, VolumeRecord};
use crate::host::config::Config;
use crate::host::recover_reach_tests::mapped;
use crate::storage::Slice;

const CAPACITY: u64 = 5_625_000_000_000;

fn entry(kind: DeviceKind, name: &str, capacity: u64) -> NvmeBinding {
    NvmeBinding {
        volume: name.to_owned(),
        capacity,
        ..mapped(kind)
    }
}

fn ranged(name: &str, count: u8, index: u8) -> Plan {
    let entry = entry(DeviceKind::Nvme, name, CAPACITY);
    let plan = Plan::of_range(&shared_by(count), cpus(), &entry).expect("the range plans");
    assert_eq!(plan.range(), Split::new(count, index), "{name}");
    plan
}

fn whole(kind: DeviceKind, name: &str) -> Plan {
    let entry = entry(kind, name, CAPACITY);
    Plan::of(&configured(), cpus(), Some(&entry)).expect("the drive plans")
}

fn records(plan: &Plan, name: &str) -> (VolumeRecord, ShardRecord) {
    let volume = VolumeRecord {
        volume: VolumeId::new(name).unwrap(),
        layout: plan.layout(),
        ..fresh_tests::volume_record()
    };
    let shard = ShardRecord {
        reach: plan.reach,
        ..fresh_tests::shard_record(0)
    };
    (volume, shard)
}

fn vetted(plan: &Plan, name: &str) -> Result<(), String> {
    let (volume, shard) = records(plan, name);
    plan.vet(&volume, &shard)
}

#[test]
fn a_plan_of_a_range_hands_the_driver_the_range_s_slice_and_holds_a_third_of_the_drive_s_get_bytes()
{
    let plan = ranged("vol-0123456789abcde32", 3, 2);
    let slice = Slice {
        base: 3_749_506_449_408,
        length: 1_874_753_224_704,
    };
    assert_eq!(plan.spdk().slice, Some(slice));
    assert_eq!(plan.range(), Split::new(3, 2));
    let first = ranged("vol-0123456789abcde20", 2, 0);
    let half = Slice {
        base: 0,
        length: 2_812_129_837_056,
    };
    assert_eq!(first.spdk().slice, Some(half));
    assert_eq!(
        first.spdk().timeout_io_us,
        None,
        "a shipped owner's polls read no clock and no command for a report that nothing reads"
    );
    let drive = whole(DeviceKind::Nvme, "vol-0123456789abcde32");
    let rest = |plan: &Plan| {
        let spdk = plan.spdk();
        let driver = (
            spdk.queue_depth,
            spdk.queue_pairs,
            spdk.timeout_io_us,
            spdk.timeout_admin_us,
        );
        (
            plan.layout(),
            plan.depth(),
            crate::storage::Shaped {
                get_bytes: None,
                open_writes: 0,
                ..plan.shaped()
            },
            plan.budgets(),
            driver,
        )
    };
    assert_eq!(rest(&plan), rest(&drive));
    let bytes = |plan: &Plan| plan.shaped().get_bytes;
    assert_eq!(
        (bytes(&plan), bytes(&drive)),
        (Some(2_433_333), Some(7_300_000))
    );
}

#[test]
fn an_owner_of_a_split_drive_asks_two_pairs_and_the_whole_table_and_keeps_its_part_of_four_joined_commands_out()
 {
    let alone = whole(DeviceKind::Nvme, "vol-0123456789abcde");
    let ranges = [
        ranged("vol-0123456789abcde20", 2, 0),
        ranged("vol-0123456789abcde21", 2, 1),
        ranged("vol-0123456789abcde32", 3, 2),
        ranged("vol-0123456789abcde43", 4, 3),
    ];
    let asked = |plan: &Plan| {
        let (spdk, shaped) = (plan.spdk(), plan.shaped());
        (spdk.queue_pairs, spdk.queue_depth, shaped.gets)
    };
    let pages = |plan: &Plan| plan.storage.volume().pages_out;
    assert_eq!((asked(&alone), pages(&alone)), ((2, 192, 168), 3));
    let writes = |plan: &Plan| (plan.shaped().puts, plan.shaped().open_writes);
    assert_eq!(
        (writes(&alone), ranges.each_ref().map(writes)),
        (
            (23, 24),
            [(23, crate::storage::AttachShape::SHARED_WRITES); 4]
        ),
        "an owner that shares its drive holds as many uploads and lets fewer writes out"
    );
    assert_eq!(
        ranges.each_ref().map(asked),
        [(2, 192, 168); 4],
        "each owner reaches both halves of the drive at every count of owners"
    );
    assert_eq!(
        ranges.each_ref().map(pages),
        [2, 2, 1, 1],
        "two owners keep four joined commands out, and three or four owners one each"
    );
}

#[test]
fn a_plan_of_a_whole_device_hands_the_driver_no_slice_on_every_kind_and_length_of_name() {
    let names = ["vol-0a", "vol-0123456789abcde", "vol-0123456789abcde99"];
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme] {
        for name in names {
            let plan = whole(kind, name);
            assert_eq!(
                (plan.spdk().slice, plan.range()),
                (None, None),
                "{kind:?} {name}"
            );
            assert_eq!(vetted(&plan, name), Ok(()), "{kind:?} {name}");
        }
    }
    let shared = Plan::of(&configured(), cpus(), None).expect("a shared volume plans");
    assert_eq!((shared.spdk().slice, shared.range()), (None, None));
}

#[test]
fn a_plan_refuses_a_range_that_its_entry_does_not_name_and_a_volume_longer_than_the_range() {
    let refused = |kind, name: &str, capacity, config: &Config| {
        let entry = entry(kind, name, capacity);
        Plan::of_range(config, cpus(), &entry)
            .map(drop)
            .map_err(|refused| refused.keys)
    };
    let config = shared_by(2);
    let none: &[&str] = &[];
    let unnamed = [
        (DeviceKind::Nvme, "vol-0123456789abcde"),
        (DeviceKind::Nvme, "vol-0123456789abcd21"),
        (DeviceKind::Nvme, "vol-0123456789abcde22"),
        (DeviceKind::Nvme, "vol-0a"),
        (DeviceKind::Ebs, "vol-0123456789abcde21"),
        (DeviceKind::Hdd, "vol-0123456789abcde21"),
    ];
    for (kind, name) in unnamed {
        assert_eq!(
            refused(kind, name, CAPACITY, &config),
            Err(none),
            "{kind:?} {name}"
        );
    }
    let name = "vol-0123456789abcde21";
    let volume: &[&str] = &["volume_bytes"];
    assert_eq!(refused(DeviceKind::Nvme, name, CAPACITY, &config), Ok(()));
    assert_eq!(refused(DeviceKind::Nvme, name, 2 << 30, &config), Ok(()));
    assert_eq!(
        refused(DeviceKind::Nvme, name, (2 << 30) - 1, &config),
        Err(volume)
    );
    let longer = Config {
        volume_bytes: (1 << 30) + 4096,
        ..shared_by(2)
    };
    assert_eq!(
        refused(DeviceKind::Nvme, name, 2 << 30, &longer),
        Err(volume)
    );
    assert_eq!(refused(DeviceKind::Nvme, name, 4 << 30, &longer), Ok(()));
}

#[test]
fn the_vetting_step_refuses_a_volume_not_named_as_the_plan_s_range_and_a_whole_drive_under_a_range_s_name()
 {
    let plan = ranged("vol-0123456789abcde21", 2, 1);
    assert_eq!(vetted(&plan, "vol-0123456789abcde21"), Ok(()));
    let other = "the volume vol-0123456789abcde20 is not named as the plan's range 1 of 2";
    assert_eq!(
        vetted(&plan, "vol-0123456789abcde20"),
        Err(other.to_owned())
    );
    for name in [
        "vol-0123456789abcde31",
        "vol-0123456789abcde",
        "vol-0123456789abcde22",
        "vol-0123456789abcde2",
        "vol-0a",
    ] {
        let refused = vetted(&plan, name).unwrap_err();
        assert!(
            refused.ends_with("is not named as the plan's range 1 of 2"),
            "{name}: {refused}"
        );
    }
    let drive = whole(DeviceKind::Nvme, "vol-0123456789abcde21");
    let split = "the volume vol-0123456789abcde21 is named as range 1 of 2 of a drive, and the plan is of a \
                 whole drive";
    assert_eq!(
        vetted(&drive, "vol-0123456789abcde21"),
        Err(split.to_owned())
    );
    for name in ["vol-0123456789abcde43", "vol-0123456789abcde30"] {
        assert!(vetted(&drive, name).is_err(), "{name}");
    }
    for name in [
        "vol-0123456789abcde",
        "vol-0123456789abcde22",
        "vol-0123456789abcde44",
        "vol-0a",
    ] {
        assert_eq!(vetted(&drive, name), Ok(()), "{name}");
    }
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let kept = whole(kind, "vol-0123456789abcde21");
        assert_eq!(vetted(&kept, "vol-0123456789abcde21"), Ok(()), "{kind:?}");
    }
}
