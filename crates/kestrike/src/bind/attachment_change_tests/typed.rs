use super::super::binder::{EarlierRecord, VfioPosture};
use super::super::kind::DeviceKind;
use super::*;

const EBS: &str = "0x8061\n";
const METAL: &str = "0x0065\n";
const DISK: &str = "0xcd01\n";
const DISK_MODEL: &str = "Amazon EC2 NVMe Instance Storage        \n";
const ERASED: &str = "AWS1F2E3D4C5B6A7980";
const FRESH: [&str; 2] = ["AWS1NEW0000000000A1", "AWS2NEW0000000000B2"];
const PARAMETER: &str = "sys/module/vfio/parameters/enable_unsafe_noiommu_mode";
const UNIT: &str = "sys/class/iommu/smmu3.0x0000000100000000";

#[derive(Debug, Clone, Copy)]
struct Type {
    pair: &'static str,
    at: &'static str,
    iommu: bool,
    parameter: &'static str,
    neighbor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Unit,
    Bind,
    Release,
    Named,
    Detached,
}

const ACTS: [Act; 4] = [Act::Bind, Act::Release, Act::Named, Act::Detached];

const SAME: Type = Type {
    pair: EBS,
    at: X,
    iommu: false,
    parameter: "Y\n",
    neighbor: false,
};

fn placed(world: &mut World, volume: &str, at: &'static str, pair: &str) {
    world.attach(volume, at);
    let function = format!("sys/bus/pci/devices/{at}/device");
    world.fixture.file(&function, pair);
}

fn started(iommu_before: bool, change: Type) -> World {
    let mut world = World::new();
    if iommu_before {
        world.fixture.file(UNIT, "");
        world.fixture.file(PARAMETER, "N\n");
    }
    let binder = world.tool(Owner::A);
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(V1)),
        eni: None,
        posture: VfioPosture {
            allow_no_iommu: !iommu_before,
        },
        wc: &manifest,
        others: &[],
    };
    binder
        .bind(&request)
        .expect("premise: the first boot binds");
    moved(&mut world, change);
    world
}

fn moved(world: &mut World, change: Type) {
    let Type {
        pair,
        at,
        iommu,
        parameter,
        neighbor,
    } = change;
    leave_any(world, X);
    placed(world, V1, at, pair);
    world
        .fixture
        .file("proc/sys/kernel/random/boot_id", &format!("{LATER_BOOT}\n"));
    world.fixture.file(PARAMETER, parameter);
    let unit = world.fixture.root.join(UNIT);
    match iommu {
        true => world.fixture.file(UNIT, ""),
        false => drop(fs::remove_file(unit)),
    }
    if neighbor {
        let group = group_of(at);
        let members = format!("sys/kernel/iommu_groups/{group}/devices/0000:00:1c.0");
        world.fixture.file(&members, "");
    }
}

fn leave_any(world: &mut World, bdf: &'static str) {
    let host = &world.fixture.host;
    let group = group_of(bdf);
    let in_iommu = host.sys.join(format!("class/vfio/{group}"));
    if in_iommu.exists() {
        let named = format!("noiommu-{group}");
        fs::rename(&in_iommu, host.sys.join("class/vfio").join(&named)).unwrap();
        let nodes = host.dev.join("vfio");
        fs::rename(nodes.join(group.to_string()), nodes.join(&named)).unwrap();
    }
    world.leave(bdf);
}

