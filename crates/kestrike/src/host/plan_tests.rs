//! The plan over a configuration built in place: its storage initializes on a heap platform and passes the
//! serving gate's shape, each refusal names the keys its constructor was handed, the vetting step compares
//! a volume record's layout with the plan's, and an owner started from the plan's values under the serving
//! gate takes PUTs past its fill records and its key count.

use std::cell::{Cell, RefCell};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{DEPTH, Plan, Refused, SUFFIX, recovery_cpus};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::volume_record;
use crate::failover::records::{MAX_ROOT_UNIT, MIN_SLOTS, VolumeRecord, delta_blocks};
use crate::failover::report::RecoveryStatus;
use crate::host::config::{Client, Config, RESERVATION_COMMANDS};
use crate::host::duties::Periods;
use crate::host::fencer::Fencer;
use crate::host::fencer_tests::{Driving, connected, shared_table};
use crate::host::recover::{Role, Sources, recover};
use crate::host::recover_tests::{fresh_own, inputs, reached_over, tenure};
use crate::host::serve::loop_tests::ROUND_US;
use crate::host::serve::tests::{Wire, endpoint_on, inline, unread};
use crate::host::serve::{Attachment, Endpoint, Served, bring_up, serve};
use crate::host::{Exit, HostGate};
use crate::native::SOURCE_PORTS;
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{OWNER, sourced_client};
use crate::net::{PrepareRefused, Releases, UploadOutcome};
use crate::storage::device::sim::{Mode, SCRIPT, SimConfig, StatusForm, media, sim_attached};
use crate::storage::gate_fixture::{OwnerClock, Strategy, reserving_as};
use crate::storage::owner_fixture::storage_watched;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{MEDIA, TICK, arena_with, attached, facts_for};
use crate::storage::warm_sim::object_key;
use crate::storage::{
    BufferArena, CacheVersion, CpuSet, Disk, EngineBudget, IO_UNIT, PoolKind, ReservationLimits,
    VolumeWatermarks,
};

/// The configuration the owner binary's lab cases load, built by the constructors its loader calls, but for
/// its largest object: 1 MiB here, which spans five extents, where the lab cases' object of 253,888 bytes
/// rests in one. The cases below that are named for the lab configuration plan this sizing.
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

/// The plan of the lab configuration with an object of 1 MiB ([`configured`]): a layout of the least slot
/// count whose prefix is a whole number of root units and holds an entry for each extent a key may have, a
/// storage that initializes with its index on a heap platform inside its engine budget, and a dataplane
/// configuration whose arena validates and holds the configuration's port and clients.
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
    // The storage holds a slot for each of the 6,144 entries and its index admits 1,024 keys, so the free-slot
    // floor is the 5,120 slots the keys cannot fill and one more for each of the cap's two PUTs.
    let marks = storage.floor_terms().and_then(|terms| terms.marks);
    assert_eq!(marks.map(|marks| marks.min_free_slots), Some(5122));
    // The caps' maintenance work is the storage's own minimum, which is never zero.
    let owner = plan.owner(&storage);
    let owner = owner.expect("the plan's caps over its own storage");
    assert_eq!(owner.maintain_work, storage.maintain_minimum());
    assert!(owner.maintain_work > 0);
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

/// The serving gate admits the plan of the lab configuration with an object of 1 MiB ([`configured`]): its
/// storage, its arena and its command table's depth hold the attach shape every serving gate compares, over
/// a device that grants 16 queued commands of 256 KiB.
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

