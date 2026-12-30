use super::tests::{configured, cpus, shared_by};
use super::{Plan, Refused, SplitVolumes};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::identity::Split;
use crate::failover::records::{Layout, ShardRecord, VolumeId, VolumeRecord};
use crate::host::config::Config;
use crate::host::recover_reach_tests::mapped;
use crate::storage::{AttachShape, HostShare, Slice};

const DRIVE: &str = "vol-0123456789abcd";
const CAPACITY: u64 = 5_625_000_000_000;
const GIB: u64 = 1 << 30;

fn entry(kind: DeviceKind, name: &str) -> NvmeBinding {
    NvmeBinding {
        volume: name.to_owned(),
        capacity: CAPACITY,
        ..mapped(kind)
    }
}

fn by_owners(words: &str) -> Refused {
    Refused {
        keys: &["owners"],
        refusal: words.to_owned(),
    }
}

fn vetted(plan: &Plan, name: &str) -> Result<(), String> {
    vetted_as(plan, name, plan.range().filter(|_| !plan.local()))
}

fn vetted_as(plan: &Plan, name: &str, recorded: Option<Split>) -> Result<(), String> {
    let volume = VolumeRecord {
        volume: VolumeId::new(name).unwrap(),
        layout: plan.layout(),
        ..fresh_tests::volume_record()
    };
    let shard = ShardRecord {
        reach: plan.reach,
        follow: recorded.map(|range| crate::failover::records::Follow {
            leader: crate::storage::store_tests::shard(),
            range,
            under: 0,
        }),
        ..fresh_tests::shard_record(0)
    };
    plan.vet(&volume, &shard)
}

#[test]
fn one_owner_plans_through_the_owner_s_entry_the_whole_plan_of_a_start() {
    let config = configured();
    assert_eq!(config.owners, 1);
    let devices = [
        None,
        Some(entry(DeviceKind::Ebs, "vol-0a")),
        Some(entry(DeviceKind::Hdd, "vol-0a")),
        Some(entry(DeviceKind::Nvme, DRIVE)),
    ];
    for device in &devices {
        let start = Plan::starting(&config, cpus(), device.as_ref()).expect("a start plans");
        let owner = Plan::of_owner(&config, cpus(), device.as_ref(), 0).expect("owner 0 plans");
        assert_eq!(
            format!("{owner:?}"),
            format!("{start:?}"),
            "a plan of one owner that takes a range, a directory `owner.0` or a divided share differs here"
        );
        assert_eq!((owner.range(), owner.spdk().slice), (None, None));
        assert_eq!(
            owner.permitted(&[5, 3, 4]),
            [5, 3, 4],
            "one owner keeps the whole set"
        );
        assert_eq!(owner.owner.endpoint, 7);
        let second = Plan::of_owner(&config, cpus(), device.as_ref(), 1).map(drop);
        let none = "owner 1 is none of the 1 owners, or its endpoint number passes 32 bits";
        assert_eq!(second, Err(by_owners(none)));
    }
}

#[test]
fn owner_k_of_n_plans_range_k_of_n_under_the_range_s_name_at_the_endpoint_plus_k() {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    for (owners, whole) in [(2u8, 2_619u64), (3, 1_746), (4, 1_309), (8, 654)] {
        let config = shared_by(owners);
        for index in 0..owners {
            let plan = Plan::of_owner(&config, cpus(), Some(&drive), index).expect("a range plans");
            let slice = Slice {
                base: u64::from(index) * whole * GIB,
                length: whole * GIB,
            };
            assert_eq!(plan.range(), Split::new(owners, index));
            assert_eq!(plan.spdk().slice, Some(slice), "{index} of {owners}");
            assert_eq!(plan.owner.endpoint, 7 + u32::from(index));
            let process: Vec<u32> = (10..34).collect();
            let own = plan.permitted(&process);
            let (first, step) = (10 + u32::from(index), u32::from(owners));
            assert_eq!(own.len(), 24 / usize::from(owners), "{index} of {owners}");
            assert!(
                own.iter()
                    .zip(0..)
                    .all(|(cpu, at)| *cpu == first + at * step),
                "{own:?}"
            );
            let name = format!("{DRIVE}{owners}{index}");
            assert_eq!(vetted(&plan, &name), Ok(()), "{name}");
            assert!(
                vetted(&plan, DRIVE).is_err(),
                "{name} under the drive's name"
            );
        }
        let past = Plan::of_owner(&config, cpus(), Some(&drive), owners).map(drop);
        let none = format!(
            "owner {owners} is none of the {owners} owners, or its endpoint number passes 32 bits"
        );
        assert_eq!(past, Err(by_owners(&none)));
    }
}

