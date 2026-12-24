//! The plan over a configuration built in place: its storage initializes on a heap platform and passes the
//! serving gate's shape, each refusal names the keys its constructor was handed, and the vetting step compares
//! a volume record's layout with the plan's.

use std::net::Ipv4Addr;
use std::path::PathBuf;

use super::{DEPTH, Plan, Refused, SUFFIX, recovery_cpus};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::fresh::tests::volume_record;
use crate::failover::records::{MAX_ROOT_UNIT, MIN_SLOTS, VolumeRecord, delta_blocks};
use crate::host::HostGate;
use crate::host::config::{Client, Config, RESERVATION_COMMANDS};
use crate::host::duties::Periods;
use crate::native::SOURCE_PORTS;
use crate::storage::device::sim::{Mode, SCRIPT, SimConfig, StatusForm};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{MEDIA, attached};
use crate::storage::{BufferArena, CpuSet, EngineBudget, IO_UNIT, PoolKind, ReservationLimits};

/// The configuration the owner binary's lab cases load, built by the constructors its loader calls.
fn configured() -> Config {
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 200_000).unwrap();
    let bounds = Bounds::new(8, 3, 10_000_000, 100_000, 90_000, 1_000).unwrap();
    let periods = Periods::new(&bounds, 50_000, 1_000_000, (5_000, 6_000)).unwrap();
    let client = |principal, address: &str| Client {
        principal,
        address: address.parse().unwrap(),
    };
    Config {
        state: PathBuf::from("/var/lib/kestrike/owner-1"),
        keys: PathBuf::from("/etc/kestrike/owner-1.keys"),
        endpoint: 7,
        port: 4000,
        clients: vec![client(11, "10.0.0.11:4100"), client(12, "10.0.0.12:4101")],
        put: vec![11, 12],
        hugepages: PathBuf::from("/dev/hugepages"),
        no_iommu: false,
        limits,
        bounds,
        clock_error_us: 1_000,
        periods,
        volume_bytes: 1 << 30,
        keys_max: 1024,
        object_bytes: 1 << 20,
        attachment: InstanceId::new("i-0123456789abcdef0").unwrap(),
    }
}

/// The recovery CPUs the cases plan with: two CPUs written out, since no case starts a helper on them.
fn cpus() -> CpuSet {
    CpuSet::from_cpus(&[1, 2]).expect("two CPUs inside the set's width")
}

fn planned(config: &Config) -> Result<Plan, Refused> {
    Plan::of(config, cpus())
}

/// The lab configuration's plan: a layout of the least slot count whose prefix is a whole number of root
/// units and holds an entry for each extent a key may have, a storage that initializes with its index on a
/// heap platform inside its engine budget, and a dataplane configuration whose arena validates and holds the
/// configuration's port and clients.
#[test]
fn the_plan_of_the_lab_configuration_initializes_its_storage_and_validates_its_arena() {
    let config = configured();
    let plan = planned(&config).expect("the lab configuration plans");
    let layout = plan.layout();
    assert_eq!(u64::from(layout.slots), MIN_SLOTS);
    // An object of 1 MiB and its metadata spans five extents, and the entry cap holds one more a key.
    assert_eq!(layout.entries, 1024 * 6);
    assert_eq!(layout.units % (MAX_ROOT_UNIT / IO_UNIT as u64), 0);
    assert!(layout.units * (IO_UNIT as u64) < config.volume_bytes);
    // The index admits a visible entry for each of the 1,024 keys the entry cap is laid out for, and no more.
    assert_eq!(plan.index.shards()[0].visible, 1024);
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    // The storage carries no sequence arena, which the duties require of a tenure that captures, although the
    // configuration's largest object spans five extents.
    assert!(!storage.has_sequence_arena());
    drop(storage);
    let dataplane = plan.dataplane().expect("node 0");
    let arena = dataplane.arena.validate().expect("the arena validates");
    assert_eq!(
        arena.pool(PoolKind::Reservation).count,
        config.limits.commands()
    );
    // A report of eight registrants takes 64 * 10 = 640 bytes, and its buffer the least a pool's buffer is.
    assert_eq!(arena.pool(PoolKind::Reservation).buffer_len, 4096);
    assert_eq!(dataplane.receive, arena.pool(PoolKind::PacketReceive).count);
    assert!(dataplane.reserve < dataplane.receive);
    assert_eq!(dataplane.port, config.port);
    assert_eq!(dataplane.hugepage_dir, config.hugepages);
    assert!(!dataplane.dma.allow_no_iommu);
    let peers = [
        (Ipv4Addr::new(10, 0, 0, 11), 4100),
        (Ipv4Addr::new(10, 0, 0, 12), 4101),
    ];
    assert_eq!(dataplane.peers, peers);
    let owner = plan.owner();
    assert_eq!(owner.endpoint, config.endpoint);
    assert_eq!(dataplane.batch, owner.batch as usize);
    // The duties open a tenure's suffix only under bounded limits and a step that the layout's delta region
    // holds. A slot of 6,144 entries spans 151 units, 150 of 41 entries and its first; three slots behind the
    // nine units ahead of them end at unit 462; 256 delta units beyond that, 2 * (64 + 32) + 64, end at 718,
    // which the root's four units round up to 720.
    assert_eq!((layout.slot_units, layout.units), (151, 720));
    assert_eq!(delta_blocks(&layout), 258);
    assert!(SUFFIX.limits.bounded() && (1..=258).contains(&SUFFIX.step));
    // The records' own rule for a volume the control plane creates admits the layout on the configuration's
    // volume of 2^18 units.
    assert_eq!(layout.check_created_on(1 << 18), Ok(()));
}