/// The recovery CPUs are the thread's permitted CPUs less one, and the CPU the read returns beside them is that
/// one: it lies inside the permitted set and outside the recovery set, and no other CPU is left out. A thread
/// bound to the returned CPU, as a start binds its thread ahead of the dataplane, runs on it, so on no CPU of
/// the recovery set. Such a thread is permitted one CPU, and the read from it refuses and names that CPU. A
/// read that leaves out another CPU than the one it returns, or that returns a CPU of the set, fails it.
#[test]
fn the_recovery_cpus_leave_out_the_one_cpu_the_read_returns_as_the_owner_s() {
    // On a thread of its own: the case binds the thread it reads on.
    let case = std::thread::spawn(|| {
        let permitted = CpuSet::current().expect("the thread's affinity mask");
        let (recovery, owner) = match recovery_cpus() {
            Ok(read) => read,
            Err(words) => {
                assert_eq!(permitted.len(), 1, "{words}");
                assert!(
                    words.starts_with("recovery CPUs: none apart from"),
                    "{words}"
                );
                return;
            }
        };
        let left_out: Vec<usize> = (permitted.cpus())
            .filter(|&cpu| !recovery.contains(cpu))
            .collect();
        assert_eq!(left_out, [owner as usize]);
        assert!(recovery.cpus().all(|cpu| permitted.contains(cpu)));
        let one = CpuSet::from_cpus(&[owner as usize]).expect("a CPU of the mask");
        one.apply_current().expect("the bind to the owner's CPU");
        assert_eq!(crate::soak::current_cpu(), Some(owner));
        let refused = recovery_cpus().expect_err("a thread of one CPU has no recovery CPU");
        let words = format!("recovery CPUs: none apart from the owner's CPU {owner}");
        assert_eq!(refused, words);
    });
    case.join().expect("the case's thread");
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

/// The dataplane's DMA policy admits a host without an IOMMU exactly where the configuration lists its host:
/// with `no_iommu` unset the plan's policy is closed, and with it set the policy is open, each read from the
/// plan with no second look at the configuration. A listed host plans as an unlisted one does, with the same
/// layout, so the key moves nothing but the policy. A plan that hands the policy a constant, either one, fails
/// it.
#[test]
fn the_dma_policy_admits_a_host_without_an_iommu_only_where_the_configuration_lists_it() {
    let unlisted = configured();
    assert!(!unlisted.no_iommu);
    let closed = planned(&unlisted).expect("a host that is not listed plans");
    assert!(!closed.dataplane().expect("node 0").dma.allow_no_iommu);
    let listed = Config {
        no_iommu: true,
        ..configured()
    };
    let open = planned(&listed).expect("a listed host plans");
    assert!(open.dataplane().expect("node 0").dma.allow_no_iommu);
    assert_eq!(open.layout(), closed.layout());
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
    // The prefix of [`configured`] spans 720 units, so a volume of that many units holds no payload.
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
    // Two keys do not pass the cap's two PUTs. Their six entries each make twelve slots, and the free-slot
    // floor, the ten slots the keys cannot fill and two more, leaves none free of it, which the storage's own
    // validation refuses.
    let few = Config {
        keys_max: 2,
        ..configured()
    };
    let words = "storage config: MinFreeSlotsOutOfRange { min_free_slots: 12 }".to_owned();
    assert_eq!(refusal(&few), (sizing.clone(), words));
    // A payload of 600 units behind the lab's prefix holds the largest object's charge and the reserve, and
    // not the structural floor of the cap. An object of 1 MiB with its metadata charges 261 units, four
    // extents of 63 and one of 9; the reserve's unit, two such charges for the cap's PUTs and an allowance of
    // two more come to 1,045. The floor and the ceiling are the storage's figures, so the case holds the
    // words up to them.
    let shallow = Config {
        volume_bytes: (720 + 600) * IO_UNIT as u64,
        ..configured()
    };
    let (keys, words) = refusal(&shallow);
    assert_eq!(keys, sizing);
    let under = "storage config: FloorExceedsCeiling { floor: ";
    assert!(words.starts_with(under), "{words}");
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

/// The configuration of the PUT cases: six keys of 16 KiB objects on 4 MiB, under the endpoint identifier that
/// the fixture's client and its keys name.
fn six_keys() -> Config {
    Config {
        volume_bytes: 1 << 22,
        keys_max: 6,
        object_bytes: 16 << 10,
        endpoint: OWNER.endpoint,
        ..configured()
    }
}

/// The outcomes of `count` PUTs of `body` bytes each, one fragment or less, of distinct keys, one behind
/// another, from one client of an owner that `plan`'s values start: the plan's storage on a heap platform, its
/// arena, its command table's depth and its caps over that storage, brought up under the serving gate over a
/// simulated device of the plan's volume and a store whose volume record holds the plan's layout. The client's
/// key and the wire are the fixture's. The owner runs in the serve loop from its bring-up to its stop, so every
/// poll is the loop's own, and the case calls no maintenance, services no fill record and neither closes nor
/// reopens the storage. When `retiring`, each PUT behind the first sends an INVALIDATE of the key before its
/// own in the turn of its PREPARE, so that object's units stand retired at the PUT's claim.
fn uploads(
    plan: &Plan,
    bytes: u64,
    (count, body): (usize, usize),
    retiring: bool,
) -> Vec<UploadOutcome> {
    let platform = TestPlatform::heap(4096);
    // The publication clock's one sample, which every later read repeats.
    platform.ticks(&[Some(1)]);
    let storage = plan.storage(platform).expect("the storage initializes");
    let pools = plan.dataplane().expect("node 0").arena.validate();
    let mut unbounded = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(
        &pools.expect("the arena validates"),
        TestPlatform::heap(4096),
        &mut unbounded,
    );
    let arena = arena.expect("the arena initializes");
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: 16,
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(sim, media(bytes), facts_for(bytes, 262_144));
    let disk = reserving_as(disk, &registry, fresh_own(), 1);
    let fencing = Driving::new(&control, []);
    // The serving clock reads the round's time, which the bring-up's turns and the serve loop's both set.
    let (time, turn) = (Rc::new(Cell::new(0_u64)), Cell::new(0_u64));
    let serving = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(&time),
    };
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let store = fresh_tests::store(fresh_tests::shard_record(0), record);
    let log = fresh_tests::Log::default();
    let mut local = fresh_tests::records(&log);
    let limits = disk.reservation_limits().expect("a reserving driver");
    let fencer = Fencer::new(
        &gate,
        connected(disk, fresh_own()),
        limits,
        &arena,
        &fencing,
    );
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let tenure = tenure(recover(
        &gate,
        (Role::Fresh, reached_over(&store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&store),
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        Box::new(serving),
        (&mut attempts, 0),
    ));
    let wire = Wire::holding(136);
    let receive = wire.pool();
    let client_wire = Wire::new();
    let client_pool = client_wire.pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let sourcing = arena_with(8, 4);
    let sources = crate::net::sources(&sourcing, 4, &mut EngineBudget::new(1 << 20));
    let (client_end, owner_end, net) = network(64, 8384, 21, [Faults::default(); 2]);
    let caps = plan
        .owner(&storage)
        .expect("the plan's caps over its own storage");
    let endpoint = Endpoint {
        config: caps,
        ..endpoint_on(&wire, &receive, owner_end)
    };
    let nonce = |nonce: &mut [u8; 16]| {
        nonce[0] = 2;
        Ok(())
    };
    let client = sourced_client(
        0,
        &client_pool,
        &releases,
        client_end,
        sources.expect("source slots"),
        nonce,
    );
    let mut budget = EngineBudget::new(1 << 26);
    let round = || {
        let now = (turn.get() + 1) * ROUND_US;
        turn.set(turn.get() + 1);
        time.set(now);
        now
    };
    let attachment = Attachment {
        storage: &storage,
        clock: ScriptedClock::trusted(),
        depth: DEPTH,
        tick: TICK,
    };
    let bootstrap = || {
        assert!(turn.get() < 4_000, "the bootstrap never ended");
        control.tick(64);
        round()
    };
    let link = crate::host::link::Link::default();
    let unread = unread(&link);
    let owner = inline(|| {
        bring_up(
            &gate,
            tenure,
            attachment,
            endpoint,
            &mut budget,
            None,
            bootstrap,
            unread,
        )
    })
    .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));

    let client = RefCell::new(client);
    client.borrow_mut().session(turn.get() * ROUND_US);
    let (stop, started) = (AtomicBool::new(false), turn.get());
    let outcomes = RefCell::new(Vec::new());
    // The upload in hand and whether its PREPARE and its one fragment went out.
    let upload = Cell::new(None);
    let object = vec![0x5A_u8; body];
    let served = serve(
        &gate,
        owner,
        &stop,
        || {
            let now = round();
            assert!(turn.get() < started + 4_000, "the PUTs never ended");
            let mut client = client.borrow_mut();
            let done = outcomes.borrow().len();
            match upload.get() {
                None if done == count => stop.store(true, Ordering::Relaxed),
                None => {
                    let key = object_key(done as u8 + 1);
                    if let Ok(id) = client.put(key, CacheVersion(0), now, 2_000_000) {
                        upload.set(Some((id, false, false)));
                    }
                }
                Some((id, prepared, supplied)) => {
                    if let Some(outcome) = client.put_outcome(id) {
                        outcomes.borrow_mut().push(outcome);
                        assert!(client.retire(id), "an ended upload retires");
                        upload.set(None);
                    } else if !prepared {
                        let prepared = client.prepare(id, 0, object.len() as u32, 60_000);
                        assert!(matches!(prepared, Ok(()) | Err(PrepareRefused::Phase)));
                        // The INVALIDATE leaves at its call and the PREPARE at the poll below, so the owner
                        // retires the object ahead of this PUT's claim, in one turn.
                        if retiring && prepared.is_ok() && done > 0 {
                            let sent = client.invalidate(object_key(done as u8), 0, 0);
                            assert!(sent.is_ok(), "the INVALIDATE leaves");
                        }
                        upload.set(Some((id, prepared.is_ok(), false)));
                    } else if !supplied {
                        let supplied = client.supply(id, 0, &object).is_ok();
                        upload.set(Some((id, true, supplied)));
                    }
                }
            }
            net.borrow_mut().advance(turn.get());
            client.poll(now);
            control.tick(64);
            now
        },
        |_, _| None,
        &mut std::io::sink(),
        u64::MAX,
    );
    let Served::Ended { exit, .. } = served else {
        panic!("the teardown kept the owner");
    };
    assert_eq!(exit, Exit::Stopped);
    outcomes.into_inner()
}