#[test]
fn a_count_above_the_kind_s_most_is_refused_by_the_key_the_kind_and_both_numbers() {
    let most = [
        (DeviceKind::Ebs, 2u8),
        (DeviceKind::Hdd, 1),
        (DeviceKind::Nvme, 8),
    ];
    for (kind, most) in most {
        assert_eq!(AttachShape::owners_most(kind), most, "{kind}");
        let device = entry(kind, DRIVE);
        let above = shared_by(most + 1);
        let pairs = match kind {
            DeviceKind::Ebs => {
                ": its controller grants 2 I/O queue pairs, and each owner takes one"
            }
            DeviceKind::Nvme | DeviceKind::Hdd => "",
        };
        let words = format!(
            "{} owners pass the {most} that share one device of kind `{kind}`{pairs}",
            most + 1
        );
        let refused = Err(by_owners(&words));
        let plans = [
            Plan::of(&above, cpus(), Some(&device)).map(drop),
            Plan::starting(&above, cpus(), Some(&device)).map(drop),
            Plan::of_owner(&above, cpus(), Some(&device), 0).map(drop),
        ];
        assert_eq!(plans, [refused.clone(), refused.clone(), refused], "{kind}");
        let _split = SplitVolumes::admitted();
        for index in 0..most {
            let admitted = Plan::of_owner(&shared_by(most), cpus(), Some(&device), index);
            assert_eq!(
                admitted.map(drop),
                Ok(()),
                "{kind}: owner {index} of {most}"
            );
        }
    }
    let range = entry(DeviceKind::Nvme, "vol-0123456789abcd21");
    let ranged = Plan::of_range(&shared_by(9), cpus(), &range).map(drop);
    let words = "9 owners pass the 8 that share one device of kind `nvme`";
    assert_eq!(ranged, Err(by_owners(words)));
    for count in 2..=AttachShape::owners_most(DeviceKind::Nvme) {
        assert!(Split::new(count, count - 1).is_some(), "{count} ranges");
    }
}

#[test]
fn a_plan_of_a_whole_device_refuses_several_owners_and_a_range_refuses_another_count() {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    let whole = "2 owners share the device, each over a range of its own, and this plan is one owner's \
                 over the whole device";
    let several = shared_by(2);
    assert_eq!(
        Plan::of(&several, cpus(), Some(&drive)).map(drop),
        Err(by_owners(whole))
    );
    assert_eq!(
        Plan::starting(&several, cpus(), Some(&drive)).map(drop),
        Err(by_owners(whole))
    );
    let one = Plan::starting(&configured(), cpus(), Some(&drive)).expect("one owner plans");
    let recorded = one.layout();
    assert_eq!(
        Plan::recorded(&configured(), cpus(), Some(&drive), &recorded).map(drop),
        Ok(()),
        "premise: one owner plans by its volume's record"
    );
    assert_eq!(
        Plan::recorded(&several, cpus(), Some(&drive), &recorded).map(drop),
        Err(by_owners(whole)),
        "a start that plans by its volume's record"
    );
    let range = entry(DeviceKind::Nvme, "vol-0123456789abcd21");
    for owners in [1, 3, 4] {
        let other = Plan::of_range(&shared_by(owners), cpus(), &range).map(drop);
        let words = format!(
            "range 1 of 2 stands under an `owners` of {owners}, and a range's count is that key's"
        );
        assert_eq!(other, Err(by_owners(&words)), "{owners}");
    }
    assert_eq!(Plan::of_range(&several, cpus(), &range).map(drop), Ok(()));
    let unsplit = "the mapped entry names no drive that splits into 2 ranges: a drive of several owners is \
                   named `vol-` and 14 digits, and its count is 2 to 8";
    for name in ["vol-0a", "vol-0123456789abcd21", "vol-0123456789abc"] {
        let named = entry(DeviceKind::Nvme, name);
        let refused = Plan::of_owner(&several, cpus(), Some(&named), 0).map(drop);
        assert_eq!(refused, Err(by_owners(unsplit)), "{name}");
    }
    let rated = Config {
        volume_iops: Some(16_000),
        volume_bytes_per_sec: Some(131_072_000),
        ..shared_by(2)
    };
    let refused = Plan::of_owner(&rated, cpus(), Some(&drive), 1).unwrap_err();
    assert_eq!(refused.keys, ["volume_iops", "volume_bytes_per_sec"]);
}