fn typed(world: &World, act: Act, device: DeviceRequest<'_>, allowed: bool) -> (String, u8, usize) {
    let binder = world.tool(Owner::A);
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(device),
        eni: None,
        posture: VfioPosture {
            allow_no_iommu: allowed,
        },
        wc: &manifest,
        others: &[],
    };
    let volume = device.volume;
    let ended = |released| match released {
        Released::Cleared { .. } => "cleared".to_owned(),
        other => format!("{other:?}"),
    };
    let result = match act {
        Act::Unit => (binder.bind_earlier(&request).0).map(|_| "bound".to_owned()),
        Act::Bind => binder.bind(&request).map(|_| "bound".to_owned()),
        Act::Release => (binder.release_kept(&[]).0).map(ended),
        Act::Named => (binder.release_expecting(&[], volume, false).0).map(ended),
        Act::Detached => (binder.release_expecting(&[], volume, true).0).map(ended),
    };
    let writes = binder.kernel.writes.take().len();
    match result {
        Ok(line) => (line, 0, writes),
        Err(error) => {
            let again =
                act == Act::Unit && matches!(&error, BindError::Identity(IdentityError::NotFound));
            let line = match &error {
                BindError::EarlierBoot(why) => format!("Mappings(Boot) {why:?}"),
                BindError::AlreadyBound { .. } => "AlreadyBound".to_owned(),
                BindError::EarlierRecord(EarlierRecord::Devices) => "EarlierRecord(Devices)".into(),
                other => format!("{other}"),
            };
            (line, if again { 75 } else { 1 }, writes)
        }
    }
}