/// An owner started from the plan's values takes a PUT past its fill records and a key past its key count in
/// one tenure. The index holds four fill records, one for each request slot, and admits six keys. Seven PUTs
/// of seven keys, each ended before the next begins, therefore need a fill record serviced by the fifth and
/// an index entry freed by the seventh. The plan's caps fund the maintenance that does both, and all seven
/// are published.
#[test]
fn an_owner_from_the_plan_publishes_past_its_fill_records_and_its_key_count_in_one_tenure() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let outcomes = uploads(&plan, config.volume_bytes, (7, 8192), false);
    // Four fill records: the fifth BEGIN is granted only behind a record that maintenance serviced.
    assert_eq!(outcomes[..5], [UploadOutcome::Published; 5]);
    // Six keys: the seventh is published only behind an eviction that the free-slot floor drives.
    assert_eq!(outcomes[5..], [UploadOutcome::Published; 2]);
}

/// A PUT is admitted beside one retired object of the largest charge. The second of two PUTs of the largest
/// body sends an INVALIDATE of the first's key in the turn of its PREPARE, so the first object's units stand
/// retired and not yet returned at the second's claim. The plan's allowance of two largest charges, one for
/// each PUT of the cap, holds that one victim below it, and both PUTs are published. An allowance of one
/// charge stands at its limit beside that victim and refuses the claim.
#[test]
fn a_put_is_admitted_beside_one_retired_object_of_the_largest_charge() {
    let config = Config {
        object_bytes: 8_128,
        ..six_keys()
    };
    let plan = planned(&config).expect("the configuration plans");
    let outcomes = uploads(&plan, config.volume_bytes, (2, 8_128), true);
    assert_eq!(outcomes, [UploadOutcome::Published; 2]);
}