#[test]
fn the_recovery_share_of_n_owners_is_n_times_the_kind_s_and_each_owner_s_part_is_the_kind_s() {
    let share = |plan: &Plan| plan.storage.volume().recovery.io;
    let of = |bytes: u64, owners: u32| HostShare {
        bytes,
        interval: 1_000_000,
        owners,
    };
    let drive = entry(DeviceKind::Nvme, DRIVE);
    let one = Plan::of_owner(&configured(), cpus(), Some(&drive), 0).expect("one owner plans");
    assert_eq!(share(&one), of(200_000_000, 1));
    let volume = entry(DeviceKind::Ebs, "vol-0a");
    let shared = Plan::of_owner(&configured(), cpus(), Some(&volume), 0).expect("a volume plans");
    assert_eq!(share(&shared), of(64 << 20, 1));
    for owners in 2..=8u8 {
        for index in 0..owners {
            let plan = Plan::of_owner(&shared_by(owners), cpus(), Some(&drive), index);
            let host = share(&plan.expect("a range plans"));
            assert_eq!(
                host,
                of(u64::from(owners) * 200_000_000, u32::from(owners)),
                "owner {index} of {owners}: one share divided holds 200,000,000 bytes for all its owners"
            );
            assert_eq!(host.part(0), Some(200_000_000), "owner {index} of {owners}");
        }
    }
}

#[test]
fn the_get_bytes_of_n_owners_are_the_drive_s_7_300_000_over_n() {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    let one = Plan::of_owner(&configured(), cpus(), Some(&drive), 0).expect("one owner plans");
    assert_eq!(one.shaped().get_bytes, Some(7_300_000));
    for (owners, part) in [
        (2_u8, 3_650_000_u64),
        (3, 2_433_333),
        (4, 1_825_000),
        (8, 912_500),
    ] {
        for index in 0..owners {
            let plan = Plan::of_owner(&shared_by(owners), cpus(), Some(&drive), index);
            let plan = plan.expect("a range plans");
            assert_eq!(
                (plan.grant().owners, plan.shaped().get_bytes),
                (u16::from(owners), Some(part)),
                "owner {index} of {owners}: the owners of one drive hold its 7,300,000 bytes of GET records together"
            );
        }
    }
}

const IOPS: u64 = 256_000;
const BYTES: u64 = 4_194_304_000;
const VOLUME: &str = "vol-0123456789abcdef0";

fn rated(owners: u8) -> Config {
    Config {
        volume_iops: Some(IOPS),
        volume_bytes_per_sec: Some(BYTES),
        volume_bytes: 1 << 36,
        keys_max: 1 << 20,
        engine_bytes: 1 << 33,
        ..shared_by(owners)
    }
}

fn halves() -> [Plan; 2] {
    halves_of(VOLUME)
}

fn halves_of(name: &str) -> [Plan; 2] {
    let volume = entry(DeviceKind::Ebs, name);
    let _split = SplitVolumes::admitted();
    [0, 1].map(|index| {
        let plan = Plan::of_owner(&rated(2), cpus(), Some(&volume), index);
        plan.expect("a half of the volume plans")
    })
}

#[test]
fn two_owners_of_an_ebs_volume_plan_its_two_halves_and_together_take_no_more_than_one_owner() {
    let volume = entry(DeviceKind::Ebs, VOLUME);
    let one = Plan::of_owner(&rated(1), cpus(), Some(&volume), 0).expect("one owner plans");
    let layout = Layout {
        units: 365_152,
        slots: 4,
        slot_units: 25_749,
        entries: 1_055_656,
    };
    let memory = (one.backing(), one.budgets());
    assert_eq!((one.layout(), one.depth()), (layout, 179));
    assert_eq!(
        memory,
        (Ok(144_703_488), 11_680_979_798),
        "the memory of a volume with one owner"
    );
    let two = halves();
    let length = 2_619 * GIB;
    let slices = two.each_ref().map(|plan| plan.spdk().slice);
    let half = |base| Some(Slice { base, length });
    assert_eq!(slices, [half(0), half(length)]);
    assert_eq!(two.each_ref().map(|plan| plan.spdk().queue_pairs), [1, 1]);
    type Take = fn(&Plan) -> u64;
    let takes: [(&str, Take, u64); 8] = [
        ("operations", |plan| plan.grant().operations.unwrap(), IOPS),
        ("bytes", |plan| plan.grant().bytes.unwrap(), BYTES),
        ("a paced pass", |plan| plan.pass.0, 67_108_864),
        ("a pressed pass", |plan| plan.pass.1, 524_288_000),
        ("read buffers", |plan| plan.grant().read_bytes, 64 << 20),
        ("write buffers", |plan| plan.grant().write_bytes, 24 << 20),
        ("large PUTs", |plan| u64::from(plan.shaped().puts), 48),
        (
            "write commands",
            |plan| u64::from(plan.shaped().write_commands),
            48,
        ),
    ];
    for (what, take, whole) in takes {
        assert_eq!(take(&one), whole, "{what} of one owner");
        assert_eq!(
            two.each_ref().map(take),
            [whole / 2; 2],
            "{what} of each half"
        );
    }
    let host = |bytes, owners| HostShare {
        bytes,
        interval: 1_000_000,
        owners,
    };
    assert_eq!(one.recovery_share(), host(64 << 20, 1));
    for plan in &two {
        assert_eq!(plan.recovery_share(), host(64 << 20, 2));
        assert_eq!(plan.recovery_share().part(0), Some(32 << 20));
    }
}