/// The serving gate admits the lab configuration's plan: its storage, its arena and its command table's depth
/// hold the attach shape every serving gate compares, over a device that grants 16 queued commands of 256 KiB.
#[test]
fn the_serving_gate_admits_the_shape_of_the_lab_configurations_plan() {
    let plan = planned(&configured()).expect("the lab configuration plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    let pools = plan.dataplane().expect("node 0").arena.validate();
    let mut unbounded = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(
        &pools.expect("the arena validates"),
        TestPlatform::heap(4096),
        &mut unbounded,
    );
    let arena = arena.expect("the arena initializes");
    let (disk, _control) = attached(SimConfig {
        seed: 7,
        capacity: MEDIA,
        queue_depth: 16,
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    });
    let admitted = HostGate::serving().admit(&storage, &arena, &disk, DEPTH);
    assert_eq!(admitted, Ok(()));
}

/// The recovery CPUs are the thread's permitted CPUs less one, the CPU it ran on at the read: a set of one CPU
/// fewer and inside the permitted ones. A thread that is permitted one CPU has none apart from its own.
#[test]
fn the_recovery_cpus_are_the_permitted_cpus_less_the_threads_own() {
    let permitted = CpuSet::current().expect("the thread's affinity mask");
    match recovery_cpus() {
        Ok(recovery) => {
            assert_eq!(recovery.len() + 1, permitted.len());
            assert!(recovery.cpus().all(|cpu| permitted.contains(cpu)));
        }
        Err(words) => {
            assert_eq!(permitted.len(), 1, "{words}");
            assert!(
                words.starts_with("recovery CPUs: none apart from"),
                "{words}"
            );
        }
    }
}

/// Two sizings whose layouts are equal hold equal slot counts. 120 keys of 1 KiB objects take two entries a
/// key, and 80 keys of 300 KiB objects, which span two extents, take three: both lay out 240 entries, and the
/// storage of each holds 240 object slots. A volume record of that layout therefore names one slot count for
/// every plan it is vetted against.
#[test]
fn two_sizings_of_an_equal_layout_hold_an_equal_slot_count() {
    let sized = |keys_max, object_bytes| {
        let config = Config {
            keys_max,
            object_bytes,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        (plan.layout(), plan.storage.volume().slot_count)
    };
    let (small, large) = (sized(120, 1 << 10), sized(80, 300 << 10));
    assert_eq!(small.0.entries, 240);
    assert_eq!(small.0, large.0);
    assert_eq!((small.1, large.1), (240, 240));
}

/// The refusal of `config`'s plan: its keys and its words.
#[track_caller]
fn refusal(config: &Config) -> (Vec<&'static str>, String) {
    let refused = planned(config).expect_err("the plan is refused");
    let shown = refused.to_string();
    let keys = refused.keys.join(", ");
    assert_eq!(
        shown,
        format!("the values of {keys} are refused: {}", refused.refusal)
    );
    (refused.keys.to_vec(), refused.refusal)
}

/// A port whose source ports run past 65535 is refused by the wire's own constructor with the wire's keys,
/// for the owner's port and for a client's, and so are two clients whose port ranges overlap at one address;
/// the last port whose range fits is planned.
#[test]
fn a_port_the_wire_refuses_is_refused_with_the_wires_keys() {
    let last = u16::MAX - (SOURCE_PORTS - 1);
    let fits = Config {
        port: last,
        ..configured()
    };
    assert!(planned(&fits).is_ok());
    let past = Config {
        port: last + 1,
        ..configured()
    };
    assert_eq!(
        refusal(&past),
        (vec!["port", "client"], "wire: Ports".to_owned())
    );
    let mut client_past = configured();
    client_past.clients[1].address.set_port(last + 1);
    assert_eq!(
        refusal(&client_past),
        (vec!["port", "client"], "wire: Ports".to_owned())
    );
    let mut overlapping = configured();
    overlapping.clients[1].address = overlapping.clients[0].address;
    assert_eq!(
        refusal(&overlapping),
        (vec!["port", "client"], "wire: Overlap".to_owned())
    );
}

/// A third client is refused by the endpoint's own constructor with the clients' key: the owner's table holds
/// four request slots and a peer's share of them is two, so two clients take the whole table. The wire admits
/// the three addresses, which share no address and no port range.
#[test]
fn a_client_count_the_endpoint_refuses_is_refused_with_the_clients_key() {
    let mut crowded = configured();
    crowded.clients.push(Client {
        principal: 13,
        address: "10.0.0.13:4102".parse().unwrap(),
    });
    let words = "endpoint config: PeerRequests".to_owned();
    assert_eq!(refusal(&crowded), (vec!["client"], words));
}

/// A configuration that puts its host on the no-IOMMU allowlist is refused with that key and the plan's words,
/// ahead of every other refusal: the same configuration with an object whose length passes its type, which
/// the first check of the sizing refuses, is refused for the key and not for the sizing. With the key unset
/// the configuration plans, and its dataplane's DMA policy admits no host without an IOMMU.
#[test]
fn a_host_on_the_no_iommu_allowlist_is_refused_with_its_key() {
    let unlisted = configured();
    assert!(!unlisted.no_iommu);
    let plan = planned(&unlisted).expect("a host that is not listed plans");
    let dataplane = plan.dataplane().expect("node 0");
    assert!(!dataplane.dma.allow_no_iommu);
    let listed = Config {
        no_iommu: true,
        ..configured()
    };
    let words = "no host without an IOMMU is admitted yet".to_owned();
    assert_eq!(refusal(&listed), (vec!["no_iommu"], words.clone()));
    let endless = Config {
        object_bytes: u64::MAX,
        ..listed
    };
    assert_eq!(refusal(&endless), (vec!["no_iommu"], words));
}

/// A registrant bound whose report passes the storage driver's largest command is refused in the plan's
/// words, with the key the reservation pool is sized from and ahead of the arena. A report takes 64 bytes for
/// each registrant and two rows more: 4,094 registrants take 262,144 bytes, the driver's 256 KiB to the byte,
/// and are planned with a buffer of that length; 4,095 take 262,208 bytes and are refused. 32,767 take
/// 2,097,216 bytes, 64 past one 2 MiB hugepage, a pool the arena's constructor refuses too: the refusal is
/// the plan's, so the plan's stands ahead of the arena's.
#[test]
fn a_report_above_the_drivers_largest_command_is_refused_with_the_registrant_key() {
    let limits = |registrants| {
        ReservationLimits::new(registrants, RESERVATION_COMMANDS, 100_000, 200_000).unwrap()
    };
    let fits = Config {
        limits: limits(4_094),
        ..configured()
    };
    let plan = planned(&fits).expect("a report of 256 KiB is planned");
    let arena = plan.dataplane().expect("node 0").arena.validate();
    let reports = arena
        .expect("the arena validates")
        .pool(PoolKind::Reservation);
    assert_eq!(reports.buffer_len, 262_144);
    let past = Config {
        limits: limits(4_095),
        ..configured()
    };
    let words = "the reservation report of 262208 bytes passes the storage driver's largest command of \
        262144 bytes";
    assert_eq!(refusal(&past), (vec!["registrant_max"], words.to_owned()));
    let both = Config {
        limits: limits(32_767),
        ..configured()
    };
    let words = "the reservation report of 2097216 bytes passes the storage driver's largest command of \
        262144 bytes";
    assert_eq!(refusal(&both), (vec!["registrant_max"], words.to_owned()));
}

/// A sizing value its constructor refuses is refused with the three sizing keys and that constructor's
/// words, and one the plan's own arithmetic refuses with the plan's: a volume the metadata prefix fills, a
/// volume off the storage's unit, a key count whose entry cap passes its type, a volume whose warm guard passes
/// the plan's limit, two sizings whose storage charges the engine more than its budget for the layout's
/// entries, and an object above the storage's ceiling. Of the two sizings the first would exceed the budget
/// at one slot a key as well, and the second would not.
#[test]
fn a_sizing_value_its_constructor_refuses_is_refused_with_the_sizing_keys() {
    let sizing = vec!["volume_bytes", "keys_max", "object_bytes"];
    // The lab configuration's prefix spans 720 units, so a volume of that many units holds no payload.
    let filled = Config {
        volume_bytes: 720 * IO_UNIT as u64,
        ..configured()
    };
    let words = "the metadata prefix fills the volume".to_owned();
    assert_eq!(refusal(&filled), (sizing.clone(), words));
    let off_unit = Config {
        volume_bytes: (1 << 30) + 1,
        ..configured()
    };
    let words = "storage config: RawBytesNotUnitMultiple { raw_bytes: 1073741825 }".to_owned();
    assert_eq!(refusal(&off_unit), (sizing.clone(), words));
    let countless = Config {
        keys_max: u64::MAX,
        ..configured()
    };
    let words = "the entry cap passes its type".to_owned();
    assert_eq!(refusal(&countless), (sizing.clone(), words));
    // A volume of 4 TiB holds 2^30 units, and the warm load's guard a bit for each of them: 2^24 words of eight
    // bytes, 128 MiB, twice the plan's limit of 64 MiB.
    let wide = Config {
        volume_bytes: 1 << 42,
        ..configured()
    };
    let words = "the warm load's guard passes its limit".to_owned();
    assert_eq!(refusal(&wide), (sizing.clone(), words));
    // Four million keys on 256 GiB charge the engine more than its budget of 256 MiB, which the storage's own
    // budget refuses. The charge asked is the storage's figure, so the case holds the words up to it.
    let crowded = Config {
        volume_bytes: 1 << 38,
        keys_max: 1 << 22,
        ..configured()
    };
    let (keys, words) = refusal(&crowded);
    assert_eq!(keys, sizing);
    let over = "storage: EngineBudgetExceeded { limit: 268435456, used: 0, requested: ";
    assert!(words.starts_with(over), "{words}");
    // 150,000 keys of 16 MiB objects on 64 GiB lay out 68 entries a key, 67 extents of 248 KiB and one more,
    // so 10,200,000 in all. The storage holds an object slot for each entry, and its initialization then asks
    // the engine for more than its budget. A storage of one slot a key stays within the budget for this sizing,
    // so the row fails where the slots are taken from the keys.
    let entried = Config {
        volume_bytes: 1 << 36,
        keys_max: 150_000,
        object_bytes: 1 << 24,
        ..configured()
    };
    let (keys, words) = refusal(&entried);
    assert_eq!(keys, sizing);
    assert!(words.starts_with(over), "{words}");
    // An object of 1 GiB lies above the storage's ceiling of 512 MiB. On a volume wide enough for its prefix
    // the storage's own validation refuses it, with its length beside its 64 bytes of metadata.
    let oversized = Config {
        volume_bytes: 1 << 34,
        object_bytes: 1 << 30,
        ..configured()
    };
    let words = "storage config: ObjectTooLarge { len: 1073741888, limit: 536870912 }".to_owned();
    assert_eq!(refusal(&oversized), (sizing, words));
}

/// The vetting step passes a volume record that holds the plan's layout and refuses one of another layout
/// with both layouts, the recorded one first: a layout of another prefix, and one of the same prefix and slot
/// width whose entry cap differs. It takes no store client, so no case counts its reads.
#[test]
fn the_vetting_step_compares_the_volume_records_layout_with_the_plans() {
    let plan = planned(&configured()).unwrap();
    let fitting = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    assert_eq!(plan.vet(&fitting), Ok(()));
    // The plan's prefix spans 720 units, and the record's one unit more.
    let other = VolumeRecord {
        layout: crate::failover::records::Layout {
            units: 721,
            ..plan.layout()
        },
        ..volume_record()
    };
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 721, slots: 3, slot_units: 151, entries: 6144 } against \
        Layout { units: 720, slots: 3, slot_units: 151, entries: 6144 }";
    assert_eq!(plan.vet(&other), Err(words.to_owned()));

    // A plan of 1,023 keys lays out the same prefix and the same slot width as the plan of 1,024: 6,138 entries
    // take 150 units of 41 entries and the slot's first, as 6,144 do. Its entry cap differs, so each of the two
    // plans refuses the other's layout, and the step compares the whole layout and not the prefix alone.
    let fewer = Config {
        keys_max: 1023,
        ..configured()
    };
    let fewer = planned(&fewer).unwrap();
    let (wide, narrow) = (plan.layout(), fewer.layout());
    assert_eq!(
        (narrow.units, narrow.slot_units, narrow.entries),
        (720, 151, 6138)
    );
    assert_eq!(
        (wide.units, wide.slot_units, wide.entries),
        (720, 151, 6144)
    );
    let recorded = |layout| VolumeRecord {
        layout,
        ..volume_record()
    };
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 720, slots: 3, slot_units: 151, entries: 6138 } against \
        Layout { units: 720, slots: 3, slot_units: 151, entries: 6144 }";
    assert_eq!(plan.vet(&recorded(narrow)), Err(words.to_owned()));
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 720, slots: 3, slot_units: 151, entries: 6144 } against \
        Layout { units: 720, slots: 3, slot_units: 151, entries: 6138 }";
    assert_eq!(fewer.vet(&recorded(wide)), Err(words.to_owned()));
}