type End = (&'static str, u8);
type Row = (&'static str, bool, Type, bool, End, [End; 3]);

const BOUND: End = ("bound", 0);
const CLEARED: End = ("cleared", 0);
const STANDS: End = ("AlreadyBound", 1);
const KEPT: End = ("Mappings(Boot) Device", 1);
const LOOKED: End = ("Mappings(Boot) Serial", 1);
const FAR: End = ("identity: not-found", 75);
const POSTURE: End = ("Posture", 1);
const PAIR: End = ("identity: kind-pci kind=ebs pci=1d0f:0065", 1);

fn ends(row: &str, act: Act, (line, status, writes): &(String, u8, usize), expected: End) {
    let (prefix, code) = expected;
    assert!(
        line.starts_with(prefix) && *status == code,
        "{row}, {act:?}: {line:?}, {status}; expected {expected:?}"
    );
    assert_eq!(
        *writes == 0,
        prefix != "bound",
        "{row}, {act:?}: {writes} writes"
    );
}

#[test]
fn each_act_over_the_record_of_a_boot_on_another_instance_type_ends_as_the_table_says() {
    let metal = Type {
        pair: METAL,
        ..SAME
    };
    let guest = Type {
        iommu: true,
        ..SAME
    };
    let off = Type {
        parameter: "N\n",
        ..guest
    };
    let shared = Type {
        neighbor: true,
        ..off
    };
    let none = Type {
        parameter: "N\n",
        ..SAME
    };
    let there = [CLEARED; 3];
    let rows: [Row; 10] = [
        ("the same", false, SAME, true, BOUND, there),
        (
            "elsewhere",
            false,
            Type { at: Z, ..SAME },
            true,
            BOUND,
            [KEPT, KEPT, LOOKED],
        ),
        ("another pair", false, metal, true, PAIR, [KEPT; 3]),
        (
            "another pair elsewhere",
            false,
            Type { at: Z, ..metal },
            true,
            PAIR,
            [KEPT, KEPT, LOOKED],
        ),
        ("an IOMMU, and Y", false, guest, true, POSTURE, there),
        ("an IOMMU, and N", false, off, true, BOUND, there),
        (
            "an IOMMU, a group of two",
            false,
            shared,
            true,
            ("Group", 1),
            there,
        ),
        ("no IOMMU, N, no option", true, none, false, POSTURE, there),
        ("no IOMMU, Y, no option", true, SAME, false, POSTURE, there),
        ("no IOMMU, Y, the option", true, SAME, true, BOUND, there),
    ];
    let ebs = DeviceRequest::ebs(V1);
    for (row, iommu_before, change, allowed, unit, [release, named, detached]) in rows {
        let world = started(iommu_before, change);
        let before = world.records();
        ends(
            row,
            Act::Unit,
            &typed(&world, Act::Unit, ebs, allowed),
            unit,
        );
        assert_eq!(
            world.records() == before,
            unit != BOUND,
            "{row}: the record behind the unit"
        );
        let acts = [STANDS, release, named, detached];
        for (act, expected) in ACTS.into_iter().zip(acts) {
            let world = started(iommu_before, change);
            ends(row, act, &typed(&world, act, ebs, allowed), expected);
            assert_eq!(
                world.gone(Owner::A),
                expected == CLEARED,
                "{row}, {act:?}: the record"
            );
        }
    }
}

fn disk(serial: &'static str) -> DeviceRequest<'static> {
    DeviceRequest {
        kind: DeviceKind::Nvme,
        volume: V1,
        serial: Some(serial),
    }
}

fn place_disk(world: &mut World, at: &'static str, serial: &str) {
    placed(world, V1, at, DISK);
    let class = format!("sys/class/nvme/{}", world.at[at]);
    world.fixture.file(&format!("{class}/model"), DISK_MODEL);
    let serial = format!("{serial:<20}\n");
    world.fixture.file(&format!("{class}/serial"), &serial);
}

#[test]
fn each_act_over_the_record_of_an_erased_disk_ends_as_the_table_says_for_each_count_of_disks() {
    let rows: [(&str, &[&'static str], End); 5] = [
        ("no disk", &[], KEPT),
        ("one at the address", &[X], CLEARED),
        ("one elsewhere", &[Z], KEPT),
        ("two, one at the address", &[X, Z], CLEARED),
        ("two elsewhere", &[Z, "0000:00:1c.0"], KEPT),
    ];
    for (row, places, release) in rows {
        let acts = [
            (Act::Unit, FAR),
            (Act::Bind, STANDS),
            (Act::Release, release),
            (Act::Named, release),
            (Act::Detached, CLEARED),
        ];
        for (act, expected) in acts {
            let mut world = World::new();
            world.leave(X);
            place_disk(&mut world, X, ERASED);
            ends(
                row,
                Act::Bind,
                &typed(&world, Act::Bind, disk(ERASED), true),
                BOUND,
            );
            leave_any(&mut world, X);
            for (at, serial) in places.iter().zip(FRESH) {
                place_disk(&mut world, at, serial);
            }
            let boot = "proc/sys/kernel/random/boot_id";
            world.fixture.file(boot, &format!("{LATER_BOOT}\n"));
            ends(row, act, &typed(&world, act, disk(ERASED), true), expected);
            assert_eq!(
                world.gone(Owner::A),
                expected == CLEARED,
                "{row}, {act:?}: the record"
            );
            if expected == CLEARED && !places.is_empty() {
                let next = typed(&world, Act::Bind, disk(FRESH[0]), true);
                ends(row, Act::Bind, &next, BOUND);
            }
        }
    }
}

#[test]
fn the_unit_binds_again_on_the_former_type_behind_a_boot_on_one_whose_pair_it_refused() {
    let metal = Type {
        pair: METAL,
        ..SAME
    };
    let ebs = DeviceRequest::ebs(V1);
    let mut world = started(false, metal);
    ends(
        "another pair",
        Act::Unit,
        &typed(&world, Act::Unit, ebs, true),
        PAIR,
    );
    moved(&mut world, SAME);
    ends(
        "the former type",
        Act::Unit,
        &typed(&world, Act::Unit, ebs, true),
        BOUND,
    );
}

#[test]
fn the_unit_with_another_kind_refuses_the_record_of_a_volume_whose_pair_changed() {
    let kinds = [
        (DeviceKind::Hdd, None),
        (DeviceKind::Nvme, Some("vol0123456789abcdef0")),
    ];
    for (kind, serial) in kinds {
        for at in [X, Z] {
            let change = Type {
                pair: METAL,
                at,
                ..SAME
            };
            let world = started(false, change);
            let before = world.records();
            let device = DeviceRequest {
                kind,
                volume: V1,
                serial,
            };
            let row = format!("{kind:?} at {at}");
            let end = typed(&world, Act::Unit, device, true);
            ends(&row, Act::Unit, &end, ("EarlierRecord(Devices)", 1));
            assert_eq!(world.records(), before, "{row}: the record");
        }
    }
}