#[test]
fn a_half_of_256_000_operations_and_4_000_mib_keeps_four_commands_a_large_body() {
    for (index, plan) in halves().iter().enumerate() {
        let shaped = plan.shaped();
        let table = (
            shaped.shape.read_commands,
            shaped.shape.metadata_commands,
            shaped.write_commands,
            shaped.shape.table_depth,
        );
        assert_eq!(table, (64, 1, 24, 91), "half {index}");
        assert_eq!(shaped.shape.buffer_bytes / shaped.read_buffer_bytes, 4);
        assert_eq!((shaped.read_buffers, shaped.write_buffers), (512, 48));
        let part = format!(
            "range {index} of 2 of the volume, 2812129837056 bytes from byte {}: 128000 operations and \
             2097152000 bytes a second, a table of 91 commands, 24 large PUTs, 512 read buffers of 65536 \
             bytes, 48 write buffers of 262144 bytes, and a checkpoint pass of 33554432 to 262144000 bytes \
             a second",
            index as u64 * 2_812_129_837_056
        );
        assert_eq!(plan.part(), Some(part));
    }
}

#[test]
fn a_volume_whose_id_reads_as_a_range_is_whole_for_one_owner() {
    const RANGED: &str = "vol-0123456789abcd21";
    let volume = entry(DeviceKind::Ebs, RANGED);
    let named = Split::of(RANGED).map(|(_, split)| split);
    assert_eq!(
        named,
        Split::new(2, 1),
        "premise: the ID reads as range 1 of 2"
    );
    let one = Plan::of_owner(&rated(1), cpus(), Some(&volume), 0).expect("one owner plans");
    assert_eq!(
        (one.range(), one.spdk().slice, one.part()),
        (None, None, None)
    );
    assert_eq!(vetted(&one, RANGED), Ok(()));
    for (index, plan) in halves_of(RANGED).iter().enumerate() {
        assert_eq!(
            plan.range(),
            Split::new(2, index as u8),
            "by the configuration's index"
        );
        assert_eq!(
            vetted(plan, RANGED),
            Ok(()),
            "half {index} keeps the volume's name"
        );
        assert_eq!(plan.named(RANGED), None);
    }
}

#[test]
fn a_start_refuses_several_owners_of_an_ebs_volume_by_the_key_and_the_reason() {
    let volume = entry(DeviceKind::Ebs, VOLUME);
    let held_back = "2 owners on one volume of kind `ebs` are refused: no takeover and no restart reads a \
                     volume that several owners split, so a start plans the volume for one owner";
    let past = |owners: u8| {
        format!(
            "{owners} owners pass the 2 that share one device of kind `ebs`: its controller grants 2 I/O \
             queue pairs, and each owner takes one"
        )
    };
    let refusals = |owners: u8| {
        let config = rated(owners);
        [
            Plan::of_owner(&config, cpus(), Some(&volume), 0).map(drop),
            Plan::starting(&config, cpus(), Some(&volume)).map(drop),
            Plan::of_owner(&config, cpus(), None, 0).map(drop),
        ]
    };
    assert_eq!(refusals(2), [(); 3].map(|()| Err(by_owners(held_back))));
    for owners in [3, 4, 8] {
        assert_eq!(
            refusals(owners),
            [(); 3].map(|()| Err(by_owners(&past(owners))))
        );
        let _split = SplitVolumes::admitted();
        assert_eq!(
            refusals(owners),
            [(); 3].map(|()| Err(by_owners(&past(owners))))
        );
    }
    drop(halves());
    assert_eq!(
        refusals(2)[0],
        Err(by_owners(held_back)),
        "the lab's leave ends with its guard"
    );
}

#[test]
fn a_plan_starts_over_a_record_of_its_own_range_alone_and_a_whole_plan_over_a_record_of_none() {
    let volume = entry(DeviceKind::Ebs, VOLUME);
    let one = Plan::of_owner(&rated(1), cpus(), Some(&volume), 0).expect("one owner plans");
    let [first, second] = halves();
    let ranges = [None, Split::new(2, 0), Split::new(2, 1)];
    for (at, plan) in [one, first, second].iter().enumerate() {
        for (held, range) in ranges.into_iter().enumerate() {
            let vetted = vetted_as(plan, VOLUME, range);
            assert_eq!(
                vetted.is_ok(),
                at == held,
                "plan {at}, record {held}: {vetted:?}"
            );
        }
    }
}