/// The plan's caps are refused over a storage that answers no maintenance watermarks, and over one whose
/// watermarks are not the plan's own: here the plan's storage, whose retired allowance is one largest charge
/// short of the allowance a second plan holds.
///
/// The marks of the six-key sizing, by hand: an object of 16 KiB with its 64 bytes of metadata charges five
/// units, so the allowance of two charges is 10 units, and the structural floor is the reserve's one unit,
/// two charges for the cap's two PUTs and the allowance, 21. The storage's twelve slots less its six keys,
/// and two more, are 8.
#[test]
fn the_caps_are_refused_over_a_storage_whose_watermarks_are_not_the_plans() {
    let plan = planned(&six_keys()).expect("the configuration plans");
    let unwatched = storage_watched(|_| None);
    let words = "the storage answers no maintenance watermarks".to_owned();
    assert_eq!(plan.owner(&unwatched), Err(words));
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    assert!(plan.owner(&storage).is_ok());
    let wider = Plan {
        marks: VolumeWatermarks {
            retired_units: 15,
            ..plan.marks
        },
        ..plan.clone()
    };
    let words = "the storage holds other maintenance watermarks than the plan's: \
        VolumeWatermarks { low_units: 21, min_free_slots: 8, retired_units: 10 } against \
        VolumeWatermarks { low_units: 21, min_free_slots: 8, retired_units: 15 }";
    assert_eq!(wider.owner(&storage), Err(words.to_owned()));
}
