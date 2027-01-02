//! The plan over a configuration built in place: its storage initializes on a heap platform and passes the
//! serving gate's shape, each refusal names the keys its constructor or the plan's own arithmetic was handed,
//! the vetting step compares a volume record's layout with the plan's, and an owner started from the plan's
//! values under the serving gate takes PUTs past its fill records and its key count, keeps an object of the
//! largest size at rest, names a checkpoint under the plan's capture policy and restarts warm behind a power
//! cut under its own plan.

use std::cell::{Cell, RefCell};
use std::net::Ipv4Addr;
use std::num::{NonZeroU16, NonZeroU32};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::task::Poll;
use std::thread::Scope;
use std::time::{Duration, Instant};

use super::{
    BUDGET, COVERAGE_SHARE, Hosted, INTERVALS, Plan, PutConfig, RECEIVE, Reader, Refused, SUFFIX,
    SUFFIX_SMALL, Shaped, TICK, checking, coverage_ceiling, free_slots, lowered, receive,
    recovery_cpus, recovery_cpus_below,
};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::volume_record;
use crate::failover::reconcile::{ReconcileError, Reconciler, StandbyGate};
use crate::failover::records::{
    Ancestry, CodecError, CoveragePage, ERA, Host, Layout, MAX_ROOT_UNIT, NamedCheckpoint,
    Namespace, Reach, Record, ShardRecord, Suffix, UNIT_ENTRIES, VolumeRecord, delta_blocks,
};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::FENCE_ROUNDS;
use crate::failover::single_reach::tests::{created, first_generation, single};
use crate::host::config::{
    Client as Peer, ClockSource, Config, ENGINE_BYTES, RESERVATION_COMMANDS,
};
use crate::host::duties::{Composes, Duties, Filed, Periods, Records};
use crate::host::fencer::{Admitted, Fencer};
use crate::host::fencer_tests::{Driving, connected, shared_table};
use crate::host::incarnation::{PassShape, Serving};
use crate::host::lane::tests::{SharedLog, landed};
use crate::host::lane::{Lane, Plane};
use crate::host::recover::{Role, Sources, Tenure, recover};
use crate::host::recover_reach_tests::{self, compared, mapped, recovered_clocked};
use crate::host::recover_tests::{self, fresh_own, inputs, reached_over};
use crate::host::renewal::Renewal;
use crate::host::serve::loop_tests::{ROUND_US, end_second_use, end_use, journal_units};
use crate::host::serve::tests::{Wire, inline, unread};
use crate::host::serve::{Attachment, Endpoint, Served, bring_up, serve};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Rerun};
use crate::index::KeyHasher;
use crate::native::mock::{self, MockPort};
use crate::native::{
    Burst, EnaPort, Link, PacketMempool, SOURCE_PORTS, Station, Wire as Addressing,
};
use crate::net::link::{Faults, LinkEnd, Net, network};
use crate::net::owner_tests::{
    CROWD, Mux, OWNER, crowd_entries, sourced_client, sourced_client_of,
};
use crate::net::{
    Client, Datagrams, FRAGMENT_LEN, FragmentGeometry, Keys, Outcome as Fetched, Owner, PacketPool,
    PrepareRefused, Releases, RequestId, Status, UploadOutcome,
};
use crate::storage::checkpoint::{Checkpoint, Cut, SlotReader, SuffixBounds, encode};
use crate::storage::device::identify_fixture::{
    Fields, HDD_8061, HDD_CD02, NVME_CD01, facts_sized,
};
use crate::storage::device::sim::{
    Captured, Event, Fault, Media, Mode, QuiesceMode, SCRIPT, SimConfig, SimControl, SimDisk,
    Stage, StatusForm, media, sim_attached,
};
use crate::storage::device::{
    DeviceAcceptance, DeviceStatus, Operation, assume_label, assume_supplies,
};
use crate::storage::gate_fixture::{Control, OwnerClock, Strategy, reserving_as};
use crate::storage::owner_fixture::{
    LENT, UNPLACED, set_clock, storage_watched, storage_watched_over,
};
use crate::storage::page_coverage::{Coverage, ENTRY_LEN, Fencing, page_len, page_of};
use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{Arm, AsProvisioner, MemLog, Shared, SimStore};
use crate::storage::store::{
    Client as StoreClient, ITEM_LIMIT, Item, Key, Outcome, Store, StoreError, Unavailable, Version,
    WatermarkLog, Write,
};
use crate::storage::store_tests::{client, record as store_record};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{MEDIA, arena_with, attached, facts_for, fenced};
use crate::storage::warm_sim::{carrying, object_key};
use crate::storage::{
    AttachError, AttachFacts, AttachShape, BufferArena, BufferConfig, CacheVersion, CaptureEntry,
    CapturePolicy, CpuSet, Crc32c, Disk, EngineBudget, ExtentLocator, IO_UNIT, LoadLimits,
    LoadRefusal, MetadataOutcome, PoolKind, REPORT_SERVICE_US, Readiness, ReservationLimits, Rest,
    SMALL_UNITS, ServingAuthority, ShapeMember, ShapeRefusal, Storage, Volume as Attached,
    VolumeWatermarks, WarmSource,
};

impl Plan {
    /// The time ceiling that every plan gives an owner's capture policy, for the gated hardware tests.
    pub(crate) const CAPTURE_CEILING_NS: u64 = super::CAPTURE_CEILING_NS;
}

/// The lab configuration of the plan's cases, built by the constructors the owner binary's loader calls, with the
/// values of the owner binary's lab configuration: its largest object fills one extent with its metadata, since
/// the plan's storage holds objects of one extent. An extent's payload is 62 units of 4 KiB, 253,952 bytes, and
/// the object's metadata takes 64 of them.
pub(in crate::host) fn configured() -> Config {
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 200_000).unwrap();
    let bounds = Bounds::new(8, 3, 10_000_000, 100_000, 90_000, 1_000).unwrap();
    let periods = Periods::new(&bounds, 50_000, 1_000_000, (5_000, 6_000)).unwrap();
    let client = |principal, address: &str| Peer {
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
        object_bytes: 253_888,
        engine_bytes: ENGINE_BYTES,
        engine_absent: false,
        clock: ClockSource::Fixture,
        store_call_us: 0,
        volume_iops: None,
        volume_bytes_per_sec: None,
        owners: 1,
        attachment: InstanceId::new("i-0123456789abcdef0").unwrap(),
    }
}

pub(crate) fn shared_by(owners: u8) -> Config {
    Config {
        owners,
        ..configured()
    }
}

/// The device kind that `word` names and the attach shape of [`configured`]'s plan over its mapped device.
pub(crate) fn planned_shape(word: &str) -> (DeviceKind, AttachShape) {
    let kind = DeviceKind::parse(word).expect("a kind of the product");
    let plan = Plan::of(&configured(), cpus(), Some(&mapped(kind)));
    let shape = plan.expect("the configuration plans").shaped().shape;
    (kind, shape)
}

/// What an owner's start answers [`configured`] where its volume states `rates`, the operations and the bytes of
/// a second, over the mapped device of the kind that `word` names: the refusal's text, or `None` where the
/// start plans it.
pub(crate) fn start_refusal(word: &str, (operations, bytes): (u64, u64)) -> Option<String> {
    let kind = DeviceKind::parse(word).expect("a kind of the product");
    let config = Config {
        volume_iops: Some(operations),
        volume_bytes_per_sec: Some(bytes),
        ..configured()
    };
    let start = Plan::starting(&config, cpus(), Some(&mapped(kind)));
    start.err().map(|refused| refused.to_string())
}

pub(crate) fn planned_suffix(word: &str) -> SuffixBounds {
    let kind = DeviceKind::parse(word).expect("a kind of the product");
    let plan = Plan::of(&configured(), cpus(), Some(&mapped(kind)));
    plan.expect("the configuration plans").suffix
}

pub(crate) fn planned_pace(word: &str) -> [u64; 4] {
    let kind = DeviceKind::parse(word).expect("a kind of the product");
    let plan = Plan::of(&configured(), cpus(), Some(&mapped(kind)));
    let plan = plan.expect("the configuration plans");
    let io = plan.storage.volume().recovery.io;
    [
        plan.capture.paced_unit_ns,
        plan.capture.fast_unit_ns,
        io.bytes,
        io.interval,
    ]
}

/// The recovery CPUs the cases plan with: two CPUs that the thread may run on, the same pair at each call of the thread.
/// The threads take the pairs of the permitted set in turn, so the warm loads of cases that run at once stand on
/// processors apart where the set holds several pairs. No case starts a thread of the helper pool.
pub(crate) fn cpus() -> CpuSet {
    static THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    thread_local! {
        static TURN: usize = THREADS.fetch_add(1, Ordering::Relaxed);
    }
    let permitted: Vec<usize> = (CpuSet::current()
        .expect("the thread's affinity mask")
        .cpus())
    .collect();
    let pairs = permitted.len() / 2;
    let pair = match pairs {
        0 => &[1, 2][..],
        _ => &permitted[2 * (TURN.with(|turn| *turn) % pairs)..][..2],
    };
    CpuSet::from_cpus(pair).expect("two CPUs inside the set's width")
}

fn planned(config: &Config) -> Result<Plan, Refused> {
    Plan::of(config, cpus(), None).map(AskedTwice::paced)
}

/// The lab configuration's plan: a layout of four checkpoint slots whose prefix is a whole number of root
/// units, a storage that initializes with its index on a
/// heap platform inside its engine budget, and a dataplane configuration whose arena validates and holds the
/// configuration's port and clients.
#[test]
fn the_plan_of_the_lab_configuration_initializes_its_storage_and_validates_its_arena() {
    let config = configured();
    let plan = planned(&config).expect("the lab configuration plans");
    let layout = plan.layout();
    assert_eq!(layout.entries, 1024 + 64 + 68);
    assert_eq!(layout.units % (MAX_ROOT_UNIT / IO_UNIT as u64), 0);
    assert!(layout.units * (IO_UNIT as u64) < config.volume_bytes);
    assert_eq!(plan.index.shards()[0].visible, 1156);
    assert_eq!(plan.storage.volume().slot_count, 1156);
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    // The storage carries no sequence arena, which the duties require of a tenure that captures.
    assert!(!storage.has_sequence_arena());
    let marks = storage.floor_terms().and_then(|terms| terms.marks);
    assert_eq!(marks.map(|marks| marks.min_free_slots), Some(132));
    let owner = plan.owner(&storage);
    let owner = owner.expect("the plan's caps over its own storage");
    assert!(storage.maintain_minimum() > 0);
    assert_eq!(plan.shaped().maintain, 4, "the row of `ebs`");
    assert!(
        !owner.maintain_by_marks,
        "the row of `ebs` takes its most in every call, also of a volume with room"
    );
    assert_eq!(
        owner.maintain_work,
        4 * storage.maintain_minimum(),
        "the caps fund a turn with the row's multiple of the storage's least"
    );
    let mut single = plan.clone();
    single.shaped.maintain = 1;
    let funded = single.owner(&storage).expect("the caps of a row of one");
    assert_eq!(
        funded.maintain_work,
        storage.maintain_minimum(),
        "caps that took four times the least whatever the shape states would fund four under a row of one"
    );
    drop(storage);
    let dataplane = plan.dataplane();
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
    // The endpoint's start requires the receive pool's control reserve to hold the batch and the port's receive
    // ring. The reserve check budgets 512 buffers for the ring.
    assert_eq!((dataplane.receive, dataplane.reserve), (1024, 600));
    assert!(512 + owner.batch <= dataplane.reserve);
    let shares = (owner.caps.slots, owner.peer_requests, owner.request_slots);
    assert_eq!((shares, owner.common_gets), ((8, 4, 12), 4));
    let put = owner.put;
    assert_eq!((put.puts, put.peer_puts), (4, 2), "the PUT caps");
    assert_eq!(
        (
            owner.peer_put_reserve,
            owner.serve.slots,
            owner.serve.replies
        ),
        (2, 8, 12),
        "a peer's GETs leave its PUTs their two places"
    );
    let follow = owner.follow;
    let followers = (
        follow.followers,
        follow.fill_followers,
        follow.peer_followers,
    );
    assert_eq!(followers, (8, 2, 6), "a follower place for each GET place");
    let per_poll = (owner.caps.window, put.window, owner.batch);
    assert_eq!(
        per_poll,
        (32, 16, 16),
        "a GET's window, a PUT's and the batch"
    );
    assert_eq!(
        put.copy_bytes, 139_264,
        "a turn's copy budget holds the 16 fragments of 8,192 bytes that its batch admits and one more"
    );
    let older = crate::net::Caps {
        slots: 4,
        window: 4,
    };
    assert_eq!(owner.caps.meet(older).window, 4, "the lesser window");
    assert_eq!(plan.index.fills(), [4], "a fill record for each PUT");
    let staged = (dataplane.receive - dataplane.reserve, put.puts * put.window);
    assert_eq!(staged, (424, 64), "the data buffers and the PUT windows");
    // The owner's fills take a PUT's fragments as device references where the data buffers hold 32 packets for
    // each PUT of the cap, 128 here, and the record's chunk is a fragment's 8,192 bytes.
    assert!(
        put.lends(424, 8192),
        "the data buffers hold each PUT's packets"
    );
    assert!(put.lends(128, 8192) && !put.lends(127, 8192) && !put.lends(424, 4096));
    let writes = arena.pool(PoolKind::ReceiveWrite).count;
    assert_eq!(writes, 8, "a buffer for each fill record and one more");
    let chained = (1 + crate::net::MAX_PAYLOAD_SLICES) * dataplane.batch;
    let headers = arena.pool(PoolKind::PacketHeader).count;
    assert_eq!((chained, headers, dataplane.descriptors), (48, 512, 256));
    let shape = (layout.slots, layout.slot_units, layout.units);
    assert_eq!(shape, (4, 30, 4228));
    assert_eq!(delta_blocks(&layout), 4099);
    // The duties open a tenure's suffix only under bounded limits and a step that the delta region holds.
    assert!(SUFFIX.limits.bounded() && (1..=4099).contains(&SUFFIX.step));
    // The records' own rule for a volume the control plane creates admits the layout on the configuration's
    // volume of 2^18 units.
    assert_eq!(layout.check_created_on(1 << 18), Ok(()));
}

#[test]
fn the_plan_s_inputs_state_its_storage_s_limits_on_ebs_and_none_where_the_unit_selects_the_encoding()
 {
    use crate::failover::takeover::tests::{c_host, holder_of};
    use crate::storage::device::BlockWrite;
    let config = configured();
    let plan = planned(&config).expect("the lab configuration plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    let shard = crate::storage::store_tests::shard();
    let on = |kind| plan.inputs(shard, holder_of(c_host()), (&storage, Some(&mapped(kind))));
    let inputs = on(DeviceKind::Ebs).expect("the configuration's limits agree with its bounds");
    assert_eq!(
        (inputs.bounds(), inputs.limits()),
        (config.bounds, config.limits)
    );
    let stated = inputs.stated().expect("a start on `ebs` states its limits");
    assert_eq!(
        (
            stated.slots.get(),
            stated.payload_units.get(),
            stated.largest_units.get(),
            stated.encoding,
            stated.admitted
        ),
        (1_156, (1 << 18) - 4_228, 63, BlockWrite::Atomic, false),
        "1,024 keys, 64 spare slots and 68 above them, the volume's 2^18 units behind a prefix of 4,228, and the 63 units an \
         object of the largest size charges"
    );
    assert_eq!(Some(stated), storage.stated_limits(BlockWrite::Atomic));
    let unmapped = plan.inputs(shard, holder_of(c_host()), (&storage, None));
    assert_eq!(unmapped.map(|inputs| inputs.stated()), Some(Some(stated)));
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let stated = on(kind).map(|inputs| inputs.stated());
        assert_eq!(stated, Some(None), "{kind:?}");
    }
}

#[test]
fn a_rated_plan_takes_its_slots_shares_fill_records_rights_leases_marks_and_pools_from_the_one_shape()
 {
    let config = Config {
        volume_iops: Some(64_000),
        ..configured()
    };
    let plan = planned(&config).expect("the rated lab configuration plans");
    let shaped = plan.shaped();
    let members = (
        shaped.shape.table_depth,
        shaped.shape.read_ops,
        shaped.shape.read_commands,
    );
    assert_eq!(members, (192, 128, 128));
    assert_eq!((shaped.write_commands, shaped.open_writes), (61, 32));
    assert_eq!((shaped.gets, shaped.puts), (128, 32));
    assert_eq!((plan.depth(), plan.spdk().queue_depth), (192, 192));
    assert_eq!(plan.grant().operations, Some(64_000));
    // A poll's two bursts are the table's 192, where the plan of no stated rate keeps 8.
    let tick = plan.tick();
    assert_eq!((tick.submit_burst, tick.terminal_burst), (192, 192));
    assert_eq!(planned(&configured()).map(|plan| plan.tick()), Ok(TICK));
    let volume = plan.storage.volume();
    assert_eq!(
        (volume.read_ops, volume.read_commands, volume.read_ahead),
        (128, 128, 0)
    );
    assert_eq!(
        (plan.storage.lease_limit(), plan.storage.object_rights()),
        (336, 161)
    );
    let marks = volume.maintenance.expect("the plan's watermarks");
    assert_eq!(plan.storage.largest_geometry().total_units(), 63);
    assert_eq!(
        (marks.apart_units, marks.retired_units, marks.min_free_slots),
        (10_143, 4_033 + 1_638, 132)
    );
    assert_eq!(plan.index.fills(), [32], "a fill record for each PUT");
    let storage = plan
        .storage(TestPlatform::heap(4096))
        .expect("the storage initializes");
    let owner = plan
        .owner(&storage)
        .expect("the plan's caps over its own storage");
    let shares = (owner.caps.slots, owner.peer_requests, owner.request_slots);
    assert_eq!((shares, owner.common_gets), ((112, 48, 160), 64));
    assert_eq!(
        (owner.put.puts, owner.put.peer_puts, owner.peer_put_reserve),
        (32, 16, 16)
    );
    assert_eq!((owner.serve.slots, owner.serve.replies), (112, 160));
    let follow = owner.follow;
    assert_eq!((follow.followers, follow.peer_followers), (128, 96));
    let dataplane = plan.dataplane();
    let arena = dataplane.arena.validate().expect("the arena validates");
    let pool = |kind| (arena.pool(kind).count, arena.pool(kind).buffer_len);
    assert_eq!(pool(PoolKind::ReadResponse), (256, 262_144));
    assert_eq!(pool(PoolKind::ReceiveWrite), (96, 262_144));
    assert_eq!(pool(PoolKind::PacketReceive), (1_624, 16_384));
    assert_eq!((plan.receive(), dataplane.reserve), (1_624, 600));
    assert_eq!(
        plan.receive() - dataplane.reserve,
        32 * 32,
        "each of the 32 uploads lends a packet for each of the 32 fragments of the largest record"
    );
    assert!(
        owner.put.lends(32 * 32, 8192) && !owner.put.lends(32 * 32 - 1, 8192),
        "the owner lends over these packets, and over one fewer it lends none"
    );
    // One client holds every GET place and half the PUTs.
    let mut alone = config.clone();
    alone.clients.truncate(1);
    alone.put.truncate(1);
    let alone = planned(&alone).expect("one client").owner;
    let held = (alone.peer_requests, alone.common_gets, alone.caps.slots);
    assert_eq!(held, (128 + 16, 0, 144));
}

/// A volume's layout is one at every grant: the plan of a configuration with no rate, of the same keys under
/// four stated rates whose tables are 192, 166, 22 and 16, each hold the layout of the first, and each admits
/// the volume record that the first one's volume was created with. No plan reads the driver's queue, so the
/// layout is the same over every driver too. So a volume that an owner of the `ebs` shape formatted starts
/// under every one of them, and none is formatted again. A plan whose entries followed its PUTs or its
/// request slots would hold another layout under each.
#[test]
fn the_layout_of_a_volume_is_one_at_every_grant_and_its_record_is_admitted_under_each() {
    let unrated = configured();
    let first = planned(&unrated).expect("the lab configuration plans");
    let rated = |operations, bytes| Config {
        volume_iops: Some(operations),
        volume_bytes_per_sec: bytes,
        ..configured()
    };
    let plans = [
        (rated(64_000, None), 192),
        (rated(27_700, None), 166),
        (rated(4_000, Some(125 << 20)), 22),
        (rated(356, None), 16),
    ];
    let record = VolumeRecord {
        layout: first.layout(),
        ..volume_record()
    };
    let shard = fresh_tests::shard_record(0);
    assert_eq!(first.vet(&record, &shard), Ok(()));
    for (config, depth) in &plans {
        let plan = planned(config).expect("a stated rate plans");
        assert_eq!(plan.depth(), *depth);
        assert_eq!(plan.layout(), first.layout(), "a table of {depth}");
        assert_eq!(plan.vet(&record, &shard), Ok(()), "a table of {depth}");
        let slots = (
            plan.storage.volume().slot_count,
            plan.index.shards()[0].visible,
        );
        assert_eq!(slots, (1156, 1156), "a table of {depth}");
    }
}

/// A rate the volume states under the kind's table is refused with the keys of the rate and of the Report
/// deadline, in the plan's words with both numbers: 100 operations a second end 4 commands in the 45 ms that
/// half of 100 ms leaves beside a Report's own service, under the 16 of the `ebs` table. The plan plans no
/// table below the kind's and raises no bound to it: 356 operations a second are the least that plan, and 355
/// end 15 commands.
#[test]
fn a_rate_whose_bound_is_under_the_kind_s_table_is_refused_with_the_rate_s_keys_and_both_numbers() {
    let slow = Config {
        volume_iops: Some(100),
        ..configured()
    };
    let (keys, words) = refusal(&slow);
    assert_eq!(
        keys,
        ["volume_iops", "volume_bytes_per_sec", "report_deadline_us"]
    );
    assert_eq!(
        words,
        "the rate stated of the volume ends 4 commands in half the Report deadline of 100000 microseconds \
         less the 5000 of a Report's own service, under the 16 commands of the kind's table: a Report behind \
         a full table would pass half its deadline, the rule's target, so the plan raises the table to no \
         such rate; state the rate the volume is provisioned for, or state none and plan the kind's table"
    );
    let stating = |operations| Config {
        volume_iops: Some(operations),
        ..configured()
    };
    assert_eq!(planned(&stating(356)).map(|plan| plan.depth()), Ok(16));
    let (_, under) = refusal(&stating(355));
    assert!(
        under.starts_with("the rate stated of the volume ends 15 commands in half"),
        "{under}"
    );
}

#[test]
fn a_plan_of_2_048_slots_holds_them_in_one_shard_with_the_bytes_and_the_layout_of_that_limit() {
    use crate::index::{ShardGeometry, shard_room};
    let sizing = Config {
        keys_max: 2048 - 64 - 120,
        ..configured()
    };
    let plan = planned(&sizing).expect("the sizing plans");
    assert_eq!(shard_room(2048, 1), 2048);
    let shard = ShardGeometry {
        visible: 2048,
        base: 512,
        overflow: 147,
        physical: 9226,
        extent: 90_112,
    };
    assert_eq!(plan.index.shards(), [shard]);
    let inventory = plan.index.inventory();
    let bytes = (
        inventory.shard_bytes,
        inventory.mapping_bytes,
        inventory.geometry_bytes,
        inventory.total,
    );
    assert_eq!(bytes, (90_112, 94_208, 64, 94_632));
    let layout = crate::failover::records::Layout {
        units: 7672,
        slots: 4,
        slot_units: 51,
        entries: 2048,
    };
    assert_eq!(plan.layout(), layout);
    let charges = crate::storage::StorageCharges::of(&plan.storage, Some(&plan.index));
    let charges = charges.expect("the plan's charges");
    let charged = (
        charges.root,
        charges.control,
        charges.index,
        charges.startup,
    );
    assert_eq!(charged, (4096, 325_576 + 2048 * 184, 94_632, 1024));
    assert_eq!(charges.total(), Some(425_328 + 2048 * 184));
}

/// The serving gate admits the lab configuration's plan: its storage, its arena and its command table's depth
/// hold the attach shape every serving gate compares, over a device that grants 16 queued commands of 256 KiB.
#[test]
fn the_serving_gate_admits_the_shape_of_the_lab_configurations_plan() {
    let plan = planned(&configured()).expect("the lab configuration plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    let arena = arena_of(&plan);
    let (disk, _control) = attached(SimConfig {
        seed: 7,
        capacity: MEDIA,
        queue_depth: 16,
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    });
    let admitted = HostGate::serving()
        .admit(&storage, &arena, &disk, plan.depth(), &plan.grant())
        .map(drop);
    assert_eq!(admitted, Ok(()));
}

/// The bytes of the journal's queue in a warm start's terms: one unit for each block of the plan's queue bound.
fn queue_bytes(plan: &Plan) -> usize {
    plan.suffix.limits.queue_blocks * IO_UNIT
}

fn planned_on(config: &Config, kind: DeviceKind) -> Result<Plan, Refused> {
    Plan::of(config, cpus(), Some(&mapped(kind))).map(AskedTwice::paced)
}

#[test]
fn the_plan_of_a_local_nvme_disk_holds_the_data_buffers_its_puts_lend_from() {
    let plan = planned_on(&configured(), DeviceKind::Nvme).expect("the configuration plans");
    let dataplane = plan.dataplane();
    let data = plan.receive() - dataplane.reserve;
    assert_eq!(
        (dataplane.receive, dataplane.reserve),
        (2 * 1_024, 1_024 + 32),
        "the buffers of a receive ring of 1,024, and a batch beside the ring"
    );
    let put = plan.owner.put;
    assert!(
        put.puts * put.window <= 1_024,
        "the fragments granted at once lie in the ring"
    );
    assert!(
        put.lent_packets() <= u64::from(data) && put.lends(data, 8192),
        "{data} data buffers for {} PUTs",
        put.puts
    );
}

#[test]
fn the_plan_of_a_rotating_disk_holds_a_window_of_data_buffers_for_each_put_and_lends_none() {
    let rotating = planned_on(&configured(), DeviceKind::Hdd).expect("the configuration plans");
    let joining = Shaped {
        puts: 32,
        ..rotating.shaped()
    };
    assert!(joining.shape.write_join > 0, "the volume joins its writes");
    let pool = |kind, plan: &Plan, shaped: &Shaped| {
        receive(
            shaped,
            &plan.grant(),
            &AttachShape::facts(kind),
            plan.owner.put.window,
        )
    };
    let joined = pool(DeviceKind::Hdd, &rotating, &joining);
    assert_eq!(
        (super::WINDOW, joined, RECEIVE.1),
        (16, 1_112, 600),
        "a window of data buffers for each of 32 PUTs beside the reserve"
    );
    let data = joined - RECEIVE.1;
    let put = PutConfig {
        puts: 32,
        ..rotating.owner.put
    };
    assert!(
        !put.lends(data, 8192),
        "an owner over {data} data buffers lends none of its 32 PUTs' fragments"
    );
    let local = planned_on(&configured(), DeviceKind::Nvme).expect("the configuration plans");
    let lending = Shaped {
        puts: 32,
        ..local.shaped()
    };
    assert_eq!(
        (
            lending.shape.write_join,
            pool(DeviceKind::Nvme, &local, &lending)
        ),
        (131_072, 1_056 + 32 * 32),
        "a whole body of data buffers for each of 32 PUTs beside the reserve"
    );
}

/// With only large PUTs, the EBS receive pool holds max(1,024, 600 + 32 * PUT count) buffers: 600 for the reserve and 32 per PUT for lending.
#[test]
fn the_plan_of_an_ebs_volume_holds_the_data_buffers_its_large_puts_lend_from() {
    let plan = planned_on(&configured(), DeviceKind::Ebs).expect("the configuration plans");
    assert!(
        plan.shaped().shape.write_join > 0,
        "the volume joins its writes"
    );
    let dataplane = plan.dataplane();
    let data = plan.receive() - dataplane.reserve;
    let put = plan.owner.put;
    let large = u64::from(put.puts - put.small_puts);
    assert!(
        32 * large + 2 * u64::from(put.small_puts) <= u64::from(data)
            && put.lends(data, 8192)
            && plan.lends(),
        "{data} data buffers for {large} large PUTs and {} small ones",
        put.small_puts
    );
    let counts = [4, 23, 32, 48].map(|puts| {
        let shaped = Shaped {
            write_buffers: 2 * puts,
            small_puts: 0,
            ..plan.shaped()
        };
        let grant = crate::storage::HostGrant {
            free_slots: Some(2 * puts),
            ..plan.grant()
        };
        receive(
            &shaped,
            &grant,
            &AttachShape::facts(DeviceKind::Ebs),
            super::WINDOW,
        )
    });
    assert_eq!(
        counts,
        [1_024, 1_336, 1_624, 2_136],
        "the pool where the write buffers and the free slots back 4, 23, 32 and 48 large PUTs"
    );
}

#[test]
fn a_plan_names_the_nodes_of_its_owner_s_thread_and_of_its_checks_where_they_differ() {
    let set = |cpus: &[usize]| CpuSet::from_cpus(cpus).expect("CPUs inside the set's width");
    let node_of = |cpu: u32| (cpu < 12).then_some(cpu / 6);
    let said = |recovery: &[usize], kind: DeviceKind, owner: Option<u32>| {
        let plan = Plan::of(&configured(), set(recovery), Some(&mapped(kind)));
        let plan = plan.expect("the lab configuration plans");
        plan.body_checks_apart(owner, node_of)
    };
    let nvme = DeviceKind::Nvme;
    let both = "body checks: the owner's thread stands on node 0, and its checks on CPU 9 of node 1, CPU 11 \
                of node 1";
    assert_eq!(said(&[1, 9, 11], nvme, Some(0)).as_deref(), Some(both));
    let one = "body checks: the owner's thread stands on node 0, and its checks on CPU 9 of node 1";
    assert_eq!(said(&[1, 5, 9], nvme, Some(0)).as_deref(), Some(one));
    assert_eq!(
        said(&[1, 9, 11], nvme, Some(1)),
        None,
        "one node holds all three"
    );
    assert_eq!(
        said(&[1, 9, 11], nvme, None),
        None,
        "no node is known for the owner"
    );
    assert_eq!(
        said(&[1, 14, 15], nvme, Some(0)),
        None,
        "no node is known for the checks"
    );
    assert_eq!(
        said(&[1, 9, 11], DeviceKind::Ebs, Some(0)),
        None,
        "no checking thread"
    );
}

#[test]
fn a_plan_takes_the_body_check_cpus_its_volume_asks_out_of_the_recovery_set_and_says_what_it_lacks()
{
    let set = |cpus: &[usize]| CpuSet::from_cpus(cpus).expect("CPUs inside the set's width");
    let planned = |recovery: &[usize], kind: Option<DeviceKind>| {
        let entry = kind.map(mapped);
        let plan = Plan::of(&configured(), set(recovery), entry.as_ref());
        let plan = plan.expect("the lab configuration plans");
        let left: Vec<usize> = plan.storage.volume().recovery.cpus.cpus().collect();
        let lacks = plan.body_check_shortfall();
        (plan.body_check_cpus().to_vec(), left, lacks)
    };
    let nvme = Some(DeviceKind::Nvme);
    assert_eq!(
        planned(&[3, 5, 9, 11, 13], nvme),
        (vec![9, 11, 13], vec![3, 5], None)
    );
    assert_eq!(
        planned(&[3, 5, 9, 11], nvme),
        (vec![5, 9, 11], vec![3], None)
    );
    let (checks, left, lacks) = planned(&[3, 5, 9], nvme);
    assert_eq!((checks, left), (vec![5, 9], vec![3]));
    assert_eq!(
        lacks.expect("two threads of three"),
        "body checks: 2 of 3 threads: the CPUs free for them beside the owner's own and one for its recovery helpers \
         number 2, so a fill's last verdict comes later"
    );
    let (checks, left, lacks) = planned(&[3, 5], nvme);
    assert_eq!((checks, left), (vec![5], vec![3]));
    let lacks = lacks.expect("one thread of three");
    assert!(lacks.starts_with("body checks: 1 of 3 threads"), "{lacks}");
    let (checks, left, lacks) = planned(&[3], nvme);
    assert_eq!((checks, left), (vec![], vec![3]));
    let lacks = lacks.expect("no thread of three");
    assert!(lacks.starts_with("body checks: 0 of 3 threads"), "{lacks}");
    for other in [None, Some(DeviceKind::Ebs), Some(DeviceKind::Hdd)] {
        assert_eq!(
            planned(&[3, 5, 9], other),
            (vec![], vec![3, 5, 9], None),
            "{other:?}"
        );
    }
    let stated_at = |recovery: &[usize], operations: u64, bytes: u64| {
        let rated = Config {
            volume_iops: Some(operations),
            volume_bytes_per_sec: Some(bytes),
            ..configured()
        };
        let entry = mapped(DeviceKind::Ebs);
        let plan = Plan::starting(&rated, set(recovery), Some(&entry)).expect("the rates plan");
        let left: Vec<usize> = plan.storage.volume().recovery.cpus.cpus().collect();
        let lacks = plan.body_check_shortfall();
        (plan.body_check_cpus().to_vec(), left, lacks)
    };
    let stated = |recovery: &[usize], bytes: u64| stated_at(recovery, 256_000, bytes);
    let most = 4_194_304_000;
    let bound = AttachShape::BODY_CHECK_OPERATIONS;
    for (operations, checks) in [
        (16_000, vec![]),
        (55_000, vec![]),
        (bound - 1, vec![]),
        (bound, vec![9]),
        (256_000, vec![9]),
    ] {
        let (asked, _, lacks) = stated_at(&[3, 5, 9], operations, most);
        assert_eq!(
            (asked, lacks),
            (checks, None),
            "{operations} operations a second"
        );
    }
    assert_eq!(stated(&[3, 5, 9], most), (vec![9], vec![3, 5], None));
    assert_eq!(stated(&[3, 5], most), (vec![5], vec![3], None));
    assert_eq!(
        stated(&[3, 5, 9], 2_980_000_000),
        (vec![], vec![3, 5, 9], None),
        "a rate the owner's thread carries with its checks"
    );
    assert_eq!(
        stated(&[3, 5, 9], 2_980_000_001),
        (vec![9], vec![3, 5], None)
    );
    let (checks, left, lacks) = stated(&[3], most);
    assert_eq!((checks, left), (vec![], vec![3]));
    let lacks = lacks.expect("no thread of one");
    assert!(lacks.starts_with("body checks: 0 of 1 threads"), "{lacks}");
    let least = Config {
        volume_iops: Some(bound),
        volume_bytes_per_sec: Some(most),
        ..configured()
    };
    let entry = mapped(DeviceKind::Ebs);
    let plan = Plan::starting(&least, set(&[3, 5, 9]), Some(&entry)).expect("the rates plan");
    assert_eq!(
        plan.body_checkers(),
        1,
        "a volume at the bound asks its thread"
    );
    let unseated = plan.seated(set(&[3, 5, 9]), (&[], None), None);
    let unseated = unseated.expect("a seat with no check CPU");
    assert!(unseated.body_check_cpus().is_empty());
    let lacks = unseated.body_check_shortfall().expect("no thread of one");
    assert!(
        lacks.starts_with("body checks: 0 of 1 threads: "),
        "{lacks}"
    );
    let two = |recovery: &[usize]| {
        let (left, checks) = checking(set(recovery), 2);
        (checks.cpus, left.cpus().collect::<Vec<usize>>())
    };
    assert_eq!(two(&[3, 5, 9, 11]), (vec![9, 11], vec![3, 5]));
    assert_eq!(two(&[3, 5, 9]), (vec![5, 9], vec![3]));
    assert_eq!(two(&[3, 5]), (vec![5], vec![3]));
    assert_eq!(two(&[3]), (vec![], vec![3]));
    assert_eq!(two(&[]), (vec![], vec![]));
    let seated = |checks: &[usize], shares: Option<&str>| {
        let entry = mapped(DeviceKind::Nvme);
        let plan = Plan::of(&configured(), set(&[3, 5, 9, 11]), Some(&entry));
        let plan = plan.expect("the lab configuration plans");
        let plan = plan.seated(set(&[3, 5, 9, 11]), (checks, shares), None)?;
        let left: Vec<usize> = plan.storage.volume().recovery.cpus.cpus().collect();
        let lacks = plan.body_check_shortfall();
        Ok::<_, String>((plan.body_check_cpus().to_vec(), left, lacks))
    };
    assert_eq!(
        seated(&[5, 9, 11], None),
        Ok((vec![5, 9, 11], vec![3], None)),
        "a seated plan that chooses its own check CPUs names 5, 9 and 11 as well"
    );
    let few = "body checks: 1 of 3 threads: the CPUs free for them beside the owner's own and one for \
               its recovery helpers number 1, so a fill's last verdict comes later";
    assert_eq!(
        seated(&[9], None),
        Ok((vec![9], vec![3, 5, 11], Some(few.to_owned())))
    );
    let shared = "body checks: 0 of 3 threads on CPUs of their own: one thread runs on CPU 9, which the \
                  check file of /etc/kestrike-owner/a.conf names as well";
    assert_eq!(
        seated(&[9], Some("/etc/kestrike-owner/a.conf")),
        Ok((vec![9], vec![3, 5, 11], Some(shared.to_owned())))
    );
    let (checks, left, lacks) = seated(&[], None).expect("a seat with no check CPU");
    assert_eq!((checks, left), (vec![], vec![3, 5, 9, 11]));
    let lacks = lacks.expect("no thread of three");
    assert!(
        lacks.starts_with("body checks: 0 of 3 threads: "),
        "{lacks}"
    );
    assert_eq!(
        seated(&[3, 5, 9, 11], None),
        Err("the seat names 4 body-check CPUs and the plan asks 3".to_owned())
    );
    let plan = planned_on(&configured(), DeviceKind::Nvme).expect("the lab configuration plans");
    assert_eq!(
        plan.body_checks(),
        23 * 32,
        "23 PUT records of a window of 32"
    );
}

/// Tests use `laid` as an independent reference for the layout of `keys + 64` entries.
fn laid(keys: u64, most: u64) -> Layout {
    formed(keys, keys + 64, most)
}

/// Tests use `topped` as an independent reference for `Plan::layout`.
fn topped(keys: u64, most: u64) -> Layout {
    formed(keys, keys + 64 + ((keys + 64) / 16).min(7_016), most)
}

pub(super) fn standing(config: &Config) -> Result<Plan, Refused> {
    let by = |layout: Layout| recorded_on(config, None, &layout);
    let plan = by(topped(config.keys_max, 16_384));
    let plan = plan.or_else(|_| by(laid(config.keys_max, 16_384)));
    plan.map(AskedTwice::paced)
}

fn formed(keys: u64, entries: u64, most: u64) -> Layout {
    let slot = entries.div_ceil(41) + 1;
    Layout {
        units: (9 + 4 * slot + (4 * keys).clamp(256, most)).next_multiple_of(4),
        slots: 4,
        slot_units: slot as u32,
        entries: entries as u32,
    }
}

fn recorded_on(
    config: &Config,
    kind: Option<DeviceKind>,
    recorded: &Layout,
) -> Result<Plan, Refused> {
    let entry = kind.map(mapped);
    Plan::recorded(config, cpus(), entry.as_ref(), recorded)
}

fn direct_hdd() -> NvmeBinding {
    NvmeBinding {
        pci: (0x1d0f, 0xcd02),
        ..mapped(DeviceKind::Hdd)
    }
}

fn nvme_facts(capacity: u64) -> AttachFacts {
    let facts = facts_sized(NVME_CD01, capacity / 512);
    let (name, pci) = (String::new, mapped(DeviceKind::Nvme).pci);
    DeviceAcceptance::form_over(DeviceKind::Nvme, name(), name(), pci, facts, true).0
}

struct Composed {
    plan: Plan,
    storage: Storage<TestPlatform>,
    arena: BufferArena<TestPlatform>,
}

impl Composed {
    fn of(kind: DeviceKind) -> Self {
        Self::over(&configured(), &mapped(kind))
    }

    fn over(config: &Config, entry: &NvmeBinding) -> Self {
        let plan = Plan::of(config, cpus(), Some(entry)).expect("the configuration plans");
        let storage = plan.storage(TestPlatform::heap(4096));
        let storage = storage.expect("the storage initializes");
        let arena = arena_of(&plan);
        Self {
            plan,
            storage,
            arena,
        }
    }

    fn shape(&self) -> AttachShape {
        let (volume, pools) = (self.plan.storage.volume(), self.arena.config());
        let buffer = |kind| pools.pool(kind).buffer_len;
        assert_eq!(
            (buffer(PoolKind::ReceiveWrite), self.plan.spdk().queue_depth),
            (buffer(PoolKind::ReadResponse), u32::from(self.plan.depth()))
        );
        AttachShape {
            read_ops: volume.read_ops,
            read_commands: volume.read_commands,
            read_ahead: volume.read_ahead,
            buffer_bytes: buffer(PoolKind::ReadResponse),
            table_depth: self.plan.depth(),
            metadata_commands: volume.metadata_commands,
            write_join: volume.write_join,
        }
    }

    fn admitted(&self, kind: DeviceKind, max_transfer: u32) -> Result<(), ShapeRefusal> {
        let _assumed = assume_label(kind);
        self.judged(kind, max_transfer)
    }

    fn kept(
        &self,
        kind: DeviceKind,
        queue_depth: u32,
    ) -> Result<Option<crate::storage::Shaped>, ShapeRefusal> {
        let _assumed = assume_label(kind);
        HostGate::serving().admit(
            &self.storage,
            &self.arena,
            &self.driver(kind, queue_depth, MEDIA),
            self.plan.depth(),
            &self.plan.grant(),
        )
    }

    fn driver(
        &self,
        kind: DeviceKind,
        queue_depth: u32,
        capacity: u64,
    ) -> crate::storage::device::sim::SimDisk {
        let max_transfer = self.plan.shaped().shape.buffer_bytes;
        let config = SimConfig {
            seed: 7,
            capacity,
            queue_depth,
            max_transfer,
            form: StatusForm::Kernel,
            mode: Mode::Direct,
            script: SCRIPT,
        };
        let mut facts = facts_for(capacity, max_transfer);
        facts.kind = kind;
        sim_attached(config, media(capacity), facts).0
    }

    fn judged(&self, kind: DeviceKind, max_transfer: u32) -> Result<(), ShapeRefusal> {
        let config = SimConfig {
            seed: 7,
            capacity: MEDIA,
            queue_depth: u32::from(self.plan.depth()).max(24),
            max_transfer,
            form: StatusForm::Kernel,
            mode: Mode::Direct,
            script: SCRIPT,
        };
        let mut facts = facts_for(MEDIA, max_transfer);
        facts.kind = kind;
        let (disk, _control) = sim_attached(config, media(MEDIA), facts);
        HostGate::serving()
            .admit(
                &self.storage,
                &self.arena,
                &disk,
                self.plan.depth(),
                &self.plan.grant(),
            )
            .map(drop)
    }
}

/// The plan's walk is a value of the device kind: ten checkpoint units' entries a turn on an instance NVMe drive
/// and one unit's on a volume and on a rotating disk.
#[test]
fn a_plan_walks_410_slots_a_turn_on_an_instance_nvme_drive_and_41_on_every_other_device() {
    let config = configured();
    let walk = |entry: Option<NvmeBinding>| {
        let plan = Plan::of(&config, cpus(), entry.as_ref()).expect("the configuration plans");
        let plane = Plane(Box::new(fresh_tests::plane()));
        let serving = plan.serving(plane, config.periods, hosted(&plan, &Rc::default()));
        let (_, _, PassShape { walk_slots, .. }) =
            serving.capture.expect("the plan gives a capture policy");
        walk_slots
    };
    assert_eq!(walk(Some(mapped(DeviceKind::Nvme))), 410);
    for entry in [
        None,
        Some(mapped(DeviceKind::Ebs)),
        Some(mapped(DeviceKind::Hdd)),
        Some(direct_hdd()),
    ] {
        assert_eq!(walk(entry.clone()), 41, "{entry:?}");
    }
}

/// The plan spaces a pass's units by 8,192 bytes over the kind's rate, rounded up to a nanosecond, and gives the
/// volume's recovery share the paced rate.
#[test]
fn a_plan_paces_a_pass_by_its_kind_s_share_and_presses_it_to_a_unit_each_15_360_ns_on_an_instance_nvme_drive()
 {
    let config = configured();
    let paced = |entry: Option<NvmeBinding>| {
        let plan = Plan::of(&config, cpus(), entry.as_ref()).expect("the configuration plans");
        let share = plan.storage.volume().recovery.io;
        assert_eq!((share.interval, share.owners), (1_000_000, 1), "{entry:?}");
        let plane = Plane(Box::new(fresh_tests::plane()));
        let serving = plan.serving(plane, config.periods, hosted(&plan, &Rc::default()));
        let (capture, _, shape) = serving.capture.expect("the plan gives a capture policy");
        let intervals = (capture.paced_unit_ns, capture.fast_unit_ns);
        (share.bytes, intervals.0, intervals.1, shape.spread_unit_ns)
    };
    assert_eq!(
        paced(Some(mapped(DeviceKind::Nvme))),
        (200_000_000, 40_960, 15_360, 0)
    );
    for entry in [None, Some(mapped(DeviceKind::Ebs))] {
        assert_eq!(
            paced(entry.clone()),
            (67_108_864, 122_071, 30_518, 0),
            "{entry:?}: 8,192 bytes over 256 MiB a second are 30,517.6 ns"
        );
    }
    for entry in [Some(mapped(DeviceKind::Hdd)), Some(direct_hdd())] {
        assert_eq!(
            paced(entry.clone()),
            (67_108_864, 122_071, 122_071, 3_906_250),
            "{entry:?}: 8,192 bytes over 2 MiB a second are 3,906,250 ns where nothing waits for the pass"
        );
    }
}

#[test]
fn the_plan_and_the_serving_gate_agree_on_the_shape_of_each_kind() {
    let ebs = AttachShape {
        read_ops: 8,
        read_commands: 8,
        read_ahead: 0,
        buffer_bytes: 262_144,
        table_depth: 16,
        metadata_commands: 1,
        write_join: 262_144,
    };
    let nvme = AttachShape {
        read_ops: 168,
        read_commands: 168,
        read_ahead: 1,
        buffer_bytes: 131_072,
        table_depth: 192,
        metadata_commands: 1,
        write_join: 131_072,
    };
    let hdd = AttachShape {
        table_depth: 48,
        write_join: 262_144,
        ..ebs
    };
    for (entry, granted, shape) in [
        (mapped(DeviceKind::Ebs), 262_144, ebs),
        (mapped(DeviceKind::Nvme), 131_072, nvme),
        (mapped(DeviceKind::Hdd), 262_144, hdd),
        (direct_hdd(), 262_144, hdd),
    ] {
        let composed = Composed::over(&configured(), &entry);
        assert_eq!(composed.shape(), shape, "{entry:?}");
        assert_eq!(composed.admitted(entry.kind, granted), Ok(()), "{entry:?}");
    }
}

#[test]
fn an_ebs_plan_joins_under_best_fit_and_the_hold_at_no_room_and_an_hdd_plan_in_the_order_by_place()
{
    for (kind, members) in [
        (DeviceKind::Ebs, (262_144, true, true, false)),
        (DeviceKind::Hdd, (262_144, false, false, true)),
        (DeviceKind::Nvme, (131_072, true, false, false)),
    ] {
        let composed = Composed::of(kind);
        let volume = composed.plan.storage.volume();
        let ordered = (composed.storage.domain_report()).map(|report| report.ordered);
        assert_eq!(
            (
                volume.write_join,
                volume.best_fit,
                volume.hold_full,
                ordered.expect("a live storage")
            ),
            members,
            "{kind}: the join, best fit, the hold at no room, and the tables' order by place"
        );
    }
}

#[test]
fn the_plan_of_each_kind_holds_the_rule_s_result_under_the_kind_s_one_grant_member_for_member() {
    use crate::storage::{DriverGrant, HostGrant, ReportShare};
    let config = configured();
    for entry in [
        mapped(DeviceKind::Ebs),
        mapped(DeviceKind::Nvme),
        mapped(DeviceKind::Hdd),
        direct_hdd(),
    ] {
        let plan = Plan::of(&config, cpus(), Some(&entry)).expect("the configuration plans");
        let report = match crate::bind::identity_reach(entry.kind, entry.pci) {
            Reach::Shared => Some(ReportShare::of(config.limits)),
            Reach::Instance | Reach::Attached => None,
        };
        let driver = DriverGrant::expected(entry.kind, report);
        let grant = HostGrant::planned(entry.kind);
        let derived = AttachShape::derive(Some(entry.kind), &driver, 8192, &grant);
        assert_eq!(
            derived,
            Ok(plan.shaped()),
            "{entry:?}: the shape and the counts a caller derives under the kind's grant are the plan's"
        );
        let held = plan.grant();
        assert_eq!(
            (held.read_bytes, held.write_bytes),
            (grant.read_bytes, grant.write_bytes),
            "{entry:?}: the plan's grant holds the kind's bytes"
        );
        assert_eq!(
            plan.owner.batch,
            AttachShape::batch(entry.kind),
            "{entry:?}"
        );
    }
    let bytes = |kind| {
        let grant = HostGrant::planned(kind);
        (grant.read_bytes >> 20, grant.write_bytes >> 20)
    };
    assert_eq!(
        bytes(DeviceKind::Nvme),
        (36, 8),
        "288 and 64 buffers of 131,072 bytes: one for each of the 168 GETs and two more for each of the 55 records of more than one command that 7,300,000 bytes hold, and 46 of the 64 for the writes"
    );
    assert_eq!(bytes(DeviceKind::Ebs), (64, 24));
    assert_eq!(
        bytes(DeviceKind::Hdd),
        (16, 24),
        "64 and 96 buffers of 262,144 bytes, of which a table of 48 uses 16 and 71"
    );
    let batches = [DeviceKind::Nvme, DeviceKind::Ebs, DeviceKind::Hdd].map(AttachShape::batch);
    assert_eq!(batches, [32, 16, 16]);
}

#[test]
fn a_start_with_no_rate_holds_the_ebs_shape_of_16_commands_and_one_with_both_rates_the_table_of_192()
 {
    use crate::storage::Shaped;
    let shape = AttachShape {
        read_ops: 8,
        read_commands: 8,
        read_ahead: 0,
        buffer_bytes: 262_144,
        table_depth: 16,
        metadata_commands: 1,
        write_join: 262_144,
    };
    let today = Shaped {
        shape,
        write_commands: 5,
        read_buffers: 64,
        read_buffer_bytes: 262_144,
        write_buffers: 8,
        gets: 8,
        get_bytes: None,
        puts: 4,
        small_puts: 0,
        open_writes: 13,
        maintain: 4,
    };
    let ebs = mapped(DeviceKind::Ebs);
    for entry in [None, Some(&ebs)] {
        let plan = Plan::starting(&configured(), cpus(), entry);
        let plan = plan.unwrap_or_else(|refused| panic!("{entry:?}: {refused}"));
        assert_eq!(
            plan.shaped(),
            today,
            "{entry:?}: 16 - 8 reads - the metadata command - 2 reservation commands leave 5 writes, and the \
             writes, the metadata slot and the 7 read slots ebs lends hold 13 writes open; a turn's \
             maintenance takes the least"
        );
        let tick = plan.tick();
        assert_eq!(
            (tick.submit_burst, tick.terminal_burst),
            (8, 8),
            "{entry:?}"
        );
    }
    // 189 slots stand beside the metadata command and
    // the two reservation commands; the 256 read buffers back 128 gets, the writes keep 61, and a put takes
    // one of the 96 write buffers up to the 32 that the volume's 64 free slots back. A large object is four
    // commands, so the 32 puts ask 128 and hold the 61 write slots and the metadata slot.
    let rated = Config {
        volume_iops: Some(64_000),
        volume_bytes_per_sec: Some(4_194_304_000),
        ..configured()
    };
    for entry in [None, Some(&ebs)] {
        let plan = Plan::starting(&rated, cpus(), entry);
        let plan = plan.unwrap_or_else(|refused| panic!("{entry:?}: {refused}"));
        let shaped = plan.shaped();
        assert_eq!(
            (
                shaped.shape.table_depth,
                shaped.shape.read_commands,
                shaped.write_commands
            ),
            (192, 128, 61),
            "{entry:?}"
        );
        assert_eq!(
            (shaped.gets, shaped.puts, shaped.open_writes),
            (128, 32, 62),
            "{entry:?}"
        );
        let tick = plan.tick();
        assert_eq!(
            (tick.submit_burst, tick.terminal_burst),
            (192, 192),
            "{entry:?}"
        );
    }
    // The rows of nvme and hdd take no stated rate, so a start over either refuses a file that states a key,
    // by both keys, and starts from the same file without them.
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let entry = mapped(kind);
        let words = format!(
            "a volume of kind {kind} takes no stated rate: the two keys move no count of its plan; take both \
             keys out of the configuration, and the owner starts with the shape of its kind"
        );
        let refusal = Refused {
            keys: &["volume_iops", "volume_bytes_per_sec"],
            refusal: words,
        };
        for (operations, bytes) in [
            (Some(16_000), Some(4_194_304_000)),
            (Some(16_000), None),
            (None, Some(4_194_304_000)),
        ] {
            let config = Config {
                volume_iops: operations,
                volume_bytes_per_sec: bytes,
                ..configured()
            };
            let refused = Plan::starting(&config, cpus(), Some(&entry)).err();
            assert_eq!(
                refused,
                Some(refusal.clone()),
                "{kind:?} {operations:?} {bytes:?}"
            );
        }
        let unstated = Plan::starting(&configured(), cpus(), Some(&entry));
        let layout = unstated.unwrap_or_else(|refused| panic!("{kind:?}: {refused}"));
        let layout = layout.layout();
        let rated = Config {
            volume_iops: Some(16_000),
            volume_bytes_per_sec: Some(4_194_304_000),
            ..configured()
        };
        assert_eq!(
            Plan::recorded(&rated, cpus(), Some(&entry), &layout).err(),
            Some(refusal),
            "{kind:?}: a start that plans by its volume's record refuses the same file"
        );
    }
}

#[test]
fn a_start_over_a_volume_of_16_000_operations_a_second_holds_a_table_of_96_with_70_gets_and_23_puts()
 {
    let rated = Config {
        volume_iops: Some(16_000),
        volume_bytes_per_sec: Some(4_194_304_000),
        ..configured()
    };
    let ebs = mapped(DeviceKind::Ebs);
    for entry in [None, Some(&ebs)] {
        let plan = Plan::starting(&rated, cpus(), entry);
        let plan = plan.unwrap_or_else(|refused| panic!("{entry:?}: {refused}"));
        let shaped = plan.shaped();
        assert_eq!(
            (
                shaped.shape.table_depth,
                shaped.shape.read_commands,
                shaped.write_commands
            ),
            (96, 70, 23),
            "{entry:?}: 16,000 operations a second end 96 commands in the 6 ms of the need, under the 720 \
             that 4,194,304,000 bytes a second end in the 45 ms and under the queue of 192: 93 slots \
             beside the metadata command and the two reservation commands, 93 / 4 = 23 kept for the \
             writes and 70 for the reads; a depth by the Report's bound alone gives 192, 128 and 61"
        );
        assert_eq!(
            (shaped.gets, shaped.puts, shaped.open_writes),
            (70, 23, 23),
            "{entry:?}: a GET for each read command, a PUT for each write slot and one open write a PUT"
        );
        let tick = plan.tick();
        assert_eq!(
            (tick.submit_burst, tick.terminal_burst),
            (96, 96),
            "{entry:?}: a poll takes the table"
        );
        assert_eq!(
            (plan.depth(), plan.spdk().queue_depth),
            (96, 96),
            "{entry:?}: the plan asks its driver for the one derived table"
        );
        let by_record = Plan::recorded(&rated, cpus(), entry, &plan.layout());
        assert_eq!(
            by_record.map(|plan| (plan.shaped(), plan.depth())),
            Ok((shaped, 96)),
            "{entry:?}: a start over a volume whose record holds this layout plans the same table; a plan \
             by the record that refused every stated rate would end each restart of a rated owner"
        );
    }
}

#[test]
fn the_serving_gate_lowers_an_nvme_plan_s_counts_to_a_driver_that_keeps_48_or_24_commands_and_refuses_one_of_23()
 {
    let nvme = Composed::of(DeviceKind::Nvme);
    let counts = |queue| {
        let kept = nvme.kept(DeviceKind::Nvme, queue);
        kept.map(|kept| {
            let kept = kept.expect("the serving gate derives a shape");
            let shape = kept.shape;
            [
                u32::from(shape.table_depth),
                shape.read_commands,
                kept.write_commands,
                kept.gets,
                kept.puts,
            ]
        })
    };
    let asked = [192, 168, 23, 168, 23];
    assert_eq!(
        counts(192),
        Ok(asked),
        "the driver keeps the table asked: the 96 commands of one queue pair and 96 more read commands, \
         with a GET for each of the 168"
    );
    assert_eq!(
        counts(384),
        Ok(asked),
        "a driver that keeps more than the table asked"
    );
    assert_eq!(
        counts(96),
        Ok([96, 72, 23, 72, 23]),
        "a driver of one queue pair: 95 slots beside the metadata command, 23 for the writes and 72 for \
         the reads"
    );
    assert_eq!(
        counts(48),
        Ok([48, 36, 11, 36, 11]),
        "47 slots beside the metadata command: 47 / 4 = 11 for the writes and 36 for the reads"
    );
    assert_eq!(
        counts(24),
        Ok([24, 16, 7, 16, 7]),
        "23 slots beside the metadata command: the 7 writes of the shape of 24 commands, above 23 / 4, \
         and 16 for the reads"
    );
    assert_eq!(
        counts(23),
        Err(ShapeRefusal::BelowToday {
            member: ShapeMember::TableDepth,
            derived: 23,
            today: 24,
        }),
        "a driver under the 24 commands of the kind's least shape is refused by name"
    );
    let kept = Composed::of(DeviceKind::Ebs)
        .kept(DeviceKind::Ebs, 24)
        .map(|kept| kept.map(|kept| kept.shape));
    assert_eq!(
        kept,
        Ok(Some(AttachShape {
            write_join: 262_144,
            ..AttachShape::EBS
        })),
        "ebs: the shape of 16 commands"
    );
}

#[test]
fn the_serving_gate_lowers_an_hdd_plan_s_counts_to_a_driver_that_keeps_24_or_16_commands_and_refuses_one_of_15()
 {
    let hdd = Composed::of(DeviceKind::Hdd);
    let counts = |queue| {
        let kept = hdd.kept(DeviceKind::Hdd, queue);
        kept.map(|kept| {
            let kept = kept.expect("the serving gate derives a shape");
            let shape = kept.shape;
            [
                u32::from(shape.table_depth),
                shape.read_commands,
                kept.write_commands,
                kept.gets,
                kept.puts,
                shape.write_join,
            ]
        })
    };
    let asked = [48, 8, 39, 8, 32, 262_144];
    assert_eq!(counts(48), Ok(asked), "the driver keeps the table asked");
    assert_eq!(
        counts(192),
        Ok(asked),
        "a driver that keeps more than the table asked"
    );
    assert_eq!(
        counts(24),
        Ok([24, 8, 15, 8, 15, 262_144]),
        "23 slots beside the metadata command: 8 for the reads and 15 for the writes, a PUT for each"
    );
    assert_eq!(
        counts(16),
        Ok([16, 8, 7, 8, 7, 262_144]),
        "15 slots beside the metadata command: the 7 writes of the shape of 16 commands and 8 reads"
    );
    assert_eq!(
        counts(15),
        Err(ShapeRefusal::BelowToday {
            member: ShapeMember::TableDepth,
            derived: 15,
            today: 16,
        }),
        "a driver under the 16 commands of the kind's least shape is refused by name"
    );
}

#[test]
fn the_serving_gate_refuses_a_single_host_kind_s_own_plan_by_its_kind_with_no_assumption_held() {
    for (kind, granted) in [(DeviceKind::Nvme, 131_072), (DeviceKind::Hdd, 262_144)] {
        let composed = Composed::of(kind);
        assert_eq!(composed.admitted(kind, granted), Ok(()), "premise: {kind}");
        let refusal = ShapeRefusal::Kind(kind);
        assert_eq!(composed.judged(kind, granted), Err(refusal), "{kind}");
        let other = match kind {
            DeviceKind::Nvme => DeviceKind::Hdd,
            _ => DeviceKind::Nvme,
        };
        for assume in [assume_label, assume_supplies] {
            let _other = assume(other);
            assert_eq!(composed.judged(kind, granted), Err(refusal), "{other}");
        }
        let _supplied = assume_supplies(kind);
        assert_eq!(composed.judged(kind, granted), Ok(()), "{kind}: supplies");
    }
}

/// A pass's command holds as many units as the driver's transfer. Under a transfer of 32,768 bytes its commands of 8 units
/// would go ahead of the journal's 16 blocks in the recovery share, so no such owner may start.
#[test]
fn an_ebs_plan_is_refused_over_a_driver_that_grants_less_than_its_pass_s_command_of_64_units() {
    let ebs = Composed::of(DeviceKind::Ebs);
    assert_eq!(ebs.admitted(DeviceKind::Ebs, 262_144), Ok(()), "premise");
    for granted in [131_072, 65_536, 32_768] {
        let refused = ebs.admitted(DeviceKind::Ebs, granted);
        assert!(
            matches!(refused, Err(ShapeRefusal::Departs { .. })),
            "{granted}: {refused:?}"
        );
    }
}

/// An owner's least volume drains 64 MiB a second. Its empty share holds a 64th of that and a command of 64 units, 320
/// units, where a pass's command asks for 64 and the journal's 16 blocks. A pass that asks for more than an empty share
/// holds never ends.
#[test]
fn the_smallest_ebs_plan_s_empty_share_holds_a_pass_s_command_and_the_journal_s_beside_it() {
    let least = Composed::over(&six_keys(), &mapped(DeviceKind::Ebs));
    let io = crate::storage::warm_sim::share_of(&least.storage);
    assert_eq!((io.bytes, io.interval, io.owners), (64 << 20, 1_000_000, 1));
    let empty = (io.bytes / 64 + 262_144) / IO_UNIT as u64;
    assert_eq!(
        (empty, AttachShape::unit_beside(DeviceKind::Ebs, 64)),
        (320, 16)
    );
}

fn told_next_start<D: Disk>(
    composed: &Composed,
    disk: D,
    told: Option<u32>,
) -> ((u32, u16), Result<(), crate::storage::StartRefusal>) {
    let plan = &composed.plan;
    let (storage, arena) = (&composed.storage, &composed.arena);
    let shaped = HostGate::serving().admit(storage, arena, &disk, plan.depth(), &plan.grant());
    let shaped = shaped.expect("the serving gate admits the driver");
    let shaped = shaped.expect("the serving gate derives a shape");
    let counts = crate::storage::Counts::under(storage, &shaped.shape);
    let counts = counts.expect("the storage holds the shape's counts");
    let tick = match shaped.shape.table_depth < plan.depth() {
        true => super::lowered_tick(plan.tick(), &shaped),
        false => plan.tick(),
    };
    let (mut lent, mut budget) = (Some(ServingAuthority::fixture()), EngineBudget::new(BUDGET));
    let clock = ScriptedClock::trusted();
    let budget = (&mut budget, 0);
    let attached = Attached::attach_lent(
        storage, arena, disk, clock, &mut lent, &counts, tick, budget,
    );
    let volume = attached.map_err(|(refused, _)| refused);
    let volume = volume.expect("the bring-up's attach");
    assert_eq!(
        (
            counts.depth(),
            volume.granted_queue() >= u32::from(counts.depth())
        ),
        (shaped.shape.table_depth, true),
        "the attach holds the table of the gate's shape inside the queue its driver keeps"
    );
    let mut next = super::Next::of(plan, hosted(plan, &Rc::default()));
    next.owner_charged(Some(0));
    next.driver_granted(told.unwrap_or(volume.granted_queue()));
    let start = crate::storage::NextStart {
        shaped: true,
        ..next.next_start()
    };
    (
        (start.queue_depth, shaped.shape.table_depth),
        volume.admit_start(&start, None),
    )
}

#[test]
fn an_nvme_next_start_told_the_queue_of_its_owner_s_attach_is_admitted_and_one_told_23_is_refused_as_the_gate_refuses_a_driver_of_23()
 {
    let under = |derived, today| ShapeRefusal::BelowToday {
        member: ShapeMember::TableDepth,
        derived,
        today,
    };
    let _assumed = assume_label(DeviceKind::Nvme);
    let bytes = configured().volume_bytes;
    let local = |queue, told| {
        let nvme = Composed::of(DeviceKind::Nvme);
        assert_eq!(nvme.plan.depth(), 192);
        let disk = nvme.driver(DeviceKind::Nvme, queue, bytes);
        told_next_start(&nvme, disk, told)
    };
    for (queue, table) in [(192, 192), (96, 96), (48, 48)] {
        let judged = local(queue, None);
        assert_eq!(judged, ((queue, table), Ok(())), "nvme: {queue}");
    }
    assert_eq!(
        local(192, Some(23)).1,
        Err(crate::storage::StartRefusal::Shape(under(23, 24)))
    );
    let nvme = Composed::of(DeviceKind::Nvme);
    assert_eq!(
        nvme.kept(DeviceKind::Nvme, 23).map(drop),
        Err(under(23, 24))
    );
}

#[test]
fn the_serving_gate_refuses_a_plan_over_a_device_of_another_shape_by_the_member_that_differs() {
    let departs = |member, held, shape| {
        Err(ShapeRefusal::Departs {
            member,
            held,
            shape,
        })
    };
    let (reads, ahead) = (ShapeMember::ReadOps, ShapeMember::ReadAhead);
    let nvme = Composed::of(DeviceKind::Nvme);
    let over = |kind, granted| nvme.admitted(kind, granted);
    assert_eq!(over(DeviceKind::Ebs, 262_144), departs(reads, 168, 8));
    assert_eq!(
        over(DeviceKind::Nvme, 16_384),
        departs(ahead, 1, 7),
        "commands of 16,384 bytes hold seven of an extent's sixteen ahead, with 168 read operations as the plan's"
    );
    let ebs = Composed::of(DeviceKind::Ebs);
    for granted in [131_072, 262_144] {
        let admitted = ebs.admitted(DeviceKind::Nvme, granted);
        assert_eq!(admitted, departs(reads, 8, 168), "{granted}");
    }
    assert_eq!(
        over(DeviceKind::Ebs, 131_072),
        departs(reads, 168, 8),
        "an ebs device's grant of 131,072 selects the shape of 8 read operations in 24 commands"
    );
}

#[test]
fn a_plan_of_single_reach_charges_no_reservation_command_and_keeps_the_reservation_pool() {
    let reserving = |commands| Config {
        limits: ReservationLimits::new(8, commands, 100_000, 200_000).unwrap(),
        ..configured()
    };
    for entry in [
        mapped(DeviceKind::Nvme),
        mapped(DeviceKind::Hdd),
        direct_hdd(),
    ] {
        for commands in [2, 7] {
            let plan = Plan::of(&reserving(commands), cpus(), Some(&entry));
            let plan = plan.expect("the write share covers the configuration's two clients");
            assert_eq!(plan.peers.len(), 2);
            let arena = plan.dataplane().arena.validate();
            let reports = arena.expect("the arena validates");
            let reports = reports.pool(PoolKind::Reservation).count;
            assert_eq!(reports, commands, "{entry:?}");
        }
    }
    let shared = planned_on(&reserving(6), DeviceKind::Ebs);
    let refused = shared.expect_err("a shared plan charges the six");
    assert_eq!(refused.keys, ["client"]);
}

#[test]
fn the_vetting_step_refuses_a_record_of_another_reach_than_the_plan_s_ahead_of_its_layout() {
    let words = |recorded: Reach, planned: Reach| {
        Err(format!(
            "the shard record holds another reach than the plan's: {recorded:?} against {planned:?}"
        ))
    };
    for (entry, reach) in [
        (None, Reach::Shared),
        (Some(mapped(DeviceKind::Ebs)), Reach::Shared),
        (Some(mapped(DeviceKind::Nvme)), Reach::Instance),
        (Some(mapped(DeviceKind::Hdd)), Reach::Attached),
        (Some(direct_hdd()), Reach::Instance),
    ] {
        let plan = Plan::of(&configured(), cpus(), entry.as_ref()).unwrap();
        let fitting = VolumeRecord {
            layout: plan.layout(),
            ..volume_record()
        };
        let other = volume_record();
        assert_ne!(other.layout, plan.layout(), "premise");
        let layouts = format!(
            "the volume record holds another layout than the plan's: {:?} against {:?}; no `keys_max` plans the \
             recorded layout at this `object_bytes`; its delta region holds {} blocks",
            other.layout,
            plan.layout(),
            delta_blocks(&other.layout)
        );
        for recorded in [Reach::Shared, Reach::Attached, Reach::Instance] {
            let shard = single(fresh_tests::shard_record(0), recorded);
            let (fits, departs) = match recorded == reach {
                true => (Ok(()), Err(layouts.clone())),
                false => (words(recorded, reach), words(recorded, reach)),
            };
            assert_eq!(plan.vet(&fitting, &shard), fits);
            assert_eq!(plan.vet(&other, &shard), departs);
        }
    }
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

/// The owner's CPU is one the native environment takes. A thread that runs on the higher of its two CPUs, read
/// under a limit of that CPU's number, gets the lower CPU as the owner's and the higher as its recovery set.
/// Bound to the higher CPU alone it is permitted no CPU below the limit, and the read ends with the words that
/// name the CPU it runs on and the limit. A read that returns the CPU the thread runs on gives the first thread
/// the higher CPU, which the environment refuses.
#[test]
fn the_owner_s_cpu_lies_below_the_environment_s_limit_and_a_thread_with_none_below_it_ends_by_name()
{
    let case = std::thread::spawn(|| {
        let permitted = CpuSet::current().expect("the thread's affinity mask");
        let (Some(low), Some(high)) = (permitted.cpus().next(), permitted.cpus().last()) else {
            panic!("the thread is permitted a CPU");
        };
        if low == high {
            crate::bind::fixture::not_run("the case needs two CPUs its thread may use");
            return;
        }
        let bind = |cpus: &[usize]| {
            let set = CpuSet::from_cpus(cpus).expect("CPUs of the mask");
            set.apply_current().expect("the bind");
        };
        let (lower, higher) = (low as u32, high as u32);
        let read = (0..1000).find_map(|_| {
            bind(&[high]);
            bind(&[low, high]);
            let ahead = crate::soak::current_cpu();
            let read = recovery_cpus_below(higher);
            (ahead == Some(higher) && crate::soak::current_cpu() == Some(higher)).then_some(read)
        });
        let read =
            read.expect("premise: a thread bound to its higher CPU and then to both runs on it");
        let other = CpuSet::from_cpus(&[high]).expect("a CPU of the mask");
        assert_eq!(
            read,
            Ok((other, lower)),
            "the limit is CPU {high}, where the thread runs"
        );
        bind(&[high]);
        let words = format!(
            "recovery CPUs: environment core: this thread runs on CPU {high} and may use no CPU below {high}, \
             the native environment's limit on a core's number; allow the run a CPU below {high} and one CPU \
             more, and run again"
        );
        assert_eq!(recovery_cpus_below(higher), Err(words));
    });
    case.join().expect("the case's thread");
}

/// The test covers 1,834,171-key and 1,000,000-key plans on a 128 GiB volume.
#[test]
fn each_mapped_kind_s_plan_stands_its_reserve_above_its_marks_at_its_most_keys_and_at_a_million() {
    let cells = [
        (1_834_171_u64, 7_016, (4_096, 1_024)),
        (1_000_000, 7_016, (3_906, 976)),
    ];
    for (keys_max, above, shares) in cells {
        let config = Config {
            volume_bytes: 1 << 37,
            keys_max,
            engine_bytes: 1 << 33,
            ..configured()
        };
        let marked = |plan: Result<Plan, Refused>| {
            let plan = plan.unwrap_or_else(|refused| panic!("{keys_max} keys plan: {refused:?}"));
            let marks = plan.storage.volume().maintenance;
            (marks.expect("the plan's watermarks"), plan.rest)
        };
        let (shared, unmapped) = marked(planned(&config));
        let least = Rest {
            units: 1_638,
            slots: 1_638,
        };
        assert_eq!(
            (shared.min_free_slots, unmapped),
            ((shares.1 + least.slots).max(64 + above), least),
            "{keys_max} keys: a volume mapped to no kind rests the least rate's 80 ms: {shared:?}"
        );
        let rows = [
            (DeviceKind::Nvme, (117_187, 251_953), 15_084, shares.0),
            (DeviceKind::Ebs, (78_125, 167_968), 10_058, shares.1),
            (DeviceKind::Hdd, (10_546, 22_675), 7_016, shares.0),
        ];
        for (kind, (units, kept), free, share) in rows {
            let slots = 7_016;
            let (marks, rest) = marked(planned_on(&config, kind));
            assert_eq!(
                (rest, marks.min_free_slots),
                (Rest { units, slots }, (share + free).max(64 + above)),
                "{keys_max} keys on {kind}: {marks:?}"
            );
            assert!(
                marks.retired_units > kept && marks.low_units > kept,
                "{keys_max} keys on {kind}: the storage is told the removals of 80 ms, and the allowance and the \
                 low-unit mark hold those of 172: {marks:?}"
            );
        }
        let (ebs, _) = marked(planned_on(&config, DeviceKind::Ebs));
        let raised = VolumeWatermarks {
            low_units: shared.low_units + 167_968 - 1_638,
            min_free_slots: (shares.1 + 10_058).max(64 + above),
            retired_units: shared.retired_units + 167_968 - 1_638,
            ..shared
        };
        assert_eq!(
            ebs, raised,
            "{keys_max} keys on ebs: the reserve above the marks of the volume mapped to no kind: {shared:?}"
        );
    }
}

/// A full volume of each kind's plan at its marks holds, with half of its retired allowance out, the slots and the
/// units that a maintenance call may be passed on: those of every PUT of the caps, and of eight more objects of 64
/// units, the largest.
#[test]
fn each_kind_s_plan_passes_maintenance_calls_at_its_marks_at_each_table_size() {
    let sizes = [
        (1_u64 << 37, 1_000_000_u64, 1_u64 << 33),
        (1 << 37, 1_834_171, 1 << 33),
        (1 << 40, 14_400_000, 1 << 36),
    ];
    for (volume_bytes, keys_max, engine_bytes) in sizes {
        let plain = DeviceKind::ALL.map(|kind| (kind, None));
        let rated = (DeviceKind::Ebs, Some((16_000, 1_000_000_000)));
        for (kind, rates) in plain.into_iter().chain([rated]) {
            let config = Config {
                volume_bytes,
                keys_max,
                engine_bytes,
                volume_iops: rates.map(|(operations, _)| operations),
                volume_bytes_per_sec: rates.map(|(_, bytes)| bytes),
                ..configured()
            };
            let plan = planned_on(&config, kind)
                .unwrap_or_else(|refused| panic!("{keys_max} keys on {kind}: {refused:?}"));
            let marks = (plan.storage.volume().maintenance).expect("the plan's watermarks");
            let (large, small) = (plan.shaped().puts, plan.shaped().small_puts);
            let slots = (large + small + 8) as usize;
            let units = u64::from(large + 8) * 64 + u64::from(small) * SMALL_UNITS.min(64);
            let retired = marks.retired_units / 2;
            assert!(
                marks.min_free_slots >= slots && retired >= units,
                "{keys_max} keys on {kind}: {slots} slots and {units} units of {marks:?}"
            );
            assert!(marks.low_units - marks.retired_units / 2 > units);
        }
    }
}

/// Plans with equal layouts have equal object-slot counts and index limits.
#[test]
fn two_sizings_of_an_equal_layout_hold_an_equal_slot_count_and_index_limit() {
    let sized = |keys_max, object_bytes| {
        let config = Config {
            keys_max,
            object_bytes,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        let volume = plan.storage.volume();
        let floor = volume.maintenance.map(|marks| marks.min_free_slots);
        let counts = (volume.slot_count, plan.index.shards()[0].visible);
        (plan.layout(), counts, floor)
    };
    let (small, large) = (sized(600, 1 << 10), sized(600, 253_888));
    assert_eq!(small.0.entries, 600 + 64 + 41);
    assert_eq!(small.0, large.0);
    assert_eq!((small.1, large.1), ((705, 705), (705, 705)));
    assert_eq!((small.2, large.2), (Some(105), Some(105)));
}

#[test]
fn a_plan_s_pass_of_one_extent_members_fits_its_side_list_and_a_checkpoint_slot() {
    use crate::storage::checkpoint::units;
    let repair = "a plan with a sequence arena makes members of several extents, and four rules then need their \
         repair: a pass is admitted by its member count alone (Capture::start), a walk turn reserves one chunk \
         (Cut::turn_reserve), the encode takes more extents than the load guard (EncodeRefusal::Extents), and a \
         side list of one word a member overflows (CaptureConfig::extent_words)";
    let two_extents = Config {
        object_bytes: 253_889,
        ..configured()
    };
    assert!(
        planned(&two_extents).is_err_and(|refused| refused.keys == ["object_bytes"]),
        "an object of 253889 bytes is not refused by its size: {repair}"
    );
    for (keys_max, object_bytes) in [(6, 1 << 10), (600, 253_888), (1024, 253_888), (1984, 1)] {
        let config = Config {
            keys_max,
            object_bytes,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        let layout = plan.layout();
        assert_eq!(
            plan.storage.volume().block_roots,
            0,
            "{keys_max} keys: {repair}"
        );
        let policy = CapturePolicy::new(plan.capture, 0, &mut EngineBudget::new(BUDGET));
        let policy = policy.expect("the plan judged its capture policy");
        let members = policy.n_max();
        assert_eq!(members, plan.storage.volume().slot_count);
        assert!(
            units(members as u64) <= u64::from(layout.slot_units),
            "{keys_max} keys: {members} rows and a slot of {} units",
            layout.slot_units
        );
        let side = policy.side_cap();
        assert!(
            side.entries >= members && side.words >= members,
            "{keys_max} keys: {members} members and {side:?}"
        );
    }
}

#[test]
fn the_delta_region_holds_four_blocks_a_key_between_its_floor_and_its_ceiling() {
    let blocks = |keys_max| {
        let config = Config {
            keys_max,
            object_bytes: 1 << 10,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        delta_blocks(&plan.layout())
    };
    let sized = [6, 65, 100, 255, 256, 257, 4_095, 4_096, 4_097, 1_800_000].map(blocks);
    assert_eq!(
        sized,
        [
            259, 263, 403, 1_023, 1_027, 1_031, 16_383, 16_387, 16_387, 16_387
        ]
    );
}

#[test]
fn a_new_volume_s_region_follows_its_keys_its_stated_rates_and_its_bytes() {
    const GIB: u64 = 1 << 30;
    let both = (Some(256_000), Some(4_000_000_000));
    let (ebs, nvme, hdd) = (DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd);
    let rows = [
        (ebs, (None, None), 16 * GIB, 1_566_914, 16_387),
        (ebs, (None, None), 16 * GIB, 1_566_915, 65_539),
        (ebs, (None, None), 16 * GIB - 4_096, 1_566_915, 16_387),
        (ebs, (Some(3_000), None), 16 * GIB, 1_915_121, 16_387),
        (ebs, (Some(3_000), None), 16 * GIB, 1_915_122, 65_539),
        (ebs, both, 64 * GIB, 90_000, 16_387),
        (ebs, both, 64 * GIB, 300_000, 65_539),
        (ebs, both, 64 * GIB, 600_000, 262_147),
        (ebs, both, 64 * GIB - 4_096, 600_000, 65_539),
        (nvme, (None, None), 700 * GIB, 100_000, 65_539),
        (nvme, (None, None), 700 * GIB, 900_000, 262_147),
        (nvme, (None, None), 64 * GIB, 335_831, 65_539),
        (nvme, (None, None), 64 * GIB, 335_832, 262_147),
        (nvme, (None, None), 64 * GIB - 4_096, 335_832, 65_539),
        (hdd, (None, None), 700 * GIB, 900_000, 65_539),
        (hdd, (None, None), 64 * GIB, 7_300_000, 65_539),
    ];
    for (kind, (volume_iops, volume_bytes_per_sec), volume_bytes, keys_max, blocks) in rows {
        let config = Config {
            keys_max,
            volume_bytes,
            volume_iops,
            volume_bytes_per_sec,
            object_bytes: 1 << 10,
            engine_bytes: 8 * ENGINE_BYTES,
            ..configured()
        };
        let plan = planned_on(&config, kind).expect("the sizing plans");
        let row = format!("{keys_max} keys on {kind} of {volume_bytes} bytes");
        assert_eq!(delta_blocks(&plan.layout()), blocks, "{row}");
        let again = recorded_on(&config, Some(kind), &plan.layout()).expect("the record plans");
        assert_eq!(again.layout(), plan.layout(), "{row}");
    }
}

/// The refusal of `config`'s plan: its keys and its words. Its printed form names the keys, or says that no key
/// of the configuration refuses where the refusal carries none.
#[track_caller]
fn refusal(config: &Config) -> (Vec<&'static str>, String) {
    let refused = planned(config).expect_err("the plan is refused");
    let shown = refused.to_string();
    let keys = refused.keys.join(", ");
    let printed = match refused.keys {
        [] => format!(
            "refused, by no key of the configuration: {}",
            refused.refusal
        ),
        _ => format!("the values of {keys} are refused: {}", refused.refusal),
    };
    assert_eq!(shown, printed);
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
    assert!(!closed.dataplane().dma.allow_no_iommu);
    let listed = Config {
        no_iommu: true,
        ..configured()
    };
    let open = planned(&listed).expect("a listed host plans");
    assert!(open.dataplane().dma.allow_no_iommu);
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
    let arena = plan.dataplane().arena.validate();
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

/// A reservation command count is held to the attach's own rule ahead of the arena: the read, metadata and
/// reservation shares of the command table stay under its depth, so a write keeps a slot. The attach shape holds
/// eight read commands and one metadata command over a depth of 16. Two reservation commands, the loader's
/// count, and five are planned beside the lab's two clients, and the reservation pool holds a buffer for each.
/// Seven reach the depth and are refused in the plan's words, and so are eight, a sum above the depth,
/// and the widest count of the limits' type, whose sum with the other shares passes that type. The refusal
/// carries no key, since no key of the configuration sets the count, and reads the same under another
/// registrant bound; its printed form says that no key refuses. The limits' own constructor admits each count,
/// so a plan that judged the report's length alone would stand, and its volume would be refused at the attach.
#[test]
fn a_reservation_command_count_that_leaves_a_write_no_slot_is_refused_ahead_of_the_arena() {
    let limits = |commands| ReservationLimits::new(8, commands, 100_000, 200_000).unwrap();
    for commands in [2, 5] {
        let fits = Config {
            limits: limits(commands),
            ..configured()
        };
        let plan = planned(&fits).expect("a count that leaves a write a slot is planned");
        let arena = plan.dataplane().arena.validate();
        let reports = arena
            .expect("the arena validates")
            .pool(PoolKind::Reservation);
        assert_eq!(reports.count, commands);
    }
    for (registrants, commands) in [(8, 7), (16, 7), (8, 8), (8, u32::MAX)] {
        let limits = ReservationLimits::new(registrants, commands, 100_000, 200_000).unwrap();
        let past = Config {
            limits,
            ..configured()
        };
        let words = format!(
            "{commands} reservation commands leave a write no slot of the command table of 16 slots beside \
             its 8 read and 1 metadata commands; the count is the command reserve, which no key of the \
             configuration sets"
        );
        assert_eq!(refusal(&past), (Vec::new(), words.clone()));
        let shown = planned(&past).expect_err("refused").to_string();
        assert_eq!(
            shown,
            format!("refused, by no key of the configuration: {words}")
        );
    }
}

#[test]
fn a_client_count_past_the_write_share_is_refused_with_the_clients_key() {
    let sized = |commands, clients: usize| {
        let mut config = Config {
            limits: ReservationLimits::new(8, commands, 100_000, 200_000).unwrap(),
            ..configured()
        };
        for principal in 13..16 {
            config.clients.push(Peer {
                principal,
                address: format!("10.0.0.{principal}:4102").parse().unwrap(),
            });
        }
        config.clients.truncate(clients);
        config.put.truncate(clients);
        config
    };
    // Six commands are the most the attach's rule admits: one client plans beside them, and the reservation
    // pool holds a buffer for each.
    let plan = planned(&sized(6, 1)).expect("a write share of one covers one client");
    let arena = plan.dataplane().arena.validate();
    let reports = arena
        .expect("the arena validates")
        .pool(PoolKind::Reservation);
    assert_eq!(reports.count, 6);
    assert!(
        planned(&sized(5, 2)).is_ok(),
        "five reservation commands leave two write commands of the table's 16"
    );
    let words = "2 clients pass the write share of 1 that the command table of 16 slots leaves beside its 8 \
        read, 1 metadata and 6 reservation commands: each client's PUT needs a write command; the reservation \
        commands' count is the command reserve, which no key of the configuration sets";
    assert_eq!(
        refusal(&sized(6, 2)),
        (vec!["client"], words.to_owned()),
        "a plan that held the count to the attach's rule alone admits six commands beside two clients, and \
         the owner's start then refuses its PUT slots"
    );
    let (keys, words) = refusal(&sized(6, 5));
    assert_eq!(keys, ["client"]);
    assert!(
        words.starts_with("5 clients pass the 4 large PUTs "),
        "the plan divides the large PUTs ahead of the write share, so a plan that judged the share first \
         answers in the share's words: {words}"
    );
}

#[test]
fn a_sizing_value_its_constructor_refuses_is_refused_with_the_sizing_keys() {
    let sizing = vec!["volume_bytes", "keys_max", "object_bytes"];
    let narrow = Config {
        volume_bytes: 4221 * IO_UNIT as u64,
        ..configured()
    };
    let words = "layout: TooWide { units: 4220, max: 4219 }".to_owned();
    assert_eq!(refusal(&narrow), (sizing.clone(), words.clone()));
    let small = Config {
        object_bytes: 1 << 10,
        ..narrow
    };
    assert_eq!(refusal(&small), (sizing.clone(), words));
    let fitting = Config {
        volume_bytes: 4222 * IO_UNIT as u64,
        ..configured()
    };
    let (keys, words) = refusal(&fitting);
    assert_eq!(keys, sizing);
    assert!(words.starts_with("storage config: "), "{words}");
    let off_unit = Config {
        volume_bytes: (1 << 30) + 1,
        ..configured()
    };
    let words = "storage config: RawBytesNotUnitMultiple { raw_bytes: 1073741825 }".to_owned();
    assert_eq!(refusal(&off_unit), (sizing.clone(), words));
    // The entry cap is counted from the keys and the largest object's extents, and the volume's bytes are no
    // part of it, so its refusal names those two keys.
    let countless = Config {
        keys_max: u64::MAX,
        ..configured()
    };
    let words = "the entry cap passes its type".to_owned();
    assert_eq!(
        refusal(&countless),
        (vec!["keys_max", "object_bytes"], words)
    );
    // Four million keys on 256 GiB charge the engine more than its budget of 256 MiB, which the storage's own
    // budget refuses. The charge asked is the storage's figure, so the case holds the budget's words up to it,
    // and behind them the plan's, which name the keys that lower the charge.
    let crowded = Config {
        volume_bytes: 1 << 38,
        keys_max: 1 << 22,
        ..configured()
    };
    let (keys, words) = refusal(&crowded);
    assert_eq!(keys, super::ENGINE);
    let over = "storage: EngineBudgetExceeded { limit: 268435456, used: 0, requested: ";
    let lowered = " }; the engine budget is `engine_bytes`; the charge grows with the entry cap, \
        `keys_max` and the spare slots, and with the units of `volume_bytes`, so fewer keys or a smaller \
        `volume_bytes` lower it, and a workload that needs both as they are needs more than one owner or a \
        larger `engine_bytes`, which the host's memory bounds; on one \
        device a `volume_bytes` below the device's size is admitted, and the rest of the device then stays \
        unused";
    assert!(
        words.starts_with(over) && words.ends_with(lowered),
        "{words}"
    );
    let many = Config {
        volume_bytes: 1 << 36,
        keys_max: 150_000,
        ..configured()
    };
    let entries = planned(&many)
        .expect("an object of one extent plans")
        .layout()
        .entries;
    assert_eq!(entries, 150_064 + 7_016);
    let wide_volume = |volume_bytes| Config {
        volume_bytes,
        keys_max: 1_834_944,
        object_bytes: 1 << 10,
        ..configured()
    };
    assert!(planned(&wide_volume(1 << 30)).is_ok());
    let (keys, words) = refusal(&wide_volume(1 << 36));
    assert_eq!(keys, super::ENGINE);
    assert!(
        words.starts_with(over) && words.ends_with(lowered),
        "{words}"
    );
    let one = Config {
        keys_max: 1,
        ..configured()
    };
    let one = planned(&one).expect("one key plans");
    let floor = one
        .storage
        .volume()
        .maintenance
        .map(|marks| marks.min_free_slots);
    assert_eq!((one.layout().entries, floor), (69, Some(68)));
    let none = Config {
        keys_max: 0,
        ..configured()
    };
    let words = "storage config: MinFreeSlotsOutOfRange { min_free_slots: 64 }".to_owned();
    assert_eq!(refusal(&none), (sizing.clone(), words));
    // A payload of 200 units behind the lab's prefix holds the largest object's charge and the reserve, and
    // not the structural floor of the cap. An object of one extent with its metadata charges 63 units, the
    // extent's 62 and its record's first. The floor and the ceiling are the storage's figures, so the case
    // holds the words up to them.
    let shallow = Config {
        volume_bytes: (4220 + 200) * IO_UNIT as u64,
        ..configured()
    };
    let (keys, words) = refusal(&shallow);
    assert_eq!(keys, sizing);
    let under = "storage config: FloorExceedsCeiling { floor: ";
    assert!(words.starts_with(under), "{words}");
}

#[test]
fn a_largest_object_that_needs_more_than_one_extent_with_its_metadata_is_refused_with_its_limit() {
    let sized = |object_bytes| Config {
        object_bytes,
        ..configured()
    };
    let (extent_units, unit_bytes, metadata_bytes) = (62_u64, 4_096_u64, 64_u64);
    let payload = extent_units * unit_bytes;
    let limit = payload - metadata_bytes;
    assert_eq!((payload, limit), (253_952, 253_888));
    let at_the_limit = planned(&sized(limit)).expect("an object at the limit plans");
    assert_eq!(at_the_limit.layout().entries, 1024 + 64 + 68);
    let above = planned(&sized(limit + 1)).expect_err("one byte above the limit is refused");
    assert_eq!(above.keys, ["object_bytes"]);
    assert_eq!(
        above.to_string(),
        "the values of object_bytes are refused: the largest object of 253889 bytes passes its limit of 253888 \
         bytes: an owner caches objects of one extent, whose payload of 253952 bytes holds an object with the 64 \
         bytes of its metadata; set object_bytes to the limit, and over a volume that a larger value laid out \
         set keys_max to the count the start then names for the volume's record"
    );
    let words = |bytes: u64| {
        format!(
            "the largest object of {bytes} bytes passes its limit of 253888 bytes: an owner caches objects of \
             one extent, whose payload of 253952 bytes holds an object with the 64 bytes of its metadata; set \
             object_bytes to the limit, and over a volume that a larger value laid out set keys_max to the \
             count the start then names for the volume's record"
        )
    };
    let body_alone_fills_the_extent = payload;
    for bytes in [body_alone_fills_the_extent, 300_000, 1 << 30, u64::MAX] {
        assert_eq!(refusal(&sized(bytes)), (vec!["object_bytes"], words(bytes)));
    }
    let refused_by_every_judgment = Config {
        volume_bytes: (1 << 30) + 1,
        keys_max: u64::MAX,
        ..sized(limit + 1)
    };
    assert_eq!(
        refusal(&refused_by_every_judgment),
        (vec!["object_bytes"], words(limit + 1)),
        "the largest object is judged ahead of the entry cap and the volume"
    );
}

/// A sizing that keeps no object of the largest size at rest is refused with the sizing keys, in the plan's
/// words. With one largest object resident, free units equal the payload minus that object's charge.
#[test]
fn a_sizing_that_keeps_no_object_of_the_largest_size_at_rest_is_refused() {
    let sized = |object_bytes: u64, payload: u64| Config {
        volume_bytes: (280 + payload) * IO_UNIT as u64,
        object_bytes,
        ..six_keys()
    };
    let words = |beside: u64, floor: u64| {
        format!(
            "the sizing keeps no object of the largest size its storage places at rest: beside one such \
             object {beside} units of the payload are free, under the low-unit mark of {floor}, \
             so maintenance evicts it once its lease ends"
        )
    };
    let sizing = vec!["volume_bytes", "keys_max", "object_bytes"];
    let (reserve, puts, retired) = (1, 4, 8);
    let rows = [
        (16 << 10, 66, 5),
        (1 << 10, 14, 1),
        (8_128, 40, 3),
        (253_888, 820, 63),
    ];
    for (object_bytes, payload, charge) in rows {
        let floor = reserve + puts * charge + retired * charge + 1;
        let beside = payload - charge;
        let refused = refusal(&sized(object_bytes, payload));
        assert_eq!(refused, (sizing.clone(), words(beside, floor)));
        let plan = planned(&sized(object_bytes, payload + 1)).expect("the sizing is planned");
        let units = plan.layout().units;
        assert_eq!(units, 280);
    }
}

/// One object of the largest size rests on the least volume the plan admits for it, placed on a fresh volume.
/// Both payloads leave exactly the low-unit mark free after one largest object becomes resident.
#[test]
fn one_object_of_the_largest_size_rests_on_the_least_volume_the_plan_admits() {
    let rows = [
        (6, 1_u64 << 10, 280, 15_u64),
        (6, 8_128, 280, 41),
        (4_096, 1 << 10, 16_808, 15),
    ];
    for (keys_max, object_bytes, prefix, payload) in rows {
        let config = Config {
            volume_bytes: (prefix + payload) * IO_UNIT as u64,
            keys_max,
            object_bytes,
            ..six_keys()
        };
        let plan = planned(&config).expect("the sizing plans");
        let units = plan.layout().units;
        assert_eq!(units, prefix);
        let smaller = Config {
            volume_bytes: config.volume_bytes - IO_UNIT as u64,
            ..config.clone()
        };
        let (_, words) = refusal(&smaller);
        assert!(words.starts_with("the sizing keeps no object"), "{words}");
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let (key, object) = (object_key(1), vec![0x5A_u8; object_bytes as usize]);
        let (mut upload, mut outcome, mut idle) = (None, None, 0_u32);
        let (mut fetch, mut fetched) = (None, None);
        let script = &mut |round: &mut Round<'_, '_>| {
            let client = &mut round.clients[0];
            if outcome.is_none() {
                (outcome, _) = put(client, &mut upload, (key, 0), &object, round.now);
                return;
            }
            idle += 1;
            if idle <= 3_000 || fetched.is_some() {
                return;
            }
            fetched = get(client, &mut fetch, key, round.now);
            if fetched.is_some() {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let fresh = (Role::Fresh, &volume);
        let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
        assert_eq!(exit, Exit::Stopped);
        assert_eq!(outcome, Some(UploadOutcome::Published));
        assert_eq!(fetched, Some((Fetched::Complete, object)));
    }
}

/// The vetting step passes a volume record that holds the plan's layout and refuses one of another layout
/// with both layouts, the recorded one first: a layout of another prefix, and one of the same prefix and slot
/// width whose entry cap differs. It takes no store client, so no case counts its reads.
#[test]
fn the_vetting_step_compares_the_volume_records_layout_with_the_plans() {
    let plan = planned(&configured()).unwrap();
    let shard = fresh_tests::shard_record(0);
    let fitting = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    assert_eq!(plan.vet(&fitting, &shard), Ok(()));
    let other = VolumeRecord {
        layout: crate::failover::records::Layout {
            units: 4221,
            ..plan.layout()
        },
        ..volume_record()
    };
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 4221, slots: 4, slot_units: 30, entries: 1156 } against \
        Layout { units: 4228, slots: 4, slot_units: 30, entries: 1156 }; \
        no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds 4092 blocks";
    assert_eq!(plan.vet(&other, &shard), Err(words.to_owned()));

    let keyed = |keys_max| {
        let config = Config {
            keys_max,
            ..configured()
        };
        planned(&config).expect("the key count plans")
    };
    let (fewer, more) = (keyed(5_000), keyed(5_001));
    let (narrow, wider) = (fewer.layout(), more.layout());
    assert_eq!(
        (wider.units, wider.slot_units, wider.entries),
        (16_928, 133, 5_381)
    );
    assert_eq!(
        (narrow.units, narrow.slot_units, narrow.entries),
        (16_928, 133, 5_380)
    );
    let recorded = |layout| VolumeRecord {
        layout,
        ..volume_record()
    };
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 16928, slots: 4, slot_units: 133, entries: 5381 } against \
        Layout { units: 16928, slots: 4, slot_units: 133, entries: 5380 }; \
        a `keys_max` of 5001 plans the recorded layout";
    assert_eq!(fewer.vet(&recorded(wider), &shard), Err(words.to_owned()));
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 16928, slots: 4, slot_units: 133, entries: 5380 } against \
        Layout { units: 16928, slots: 4, slot_units: 133, entries: 5381 }; \
        a `keys_max` of 5000 plans the recorded layout";
    assert_eq!(more.vet(&recorded(narrow), &shard), Err(words.to_owned()));

    let earlier = recorded(crate::failover::records::Layout {
        units: 1160,
        slots: 4,
        slot_units: 31,
        entries: 3 * 400,
    });
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 1160, slots: 4, slot_units: 31, entries: 1200 } against \
        Layout { units: 4400, slots: 4, slot_units: 31, entries: 1200 }; \
        no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds 1027 blocks";
    assert_eq!(
        keyed(1200 - 64 - 70).vet(&earlier, &shard),
        Err(words.to_owned())
    );
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 1160, slots: 4, slot_units: 31, entries: 1200 } against \
        Layout { units: 1668, slots: 4, slot_units: 14, entries: 493 }; \
        no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds 1027 blocks";
    assert_eq!(keyed(400).vet(&earlier, &shard), Err(words.to_owned()));
}

#[test]
fn a_record_of_the_earlier_ceiling_is_the_plan_s_own_layout_through_256_keys_and_is_refused_with_its_region_above()
 {
    let shard = fresh_tests::shard_record(0);
    let recorded = |units, entries| VolumeRecord {
        layout: crate::failover::records::Layout {
            units,
            slots: 4,
            slot_units: 9,
            entries,
        },
        ..volume_record()
    };
    let keyed = |keys_max| {
        let config = Config {
            keys_max,
            ..configured()
        };
        planned(&config).expect("the key count plans")
    };
    let (last, first) = (keyed(256), keyed(257));
    assert_eq!(delta_blocks(&last.layout()), 1_027);
    let earlier = recorded(1_072, 320);
    let config = Config {
        keys_max: 256,
        ..configured()
    };
    let by_record = recorded_on(&config, None, &earlier.layout).expect("the earlier record plans");
    assert_eq!(by_record.vet(&earlier, &shard), Ok(()));
    assert_eq!(delta_blocks(&first.layout()), 1_031);
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 1072, slots: 4, slot_units: 9, entries: 321 } against \
        Layout { units: 1080, slots: 4, slot_units: 10, entries: 341 }; \
        no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds 1027 blocks";
    assert_eq!(
        first.vet(&recorded(1_072, 321), &shard),
        Err(words.to_owned())
    );
}

#[test]
fn a_volume_of_two_entries_a_key_is_refused_with_the_keys_that_plan_its_layout_where_such_keys_exist()
 {
    let shard = fresh_tests::shard_record(0);
    let recorded = |layout| VolumeRecord {
        layout,
        ..volume_record()
    };
    let standing = crate::failover::records::Layout {
        units: 1240,
        slots: 4,
        slot_units: 51,
        entries: 2048,
    };
    let plan = planned(&configured()).unwrap();
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 1240, slots: 4, slot_units: 51, entries: 2048 } against \
        Layout { units: 4228, slots: 4, slot_units: 30, entries: 1156 }; \
        no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds 1027 blocks";
    assert_eq!(plan.vet(&recorded(standing), &shard), Err(words.to_owned()));
    let sized = |keys_max, object_bytes| {
        let config = Config {
            keys_max,
            object_bytes,
            ..configured()
        };
        planned(&config).expect("the sizing plans")
    };
    let raised = sized(2 * 1024 - 64 - 120, 253_888);
    let words = "the volume record holds another layout than the plan's: \
        Layout { units: 1240, slots: 4, slot_units: 51, entries: 2048 } against \
        Layout { units: 7672, slots: 4, slot_units: 51, entries: 2048 }; \
        no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds 1027 blocks";
    assert_eq!(
        raised.vet(&recorded(standing), &shard),
        Err(words.to_owned())
    );
    let counts = (
        raised.storage.volume().slot_count,
        raised.index.shards()[0].visible,
    );
    assert_eq!(counts, (2048, 2048));

    let two_a_key = |keys: u64| {
        let entries = 2 * keys;
        let slot_units = entries.div_ceil(41) + 1;
        let journal = (4 * keys).clamp(256, 1_024);
        crate::failover::records::Layout {
            units: (9 + 4 * slot_units + journal).next_multiple_of(4),
            slots: 4,
            slot_units: slot_units as u32,
            entries: entries as u32,
        }
    };
    assert_eq!(two_a_key(1024), standing);
    let among = " with the slots of its removals among its `keys_max` and 64 entries and a delta region of up to \
        16384 blocks, a form this plan's device kind admits beside this plan's: a start that plans by its \
        volume's record (`Plan::recorded`) plans it";
    let ways = [
        (32, None),
        (33, Some((2, among))),
        (64, Some((57, ""))),
        (65, None),
        (255, None),
        (256, None),
        (917_504, None),
    ];
    for (keys, way) in ways {
        let stands = recorded(two_a_key(keys));
        let refused = plan.vet(&stands, &shard).unwrap_err();
        let named = match way {
            Some((way, form)) => format!("; a `keys_max` of {way} plans the recorded layout{form}"),
            None => format!(
                "; no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds {} \
                 blocks",
                delta_blocks(&stands.layout)
            ),
        };
        assert!(refused.ends_with(&named), "{keys}: {refused}");
        if let Some((keys_max, _)) = way {
            let config = Config {
                keys_max,
                ..configured()
            };
            let by_record = recorded_on(&config, None, &stands.layout);
            let by_record = by_record.expect("the record plans");
            assert_eq!(by_record.vet(&stands, &shard), Ok(()), "{keys}");
        }
    }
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

/// What outlives a tenure of one volume: its store, its media and its reservation table.
struct Volume {
    store: Shared,
    media: Media,
    registry: Control,
}

impl Volume {
    /// A volume no owner has opened: blank media of `bytes` bytes under a store whose volume record holds
    /// `plan`'s layout.
    fn fresh(plan: &Plan, bytes: u64) -> Self {
        let record = VolumeRecord {
            layout: plan.layout(),
            ..volume_record()
        };
        Self {
            store: fresh_tests::store(fresh_tests::shard_record(0), record),
            media: media(bytes),
            registry: shared_table(Vec::new()),
        }
    }

    /// The volume as a restart behind a power cut finds it: the store as it stands, copied, so that no record the
    /// cut tenure writes on its way down reaches it, over the same media and the same reservation table. A cut
    /// device lands its pending writes at the cut and writes nothing behind it, so the media need no copy.
    fn copied(&self) -> Self {
        Self {
            store: Shared(Rc::new(RefCell::new(self.store.0.borrow().clone()))),
            media: Rc::clone(&self.media),
            registry: Rc::clone(&self.registry),
        }
    }

    /// Blanks what a tenure left in its journal and its payload, and in its checkpoint slots while no pass runs, every 0.2 s
    /// of `now`, and gives the pages back. For a tenure with no GET, behind which no start reads the media: those bytes are
    /// more than half of a large owner's memory otherwise.
    fn blank_behind(&self, layout: &Layout, now: u64) {
        if now.abs_diff(BLANKED_US.get()) < 200_000 {
            return;
        }
        BLANKED_US.set(now);
        let journal_start = journal_units(layout).start;
        let slots = crate::failover::records::FIRST_SLOT_UNIT..journal_start;
        let at_rest = WHOLE_SLOT.get().is_some_and(|(_, run)| !run.running);
        let mut media = self.media.borrow_mut();
        let behind = journal_start..(media.len() / IO_UNIT) as u64;
        for units in [Some(behind), at_rest.then_some(slots)]
            .into_iter()
            .flatten()
        {
            blank(&mut media[units.start as usize * IO_UNIT..units.end as usize * IO_UNIT]);
        }
    }

    /// The shard record the store holds.
    fn shard(&self) -> ShardRecord {
        fresh_tests::shard_now(&self.store)
    }
}

/// Zeroes `bytes` and gives back the whole pages among them.
fn blank(bytes: &mut [u8]) {
    const PAGE: usize = 4096;
    let from = bytes.as_ptr().align_offset(PAGE).min(bytes.len());
    let (head, rest) = bytes.split_at_mut(from);
    let (pages, tail) = rest.split_at_mut(rest.len() / PAGE * PAGE);
    head.fill(0);
    tail.fill(0);
    // SAFETY: `pages` is an exclusively borrowed part of a heap allocation, private and anonymous memory, whose bytes read
    // zero behind this advice. A host with larger pages refuses the call and changes nothing.
    let given =
        unsafe { libc::madvise(pages.as_mut_ptr().cast(), pages.len(), libc::MADV_DONTNEED) };
    if given != 0 {
        pages.fill(0);
    }
}

/// One round of a tenure as its script sees it, ahead of the owner's poll of that round.
struct Round<'r, 'm> {
    now: u64,
    clients: &'r mut [Client<'m, LinkEnd<'m>>],
    /// `nets[i]` is the link of `clients[i]`.
    nets: &'r [Rc<RefCell<Net<'m>>>],
    storage: &'r Storage<TestPlatform>,
    control: &'r SimControl,
    /// The device ticks once every `pace` rounds, and `pace` is nonzero.
    pace: &'r Cell<u64>,
    stop: &'r AtomicBool,
    /// The entries the bring-up's warm load installed at its commit, read ahead of the tenure's first poll; none
    /// for a cold start.
    installed: u64,
    write_room: usize,
    bounds: crate::storage::RunBounds,
    checks: usize,
    seats: (u32, u64, u32),
    /// The read commands the device answered ahead of the tenure's first poll.
    reads: usize,
    /// `threaded` is true when the tenure's lane runs its jobs on the lane thread.
    threaded: bool,
    layout: Layout,
    once: &'r Cell<bool>,
}

impl Round<'_, '_> {
    /// Successive rounds call [`end_second_use`] on each `write_journal_once` invocation until it returns `true` for
    /// the tenure.
    fn write_journal_once(&self) {
        if !self.once.get() {
            self.once
                .set(end_second_use(self.control, &journal_units(&self.layout)));
        }
    }
}

/// The readings that the clock of one tenure runs through, 1 ms apart.
const CLOCK_MS: u64 = 2_000;

/// A tenure must end before `turn` reaches `live + ROUNDS`.
const ROUNDS: u64 = 3_200_000;

/// `SlotRun` holds the turn times, in microseconds, of a tenure's first pass under [`WHOLE_SLOT`]. `started_us` is
/// the pass's start; `given` records (time, slot, units); `proved` records (time, verification result).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SlotRun {
    started_us: Option<u64>,
    given: Option<(u64, u32, u32)>,
    proved: Option<(u64, bool)>,
    /// When `each` is set, an idle pass clears `given` so the next `slot_pass` call can offer `units` again. A
    /// proof leaves the exit decision to `duties.turn`.
    each: bool,
    passes: u32,
    running: bool,
}

thread_local! {
    /// The test sets the stage units for the tenure's first pass. The tenure records the pass's [`SlotRun`] here
    /// and stops at the pass's proof.
    static WHOLE_SLOT: Cell<Option<(u32, SlotRun)>> = const { Cell::new(None) };
    static BEGUN: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
    static STORE_US: Cell<Option<u64>> = const { Cell::new(None) };
    static PLANE: RefCell<Option<Plane>> = const { RefCell::new(None) };
    static LISTING_US: Cell<Option<u64>> = const { Cell::new(None) };
    static LISTED: Cell<u32> = const { Cell::new(0) };
    /// The PUT report of the owner of the thread's last tenure, as its last turn left it.
    static PUTS: Cell<Option<crate::net::PutReport>> = const { Cell::new(None) };
    static LENDS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static REWRITES: Cell<bool> = const { Cell::new(false) };
    static READ_COUNT: Cell<Option<crate::storage::ReadCount>> = const { Cell::new(None) };
}

thread_local! {
    static MAINTAIN_TIMES: Cell<usize> = const { Cell::new(1) };
    /// The turns whose work the owner does in one turn of a round, for a load that an owner of shorter turns carries.
    static TURNS: Cell<u32> = const { Cell::new(1) };
    static UPLOAD_RESENDS: Cell<u32> = const { Cell::new(20) };
    static CHECKED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PassWrites {
    passes: u32,
    running: bool,
    removed: u64,
    saved: usize,
    reserved: usize,
    faults: i64,
    most: [(usize, usize); 3],
    stepped: usize,
    steps: u32,
    step: Option<usize>,
}

thread_local! {
    static PASS_WRITES: Cell<Option<PassWrites>> = const { Cell::new(None) };
    static PASS_STORE: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn minor_faults() -> i64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `usage` is writable, aligned storage for one `rusage`, and a zero return means `getrusage` filled it.
    let usage = unsafe {
        assert_eq!(libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr()), 0);
        usage.assume_init()
    };
    usage.ru_minflt
}

fn counted_turn<'a, S: Store, L: WatermarkLog, D: Disk, T: crate::net::Datagrams<'a>>(
    mut writes: PassWrites,
    duties: &mut Duties<'_, S, L, TestPlatform>,
    owner: &mut Owner<'_, 'a, '_, TestPlatform, D, T>,
    now: u64,
) -> (PassWrites, Option<Exit>) {
    use crate::host::duties::capture_tests::walks;
    use crate::instrument::{allocated_bytes, deallocated_bytes};
    let ahead = !duties.passing() || walks(duties);
    let commits = || PASS_STORE.with_borrow(|store| store.as_ref().map_or(0, commits_of));
    let before = commits();
    let freed = deallocated_bytes();
    let (bytes, faults) = (allocated_bytes(), minor_faults());
    let exit = duties.turn(owner, now);
    let (bytes, faults) = (allocated_bytes() - bytes, minor_faults() - faults);
    let freed = deallocated_bytes() - freed;
    let stepped = commits() != before;
    let running = duties.passing();
    let ran = running || writes.running;
    writes.passes += u32::from(running && !writes.running);
    writes.running = running;
    let pass = (writes.passes as usize).wrapping_sub(1);
    if let Some(most) = writes.most.get_mut(pass).filter(|_| ran) {
        *most = (most.0.max(bytes), most.1.max(freed));
    }
    if running && ahead {
        writes.reserved += bytes;
        writes.faults += faults;
        writes.stepped += usize::from(stepped);
    }
    if !ran && stepped {
        writes.steps += 1;
        writes.step = Some(writes.step.map_or(bytes, |step| step.min(bytes)));
    }
    let storage = owner.storage();
    let open = storage.with_suffix(|log| log.is_open()) == Ok(true);
    if !running && open && writes.passes < 3 {
        duties.owe_publication();
    }
    let leave = |writes: &mut PassWrites| {
        let mut work = crate::storage::WorkBudget::new(1 << 20);
        for _ in 0..REMOVED_A_TURN {
            let removed = storage.invalidate(&numbered(writes.removed), 4, &mut work);
            assert!(removed.is_ok(), "object {} leaves", writes.removed);
            writes.removed += 1;
        }
    };
    if open && !ran && writes.passes == 3 && writes.steps < STEPS_BESIDE {
        leave(&mut writes);
    }
    if open && walks(duties) {
        let passes = writes.passes;
        let held = |storage: &Storage<TestPlatform>| {
            (storage.capture_side_len(passes)).expect("the walk's pass is in flight")
        };
        let (saved, faults) = (held(storage), minor_faults());
        leave(&mut writes);
        writes.faults += minor_faults() - faults;
        writes.saved += held(storage) - saved;
    }
    (writes, exit)
}

const REMOVED_A_TURN: u64 = 16;

const STEPS_BESIDE: u32 = 8;

fn slot_run<'a, S: Store, L: WatermarkLog, D: Disk, T: crate::net::Datagrams<'a>>(
    duties: &mut Duties<'_, S, L, TestPlatform>,
    owner: &Owner<'_, 'a, '_, TestPlatform, D, T>,
    now: u64,
) -> Option<Exit> {
    use crate::host::duties::capture_tests::{SlotPass, slot_pass};
    let (units, mut run) = WHOLE_SLOT.get()?;
    let give = run.given.is_none().then_some(units);
    let running = std::mem::replace(&mut run.running, duties.passing());
    if run.running && !running {
        let left = owner.storage().with_suffix(|log| log.headroom());
        let left = left.ok().flatten().map_or(0, |(left, _)| left);
        BEGUN.with_borrow_mut(|begun| begun.push((now, left)));
    }
    match slot_pass(duties, owner, give, run.each) {
        SlotPass::Idle if run.each && run.given.is_some() => {
            (run.given, run.passes) = (None, run.passes + 1);
        }
        SlotPass::Idle => {}
        SlotPass::Running => _ = run.started_us.get_or_insert(now),
        SlotPass::Given { slot, units } => {
            run.started_us.get_or_insert(now);
            run.given = Some((now, slot, units));
        }
        SlotPass::Proved(verified) => run.proved = Some((now, verified)),
    }
    WHOLE_SLOT.set(Some((units, run)));
    run.proved.filter(|_| !run.each).map(|_| Exit::Stopped)
}

/// The key pairs of the index's hasher in a tenure of the cases: the first for a fresh tenure, the second for
/// every other role, so a restart routes the keys it finds on the volume anew, as a start that draws its pair
/// does.
const HASH_PAIRS: [(u64, u64); 2] = [
    (0x6b65_7374_7269_6b65, 0x706c_616e_2d66_7273),
    (0x6b65_7374_7269_6b65, 0x706c_616e_2d72_7374),
];

/// One tenure of `role` over `volume`, of an owner that `plan`'s values start: the plan's storage on a heap
/// platform, its arena, its command table's depth, the work of its storage poll and its caps over that storage,
/// brought up under the serving gate over a simulated device of `bytes` bytes, with the plan's budget as the
/// start's. `peers` clients hold a session each over a link of their own; their keys and the wire are the
/// fixture's. With `serving`, the tenure runs the duties of the plan's serving values, built as the incarnation
/// builds them: the capture policy from its configuration, charged to the start's budget and run under its
/// headroom, and the roll cap.
///
/// `script` runs each round ahead of the owner's poll until it sets the stop. The owner runs in the serve loop
/// from its bring-up to its stop, so every poll is the loop's own, and the case calls no maintenance, services
/// no fill record and neither closes nor reopens the storage. The storage's clock reads the round's time. The
/// duties take each builder where the plan gives its inputs, as the incarnation's builder does, so a plan with no
/// capture policy serves with none.
///
/// The index's hasher holds a key pair of [`HASH_PAIRS`] in place of a drawn one, so the pool's placement of each
/// key repeats from run to run. The owner's nonce and the volume's format id stay the host's draws.
///
/// The bring-up and the serve loop both run under the inline flag of the recovery helpers, so the helper pool
/// starts no thread and each of its jobs, a capture pass's encode among them, runs on the case's thread: the
/// round at which a pass publishes follows from the simulation alone. A warm restart's load starts scoped
/// workers whatever the flag; they take the plan's recovery CPUs where the kernel admits them and are joined in
/// their tick.
///
/// Returns the tenure's exit and whether its authority carried a warm source into the bring-up.
fn tenure(
    plan: &Plan,
    bytes: u64,
    held: (Role, &Volume),
    (peers, serving): (usize, bool),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> (Exit, bool) {
    tenure_under(plan, bytes, held, (peers, serving.then_some(LAB)), script)
}

fn tenure_by_margin(
    plan: &Plan,
    bytes: u64,
    held: (Role, &Volume),
    peers: usize,
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> (Exit, bool) {
    let stepping = Stepping {
        margin_only: true,
        close: true,
        ..LAB
    };
    tenure_under(plan, bytes, held, (peers, Some(stepping)), script)
}

/// The view period `view_us` also sets the step period for the tenure's duties.
#[derive(Clone, Copy)]
struct Stepping {
    view_us: u64,
    listing_us: u64,
    period_only: bool,
    margin_only: bool,
    store_us: u64,
    threaded: bool,
    load_after: u64,
    /// With `Some((nth, commit))`, the threaded lane's store returns `Unknown` for the `nth` shard-record write of
    /// the load, counted from one, and commits that write when `commit` is true.
    lost: Option<(u64, bool)>,
    pass_run: Option<u32>,
    walk_slots: Option<u32>,
    /// `Some(bounds)` overrides the plan's suffix bounds for the tenure's duties.
    bounds: Option<SuffixBounds>,
    /// For rolling duties, `close: false` requests spacing via `Duties::set_spaced`.
    close: bool,
}

const LAB: Stepping = Stepping {
    view_us: 50_000,
    listing_us: 1_000_000,
    period_only: false,
    margin_only: false,
    store_us: 0,
    threaded: false,
    load_after: 0,
    lost: None,
    pass_run: None,
    walk_slots: None,
    bounds: None,
    close: false,
};

const SMALL: Stepping = Stepping {
    bounds: Some(SUFFIX_SMALL),
    ..LAB
};

thread_local! {
    /// When `A_BLOCK_A_CHANGE` is set and `stepping.bounds` is `None`, the suffix flush threshold is 1 ns.
    static A_BLOCK_A_CHANGE: Cell<bool> = const { Cell::new(false) };
}

/// Dropping any `BlockAChange` clears [`A_BLOCK_A_CHANGE`], even if another guard remains live on the same thread.
struct BlockAChange;

impl BlockAChange {
    fn held() -> Self {
        A_BLOCK_A_CHANGE.set(true);
        Self
    }
}

impl Drop for BlockAChange {
    fn drop(&mut self) {
        A_BLOCK_A_CHANGE.set(false);
    }
}

thread_local! {
    /// While `ASKED_TWICE` is set, the owner of each plan this thread makes takes no fragment ahead of its READY.
    static ASKED_TWICE: Cell<bool> = const { Cell::new(false) };
}

/// The scene of a case that rests on the pace of an upload of one fragment and speaks of something else: BEGIN for
/// AUTHORITY, PREPARE for READY, then the fragment, 8 rounds of the lab's link.
struct AskedTwice;

impl AskedTwice {
    fn held() -> Self {
        ASKED_TWICE.set(true);
        Self
    }

    fn paced(mut plan: Plan) -> Plan {
        if ASKED_TWICE.get() {
            plan.owner.put.ahead = 0;
            plan.owner.put.ahead_large = 0;
        }
        plan
    }
}

impl Drop for AskedTwice {
    fn drop(&mut self) {
        ASKED_TWICE.set(false);
    }
}

/// Each delayed read or write leaves the `store` mutex available to other callers during `hold`.
struct Slow {
    store: Arc<Mutex<SimStore>>,
    clock: Arc<refill::Clock>,
    hold: u64,
    held: Arc<AtomicBool>,
    lost: Option<(u64, bool)>,
    /// The shard-record writes received while `held` is true.
    writes: u64,
    fired: Arc<AtomicBool>,
}

impl Slow {
    fn request(&self) -> std::sync::MutexGuard<'_, SimStore> {
        STORE_CALLS.set(STORE_CALLS.get() + 1);
        let held = u64::from(self.held.load(Ordering::Acquire));
        self.clock.pass(held * self.hold);
        self.store.lock().unwrap()
    }
}

impl Store for Slow {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.request().read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let mut store = self.request();
        keys.iter().map(|key| store.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let loaded = self.held.load(Ordering::Acquire) && matches!(key, Key::Shard(_));
        self.writes += u64::from(loaded);
        let lost = self.lost.filter(|(nth, _)| loaded && *nth == self.writes);
        let mut store = self.request();
        if let Some((_, commit)) = lost {
            store.schedule(Arm::Timeout { commit });
            self.fired.store(true, Ordering::Release);
        }
        store.write(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let mut store = self.request();
        let each = |(key, write): &(Key, Write)| store.write(key, write);
        writes.iter().map(each).collect()
    }

    fn namespace(&self) -> Namespace {
        self.store.lock().unwrap().namespace
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

fn tenure_under(
    plan: &Plan,
    bytes: u64,
    (role, volume): (Role, &Volume),
    (peers, serving): (usize, Option<Stepping>),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> (Exit, bool) {
    let Some(stepping) = serving.filter(|stepping| stepping.threaded) else {
        return tenure_over(
            plan,
            bytes,
            (role, volume),
            (peers, serving),
            script,
            |_, _, storage| {
                let client = StoreClient::open(volume.store.clone(), MemLog::default());
                Lane::inline(client.unwrap(), storage)
            },
            None,
        );
    };
    let held = Arc::new(AtomicBool::new(false));
    let clock = Arc::new(refill::Clock::default());
    let fired = Arc::new(AtomicBool::new(false));
    let mut copied = None;
    let ended = tenure_over(
        plan,
        bytes,
        (role, volume),
        (peers, serving),
        &mut |round| {
            clock.settle();
            script(round);
            let stopped = round.stop.load(Ordering::Relaxed);
            clock.set(if stopped { u64::MAX } else { round.now });
        },
        |gate, scope, storage| {
            let store = Arc::new(Mutex::new(volume.store.0.borrow().clone()));
            copied = Some(Arc::clone(&store));
            let slow = Slow {
                store,
                clock: Arc::clone(&clock),
                hold: stepping.store_us,
                held: Arc::clone(&held),
                lost: stepping.lost,
                writes: 0,
                fired: Arc::clone(&fired),
            };
            let client = StoreClient::open(slow, SharedLog::default()).unwrap();
            let cpus = CpuSet::current().expect("the case's processors");
            let started = Lane::start(gate, scope, &mut Some(client), storage, cpus);
            let lane = started.expect("the lane thread starts");
            assert!(
                crate::host::lane::tests::threaded(&lane),
                "a threaded tenure runs its lane's jobs on the lane thread"
            );
            lane
        },
        Some(&held),
    );
    if let Some(copied) = copied {
        *volume.store.0.borrow_mut() = copied.lock().unwrap().clone();
    }
    assert!(
        stepping.lost.is_none() || fired.load(Ordering::Acquire),
        "the store answered each shard-record write of the load"
    );
    ended
}

fn tenure_over<S: Store, L: WatermarkLog>(
    plan: &Plan,
    bytes: u64,
    (role, volume): (Role, &Volume),
    (peers, serving): (usize, Option<Stepping>),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
    lane: impl for<'s, 'e> FnOnce(
        &HostGate,
        &'s Scope<'s, 'e>,
        &'s Storage<TestPlatform>,
    ) -> Lane<'s, S, L, TestPlatform>,
    held: Option<&AtomicBool>,
) -> (Exit, bool) {
    let (storage, arena) = initialized(plan, role);
    let gate = HostGate::serving();
    // The driver keeps the queue the plan asks, 16 commands for a plan of the `ebs` shape, or the fewer a case
    // sets.
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: QUEUE.get().unwrap_or(plan.spdk().queue_depth),
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(sim, Rc::clone(&volume.media), facts_for(bytes, 262_144));
    volume.registry.borrow_mut().leaves_reports = true;
    let disk = reserving_as(disk, &volume.registry, fresh_own(), 1);
    let disk = match LIMITS.get() {
        Some(limits) => disk.with_limits(limits),
        None => disk,
    };
    let fencing = Driving::new(&control, []);
    let time = Rc::new(Cell::new(0_u64));
    let log = fresh_tests::Log::default();
    // A restart finds the local record its fresh tenure persisted.
    let mut local = match role {
        Role::Fresh => fresh_tests::records(&log),
        _ => fresh_tests::holding(&log, fresh_tests::local_record()),
    };
    let limits = disk.reservation_limits().expect("a reserving driver");
    let fencer = Fencer::new(
        &gate,
        connected(disk, fresh_own()),
        limits,
        &arena,
        &fencing,
    );
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    // The start's inputs state the bounds of the limits its driver states.
    let fixed = inputs();
    let window = crate::failover::single_reach::WINDOW_MAX_US;
    let bounds = crate::storage::gate_fixture::bounds_with(limits, window, 0);
    let inputs =
        crate::host::inputs::Inputs::new(fixed.shard(), *fixed.holder(), bounds, limits, 4)
            .expect("the driver's limits give a start its inputs");
    let recovered = recover(
        (&gate, &Source::INITIAL),
        (role, reached_over(&volume.store)),
        (&inputs, &[]),
        Sources {
            client: &mut client(&volume.store),
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving_clock(&time),
        (&mut attempts, 0),
    );
    let recovered = recover_tests::tenure(recovered);
    let warm = recovered.warm().is_some();
    let acquired = Acquired {
        tenure: recovered,
        arena: &arena,
        control,
        time,
        renewal: None,
    };
    let exit = served(
        plan,
        &storage,
        acquired,
        (peers, serving),
        script,
        lane,
        held,
    );
    (exit, warm)
}

fn initialized(plan: &Plan, role: Role) -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    let platform = TestPlatform::heap(4096);
    // The storage's clock reads one sample until the serve loop sets it to each round's time.
    platform.ticks(&[Some(1)]);
    let storage = plan.storage(platform);
    let mut storage = storage.expect("the storage initializes");
    let (k0, k1) = HASH_PAIRS[usize::from(role != Role::Fresh)];
    storage.install_hasher(KeyHasher::with_key_pair(k0, k1));
    (storage, arena_of(plan))
}

fn arena_of(plan: &Plan) -> BufferArena<TestPlatform> {
    let pools = plan.dataplane().arena.validate();
    let mut unbounded = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(
        &pools.expect("the arena validates"),
        TestPlatform::heap(4096),
        &mut unbounded,
    );
    arena.expect("the arena initializes")
}

// The serving clock reads the round's time, which the bring-up's turns and the serve loop's both set.
fn serving_clock(time: &Rc<Cell<u64>>) -> Box<dyn crate::storage::ServingClock> {
    Box::new(OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(time),
    })
}

type Judge = Box<dyn FnMut(u64) -> Result<(), String>>;

pub(in crate::host) fn hosted(plan: &Plan, time: &Rc<Cell<u64>>) -> Hosted {
    let platform = TestPlatform::heap(4096);
    platform.ticks(&[Some(1)]);
    let hosted = Hosted::read_at_once(
        ScriptedClock::trusted(),
        platform,
        serving_clock(time),
        EngineBudget::new(ALLOWANCE.get().unwrap_or(plan.allowance())),
    );
    if JUDGE.with_borrow(Option::is_none) {
        return hosted;
    }
    let mut transport = mock::burst(MockPort::open(), mock::watch());
    let (hosted, reader) = hosted.rereading(&mut transport);
    READER.set((READS_FROM.get() != u64::MAX).then_some(reader));
    hosted
}

/// The reader's thread stands inside the judgment of a configuration file, as in a file system that hangs. An ask for the port's egress count then stands unanswered, a recovery of the port withdraws it with no wait for that thread, and once the judgment ends the thread answers both the judgment and the count asked behind the recovery. The thread ends once the composition and the burst are dropped.
#[test]
fn a_standing_judgment_holds_back_a_count_and_no_recovery() {
    let (reads, stands) = (Arc::new(AtomicU64::new(0)), mpsc::channel());
    let (go, gone) = mpsc::channel::<()>();
    let counted = Arc::clone(&reads);
    let port = MockPort {
        egress: Some(Arc::new(move || {
            Some(counted.fetch_add(1, Ordering::SeqCst))
        })),
        ..MockPort::open()
    };
    let mut burst = mock::burst(port, mock::watch());
    let (mut hosted, reader) = Hosted::read_at_once(
        ScriptedClock::trusted(),
        TestPlatform::heap(4096),
        serving_clock(&Rc::new(Cell::new(0))),
        EngineBudget::new(0),
    )
    .rereading(&mut burst);
    let (standing, stood) = stands;
    let thread = std::thread::spawn(move || {
        reader.run(|| {
            standing.send(()).unwrap();
            gone.recv().unwrap();
            Ok(())
        });
    });
    let mut filed = |again| hosted.file.as_mut().expect("a reader").filed(again);
    assert!(matches!(filed(true), Filed::Awaited));
    stood.recv().unwrap();
    assert_eq!(burst.egress_exceeded(), Poll::Pending);
    burst.port_mut().reset = true;
    burst.reclaim();
    assert_eq!(
        burst.link(),
        Link::Up,
        "the recovery ran beside the judgment"
    );
    assert_eq!(burst.egress_exceeded(), Poll::Pending, "the ask behind it");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    go.send(()).unwrap();
    let begun = Instant::now();
    let within = |done: &mut dyn FnMut() -> bool| {
        while !done() {
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "the reader answers"
            );
            std::thread::yield_now();
        }
    };
    within(&mut || matches!(filed(true), Filed::Admitted));
    within(&mut || burst.egress_exceeded() == Poll::Ready(Some(0)));
    drop((hosted, burst));
    thread.join().unwrap();
}

/// From the time `READS_FROM` on, answers the composition's outstanding ask with `JUDGE`'s judgment at `now` and
/// counts the answer in `READS` beside its time.
fn answered(now: u64) {
    if now < READS_FROM.get() {
        return;
    }
    READER.with_borrow(|reader| {
        let judged = || JUDGE.with_borrow_mut(|judge| (judge.as_mut().expect("a judge"))(now));
        if (reader.as_ref()).is_some_and(|reader| reader.answer(judged)) {
            READS.set((now, READS.get().1 + 1));
        }
    });
}

struct Acquired<'a, 'r, 'c, D: Disk> {
    tenure: Tenure<'a, TestPlatform, D>,
    /// The tenure's volume stands over `arena`, and the owner's receive pool is a view of its `PacketReceive` pool.
    arena: &'a BufferArena<TestPlatform>,
    control: SimControl,
    time: Rc<Cell<u64>>,
    renewal: Option<&'r mut Renewal<'c>>,
}

thread_local! {
    /// When [`Volume::blank_behind`] last blanked.
    static BLANKED_US: Cell<u64> = const { Cell::new(0) };
    static KEPT: Cell<Option<u32>> = const { Cell::new(None) };
    static SLOTS: Cell<Option<u32>> = const { Cell::new(None) };
    static ALLOWANCE: Cell<Option<usize>> = const { Cell::new(None) };
    static REFUSED: Cell<Option<crate::storage::StartRefusal>> = const { Cell::new(None) };
    static WINDOW: Cell<Option<u32>> = const { Cell::new(None) };
    /// The source slots of each client, where a case sets them in place of four. A client's link then holds
    /// eight datagrams for each slot, and 64 at the least.
    static SOURCES: Cell<Option<u32>> = const { Cell::new(None) };
    static PATIENCE: Cell<Option<u64>> = const { Cell::new(None) };
    static OWNER_KEPT: Cell<bool> = const { Cell::new(false) };
    /// `TAIL` retains `shutdown.tail` from this thread's most recent `Served::Ended` result.
    static TAIL: Cell<Option<crate::net::Tail>> = const { Cell::new(None) };
    /// The commands the cases' driver keeps accepted at once, where a case sets it under the queue its plan
    /// asks.
    static QUEUE: Cell<Option<u32>> = const { Cell::new(None) };
    static OWNERS: Cell<Option<u16>> = const { Cell::new(None) };
    /// The least time from a tenure's open to its planned roll, where a case sets it in place of the plan's.
    static ROLL_LEAST: Cell<Option<u64>> = const { Cell::new(None) };
    /// The first reading of the next tenure's clock, in milliseconds, where a case has its clock run. The tenure
    /// behind it starts [`CLOCK_MS`] later.
    static CLOCK: Cell<Option<u64>> = const { Cell::new(None) };
    /// The rounds of the clock that each turn of a tenure takes. Above one, the owner turns less often in the same time.
    static TURN_ROUNDS: Cell<u64> = const { Cell::new(1) };
    static ROUND_LASTS_US: Cell<u64> = const { Cell::new(ROUND_US) };
    /// The reservation limits the cases' driver states, where a case sets them in place of the fixture's.
    static LIMITS: Cell<Option<ReservationLimits>> = const { Cell::new(None) };
    /// The PUTs the tenure's owner counted published: at its latest turn, and in its shutdown's report once it
    /// shut down.
    static PUBLISHED: Cell<(u64, Option<u64>)> = const { Cell::new((0, None)) };
    /// While `STORE_STOPPED` is true, the inline lane keeps deferred jobs pending.
    static STORE_STOPPED: Cell<bool> = const { Cell::new(false) };
    /// `STORE_CALLS` counts the store calls that [`Slow`] received on this thread.
    static STORE_CALLS: Cell<u64> = const { Cell::new(0) };
    static JUDGE: RefCell<Option<Judge>> = const { RefCell::new(None) };
    static READER: RefCell<Option<Reader>> = const { RefCell::new(None) };
    static READS: Cell<(u64, u32)> = const { Cell::new((0, 0)) };
    static READS_FROM: Cell<u64> = const { Cell::new(0) };
    static WORDS: RefCell<Option<String>> = const { RefCell::new(None) };
    static TOLD: RefCell<Option<(&'static str, Option<String>)>> = const { RefCell::new(None) };
    static LINES: RefCell<Vec<(&'static str, Option<String>)>> = const { RefCell::new(Vec::new()) };
    static REQUESTS: RefCell<Option<Vec<Vec<u8>>>> = const { RefCell::new(None) };
    /// `STRAYED` retains the most recent `Some` returned by `Duties::strayed_roll` on this thread.
    static STRAYED: Cell<Option<crate::host::duties::StrayedRoll>> = const { Cell::new(None) };
    static STATED: Cell<Option<(u32, u16)>> = const { Cell::new(None) };
}

struct Stated(Box<dyn Composes>);

impl Composes for Stated {
    fn next_start(&mut self) -> crate::storage::NextStart<'_> {
        let next = self.0.next_start();
        STATED.set(Some((next.queue_depth, next.depth)));
        next
    }

    fn owner_charged(&mut self, bytes: Option<usize>) {
        self.0.owner_charged(bytes);
    }

    fn driver_granted(&mut self, queue: u32) {
        self.0.driver_granted(queue);
    }

    fn filed(&mut self, again: bool) -> Filed {
        self.0.filed(again)
    }

    fn unasked(&mut self) {
        self.0.unasked();
    }
}

fn served<D: Disk, S: Store, L: WatermarkLog>(
    plan: &Plan,
    storage: &Storage<TestPlatform>,
    acquired: Acquired<'_, '_, '_, D>,
    (peers, serving): (usize, Option<Stepping>),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
    lane: impl for<'s, 'e> FnOnce(
        &HostGate,
        &'s Scope<'s, 'e>,
        &'s Storage<TestPlatform>,
    ) -> Lane<'s, S, L, TestPlatform>,
    held: Option<&AtomicBool>,
) -> Exit {
    let Acquired {
        tenure: recovered,
        arena,
        control,
        time,
        renewal,
    } = acquired;
    let gate = HostGate::serving();
    let turn = Cell::new(0_u64);
    let caps = plan
        .owner(storage)
        .expect("the plan's caps over its own storage");
    // `Owner::start` requires a control reserve of at least `caps.batch` packets.
    let batch = caps.batch * TURNS.get();
    let kept = KEPT.get().unwrap_or(batch);
    let receive = PacketPool::new(arena, PoolKind::PacketReceive, kept);
    let receive = receive.expect("a view of the plan's receive pool");
    let entries = crowd_entries();
    let slots = SLOTS.get();
    let window = WINDOW.get();
    let board = slots.unwrap_or(4);
    let packets = 32.max(8 + board * window.unwrap_or(4));
    let client_wires: Vec<Wire> = (0..peers).map(|_| Wire::holding(packets)).collect();
    let client_pools: Vec<_> = client_wires.iter().map(Wire::pool).collect();
    let releases = |_| Releases::new(board, &mut EngineBudget::new(1 << 20)).unwrap();
    let releases: Vec<Releases> = (0..peers).map(releases).collect();
    let staged = SOURCES.get().unwrap_or(6);
    let sourcing: Vec<_> = (0..peers).map(|_| arena_with(staged.max(8), 4)).collect();
    let (mut owner_ends, mut nets, mut clients) = (Vec::new(), Vec::new(), Vec::new());
    for peer in 0..peers {
        let datagrams = 64.max(8 * staged as usize);
        let (client_end, owner_end, net) = network(datagrams, 8400, 21, [Faults::default(); 2]);
        // Six source slots hold a client's two uploads of three fragments each, the cut of a 16,384-byte object.
        let sources = crate::net::sources(&sourcing[peer], staged, &mut EngineBudget::new(1 << 20));
        let nonce = move |nonce: &mut [u8; 16]| {
            nonce[0] = 2 + peer as u8;
            Ok(())
        };
        let sources = sources.expect("source slots");
        let (pool, releases) = (&client_pools[peer], &releases[peer]);
        clients.push(match (slots, window) {
            (None, None) => sourced_client(peer, pool, releases, client_end, sources, nonce),
            _ => {
                let caps = (board, window.unwrap_or(4), UPLOAD_RESENDS.get());
                sourced_client_of(peer, caps, pool, releases, client_end, sources, nonce)
            }
        });
        owner_ends.push(owner_end);
        nets.push(net);
    }
    let caps = crate::net::OwnerConfig {
        maintain_work: caps.maintain_work * MAINTAIN_TIMES.get() * TURNS.get() as usize,
        batch,
        put: crate::net::PutConfig {
            commands: caps.put.commands * TURNS.get() as usize,
            command_bytes: caps.put.command_bytes * TURNS.get() as usize,
            copy_bytes: caps.put.copy_bytes * TURNS.get() as usize,
            ..caps.put
        },
        ..caps
    };
    let endpoint = Endpoint {
        config: caps,
        keys: Keys {
            principals: &CROWD[..peers],
            entries: &entries[..peers],
            epoch: 1,
            put: &CROWD[..peers],
        },
        transport: Mux::new(owner_ends),
        receive: &receive,
        body_check_cpus: match CHECKED.get() {
            true => plan.body_check_cpus().to_vec(),
            false => Vec::new(),
        },
    };
    let side = serving.map_or(0, |_| {
        let mut priced = EngineBudget::new(plan.allowance());
        CapturePolicy::new(plan.capture, 0, &mut priced).expect("the plan's side list alone");
        priced.used()
    });
    let mut budget = EngineBudget::new(plan.allowance()).stating(side);
    let round = || {
        turn.set(turn.get() + TURN_ROUNDS.get());
        let now = time.get() + TURN_ROUNDS.get() * ROUND_LASTS_US.get();
        time.set(now);
        now
    };
    let attachment = Attachment {
        storage,
        clock: match CLOCK.get() {
            None => ScriptedClock::trusted(),
            Some(from) => {
                CLOCK.set(Some(from + CLOCK_MS));
                ScriptedClock::running(from, CLOCK_MS)
            }
        },
        depth: plan.depth(),
        grant: crate::storage::HostGrant {
            owners: OWNERS.get().unwrap_or(plan.grant().owners),
            ..plan.grant()
        },
        tick: plan.tick(),
    };
    let bootstrap = || {
        let layout = plan.layout();
        assert!(
            turn.get() < 4_000 + delta_blocks(&layout) + u64::from(layout.entries) / 4,
            "the bootstrap never ended"
        );
        control.tick(64);
        round()
    };
    let link = crate::host::link::Link::default();
    let unread = unread(&link);
    let mut owner = inline(|| {
        bring_up(
            (&gate, &Source::INITIAL),
            recovered,
            attachment,
            endpoint,
            &mut budget,
            renewal,
            bootstrap,
            unread,
        )
    })
    .unwrap_or_else(|unbrought| {
        panic!(
            "the bring-up ended {:?} with {:?}",
            unbrought.exit, unbrought.cause
        )
    });
    let live = turn.get();
    budget = budget.stating(0);
    assert_eq!(owner.readiness(), Readiness::Live);
    if REWRITES.take() {
        owner.turn_rewrites_on();
    }
    let write_room = owner.volume_write_room();
    let (bounds, checks) = (owner.run_bounds(), owner.body_check_threads());
    let seats = owner.get_limits();
    let installed = owner.recovery_report().warm.installed;
    let reads = control.delivered(Operation::Read);
    for client in &mut clients {
        client.session(live * ROUND_US);
    }
    let unbound = |_: Host| None::<InstanceId>;
    std::thread::scope(|scope| {
        let mut duties = serving.map(|stepping| {
            let lane = lane(&gate, scope, storage);
            let records = Records {
                holder: fresh_tests::holder(),
                instance: &unbound,
            };
            let periods = Periods::new(
                &configured().bounds,
                stepping.view_us,
                stepping.listing_us,
                (5_000, 6_000),
            );
            let Serving {
                plane,
                bounds,
                periods,
                capture,
                roll,
                next_start,
                ..
            } = plan.serving(
                (PLANE.take()).unwrap_or_else(|| Plane(Box::new(fresh_tests::plane()))),
                periods.expect("periods the lab's bounds admit"),
                hosted(plan, &time),
            );
            let gates = (&gate, StandbyGate::qualified());
            let bounds = stepping.bounds.unwrap_or(bounds);
            let bounds = match stepping.bounds.is_none() && A_BLOCK_A_CHANGE.get() {
                true => SuffixBounds {
                    limits: crate::storage::checkpoint::SuffixLimits {
                        flush_ns: 1,
                        ..bounds.limits
                    },
                    ..bounds
                },
                false => bounds,
            };
            let mut duties = Duties::new(gates, lane, records, plane, bounds, periods);
            (duties.period_only, duties.margin_only) = (stepping.period_only, stepping.margin_only);
            if stepping.store_us > 0 && !stepping.threaded {
                duties.inline_lane().defer();
                duties.inline_lane().hold();
            }
            if let Some((config, headroom, shape)) = capture {
                let policy = CapturePolicy::new(config, live * ROUND_US * 1_000, &mut budget);
                let policy = policy.expect("the start's budget holds the policy's side list");
                let shape = PassShape {
                    run_units: stepping.pass_run.unwrap_or(shape.run_units),
                    walk_slots: stepping.walk_slots.unwrap_or(shape.walk_slots),
                    ..shape
                };
                let policy = shape.shapes(policy).expect("the plan's run and walk");
                // A pass that `slot_run` gives its units walks the few objects the case bound, and takes the memory for
                // them as it walks. Every other pass finds the memory of the plan's most members provided.
                let most = match WHOLE_SLOT.get() {
                    Some(_) => 0,
                    None => storage.most_members(config.n_max),
                };
                let spare = Cut::provided(most, &headroom);
                (duties.set_capturing(policy, headroom, spare))
                    .expect("the duties take the plan's policy");
            }
            if let Some((cap, least_us)) = roll {
                duties.set_rolling(cap, ROLL_LEAST.get().unwrap_or(least_us));
                if REQUESTS.with_borrow(Option::is_some) {
                    duties.set_requesting(crate::host::duties::transfer_tests::key(), cap);
                }
                if !stepping.close {
                    duties.set_spaced();
                }
            }
            if let Some(next) = next_start {
                duties.set_composing(Box::new(Stated(next)));
            }
            duties
        });
        let stop = AtomicBool::new(false);
        let deferring = serving.filter(|stepping| !stepping.threaded);
        let store_us = deferring.map_or(0, |stepping| stepping.store_us);
        let mut submits = std::collections::VecDeque::<u64>::new();
        let mut free_at = 0_u64;
        let mut landing = None::<u64>;
        let mut listing = None::<u64>;
        let pace = Cell::new(1_u64);
        let once = Cell::new(false);
        let served = inline(|| {
            serve(
                &gate,
                owner,
                &stop,
                || {
                    if let Some(held) = held
                        && storage.with_suffix(|log| log.is_open()) == Ok(true)
                    {
                        held.store(true, Ordering::Release);
                    }
                    let now = round();
                    assert!(turn.get() < live + ROUNDS, "the tenure never ended");
                    set_clock(storage, &[Some(now * 1_000)]);
                    script(&mut Round {
                        now,
                        clients: &mut clients,
                        nets: &nets,
                        storage,
                        control: &control,
                        pace: &pace,
                        stop: &stop,
                        installed,
                        write_room,
                        bounds,
                        checks,
                        seats,
                        reads,
                        threaded: held.is_some(),
                        layout: plan.layout(),
                        once: &once,
                    });
                    for net in &nets {
                        net.borrow_mut().advance(turn.get());
                    }
                    for client in &mut clients {
                        client.poll(now);
                    }
                    if turn.get().is_multiple_of(pace.get()) {
                        control.tick(64);
                    }
                    now
                },
                |owner, now| {
                    PUTS.set(Some(owner.put_report()));
                    let volume = owner.volume_report();
                    LENDS.set((volume.lends, volume.lends_checked));
                    READ_COUNT.set(owner.read_count());
                    PUBLISHED.set((owner.put_report().published, None));
                    let duties = duties.as_mut()?;
                    if let Some(writes) = PASS_WRITES.get() {
                        let (writes, exit) = counted_turn(writes, duties, owner, now);
                        PASS_WRITES.set(Some(writes));
                        return exit;
                    }
                    if store_us == 0 {
                        answered(now);
                        REQUESTS.with_borrow_mut(|requests| {
                            for request in requests.iter_mut().flat_map(|list| list.drain(..)) {
                                crate::host::duties::transfer_tests::deliver(duties, &request);
                            }
                        });
                        let exit = duties.turn(owner, now);
                        STRAYED.set(duties.strayed_roll(owner).or(STRAYED.get()));
                        REFUSED.set(duties.start_refused());
                        WORDS.set(duties.start_words().map(str::to_owned));
                        TOLD.with_borrow_mut(|told| {
                            if duties.start_changed(told)
                                && let Some(line) = told.clone()
                            {
                                LINES.with_borrow_mut(|lines| lines.push(line));
                            }
                        });
                        if held.is_some_and(|held| !held.load(Ordering::Acquire)) {
                            landed(duties.lane());
                        }
                        return slot_run(duties, owner, now).or(exit);
                    }
                    let stopped = STORE_STOPPED.get();
                    let store_us = STORE_US.get().unwrap_or(store_us);
                    if landing.is_some_and(|at| now >= at) && !stopped {
                        duties.inline_lane().release();
                        (landing, free_at) = (None, now);
                    }
                    if listing.is_some_and(|at| now >= at) {
                        duties.inline_lane().release_listing();
                        listing = None;
                        LISTED.set(LISTED.get() + 1);
                    }
                    // The inline lane charges the first `store_us` before running the job, starting at
                    // `submit.max(free_at)`. The job's completion lands `store_us` later for each further store
                    // call the job sent.
                    if landing.is_none()
                        && let Some(&submit) = submits.front()
                        && !stopped
                        && now >= submit.max(free_at) + store_us
                    {
                        let before = STORE_CALLS.get();
                        duties.inline_lane().release_deferred();
                        submits.pop_front();
                        let further = (STORE_CALLS.get() - before).saturating_sub(1);
                        landing = Some(now + further * store_us);
                        if further == 0 {
                            duties.inline_lane().release();
                            (landing, free_at) = (None, now);
                        }
                    }
                    let exit = duties.turn(owner, now);
                    let waiting = duties.inline_lane().deferred_len();
                    while submits.len() < waiting {
                        submits.push_back(now);
                    }
                    if listing.is_none() && duties.inline_lane().lists() {
                        listing = Some(now + LISTING_US.get().unwrap_or(store_us));
                    }
                    slot_run(duties, owner, now).or(exit)
                },
                &mut std::io::sink(),
                PATIENCE.get().unwrap_or(u64::MAX),
            )
        });
        match served {
            Served::Ended { exit, shutdown } => {
                PUBLISHED.set((PUBLISHED.get().0, Some(shutdown.puts.published)));
                TAIL.set(Some(shutdown.tail));
                exit
            }
            Served::Kept { ending, .. } if PATIENCE.get().is_some() => {
                OWNER_KEPT.set(true);
                ending
            }
            Served::Kept { ending, .. } => panic!("the teardown kept the owner behind {ending:?}"),
        }
    })
}

/// An active upload records the request ID, whether PREPARE succeeded, and the count of fragments supplied, cut as
/// the owner's READY names the first.
pub(crate) type Upload = Option<(RequestId, bool, u32)>;

/// When `put_outcome(id)` returns an outcome, `put` retires `id` and clears `upload` before returning the outcome.
/// The boolean is true exactly when `prepare` succeeds in that call.
pub(crate) fn put<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    upload: &mut Upload,
    named: ([u8; 32], u64),
    object: &[u8],
    now: u64,
) -> (Option<UploadOutcome>, bool) {
    put_for(client, upload, named, (object, 60_000), now)
}

/// Advances one round of [`put`]; the PREPARE requests an object lifetime of `ttl_ms` milliseconds.
fn put_for<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    upload: &mut Upload,
    named: ([u8; 32], u64),
    (object, ttl_ms): (&[u8], u32),
    now: u64,
) -> (Option<UploadOutcome>, bool) {
    let ended = upload.is_some_and(|(id, ..)| client.put_outcome(id).is_some());
    let round = put_within(client, upload, named, (object, ttl_ms, 2_000_000), now);
    assert!(!ended || round.0.is_some(), "an ended upload retires");
    round
}

pub(crate) fn put_within<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    upload: &mut Upload,
    (key, version): ([u8; 32], u64),
    (object, ttl_ms, wait_us): (&[u8], u32, u64),
    now: u64,
) -> (Option<UploadOutcome>, bool) {
    match *upload {
        None => {
            if let Ok(id) = client.put(key, CacheVersion(version), now, wait_us) {
                *upload = Some((id, false, 0));
            }
        }
        Some((id, prepared, supplied)) => {
            if let Some(outcome) = client.put_outcome(id) {
                if outcome == UploadOutcome::Unknown {
                    client.abandon(id);
                }
                if !client.retire(id) {
                    return (None, false);
                }
                *upload = None;
                return (Some(outcome), false);
            } else if !prepared {
                let prepared = client.prepare(id, 0, object.len() as u32, ttl_ms);
                assert!(matches!(prepared, Ok(()) | Err(PrepareRefused::Phase)));
                *upload = Some((id, prepared.is_ok(), 0));
                return (None, prepared.is_ok());
            } else if let Some(first) = client.put_first(id) {
                // A round supplies the object's next 8,192 bytes, as it did when a fragment was 8,192 bytes:
                // every fragment of the READY's cut that ends inside them.
                let total = object.len() as u64;
                let count = FragmentGeometry::cut_fragments(first, total);
                let mut supplied = supplied;
                let mut bound = None;
                while u64::from(supplied) < count {
                    let range = FragmentGeometry::cut_fragment(first, supplied, total);
                    let step = u64::from(FRAGMENT_LEN);
                    let within = *bound.get_or_insert((range.start.div_ceil(step) + 1) * step);
                    if range.end > within {
                        break;
                    }
                    let piece = &object[range.start as usize..range.end as usize];
                    if client.supply(id, supplied, piece).is_err() {
                        break;
                    }
                    supplied += 1;
                }
                *upload = Some((id, true, supplied));
            }
        }
    }
    (None, false)
}

/// The outcomes of `count` PUTs of `body` bytes each, one fragment or less, of distinct keys, one behind
/// another, from one client of an owner that `plan`'s values start on a fresh volume of `bytes` bytes, with no
/// duties. When `retiring`, each PUT behind the first sends an INVALIDATE of the key before its own in the turn
/// of its PREPARE, so that object's units stand retired at the PUT's claim.
fn uploads(
    plan: &Plan,
    bytes: u64,
    (count, body): (usize, usize),
    retiring: bool,
) -> Vec<UploadOutcome> {
    let volume = Volume::fresh(plan, bytes);
    let (mut outcomes, mut upload) = (Vec::new(), None);
    let object = vec![0x5A_u8; body];
    let script = &mut |round: &mut Round<'_, '_>| {
        let done = outcomes.len();
        if done == count {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        let key = object_key(done as u8 + 1);
        let (outcome, prepared) = put(client, &mut upload, (key, 0), &object, round.now);
        outcomes.extend(outcome);
        // The INVALIDATE leaves at its call and the PREPARE at the round's poll, so the owner retires the
        // object ahead of this PUT's claim, in one turn.
        if retiring && prepared && done > 0 {
            let sent = client.invalidate(object_key(done as u8), 0, 0);
            assert!(sent.is_ok(), "the INVALIDATE leaves");
        }
    };
    let (exit, _) = tenure(plan, bytes, (Role::Fresh, &volume), (1, false), script);
    assert_eq!(exit, Exit::Stopped);
    outcomes
}

fn single_reach_tenure(
    plan: &Plan,
    bytes: u64,
    volume: &Volume,
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> Exit {
    let device = (DeviceKind::Nvme, nvme_facts(bytes));
    single_reach_served(
        device,
        plan,
        bytes,
        (Role::Fresh, volume),
        (2, None),
        script,
    )
}

fn single_reach_tenure_on(
    device: (DeviceKind, AttachFacts),
    plan: &Plan,
    bytes: u64,
    volume: &Volume,
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> Exit {
    single_reach_serving(device, plan, (bytes, volume), (2, None), script)
}

fn single_reach_serving(
    device: (DeviceKind, AttachFacts),
    plan: &Plan,
    (bytes, volume): (u64, &Volume),
    serving: (usize, Option<Stepping>),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> Exit {
    single_reach_served(device, plan, bytes, (Role::Fresh, volume), serving, script)
}

fn single_reach_served(
    device: (DeviceKind, AttachFacts),
    plan: &Plan,
    bytes: u64,
    (role, volume): (Role, &Volume),
    serving: (usize, Option<Stepping>),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> Exit {
    let held = (bytes, (role, volume));
    single_reach_over(device, plan, held, serving, script, |_, _, storage| {
        let client = StoreClient::open(volume.store.clone(), MemLog::default());
        Lane::inline(client.unwrap(), storage)
    })
}

/// Tests use `lane` to supply the store for the tenure's duties.
fn single_reach_over<S: Store, L: WatermarkLog>(
    (kind, facts): (DeviceKind, AttachFacts),
    plan: &Plan,
    (bytes, (role, volume)): (u64, (Role, &Volume)),
    serving: (usize, Option<Stepping>),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
    lane: impl for<'s, 'e> FnOnce(
        &HostGate,
        &'s Scope<'s, 'e>,
        &'s Storage<TestPlatform>,
    ) -> Lane<'s, S, L, TestPlatform>,
) -> Exit {
    let _assumed = assume_label(kind);
    let (storage, arena) = initialized(plan, role);
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: QUEUE.get().unwrap_or(plan.spdk().queue_depth),
        max_transfer: AttachShape::expected_grant(kind),
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(sim, Rc::clone(&volume.media), facts);
    if kind == DeviceKind::Hdd {
        // The driver of a rotating disk takes a command of four transfers.
        control.set_long_write(4 * sim.max_transfer);
        control.set_long_read(4 * sim.max_transfer);
    }
    let (record, own) = (volume.shard(), fresh_own());
    control.state_single_reach(own, record.reach);
    let connect = Admitted(move |_| Ok((disk, own, compared())));
    let time = Rc::new(Cell::new(0_u64));
    let log = fresh_tests::Log::default();
    let mut local = match role {
        Role::Fresh => fresh_tests::records(&log),
        _ => fresh_tests::holding(&log, fresh_tests::local_record()),
    };
    let recovered = recovered_clocked(
        &volume.store,
        (role, record),
        (&inputs(), &mut local),
        connect,
        (&arena, serving_clock(&time)),
    );
    let mut records = client(&volume.store);
    let mut renewal = Renewal::new(&mut records);
    let acquired = Acquired {
        tenure: recover_reach_tests::tenure(recovered),
        arena: &arena,
        control,
        time,
        renewal: Some(&mut renewal),
    };
    served(plan, &storage, acquired, serving, script, lane, None)
}

#[test]
fn the_plan_asks_two_queue_pairs_of_an_nvme_device_and_one_of_every_other() {
    let config = Config {
        volume_bytes: 1 << 26,
        object_bytes: 253_888,
        ..six_keys()
    };
    let on = |kind| planned_on(&config, kind).expect("the configuration plans");
    assert_eq!(
        on(DeviceKind::Nvme).spdk().queue_pairs,
        2,
        "the first two queues of the controller, one of an odd and one of an even id"
    );
    assert_eq!(on(DeviceKind::Hdd).spdk().queue_pairs, 1);
    let shared = planned(&configured()).expect("the lab configuration plans");
    assert_eq!(
        shared.spdk().queue_pairs,
        1,
        "a shared volume, which is ebs"
    );
}

fn nvme_owner_room(queue: Option<u32>) -> usize {
    nvme_owner(queue).0
}

fn nvme_owner(queue: Option<u32>) -> (usize, (u32, u64, u32)) {
    QUEUE.set(queue);
    let config = Config {
        volume_bytes: 1 << 25,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let objects = [vec![0x5A_u8; 253_888], vec![0xA5_u8; 253_888]];
    let (mut uploads, mut outcomes) = ([None, None], [None, None]);
    let mut fetches = [None, None];
    let (mut fetched, mut room) = ([false; 2], (0, (0, 0, 0)));
    LENT.set((0, 0));
    let script = &mut |round: &mut Round<'_, '_>| {
        room = (round.write_room, round.seats);
        for (peer, client) in round.clients.iter_mut().enumerate() {
            let object = &objects[peer];
            let key = object_key(peer as u8 + 1);
            if outcomes[peer].is_none() {
                outcomes[peer] = put(client, &mut uploads[peer], (key, 0), object, round.now).0;
            } else if !fetched[peer]
                && let Some((outcome, bytes)) = get(client, &mut fetches[peer], key, round.now)
            {
                assert_eq!((outcome, bytes == *object), (Fetched::Complete, true));
                fetched[peer] = true;
            }
        }
        if fetched == [true; 2] {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let exit = single_reach_tenure(&plan, config.volume_bytes, &volume, script);
    QUEUE.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(outcomes, [Some(UploadOutcome::Published); 2]);
    let (copied, lent) = LENT.get();
    assert!(
        lent > 0,
        "the two fills lent no piece in place and copied {copied} bytes"
    );
    room
}

/// For a `len`-byte fill, `lent_on_an_nvme_plan` returns `(bytes copied, fragments taken in place)`.
fn lent_on_an_nvme_plan(len: u32) -> (usize, usize) {
    let config = Config {
        volume_bytes: 1 << 25,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    assert!(plan.lends(), "the plan's owner lends");
    assert_eq!(plan.receive(), 2_048, "the plan's receive buffers");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let object: Vec<u8> = (0..len).map(|at| (at % 251) as u8).collect();
    let (mut upload, mut outcome, mut fetch) = (None, None, None);
    LENT.set((0, 0));
    let script = &mut |round: &mut Round<'_, '_>| {
        let (client, key) = (&mut round.clients[0], object_key(1));
        if outcome.is_none() {
            outcome = put(client, &mut upload, (key, 0), &object, round.now).0;
        } else if let Some((fetched, bytes)) = get(client, &mut fetch, key, round.now) {
            assert_eq!((fetched, bytes == object), (Fetched::Complete, true));
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let exit = single_reach_tenure(&plan, config.volume_bytes, &volume, script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(outcome, Some(UploadOutcome::Published));
    LENT.get()
}

#[test]
fn a_fill_of_241_011_bytes_on_an_nvme_plan_copies_no_byte_of_a_body_whose_check_is_out() {
    assert_eq!(
        lent_on_an_nvme_plan(241_011),
        (0, 30),
        "the bytes the fill copied and the fragments it took in place"
    );
}

#[test]
fn on_an_nvme_plan_a_fill_of_two_fragments_lends_both_and_a_fill_of_one_fragment_is_copied() {
    assert_eq!(lent_on_an_nvme_plan(15_743), (0, 2));
    let (_, in_place) = lent_on_an_nvme_plan(8_076);
    assert_eq!(in_place, 0, "the one fragment is copied");
}

/// In one receive batch, the 4,096-byte upload follows the first sixteen fragments of the 253,888-byte upload. The helper returns that turn's offers, its write lengths in submission order, and the rounds from that turn to the longer upload's outcome.
fn short_fill_behind_sixteen_fragments() -> (Vec<(u16, u64)>, u32, u64) {
    let config = Config {
        volume_bytes: 1 << 25,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let object = |len: u32| -> Vec<u8> { (0..len).map(|at| (at % 251) as u8).collect() };
    let objects = [object(253_888), object(4_096)];
    let (mut ids, mut firsts) = ([None; 2], [None; 2]);
    let (mut supplied, mut outcomes) = ([0_u32; 2], [None; 2]);
    let (mut fetches, mut fetched) = ([None, None], [false; 2]);
    let (mut mark, mut sent, mut held, mut rounds) = (0, 0, None, 0);
    let mut open = false;
    SLOTS.set(Some(4));
    WINDOW.set(Some(16));
    SOURCES.set(Some(33));
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            assert!(rounds < CEILING_ROUNDS, "the journal opens");
            return;
        }
        if firsts.iter().any(Option::is_none) {
            for (peer, client) in round.clients.iter_mut().enumerate() {
                let Some(id) = ids[peer] else {
                    let named = (object_key(peer as u8 + 1), CacheVersion(0));
                    ids[peer] = client.put(named.0, named.1, round.now, 2_000_000).ok();
                    continue;
                };
                let _ = client.prepare(id, 0, objects[peer].len() as u32, 60_000);
                firsts[peer] = client.put_first(id);
            }
            return;
        }
        if sent == rounds - 1 && held.is_none() {
            let events = round.control.events();
            let evicted = round.control.logged() - events.len() as u64;
            let lens = (events.iter().skip((mark - evicted) as usize))
                .filter_map(|event| match *event {
                    Event::Submitted(token, Operation::Write) => {
                        round.control.submitted_write_len(token)
                    }
                    _ => None,
                })
                .collect::<Vec<u32>>();
            held = crate::net::OFFERS
                .take()
                .map(|offers| (offers.offered, lens));
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            let (id, first) = (ids[peer].expect("granted"), firsts[peer].expect("granted"));
            let total = objects[peer].len() as u64;
            if outcomes[peer].is_none() {
                while supplied[peer] < FragmentGeometry::cut_fragments(first, total) as u32 {
                    let range = FragmentGeometry::cut_fragment(first, supplied[peer], total);
                    let piece = &objects[peer][range.start as usize..range.end as usize];
                    if client.supply(id, supplied[peer], piece).is_err() {
                        break;
                    }
                    supplied[peer] += 1;
                }
                while client.poll(round.now).sent > 0 {}
                outcomes[peer] = client.put_outcome(id).map(|outcome| (outcome, rounds));
                if let Some((outcome, _)) = outcomes[peer] {
                    assert_eq!(outcome, UploadOutcome::Published, "upload {peer}");
                    assert!(client.retire(id), "an ended upload retires");
                }
            } else if !fetched[peer] {
                let key = object_key(peer as u8 + 1);
                if let Some((outcome, bytes)) = get(client, &mut fetches[peer], key, round.now) {
                    assert_eq!((outcome, bytes == objects[peer]), (Fetched::Complete, true));
                    fetched[peer] = true;
                }
            }
        }
        if sent == 0 {
            (sent, mark) = (rounds, round.control.logged());
            crate::net::OFFERS.set(Some(crate::net::Offers::default()));
        }
        if fetched == [true; 2] {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held_volume = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held_volume, (2, Some(LAB)), script);
    SLOTS.set(None);
    WINDOW.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    let ended = outcomes.map(|ended| ended.expect("the upload ended"));
    assert_eq!(
        ended.map(|(outcome, _)| outcome),
        [UploadOutcome::Published; 2]
    );
    let (mut offers, lens) = held.expect("the turn's record");
    let mut seen = [false; 2];
    offers.retain(|(peer, _)| !std::mem::replace(&mut seen[usize::from(*peer)], true));
    (offers, lens[0], ended[0].1 - sent)
}

#[test]
fn on_an_nvme_plan_a_fill_of_4_096_bytes_behind_a_batch_of_sixteen_fragments_is_offered_behind_four_claims()
 {
    let _pace = AskedTwice::held();
    assert_eq!(
        short_fill_behind_sixteen_fragments(),
        (vec![(1, 4), (0, 17)], 8_192, 3),
        "each upload's first offer with the fragments claimed ahead of it, the turn's first write, and \
         the rounds from the batch to the longer upload's outcome"
    );
}

#[test]
fn an_owner_from_an_nvme_plan_is_live_under_the_serving_gate_and_publishes_a_put_of_each_client() {
    assert_eq!(
        nvme_owner_room(None),
        23 + 1,
        "23 write slots and the unclaimed metadata slot"
    );
}

#[test]
fn an_owner_from_an_nvme_plan_counts_no_read_until_its_rewrites_are_on() {
    let hits_counted = |on| {
        REWRITES.set(on);
        nvme_owner(None);
        READ_COUNT.take()
    };
    assert_eq!(hits_counted(false), None);
    let on = hits_counted(true).expect("the rewrites are on");
    assert_eq!(
        on.bytes,
        2 * 497 * 512,
        "two records, each 253,888 bytes and its header to the end of a sector"
    );
    assert!(
        (8..=12).contains(&on.blocks),
        "each record is read by two commands, of two or three blocks each: {on:?}"
    );
    assert_eq!(
        on.earlier,
        Some(0),
        "the owner turned them on ahead of its first read"
    );
}

#[test]
fn an_owner_from_an_nvme_plan_holds_168_reads_and_7_300_000_bytes_of_their_records_out_over_288_buffers()
 {
    assert_eq!(
        nvme_owner(None).1,
        (168, 7_300_000, 288),
        "the serving start hands the volume the byte limit of the shape its gate derived; a start that \
         handed none would back 96 GETs of three buffers and refuse the 168 of the plan"
    );
    assert_eq!(
        (nvme_owner(Some(48)).1, nvme_owner(Some(24)).1),
        ((36, 7_300_000, 288), (16, 7_300_000, 288)),
        "a driver of 48 commands holds 36 read commands and one of 24 holds 16, with a GET for each"
    );
}

#[test]
fn each_of_three_owners_of_one_drive_holds_168_reads_and_a_third_of_its_bytes_out_from_its_start_on()
 {
    let started = |owners| {
        OWNERS.set(Some(owners));
        let seats = nvme_owner(None).1;
        OWNERS.set(None);
        seats
    };
    let (reads, bytes, buffers) = started(3);
    assert_eq!(
        (reads, bytes, buffers),
        (168, 2_433_333, 288),
        "a start whose grant states three owners of its drive: the count is each owner's own and the \
         drive's 7,300,000 bytes are divided; a rule that divided the count would leave 56"
    );
    assert!(
        u64::from(reads) * 8_192 <= bytes && 3 * bytes <= 7_300_000,
        "168 hits of 4,096 bytes, each a record of at most 8,192, are 1,376,256 bytes out, so their \
         count binds them and the third does not; the three thirds are 7,299,999"
    );
    assert_eq!(
        started(2),
        (168, 3_650_000, 288),
        "the share is the one its start's grant states: an owner that starts once one of the three has \
         ended, under a grant of two, holds half"
    );
}

#[test]
fn an_owner_from_an_nvme_plan_over_a_driver_that_keeps_48_or_24_commands_is_live_with_that_driver_s_write_slots()
 {
    assert_eq!(
        nvme_owner_room(Some(48)),
        11 + 1,
        "a driver of 48 commands: 11 write slots and the unclaimed metadata slot"
    );
    assert_eq!(
        nvme_owner_room(Some(24)),
        7 + 1,
        "a driver of 24 commands: 7 write slots and the unclaimed metadata slot"
    );
}

fn put_behind_a_held_read(entry: NvmeBinding, fields: Fields) -> u64 {
    use crate::storage::device::Operation;
    use crate::storage::owner_fixture::last_read;
    let config = Config {
        volume_bytes: 1 << 26,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = Plan::of(&config, cpus(), Some(&entry)).expect("the configuration plans");
    assert_eq!((plan.owner.put.puts, plan.owner.put.peer_puts), (32, 16));
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let reach = crate::bind::identity_reach(entry.kind, entry.pci);
    let shard = first_generation(single(fresh_tests::shard_record(0), reach));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let objects = [vec![0x5A_u8; 4_000], vec![0xA5_u8; 4_000]];
    let (mut upload, mut fetch, mut fetched) = (None, None, None);
    let (mut first, mut second) = (None, None);
    let (mut reads, mut held) = (None, None);
    let (mut begun, mut ended) = (0, 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        let (filler, reader) = round.clients.split_at_mut(1);
        let (filler, reader) = (&mut filler[0], &mut reader[0]);
        if first.is_none() {
            first = put(
                filler,
                &mut upload,
                (object_key(1), 0),
                &objects[0],
                round.now,
            )
            .0;
            return;
        }
        if fetched.is_none() {
            fetched = get(reader, &mut fetch, object_key(1), round.now);
        }
        let Some(token) = held else {
            let accepted = round.control.accepted(Operation::Read);
            if *reads.get_or_insert(accepted) < accepted {
                let token = last_read(round.control).expect("the GET's read command");
                round.control.hold(token);
                held = Some(token);
                begun = round.now;
            }
            return;
        };
        if second.is_none() {
            second = put(
                filler,
                &mut upload,
                (object_key(2), 0),
                &objects[1],
                round.now,
            )
            .0;
            if second.is_some() {
                ended = round.now;
                round.control.release(token);
            }
        } else if fetched.is_some() {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let facts = facts_sized(fields, config.volume_bytes / 512);
    let name = String::new;
    let facts = DeviceAcceptance::form_over(entry.kind, name(), name(), entry.pci, facts, true).0;
    let device = (entry.kind, facts);
    let exit = single_reach_tenure_on(device, &plan, config.volume_bytes, &volume, script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        (first, second),
        (
            Some(UploadOutcome::Published),
            Some(UploadOutcome::Published)
        )
    );
    let fetched = fetched.map(|(outcome, bytes)| (outcome, bytes == objects[0]));
    assert_eq!(fetched, Some((Fetched::Complete, true)));
    ended - begun
}

#[test]
fn a_put_on_the_plan_of_an_hdd_disk_keeps_its_ready_behind_a_read_that_does_not_end_and_publishes_a_second_later()
 {
    let durable = Fields { vwc: 0, ..HDD_CD02 };
    let waited = put_behind_a_held_read(direct_hdd(), durable);
    assert!(
        (1_000_000..1_010_000).contains(&waited),
        "the PUT ends {waited} us behind the hold of the read command"
    );
}

#[test]
fn a_put_on_the_plan_of_an_attached_hdd_volume_publishes_beside_a_read_that_does_not_end() {
    let waited = put_behind_a_held_read(mapped(DeviceKind::Hdd), HDD_8061);
    assert!(
        waited < 10_000,
        "the PUT ends {waited} us behind the hold of the read command"
    );
}

/// An owner started from the plan's values takes a PUT past its fill records and a key past its key count in
/// one tenure. The index holds four fill records, and the storage 38 object slots for the six keys. Seven
/// PUTs of seven keys, each ended before the next begins, therefore need a fill record serviced by the fifth,
/// which the plan's caps fund. The seventh key is one past the count: the index admits an entry for each slot,
/// so the seventh PUT uses an available index entry and publishes the key.
#[test]
fn an_owner_from_the_plan_publishes_past_its_fill_records_and_its_key_count_in_one_tenure() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    // The index keeps four fill records, whatever the request table holds.
    assert_eq!(plan.index.fills(), [4]);
    let outcomes = uploads(&plan, config.volume_bytes, (7, 8192), false);
    // Four fill records: the fifth BEGIN is granted only behind a record that maintenance serviced.
    assert_eq!(outcomes[..5], [UploadOutcome::Published; 5]);
    assert_eq!(outcomes[5..], [UploadOutcome::Published; 2]);
}

/// A PUT is admitted beside one retired object of the largest charge. The second of two PUTs of the largest
/// body sends an INVALIDATE of the first's key in the turn of its PREPARE, so the first object's units stand
/// retired and not yet returned at the second's claim.
/// An allowance of one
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
/// watermarks are not those of the plan's storage configuration: the storage of a second plan, of the same
/// keys and a smaller largest object, in which two marks differ, and three storages that differ in one mark
/// each, so a comparison that leaves one mark out takes a row's storage and fails the case.
#[test]
fn the_caps_are_refused_over_a_storage_whose_watermarks_are_not_the_plans() {
    let plan = planned(&six_keys()).expect("the configuration plans");
    let unwatched = storage_watched(|_| None);
    let words = "the storage answers no maintenance watermarks".to_owned();
    assert_eq!(plan.owner(&unwatched), Err(words));
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    assert!(plan.owner(&storage).is_ok());
    let sized = |keys_max, object_bytes| {
        let config = Config {
            keys_max,
            object_bytes,
            ..six_keys()
        };
        let plan = planned(&config).expect("the configuration plans");
        let storage = plan.storage(TestPlatform::heap(4096));
        let storage = storage.expect("the storage initializes");
        assert!(plan.owner(&storage).is_ok());
        (plan, storage)
    };
    let (_, smaller) = sized(6, 8_128);
    let words = "the storage holds other maintenance watermarks than the plan's: \
        Some(VolumeWatermarks { low_units: 61, min_free_slots: 68, retired_units: 48, apart_units: 39, read_units: 3, \
        spare_rights: 1 }) against \
        Some(VolumeWatermarks { low_units: 85, min_free_slots: 68, retired_units: 64, apart_units: 65, read_units: 5, \
        spare_rights: 1 })";
    assert_eq!(plan.owner(&smaller), Err(words.to_owned()));
    // The free-slot floor alone differs.
    let (wide, _) = sized(4, 24 << 10);
    let floor = storage_watched_over(72, |_| {
        Some(VolumeWatermarks {
            low_units: 109,
            min_free_slots: 69,
            retired_units: 80,
            apart_units: 91,
            read_units: 7,
            spare_rights: 1,
        })
    });
    let words = "the storage holds other maintenance watermarks than the plan's: \
        Some(VolumeWatermarks { low_units: 109, min_free_slots: 69, retired_units: 80, apart_units: 91, read_units: 7, \
        spare_rights: 1 }) against \
        Some(VolumeWatermarks { low_units: 109, min_free_slots: 68, retired_units: 80, apart_units: 91, read_units: 7, \
        spare_rights: 1 })";
    assert_eq!(wide.owner(&floor), Err(words.to_owned()));
    // The retired allowance alone differs.
    let (four, _) = sized(4, 16 << 10);
    let allowance = storage_watched_over(72, |_| {
        Some(VolumeWatermarks {
            low_units: 85,
            min_free_slots: 68,
            retired_units: 65,
            apart_units: 65,
            read_units: 5,
            spare_rights: 1,
        })
    });
    let words = "the storage holds other maintenance watermarks than the plan's: \
        Some(VolumeWatermarks { low_units: 85, min_free_slots: 68, retired_units: 65, apart_units: 65, read_units: 5, \
        spare_rights: 1 }) against \
        Some(VolumeWatermarks { low_units: 85, min_free_slots: 68, retired_units: 64, apart_units: 65, read_units: 5, \
        spare_rights: 1 })";
    assert_eq!(four.owner(&allowance), Err(words.to_owned()));
    // The low-unit mark alone differs.
    let low = storage_watched_over(72, |_| {
        Some(VolumeWatermarks {
            low_units: 110,
            min_free_slots: 68,
            retired_units: 80,
            apart_units: 91,
            read_units: 7,
            spare_rights: 1,
        })
    });
    let words = "the storage holds other maintenance watermarks than the plan's: \
        Some(VolumeWatermarks { low_units: 110, min_free_slots: 68, retired_units: 80, apart_units: 91, read_units: 7, \
        spare_rights: 1 }) against \
        Some(VolumeWatermarks { low_units: 109, min_free_slots: 68, retired_units: 80, apart_units: 91, read_units: 7, \
        spare_rights: 1 })";
    assert_eq!(wide.owner(&low), Err(words.to_owned()));
}

/// One round of a GET of `key`: the request goes out, its fragments are taken as they arrive, and the outcome
/// returns beside the bytes in the round the client holds it, behind which `fetch` is empty.
fn get<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    fetch: &mut Option<(RequestId, Vec<u8>)>,
    key: [u8; 32],
    now: u64,
) -> Option<(Fetched, Vec<u8>)> {
    let Some((id, bytes)) = fetch else {
        let sent = client.get(key, 1 << 16, 1 << 20, now, 2_000_000);
        *fetch = sent.ok().map(|id| (id, Vec::new()));
        return None;
    };
    while let Some(fragment) = client.take(*id) {
        bytes.extend_from_slice(fragment.bytes());
    }
    let outcome = client.outcome(*id)?;
    assert!(client.retire(*id), "an ended GET retires");
    fetch.take().map(|(_, bytes)| (outcome, bytes))
}

/// The rounds of the plan's capture ceiling: 60 seconds of the serve loop's rounds of 100 microseconds.
const CEILING_ROUNDS: u64 = 600_000;

/// Whether the tenure's suffix log stands idle with its head durable, behind one block or more: a power cut then
/// finds on the media each change the tenure acknowledged.
fn journal_at_rest(round: &Round<'_, '_>) -> bool {
    let log = round
        .storage
        .with_suffix(|log| (log.idle(), log.head(), log.durable()));
    matches!(log, Ok((true, head, durable)) if head == durable && head > 0)
}

/// Whether the head of the tenure's suffix log stands within half a margin of the point where a planned restart is due.
fn journal_spent(round: &Round<'_, '_>, margin: u64) -> bool {
    let left = round
        .storage
        .with_suffix(|log| log.bound().saturating_sub(log.head()));
    left.is_ok_and(|left| left <= margin + margin / 2)
}

#[test]
fn an_owner_from_the_plan_names_a_checkpoint_at_its_open_and_the_next_a_time_ceiling_behind_it() {
    // The lab configuration and the wider sizing, under the endpoint identifier that the fixture's client names.
    let lab = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let wide = Config {
        keys_max: 2_049,
        ..lab.clone()
    };
    on_threads(
        [(lab, 1_024_u64), (wide.clone(), 2_049)],
        |(config, most)| {
            let plan = planned(&config).expect("the configuration plans");
            let volume = Volume::fresh(&plan, config.volume_bytes);
            assert_eq!(volume.shard().checkpoint, None);
            let (key, object) = (object_key(1), vec![0x5A_u8; 8192]);
            let (mut upload, mut sent, mut opened) = (None, 0_u64, false);
            let (mut rounds, mut named, mut last) = (0_u64, Vec::new(), None);
            let (mut cut, mut behind) = (0_u64, 0_u64);
            let script = &mut |round: &mut Round<'_, '_>| {
                rounds += 1;
                // The store's record is read each hundredth round: a round holds no more than a part of a pass.
                if rounds % 100 == 0 {
                    let record = volume.shard();
                    if record.checkpoint != last {
                        named.push(rounds);
                        last = record.checkpoint;
                    }
                    opened = !record.ancestry.as_slice().is_empty();
                    cut = record.cut;
                }
                // Successive versions of `key` grow the replay suffix from the first checkpoint's `cut`. Once `behind`
                // exceeds `most`, only an in-flight upload can finish.
                if named.len() == 1 && opened {
                    let replayed = round.storage.with_suffix(|log| log.blocks_from(cut));
                    behind = replayed.ok().flatten().unwrap_or(behind);
                    let client = &mut round.clients[0];
                    if (upload.is_some() || behind <= most)
                        && let Some(outcome) =
                            put(client, &mut upload, (key, sent), &object, round.now).0
                    {
                        assert_eq!(outcome, UploadOutcome::Published, "change {sent}");
                        sent += 1;
                    }
                }
                let late =
                    (named.is_empty() && rounds == 1_000) || rounds == CEILING_ROUNDS + 1_000;
                if named.len() == 2 || late {
                    round.stop.store(true, Ordering::Relaxed);
                }
            };
            let fresh = (Role::Fresh, &volume);
            let (exit, warm) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
            assert_eq!((exit, warm), (Exit::Stopped, false));
            let [first, second] = named[..] else {
                panic!("the tenure names two checkpoints: {named:?}");
            };
            assert!(
                first <= 1_000,
                "the first checkpoint, from the open: {named:?}"
            );
            assert!(
                behind > most,
                "{behind} blocks of {sent} changes behind the first checkpoint"
            );
            assert!(
                (CEILING_ROUNDS..CEILING_ROUNDS + 1_000).contains(&second),
                "the next checkpoint, one ceiling behind the first pass's start and no earlier: {named:?}"
            );
        },
    );
    let plan = planned(&wide).expect("the configuration plans");
    let serving = plan.serving(
        Plane(Box::new(fresh_tests::plane())),
        wide.periods,
        hosted(&plan, &Rc::default()),
    );
    let (policy, headroom, PassShape { defer_blocks, .. }) =
        serving.capture.expect("the plan gives a capture policy");
    assert_eq!(
        defer_blocks, 2_049,
        "a quarter of the 8,199 delta blocks of 2,049 keys, a share for each of the layout's four slots"
    );
    let bounds = (
        policy.n_max,
        policy.slot_bound,
        policy.q_cap,
        policy.extent_words,
    );
    assert_eq!(bounds, (2_245, 2_245, 2_245, 2_245));
    // The starts of successive passes are 60 seconds apart.
    let paced = (
        policy.time_ceiling_ns,
        policy.paced_unit_ns,
        headroom.limit(),
    );
    assert_eq!(paced, (60_000_000_000, 122_071, 1 << 30));
    let roll = serving.roll.map(|(cap, least_us)| (cap.cap_us(), least_us));
    assert_eq!(roll, Some((10_000_000, 50_000_000)));
    assert!(roll.is_some_and(|(_, least_us)| least_us * 1_000 < paced.0));
    assert!(serving.requests.is_none() && serving.status_us.is_none());
}

/// A power cut behind an acknowledged PUT on a fresh volume restarts warm on that object. A fresh tenure's
/// journal opens behind its first checkpoint, which the tenure publishes from its open, ahead of the plan's time
/// ceiling: the record then names a checkpoint and holds the tenure's suffix. A PUT behind that is published,
/// and once the suffix log stands idle with its head durable the power is cut. The restart from the same plan
/// carries a warm source into its bring-up and serves the object with its bytes.
///
/// The PUT waits for the suffix, which opens behind the checkpoint the tenure publishes from its open, and the
/// case bounds that wait a thousand rounds behind the ceiling; the cut waits for the log's rest no longer than a
/// thousand rounds behind the PUT's end. So a start with no capture policy, which names no checkpoint and opens
/// no suffix, still takes the PUT and the cut, and its restart is cold: the case then fails at the restart's warm
/// source.
#[test]
fn a_power_cut_behind_an_acknowledged_put_on_a_fresh_volume_restarts_warm_on_the_object() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (key, object) = (object_key(1), vec![0x5A_u8; 8192]);
    let (mut upload, mut outcome, mut cut) = (None, None, None::<Volume>);
    let (mut rounds, mut begun, mut waited) = (0_u64, false, 0_u32);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        rounds += 1;
        if !begun {
            let record = volume.shard();
            let open = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
            begun = open || rounds == CEILING_ROUNDS + 1_000;
            return;
        }
        if outcome.is_none() {
            let client = &mut round.clients[0];
            (outcome, _) = put(client, &mut upload, (key, 0), &object, round.now);
            return;
        }
        waited += 1;
        if journal_at_rest(round) || waited == 1_000 {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (_, warm) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    assert!(!warm, "a fresh volume holds no checkpoint to load");
    assert_eq!(outcome, Some(UploadOutcome::Published));
    let cut = cut.expect("the power was cut behind the PUT");

    let (mut fetch, mut fetched) = (None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if fetched.is_some() {
            return;
        }
        fetched = get(&mut round.clients[0], &mut fetch, key, round.now);
        if fetched.is_some() {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = tenure(&plan, config.volume_bytes, restart, (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    assert_eq!(fetched, Some((Fetched::Complete, object)));
}

#[test]
fn a_put_behind_a_fresh_tenure_s_first_unit_write_waits_for_the_open_ahead_of_its_grant() {
    const SECOND: u64 = 1_000_000 / ROUND_US;
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let (key, object) = (object_key(1), vec![0x5A_u8; 8192]);
    let published = Some(UploadOutcome::Published);
    for store_us in [10_000, 20_000] {
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let (mut upload, mut first, mut second) = (None, None, None);
        let (mut rounds, mut held_at, mut opened_at) = (0_u64, None, None);
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            let log = (round.storage).with_suffix(|log| (log.required(), log.is_open()));
            let (required, open) = log.unwrap_or((false, false));
            if open {
                opened_at.get_or_insert(rounds);
            } else if required {
                held_at.get_or_insert(rounds);
            }
            let client = &mut round.clients[0];
            if held_at.is_some() && first.is_none() {
                (first, _) = put(client, &mut upload, (key, 0), &object, round.now);
            } else if open && first.is_some() && second.is_none() {
                (second, _) = put(client, &mut upload, (key, 1), &object, round.now);
            }
            if second.is_some() || rounds == 10 * SECOND {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let stepping = Stepping { store_us, ..LAB };
        let fresh = (Role::Fresh, &volume);
        let serving = (1, Some(stepping));
        let (exit, warm) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
        assert_eq!((exit, warm), (Exit::Stopped, false));
        let puts = PUTS.take().expect("the tenure's owner reported its PUTs");
        let closed = held_at.zip(opened_at).map(|(held, opened)| opened - held);
        assert_eq!(
            (
                first,
                puts.failed_publish,
                puts.refused_journal,
                puts.journal_waits
            ),
            (published, 0, 0, 1),
            "a store call of {store_us} us: the PUT offered at round {held_at:?}, behind the first pass's unit \
             write, waits for the open, which comes {closed:?} rounds later: {puts:?}"
        );
        assert!(
            opened_at.is_some_and(|at| at < SECOND),
            "a store call of {store_us} us: the log opens inside a second of the fixture's clock, where the time \
             ceiling is sixty: {opened_at:?}"
        );
        assert_eq!(second, published, "a store call of {store_us} us");
    }
}

#[test]
fn under_a_store_of_twenty_milliseconds_a_cold_restart_behind_a_power_cut_opens_its_log_inside_a_second_under_fills_alone()
 {
    const CUT_AT: u64 = 300;
    const KEYS: u64 = 64;
    const SECOND: u64 = 1_000_000 / ROUND_US;
    let config = Config {
        volume_bytes: 1 << 24,
        keys_max: KEYS,
        ..six_keys()
    };
    let plan = planned(&config).expect("the configuration plans");
    let bytes = config.volume_bytes;
    let object = vec![0x5A_u8; 8192];
    let stepping = Stepping {
        store_us: 20_000,
        ..LAB
    };
    let filled = |role: Role, volume: &Volume, cut_at: Option<u64>, offered_from: u64| {
        let (mut upload, mut sent, mut published) = (None, 0_u64, 0_u64);
        let (mut rounds, mut first) = (0_u64, None);
        let (mut opened, mut cut) = (None, None::<Volume>);
        let script = &mut |round: &mut Round<'_, '_>| {
            if cut.is_some() {
                return;
            }
            rounds += 1;
            if round.storage.with_suffix(|log| log.is_open()) == Ok(true) {
                opened = Some((rounds, published, first));
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            if cut_at == Some(rounds) {
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            if rounds == 10 * SECOND {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            if rounds < offered_from {
                return;
            }
            let named = (object_key((sent % KEYS) as u8 + 1), sent / KEYS);
            let client = &mut round.clients[0];
            if let (Some(outcome), _) = put(client, &mut upload, named, &object, round.now) {
                sent += 1;
                published += u64::from(outcome == UploadOutcome::Published);
                first.get_or_insert(outcome);
            }
        };
        let held = (role, volume);
        let (_, warm) = tenure_under(&plan, bytes, held, (1, Some(stepping)), script);
        (warm, opened, cut)
    };
    let cut_behind_fills = || {
        let fresh = Volume::fresh(&plan, bytes);
        let (_, opened, cut) = filled(Role::Fresh, &fresh, Some(CUT_AT), 0);
        assert_eq!(
            opened, None,
            "premise: the power is cut ahead of the log's open"
        );
        cut.expect("the power was cut")
    };
    let (warm, quiet, _) = filled(Role::Restart, &cut_behind_fills(), None, u64::MAX);
    assert!(!warm, "premise: the restart opens cold");
    let (quiet_at, ..) = quiet.expect("a quiet restart's log opens inside ten seconds");
    let offered_from = quiet_at.saturating_sub(750);
    let (warm, opened, _) = filled(Role::Restart, &cut_behind_fills(), None, offered_from);
    assert!(!warm, "premise: the restart opens cold");
    let (at, ahead, first) = opened.expect("the restart's log opens inside ten seconds");
    assert_eq!(
        (first, ahead),
        (None, 0),
        "the first fill, offered from round {offered_from}, behind the restart's first unit write, waits for the open"
    );
    assert!(
        at < SECOND,
        "the restart's log opens at round {at} with {ahead} PUTs published ahead of it: inside a second of the \
         fixture's clock, where the time ceiling is sixty"
    );
}

/// A tenure of the lab configuration takes the changes its delta region holds and no more, and a restart behind
/// its bound opens warm on its objects and takes a PUT again.
/// With the suffix log idle and its head durable the power is cut,
/// and the stored record names the whole region for replay. A tenure whose suffix has not opened a thousand
/// rounds behind the ceiling is stopped, and the case fails for the PUTs it did not publish.
///
/// The restart from the same plan carries a warm source into its bring-up and serves each of the eight keys
/// with the bytes of its last version. Its own log stays closed behind the full region until it publishes a
/// checkpoint, which the plan's capture policy starts for the publication the suffix asks: a pass over eight
/// members under the plan's headroom. Behind that checkpoint the tenure takes a PUT, inside a thousand rounds
/// of its GETs.
#[test]
fn a_tenure_at_its_journals_bound_refuses_puts_and_restarts_warm_on_its_objects() {
    at_its_journals_bound(4_096, true);
}

#[test]
fn an_owner_of_the_plan_s_most_keys_restarts_warm_behind_a_full_region_and_builds_its_side_list() {
    let _memory = holding_mib(580);
    let most = Config {
        keys_max: 1_834_944,
        ..configured()
    };
    let plan = standing(&most).expect("the largest sizing plans");
    let mut side = EngineBudget::new(BUDGET);
    CapturePolicy::new(plan.capture, 0, &mut side).expect("the side list alone");
    assert_eq!(side.used(), 104 * 1_835_008 + 34_032);
    at_its_journals_bound(most.keys_max, true);
}

#[test]
fn a_tenure_publishes_ahead_of_its_journals_bound_and_its_restart_takes_a_put_at_once() {
    let _memory = holding_mib(620);
    on_threads([4_096, 1_834_944], |keys_max| {
        at_its_journals_bound(keys_max, false);
    });
}

fn at_its_journals_bound(keys_max: u64, by_margin: bool) {
    let _pace = AskedTwice::held();
    const KEYS: u64 = 8;
    let config = Config {
        keys_max,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = standing(&config).expect("the lab configuration plans");
    assert_eq!(delta_blocks(&plan.layout()), 16_387);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    // Each PUT's bytes name its key and its version, so a served object says which version it is.
    let object = |key: u64, version: u64| {
        let mut bytes = vec![0x5A_u8; 1024];
        bytes[0] = key as u8;
        bytes[1..9].copy_from_slice(&version.to_le_bytes());
        bytes
    };
    let (mut upload, mut published, mut refused) = (None, 0_u64, 0_u32);
    let (mut open, mut rest, mut cut) = (false, 0_u32, None::<Volume>);
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        round.write_journal_once();
        rounds += 1;
        if !open {
            let record = volume.shard();
            open = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
            // A tenure whose suffix stands closed a thousand rounds behind the ceiling is stopped, no PUT sent.
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
        }
        if !open || cut.is_some() {
            return;
        }
        if refused == 2 {
            if journal_at_rest(round) {
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if rest > 0 {
            rest -= 1;
            return;
        }
        let (key, version) = (published % KEYS, published / KEYS);
        let bytes = object(key, version);
        let client = &mut round.clients[0];
        let named = (object_key(key as u8 + 1), version);
        match put(client, &mut upload, named, &bytes, round.now).0 {
            None => {}
            Some(UploadOutcome::Published) => {
                // A refusal ahead of the bound is not forgotten: no PUT is published behind one.
                assert_eq!(refused, 0, "a PUT was published behind a refusal");
                published += 1;
            }
            Some(UploadOutcome::Failed(Status::ObjectPressure)) => {
                (refused, rest) = (refused + 1, 600)
            }
            Some(other) => panic!("a PUT ended {other:?} behind {published} publications"),
        }
    };
    let fresh = (Role::Fresh, &volume);
    match by_margin {
        true => tenure_by_margin(&plan, config.volume_bytes, fresh, 1, script),
        false => {
            let stepping = Stepping { close: true, ..LAB };
            let serving = (1, Some(stepping));
            tenure_under(&plan, config.volume_bytes, fresh, serving, script)
        }
    };
    assert_eq!(
        published,
        3 * 16_350,
        "three PUTs share each block that gathers for the two milliseconds of the plan"
    );
    // The two PUTs the bound refused waited for that room and ended with no grant: the wrong form takes each whole
    // and refuses its publication.
    let puts = PUTS.take().expect("the tenure's owner reported its PUTs");
    assert_eq!(
        (puts.failed_publish, puts.refused_journal),
        (0, 2),
        "{puts:?}"
    );
    let cut = cut.expect("the power was cut at the bound");
    // The record the restart loads names the whole region for replay: its cut stands at the region's first block.
    let stored = cut.shard();
    let spans: Vec<_> = (stored.ancestry.as_slice().iter())
        .map(|suffix| (suffix.start, suffix.certified, suffix.end))
        .collect();
    assert_eq!(spans, vec![(0, 16_350, 16_387)]);
    let behind = 16_387 - stored.cut;
    match by_margin {
        true => assert_eq!(behind, 16_387),
        false => assert!(
            (33..=8_193).contains(&behind),
            "{behind} blocks behind the bound"
        ),
    }

    let (mut fetch, mut served) = (None, Vec::new());
    let (mut upload, mut taken, mut rounds) = (None, false, 0_u64);
    let mut refused = 0_u32;
    let walk = match by_margin {
        true => u64::from(plan.layout().entries) / 41,
        false => 0,
    };
    let mut reads = 0;
    let script = &mut |round: &mut Round<'_, '_>| {
        reads = round.reads;
        if (served.len() as u64) < KEYS {
            let key = object_key(served.len() as u8 + 1);
            served.extend(get(&mut round.clients[0], &mut fetch, key, round.now));
            return;
        }
        rounds += 1;
        if taken || rounds == 1_000 + walk {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        let bytes = object(0, 129);
        match put(client, &mut upload, (object_key(1), 129), &bytes, round.now).0 {
            Some(UploadOutcome::Published) => taken = true,
            Some(UploadOutcome::Failed(Status::Contended)) => refused += 1,
            None => {}
            Some(other) => panic!("the restart's PUT ended {other:?}"),
        }
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = match by_margin {
        true => tenure_by_margin(&plan, config.volume_bytes, restart, 1, script),
        false => tenure(&plan, config.volume_bytes, restart, (1, true), script),
    };
    assert_eq!((exit, warm), (Exit::Stopped, true));
    assert!(reads < 512, "{reads} reads");
    let last = |key: u64| {
        (
            Fetched::Complete,
            object(key, if key < 2 { 6_131 } else { 6_130 }),
        )
    };
    assert_eq!(served, (0..KEYS).map(last).collect::<Vec<_>>());
    assert!(taken, "the restarted tenure takes no PUT");
    let record = cut.shard();
    if !by_margin {
        assert_eq!(refused, 0, "a PUT of the restarted tenure was refused");
        let kept = (record.checkpoint, record.cut);
        assert_eq!(kept, (stored.checkpoint, stored.cut));
        let starts: Vec<_> = (record.ancestry.as_slice().iter())
            .map(|suffix| suffix.start)
            .collect();
        assert_eq!(starts, vec![0, 16_387]);
        return;
    }
    // The restarted tenure's log opened behind a checkpoint of its own: the second slot, the first capture of
    // another session, of two units, the slot's first and one of the eight keys' entries, with the record's cut
    // at the region's end, where its suffix starts.
    let named = record.checkpoint.expect("the restart names a checkpoint");
    assert_ne!(
        Some(named.session),
        stored.checkpoint.map(|named| named.session)
    );
    assert_eq!((named.slot, named.capture, named.units), (1, 1, 2));
    let starts: Vec<_> = (record.ancestry.as_slice().iter())
        .map(|suffix| suffix.start)
        .collect();
    assert_eq!((record.cut, starts), (16_387, vec![16_387]));
}

#[path = "plan_roll_tests.rs"]
mod roll;

#[path = "plan_flush_tests.rs"]
mod flush;

#[path = "plan_ring_tests.rs"]
mod ring;

#[path = "plan_burst_tests.rs"]
mod burst;

#[path = "plan_cut_log_tests.rs"]
mod cut_log;

#[path = "plan_small_first_tests.rs"]
mod small_first;

#[path = "plan_get_window_tests.rs"]
mod get_window;

#[path = "plan_bytes_back_tests.rs"]
mod bytes_back;

#[path = "plan_clients_tests.rs"]
mod clients;

#[path = "plan_joined_pages_tests.rs"]
mod joined_pages;

#[path = "plan_put_receipts_tests.rs"]
mod put_receipts;

#[path = "plan_life_tests.rs"]
mod life;

#[path = "plan_ended_first_tests.rs"]
mod ended_first;

#[path = "plan_put_flows_tests.rs"]
mod put_flows;

#[path = "plan_full_table_tests.rs"]
mod full_table;

#[path = "plan_places_tests.rs"]
mod places;

#[path = "plan_ahead_tests.rs"]
mod ahead;

#[path = "plan_journal_wait_tests.rs"]
mod journal_wait;

#[path = "plan_parts_tests.rs"]
mod parts;

#[path = "plan_edges_tests.rs"]
mod edges;

#[path = "plan_pressed_tests.rs"]
mod pressed;

#[path = "plan_offers_tests.rs"]
mod offers;

#[path = "plan_journal_forms_tests.rs"]
mod journal_forms;

fn turning_key(index: u32) -> [u8; 32] {
    let mut key = [0_u8; 32];
    key[..4].copy_from_slice(&index.to_le_bytes());
    key[31] = 0xA5;
    key
}

#[test]
fn an_owner_that_restarts_as_its_plan_does_comes_back_from_a_move_of_its_popular_keys() {
    const KEYS: u32 = 4_096;
    const POPULAR: u32 = KEYS / 16;
    // The power goes a quarter of a block for each key behind the open, where the journal ends a tenure of 65,536 keys.
    const CUT_BEHIND: u64 = 1_027;
    const TENURES: (usize, usize) = (4, 13);
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: u64::from(KEYS),
        volume_bytes: 1 << 27,
        ..configured()
    };
    let mut plan = planned(&config).expect("the sizing plans");
    // A tenure cut ahead of its journal's end leaves the next one no press for room, so that one's log opens behind the
    // pass of its ceiling.
    plan.capture.time_ceiling_ns /= 16;
    let layout = plan.layout();
    assert_eq!(
        (layout.entries, delta_blocks(&layout)),
        (4_096 + 64 + 260, 16_387)
    );
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let mut unread = 1_u32 << 21;
    for turn in 0..TENURES.0 + TENURES.1 {
        let first = u32::from(turn >= TENURES.0) << 20;
        let (mut rounds, mut open) = (0_u64, false);
        let (mut fetch, mut upload, mut cut) = (None, None, None::<Volume>);
        let (mut read, mut putting, mut rest) = (0_u32, None::<u32>, 0_u32);
        let mut opened = None::<u64>;
        let script = &mut |round: &mut Round<'_, '_>| {
            round.write_journal_once();
            rounds += 1;
            open = open || matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true));
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !open || cut.is_some() {
                return;
            }
            let head = round.storage.with_suffix(|log| log.head());
            let head = head.expect("the capture mutex is free ahead of the poll");
            if head - *opened.get_or_insert(head) >= CUT_BEHIND {
                if journal_at_rest(round) {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            if rest > 0 {
                rest -= 1;
                return;
            }
            let client = &mut round.clients[0];
            if let Some(index) = putting {
                let key = (turning_key(index), 0);
                match put(client, &mut upload, key, &object, round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => putting = None,
                    Some(UploadOutcome::Failed(Status::ObjectPressure)) => rest = 600,
                    Some(other) => panic!("a PUT of tenure {turn} ended {other:?}"),
                }
            } else if read < POPULAR {
                let key = turning_key(first + read);
                match get(client, &mut fetch, key, round.now) {
                    None => {}
                    Some((Fetched::Complete, _)) => read += 1,
                    Some((Fetched::Missing, _)) => (read, putting) = (read + 1, Some(first + read)),
                    Some((other, _)) => panic!("a GET of tenure {turn} ended {other:?}"),
                }
            } else {
                (unread, putting) = (unread + 1, Some(unread));
            }
        };
        let role = match turn {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        tenure_by_margin(&plan, config.volume_bytes, (role, &volume), 1, script);
        volume = cut.expect("the power was cut behind the open");
    }
    let (mut fetch, mut read, mut served) = (None, 0_u32, [0_u32; 2]);
    let script = &mut |round: &mut Round<'_, '_>| {
        if read == 2 * POPULAR {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let (set, index) = (read / POPULAR, read % POPULAR);
        let key = turning_key(set << 20 | index);
        if let Some((outcome, _)) = get(&mut round.clients[0], &mut fetch, key, round.now) {
            served[set as usize] += u32::from(outcome == Fetched::Complete);
            read += 1;
        }
    };
    let restart = (Role::Restart, &volume);
    let (exit, warm) = tenure_by_margin(&plan, config.volume_bytes, restart, 1, script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let [first, second] = served;
    assert!(
        first < POPULAR / 16 && second == POPULAR,
        "{first} keys of the first popular set and {second} of the second are served"
    );
}

/// Popular-key GETs come due every `every` rounds and cycle through `popular` keys.
#[derive(Clone, Copy)]
struct Popular {
    /// The keys of the plan. Its journal holds four changes a key up to 4,096 keys, so a tenure turns the cache over
    /// the same number of times at each count.
    keys: u32,
    /// The tenures that fill the cache, and the tenures counted behind them.
    tenures: (usize, usize),
    popular: u32,
    every: u64,
    gap: u64,
    rolls: bool,
    through: bool,
}

/// Eight counted tenures of an owner of 512 keys. Each case names the rest of its cell.
const EIGHT_TENURES: Popular = Popular {
    keys: 512,
    tenures: (2, 8),
    popular: 128,
    every: 50,
    gap: 40,
    rolls: false,
    through: false,
};

/// PUTs in [`popular_reads`] request a one-hour object lifetime.
const POPULAR_TTL_MS: u32 = 3_600_000;

/// `popular_reads` returns `(GETs, Missing, (GETs, Missing))` for counted tenures. The inner pair counts each
/// tenure's first `popular` GETs.
///
/// A tenure of 4,096 keys outlasts the plan's capture ceiling of 60 seconds. Fewer keys end a tenure sooner in
/// proportion, so the ceiling is scaled by `keys / 4,096` and each tenure still runs a pass at its ceiling.
fn popular_reads(cell: &Popular) -> (u64, u64, (u64, u64)) {
    use crate::failover::takeover::tests::designate;
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: u64::from(cell.keys),
        volume_bytes: 1 << 27,
        ..configured()
    };
    let mut plan = planned(&config).expect("the sizing plans");
    plan.capture.time_ceiling_ns = plan.capture.time_ceiling_ns * u64::from(cell.keys) / 4_096;
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    if cell.rolls {
        designate(&volume.store, Host::new(9));
    }
    let object =
        |index: u32| -> [u8; 1024] { std::array::from_fn(|at| index.to_le_bytes()[at % 4] ^ 0x5A) };
    let (mut clock, mut due, mut next, mut unread) = (0_u64, 0_u64, 0_u32, 1_u32 << 21);
    let mut owed = std::collections::VecDeque::new();
    let (mut reads, mut missing, mut first) = (0_u64, 0_u64, (0_u64, 0_u64));
    let mut others = Vec::new();
    for turn in 0..cell.tenures.0 + cell.tenures.1 {
        let begun = next;
        let (mut rounds, mut open, mut refused) = (0_u64, false, 0_u32);
        let (mut fetch, mut upload, mut refill) = (None, None, None);
        let (mut getting, mut putting) = (None::<u32>, None::<u32>);
        let (mut rest, mut held, mut cut) = (0_u64, 0_u64, None::<Volume>);
        let script = &mut |round: &mut Round<'_, '_>| {
            round.write_journal_once();
            (rounds, clock) = (rounds + 1, clock + 1);
            open = open || matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true));
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if cut.is_some() {
                return;
            }
            let ending = open && !cell.rolls && journal_spent(round, plan.suffix.margin);
            let resting = ending || (cell.rolls && refused > 0 && !cell.through);
            let reader = &mut round.clients[1];
            if let Some(index) = putting {
                let key = (turning_key(index), 0);
                let body = object(index);
                match put_for(reader, &mut refill, key, (&body, POPULAR_TTL_MS), round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => putting = None,
                    Some(_) => {
                        owed.push_front(index);
                        (putting, held) = (None, rounds + 600);
                    }
                }
            } else if let Some(index) = getting {
                let ended = get(reader, &mut fetch, turning_key(index), round.now);
                if let Some((outcome, body)) = ended {
                    getting = None;
                    let counted = u64::from(turn >= cell.tenures.0);
                    let early = counted * u64::from(next - begun <= cell.popular);
                    match outcome {
                        Fetched::Complete => {
                            assert_eq!(body, object(index), "key {index} in tenure {turn}");
                            (reads, first.0) = (reads + counted, first.0 + early);
                        }
                        Fetched::Missing => {
                            (reads, missing) = (reads + counted, missing + counted);
                            first = (first.0 + early, first.1 + early);
                            owed.push_back(index);
                        }
                        other if counted == 1 => others.push((turn, other)),
                        _ => {}
                    }
                }
            } else if resting {
            } else if open && refused == 0 && rounds >= held && !owed.is_empty() {
                putting = owed.pop_front();
            } else if clock >= due {
                (due, next, getting) = (due + cell.every, next + 1, Some(next % cell.popular));
            }
            if ending {
                if getting.is_none() && putting.is_none() && journal_at_rest(round) {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
            } else if !open || (cell.rolls && refused > 0) {
            } else if rest > 0 {
                rest -= 1;
            } else {
                let (key, body) = ((turning_key(unread), 0), object(unread));
                let client = &mut round.clients[0];
                match put_for(client, &mut upload, key, (&body, POPULAR_TTL_MS), round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => {
                        (unread, refused, rest) = (unread + 1, 0, cell.gap);
                    }
                    Some(_) => (refused, rest) = (refused + 1, 600),
                }
            }
        };
        let role = match turn {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        let held = (role, &volume);
        let (exit, _) = match cell.rolls {
            true => tenure(&plan, config.volume_bytes, held, (2, true), script),
            false => tenure_by_margin(&plan, config.volume_bytes, held, 2, script),
        };
        match cell.rolls {
            true => assert_eq!(exit, Exit::Rerun(Rerun::Planned), "tenure {turn}"),
            false => {
                volume = cut.unwrap_or_else(|| {
                    panic!("tenure {turn} ended {exit:?} ahead of a cut at the journal's bound")
                });
            }
        }
    }
    println!("reads {reads}, missing {missing}, ended otherwise {others:?}");
    assert!(
        50 * others.len() as u64 <= reads,
        "premise: beside {reads} reads that were answered, at most one in fifty ended otherwise: {others:?}"
    );
    (reads, missing, first)
}

#[test]
fn an_owner_that_rolls_as_its_plan_does_reads_every_key_of_a_popular_set_at_each_of_eight_tenures()
{
    let _pace = AskedTwice::held();
    on_threads([(128, 10), (32, 80)], |(popular, every)| {
        let cell = Popular {
            popular,
            every,
            gap: 0,
            rolls: true,
            ..EIGHT_TENURES
        };
        let (reads, missing, _) = popular_reads(&cell);
        assert!(
            reads >= 900 && missing == 0,
            "{popular} keys, a GET each {every} rounds: {missing} of {reads} reads ended Missing"
        );
    });
}

#[test]
fn an_owner_that_serves_reads_through_its_rolls_keeps_forty_nine_reads_in_fifty_of_a_popular_set() {
    let _pace = AskedTwice::held();
    const ROUNDS_A_PUT: u64 = 8;
    on_threads([(32, 80), (128, 20)], |(popular, every)| {
        let cell = Popular {
            popular,
            every,
            gap: 0,
            rolls: true,
            through: true,
            ..EIGHT_TENURES
        };
        let others = cell.keys - popular;
        let fills = u64::from(popular) * every / ROUNDS_A_PUT;
        assert!(
            fills < u64::from(others),
            "premise: at {ROUNDS_A_PUT} rounds a PUT, {fills} fills come between two reads of a key, and the \
             pool of {} keys turns over once in {others}",
            cell.keys
        );
        let (reads, missing, _) = popular_reads(&cell);
        assert!(
            reads >= 900 && 1_000 * missing <= reads,
            "{popular} keys, a GET each {every} rounds: {missing} of {reads} reads ended Missing"
        );
    });
}

/// `OLD_GETS_GONE` bounds cumulative `LookupError::Missing` counts in [`old_quarter_reads`]: 51 after ten
/// fillings and 918 after thirty for both device kinds.
const OLD_GETS_GONE: [(DeviceKind, [u64; 2]); 2] =
    [(DeviceKind::Ebs, [51, 918]), (DeviceKind::Nvme, [51, 918])];

/// After every 20 new-key publications, the reader checks the next of the 1,024 old keys in rotation.
fn old_quarter_reads(kind: DeviceKind) -> [(u64, u64); 2] {
    use crate::storage::{LookupError, Maintained, WorkBudget};
    const KEYS: u64 = 4_096;
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: KEYS,
        volume_bytes: 1 << 30,
        ..configured()
    };
    let plan = planned_on(&config, kind).expect("the sizing plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    set_clock(&storage, &[Some(1)]);
    let least = storage.maintain_minimum();
    let work = || WorkBudget::new(1 << 16);
    let rest = || {
        loop {
            match storage.maintain(&mut WorkBudget::new(least)) {
                Ok(Maintained::Open(report)) if report.more_work => {}
                Ok(Maintained::Open(_)) => break,
                other => panic!("an open report: {other:?}"),
            }
        }
    };
    let fill = |n: u64| {
        let reserved = loop {
            match storage.reserve(Some(4), Some(1_024), &mut work()) {
                Ok(reserved) => break reserved,
                Err(_) => rest(),
            }
        };
        let Ok(completed) = reserved.complete(numbered(n), u64::MAX, &mut work()) else {
            panic!("object {n} binds");
        };
        assert!(
            completed.publish(4, &mut work()).is_ok(),
            "object {n} publishes"
        );
        rest();
    };
    let mut reader = storage.register().expect("a reader registers");
    let mut found = |n: u64| match reader.lookup(&numbered(n), 3, &mut WorkBudget::new(1_024)) {
        Ok(lease) => {
            drop(lease);
            true
        }
        Err(LookupError::Missing) => false,
        Err(other) => panic!("a GET of key {n} ended {other:?}"),
    };
    let old = KEYS / 4;
    (0..old).for_each(&fill);
    assert!(
        (0..old).all(&mut found),
        "premise: each old key is read once"
    );
    let (mut gets, mut gone) = (0_u64, 0_u64);
    let mut ends = [(0, 0); 2];
    for put in 0..30 * KEYS {
        fill(old + put);
        if put % 20 == 19 {
            let n = gets % old;
            gets += 1;
            if !found(n) {
                gone += 1;
                fill(n);
            }
        }
        if put + 1 == 10 * KEYS {
            ends[0] = (gets, gone);
        }
    }
    ends[1] = (gets, gone);
    ends
}

#[test]
fn keys_read_once_in_five_fillings_lose_51_gets_of_2_048_in_ten_fillings_and_918_of_6_144_in_thirty()
 {
    for (kind, most) in OLD_GETS_GONE {
        let [ten, thirty] = old_quarter_reads(kind);
        assert_eq!(
            (ten.0, thirty.0),
            (2_048, 6_144),
            "{kind}: premise: each old key is asked twice in ten fillings and six times in thirty"
        );
        assert!(
            ten.1 <= most[0] && thirty.1 <= most[1],
            "{kind}: {} of {} GETs found their key gone in ten fillings and {} of {} in thirty. The hand \
             returns to the tail behind four victims a member, so a key with no read in four fillings goes \
             at the next return and is this reader's loss. A hand that returned only past the head lost \
             none of these GETs and nine in ten GETs of a reader three fills behind each fill",
            ten.1,
            ten.0,
            thirty.1,
            thirty.0
        );
    }
}

/// [`popular_reads`] of `cell` under this build's writer and under one that sets no mark, each on a thread of its own.
fn popular_reads_beside_no_mark(cell: &Popular) -> [(u64, u64, (u64, u64)); 2] {
    use crate::host::duties::capture_tests::KEYED_ALONE;
    on_threads([false, true], |no_mark| {
        KEYED_ALONE.set(no_mark);
        popular_reads(cell)
    })
}

#[test]
fn an_owner_of_hour_long_objects_cut_at_each_tenure_ends_a_read_in_a_thousand_missing_and_a_writer_of_no_mark_one_in_a_hundred()
 {
    let [(reads, missing, (_, lost)), (keyed_reads, keyed_missing, _)] =
        popular_reads_beside_no_mark(&EIGHT_TENURES);
    assert!(
        reads >= 5_000 && 1_000 * missing <= reads && 120 * keyed_missing >= keyed_reads,
        "{missing} of {reads} reads ended Missing, and {keyed_missing} of {keyed_reads} with no mark set"
    );
    assert_eq!(
        missing - lost,
        0,
        "reads of a key ended Missing behind a read of it in the same tenure"
    );
}

#[test]
fn an_owner_that_rolls_beside_fills_at_half_its_read_rate_gives_up_a_tenth_of_the_hot_keys_a_writer_of_no_mark_does()
 {
    let cell = Popular {
        popular: 51,
        every: 24,
        rolls: true,
        ..EIGHT_TENURES
    };
    let [
        (_, _, (reads, missing)),
        (_, _, (keyed_reads, keyed_missing)),
    ] = popular_reads_beside_no_mark(&cell);
    assert!(
        reads == 8 * 51
            && keyed_reads == reads
            && keyed_missing >= 10
            && 10 * missing <= keyed_missing,
        "{missing} of {reads} reads ended Missing, and {keyed_missing} of {keyed_reads} with no mark set"
    );
}

#[test]
fn a_capture_of_this_build_states_in_unit_0_the_parts_of_the_version_its_row_declares_as_written() {
    use crate::failover::rollout::{Family, FormatSet};
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if (rounds.is_multiple_of(50) && opened(&volume)) || rounds == CEILING_ROUNDS {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    let named = (volume.shard().checkpoint).expect("the record names the open's checkpoint");
    let unit = (plan.layout().prefix_unit(named.slot, 0)).expect("the named slot's unit 0");
    let at = usize::try_from(unit).unwrap() * IO_UNIT;
    let parts = crate::storage::unit_0_parts(&volume.media.borrow()[at..at + IO_UNIT]);
    let written = FormatSet::current().versions(Family::CheckpointUnit).writes;
    assert_eq!(
        (parts, written),
        (3, (3, 3)),
        "bit 0 of unit 0's word at payload byte 24 states the pair and bit 1 the hand"
    );
}

#[test]
fn a_unit_0_zeroed_at_rest_in_one_read_with_its_data_unit_opens_warm_and_the_hand_takes_the_unread_members_first()
 {
    const KEYS: u8 = 22;
    const ROOM: u8 = 2;
    const FRESH: u8 = ROOM + KEYS / 2;
    const HOUR_MS: u32 = 3_600_000;
    let config = Config {
        keys_max: u64::from(KEYS + ROOM),
        ..six_keys()
    };
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = |key: u8| {
        let mut bytes = vec![0x5A_u8; 1024];
        bytes[0] = key;
        bytes
    };
    let deferred = delta_blocks(&plan.layout()) / u64::from(plan.layout().slots);
    let (mut upload, mut fetch) = (None, None);
    let (mut published, mut read, mut version) = (0_u8, Vec::new(), 0_u64);
    let (mut rounds, mut first, mut cut) = (0_u64, None, None::<Volume>);
    let (mut read_by, mut cut_at) = (0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if cut.is_some() {
            return;
        }
        if rounds == CEILING_ROUNDS + 2_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
        if first.is_none() {
            if rounds % 50 == 0 && opened(&volume) {
                first = volume.shard().checkpoint;
            }
            return;
        }
        if published < KEYS {
            let key = published + 1;
            let client = &mut round.clients[0];
            let (named, bytes) = ((object_key(key), 0), object(key));
            match put_for(client, &mut upload, named, (&bytes, HOUR_MS), round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => published += 1,
                Some(other) => panic!("the PUT of key {key} ended {other:?}"),
            }
            return;
        }
        if read.len() < usize::from(KEYS / 2) {
            let key = 2 * read.len() as u8 + 1;
            let got = get(
                &mut round.clients[0],
                &mut fetch,
                object_key(key),
                round.now,
            );
            read.extend(got.map(|(outcome, bytes)| (outcome, bytes == object(key))));
            read_by = rounds;
            return;
        }
        let from = volume.shard().cut;
        let behind = round.storage.with_suffix(|log| log.blocks_from(from));
        if upload.is_some() || matches!(behind, Ok(Some(blocks)) if blocks <= deferred) {
            let client = &mut round.clients[0];
            let (named, bytes) = ((object_key(2), version + 1), object(2));
            match put_for(client, &mut upload, named, (&bytes, HOUR_MS), round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => version += 1,
                Some(other) => panic!("version {} of key 2 ended {other:?}", version + 1),
            }
            return;
        }
        if rounds % 100 == 0 && volume.shard().checkpoint != first && journal_at_rest(round) {
            round.control.cut(7);
            (cut, cut_at) = (Some(volume.copied()), rounds);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    assert_eq!(
        read,
        vec![(Fetched::Complete, true); usize::from(KEYS / 2)],
        "premise: the tenure holds its {KEYS} members under its key count and serves a GET of each odd key"
    );
    let cut = cut.expect("the power was cut behind the tenure's second checkpoint");
    assert!(
        read_by < 1_000 && cut_at >= CEILING_ROUNDS,
        "premise: the GETs end by round 1,000 and the pass of the named checkpoint starts at the time ceiling \
         behind them: the GETs ended at round {read_by} and the cut came at round {cut_at}"
    );
    let named = cut.shard().checkpoint.expect("a named checkpoint");
    let unit = (plan.layout().prefix_unit(named.slot, 0)).expect("the named slot's unit 0");
    let at = usize::try_from(unit).unwrap() * IO_UNIT;
    cut.media.borrow_mut()[at..at + IO_UNIT].fill(0);

    let (mut upload, mut fetch) = (None, None);
    let (mut filled, mut served) = (0_u8, Vec::new());
    let (mut rounds, mut loaded, mut evicted) = (0_u64, None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if loaded.is_none() {
            let capture = round.control.capture();
            let slot = unit..unit + u64::from(named.units);
            let reads = capture.events.iter().filter_map(|event| match event {
                Captured::Submitted {
                    operation: Operation::Read,
                    device,
                    ..
                } => Some((
                    device.start() / IO_UNIT as u64,
                    device.end() / IO_UNIT as u64,
                )),
                _ => None,
            });
            let reads: Vec<_> = reads
                .filter(|read| read.0 < slot.end && slot.start < read.1)
                .collect();
            loaded = Some((round.installed, reads, capture.overflow));
        }
        if rounds == CEILING_ROUNDS + 2_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
        if filled < FRESH {
            if !matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true)) {
                return;
            }
            let key = 100 + filled + 1;
            let client = &mut round.clients[0];
            let (named, bytes) = ((object_key(key), 0), object(key));
            match put_for(client, &mut upload, named, (&bytes, HOUR_MS), round.now).0 {
                None | Some(UploadOutcome::Failed(Status::ObjectPressure)) => {}
                Some(UploadOutcome::Published) => filled += 1,
                Some(other) => panic!("the PUT of key {key} ended {other:?}"),
            }
            return;
        }
        evicted.get_or_insert_with(|| round.storage.maintain_totals().evicted);
        if served.len() < usize::from(KEYS) {
            let key = served.len() as u8 + 1;
            let got = get(
                &mut round.clients[0],
                &mut fetch,
                object_key(key),
                round.now,
            );
            served.extend(got.map(|(outcome, bytes)| (outcome, bytes == object(key))));
            return;
        }
        round.stop.store(true, Ordering::Relaxed);
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = tenure(&plan, config.volume_bytes, restart, (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let (installed, reads, overflow) = loaded.expect("the restart ran a round");
    assert!(
        named.units == 2 && !overflow && reads.contains(&(unit, unit + 2)),
        "premise: a read command carries unit 0 of the named slot with its one data unit: units {}, reads {reads:?}",
        named.units
    );
    assert_eq!(
        installed,
        u64::from(KEYS),
        "the load installs every member of the slot whose unit 0 is zero"
    );
    assert_eq!(
        evicted,
        Some(u64::from(KEYS / 2)),
        "premise: the pool holds {} members, so {FRESH} PUTs of new keys evict {} members",
        KEYS + ROOM,
        KEYS / 2
    );
    let kept = |key: u8| match key % 2 {
        1 => (Fetched::Complete, true),
        _ => (Fetched::Missing, false),
    };
    assert_eq!(
        served,
        (1..=KEYS).map(kept).collect::<Vec<_>>(),
        "the {} evictions take the {} members no GET read before the capture, and no member a GET read",
        KEYS / 2,
        KEYS / 2
    );
}

/// The stream targets one owner. `payload` counts `IO_UNIT`s of payload capacity, and `requests` counts lookups.
struct Mix {
    payload: u64,
    keys: u32,
    requests: u64,
    seed: u64,
    /// Tenures that run before counting starts.
    settle: usize,
    /// Body bytes of the key at an index.
    body: fn(u32) -> usize,
}

#[derive(Default)]
struct Churned {
    reads: u64,
    hits: u64,
    published: u64,
    /// Used share of the payload at each publication, in parts of 1,000: sum, count and least.
    used: (u64, u64, u64),
    /// PUTs of `LARGEST` bytes sent past the first tenth of their tenure's rounds, and how many ended
    /// `StoragePressure`.
    largest: (u32, u32),
    /// The largest count of those refusals in one tenure.
    most: u32,
    /// `kept_run` at the first open round of each counted warm tenure.
    kept: Vec<u64>,
}

const LARGEST: usize = 253_888;

/// For power-of-two `keys` greater than 1, the draw favors low indexes: octave 0 contains only index 0, and
/// each successive octave contains twice as many indexes. The highest reachable index is `keys - 2`.
fn drawn_key(stream: &mut SplitMix64, keys: u32) -> u32 {
    let octave = stream.below(u64::from(keys.ilog2()));
    let first = (1_u32 << octave) - 1;
    first + stream.below(1 << octave) as u32
}

fn last_suffix(volume: &Volume) -> Option<u64> {
    let record = volume.shard();
    let last = record.ancestry.as_slice().last();
    last.map(|suffix| suffix.session)
}

/// The PUTs that [`churned`] keeps in flight, two to a client.
const PUTS_AT_ONCE: usize = 4;

/// Each tenure looks up drawn keys in the owner's storage. Lanes share at most one pending PUT per missing key.
/// When no GET is pending and a lookup finds a key whose object an earlier counted tenure published, a client issues
/// a GET for that key, which must return the bytes that the key's PUT supplied. The lookup's lease has ended by then, so an
/// eviction may take the key first: a GET that ends `Missing` counts as no answer, and the next such key is asked for.
fn churned(mix: &Mix) -> Churned {
    crate::storage::warm_sim::ONE_THREAD.set(true);
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: u64::from(mix.keys),
        volume_bytes,
        ..configured()
    };
    let prefix = planned(&sized(1 << 30))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + mix.payload) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let mut drawn = SplitMix64::new(mix.seed);
    let words = (LARGEST + mix.keys as usize).div_ceil(8);
    let bytes: Vec<u8> = (0..words)
        .flat_map(|_| drawn.next_u64().to_le_bytes())
        .collect();
    let supplied = |index: u32| &bytes[index as usize..][..(mix.body)(index)];
    let mut placed = vec![usize::MAX; mix.keys as usize];
    let (mut stream, mut left) = (SplitMix64::new(mix.seed), mix.requests);
    let mut counts = Churned::default();
    counts.used.2 = 1_000;
    for turn in 0.. {
        let counted = turn >= mix.settle;
        let before = last_suffix(&volume);
        let (mut rounds, mut open, mut refused) = (0_u64, false, 0_u32);
        let (mut cut, mut rest) = (None::<Volume>, 0_u32);
        let mut lanes: [(Upload, Option<u32>); PUTS_AT_ONCE] = [(None, None); PUTS_AT_ONCE];
        let (mut asked, mut fetch, mut returned) = (None::<u32>, None, 0_u32);
        let (mut first, mut late, mut filled) = (None::<u64>, Vec::new(), 0_u32);
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if !open && rounds % 50 == 0 {
                let last = last_suffix(&volume);
                open = last.is_some() && last != before;
            }
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !open || cut.is_some() {
                return;
            }
            if first.is_none() {
                first = Some(rounds);
                let domain = round.storage.domain_report().expect("a live storage");
                if counted && turn > 0 {
                    counts.kept.push(domain.kept_run);
                }
            }
            if let Some(index) = asked {
                let (client, key) = (&mut round.clients[0], turning_key(index));
                if let Some((outcome, read)) = get(client, &mut fetch, key, round.now) {
                    asked = None;
                    if (outcome, read.is_empty()) != (Fetched::Missing, true) {
                        assert_eq!(
                            (outcome, read == supplied(index)),
                            (Fetched::Complete, true),
                            "the GET of key {index} in tenure {turn} returns the bytes that its PUT supplied"
                        );
                        returned += 1;
                    }
                }
            }
            if refused >= 2 || left == 0 || filled >= 1_027 {
                if asked.is_none() && (left == 0 || journal_at_rest(round)) {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            if rest > 0 {
                rest -= 1;
                return;
            }
            let mut reader = round.storage.register().expect("a live storage");
            for lane in 0..PUTS_AT_ONCE {
                while lanes[lane].1.is_none() && left > 0 {
                    left -= 1;
                    let index = drawn_key(&mut stream, mix.keys);
                    let mut work = crate::storage::WorkBudget::new(1 << 12);
                    let hit = match reader.lookup(&turning_key(index), 4, &mut work) {
                        Ok(_) => true,
                        Err(crate::storage::LookupError::Missing) => false,
                        Err(other) => panic!("a lookup of tenure {turn} ended {other:?}"),
                    };
                    let restored = (mix.settle..turn).contains(&placed[index as usize]);
                    if hit && restored && asked.is_none() {
                        asked = Some(index);
                    }
                    let sent = lanes.iter().any(|(_, putting)| *putting == Some(index));
                    lanes[lane].1 = (!hit && !sent).then_some(index);
                    if counted {
                        counts.reads += 1;
                        counts.hits += u64::from(hit);
                    }
                }
                let (upload, putting) = &mut lanes[lane];
                let Some(index) = *putting else {
                    continue;
                };
                let object = supplied(index);
                let key = (turning_key(index), 0);
                let client = &mut round.clients[lane / 2];
                let Some(outcome) = put(client, upload, key, object, round.now).0 else {
                    continue;
                };
                match outcome {
                    UploadOutcome::Failed(Status::ObjectPressure) => {
                        (refused, rest) = (refused + 1, 600);
                        continue;
                    }
                    UploadOutcome::Published => {
                        filled += 1;
                        placed[index as usize] = turn;
                        let free = round.storage.domain_report().expect("a live storage");
                        let used = (mix.payload - free.free_units) * 1_000 / mix.payload;
                        if counted {
                            counts.published += 1;
                            counts.used = (
                                counts.used.0 + used,
                                counts.used.1 + 1,
                                counts.used.2.min(used),
                            );
                        }
                    }
                    UploadOutcome::Failed(Status::StoragePressure) => {}
                    other => panic!("a PUT of tenure {turn} ended {other:?}"),
                }
                if object.len() == LARGEST {
                    late.push((rounds, outcome != UploadOutcome::Published));
                }
                (refused, *putting) = (0, None);
            }
        };
        let role = match turn {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        tenure(
            &plan,
            config.volume_bytes,
            (role, &volume),
            (PUTS_AT_ONCE / 2, true),
            script,
        );
        volume = cut.expect("the tenure ended at its journal's bound or at the stream's end");
        assert!(
            turn <= mix.settle || left == 0 || returned >= 16,
            "premise: {returned} GETs of tenure {turn} read objects that an earlier counted tenure published"
        );
        if counted {
            let tenth = first.map_or(0, |first| first + (rounds - first) / 10);
            let behind = late.iter().filter(|(at, _)| *at >= tenth);
            let (sent, lost) = behind.fold((0, 0), |(sent, lost), (_, refused)| {
                (sent + 1, lost + u32::from(*refused))
            });
            counts.largest = (counts.largest.0 + sent, counts.largest.1 + lost);
            counts.most = counts.most.max(lost);
        }
        if left == 0 {
            break;
        }
    }
    counts
}

#[test]
fn an_owner_of_one_unit_objects_under_the_largest_cap_holds_its_units_to_the_low_unit_mark() {
    let counts = churned(&Mix {
        payload: 8192,
        keys: 16384,
        requests: 80_000,
        seed: 14,
        settle: 10,
        body: |_| 1024,
    });
    let (sum, samples, least) = counts.used;
    assert!(
        samples >= 2_000,
        "premise: {samples} publications behind the fill"
    );
    assert!(
        least >= 870 && sum / samples >= 870,
        "the owner holds {least} in 1,000 of its units at the least and {} in the mean, where the low-unit \
         mark of 1,014 units leaves 7,178 of 8,192, 876 in 1,000",
        sum / samples
    );
}

/// The stream runs 23 counted tenures behind ten, past the 32nd. An owner whose runs came from the policy's victims,
/// wherever they lie, held nine tenths of its units through 29 tenures and emptied its pool from the 32nd on.
#[test]
fn an_owner_with_one_key_in_a_thousand_at_the_cap_keeps_a_run_from_each_load_and_refuses_its_largest_puts_at_most_once_a_tenure()
 {
    let counts = churned(&Mix {
        payload: 8192,
        keys: 16384,
        requests: 240_000,
        seed: 14,
        settle: 10,
        body: |index| if index % 1000 == 0 { LARGEST } else { 1024 },
    });
    let (sent, lost) = counts.largest;
    assert!(
        sent >= 3 && counts.kept.len() >= 23,
        "premise: {sent} PUTs at the cap behind the first tenth of {} warm tenures",
        counts.kept.len()
    );
    assert!(
        counts.kept.iter().all(|kept| *kept == 63),
        "the most-read key is at the cap and resident at each load, so each warm tenure starts with a kept \
         run of its 63 units: {:?}",
        counts.kept
    );
    assert!(
        counts.most <= 1 && lost * 10 <= sent,
        "{lost} of {sent} PUTs at the cap behind the first tenth of their tenure were refused a run, {} in \
         one tenure at the most",
        counts.most
    );
    let (sum, samples, least) = counts.used;
    assert!(
        samples >= 2_000,
        "premise: {samples} publications behind the fill"
    );
    assert!(
        least >= 860 && sum / samples >= 870,
        "the owner holds {least} in 1,000 of its units at the least and {} in the mean over {samples} \
         publications, {} hits in {} reads",
        sum / samples,
        counts.hits,
        counts.reads
    );
}

#[test]
fn an_owner_of_sizes_spread_to_the_cap_refuses_at_most_one_in_fifty_of_its_largest_puts() {
    let counts = churned(&Mix {
        payload: 8192,
        keys: 16384,
        requests: 40_000,
        seed: 14,
        settle: 8,
        body: |index| match 1 + index as usize % 63 {
            1 => 1024,
            units => (units - 1) * IO_UNIT - 64,
        },
    });
    let (sent, lost) = counts.largest;
    assert!(
        sent >= 100,
        "premise: {sent} PUTs at the cap behind the first tenth of their tenure"
    );
    assert!(
        counts.most <= 2 && lost * 50 <= sent,
        "{lost} of {sent} PUTs at the cap behind the first tenth of their tenure were refused a run, {} in \
         one tenure at the most",
        counts.most
    );
}

fn fills_a_tenure(pause: u32, tenures: usize) -> Vec<u32> {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4096,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    assert_eq!(delta_blocks(&plan.layout()), 16_387);
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut next, mut fills) = (0_u32, Vec::new());
    for turn in 0..tenures {
        let named = volume.shard().checkpoint.map(|named| named.session);
        let (mut rounds, mut open, mut refused) = (0_u64, false, 0_u32);
        let (mut upload, mut cut, mut rest) = (None, None::<Volume>, 0_u32);
        let mut published = 0_u32;
        let script = &mut |round: &mut Round<'_, '_>| {
            round.write_journal_once();
            rounds += 1;
            if !open && rounds % 50 == 0 {
                let record = volume.shard();
                let own = record.checkpoint.map(|named| named.session);
                open = own.is_some() && own != named && !record.ancestry.as_slice().is_empty();
            }
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !open || cut.is_some() {
                return;
            }
            if refused == 2 {
                if journal_at_rest(round) {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            if rest > 0 {
                rest -= 1;
                return;
            }
            let key = (turning_key(next), 0);
            match put(&mut round.clients[0], &mut upload, key, &object, round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => {
                    (refused, rest, next, published) = (0, pause, next + 1, published + 1);
                }
                Some(UploadOutcome::Failed(Status::ObjectPressure)) => {
                    (refused, rest) = (refused + 1, 600);
                }
                Some(other) => panic!("a PUT of tenure {turn} ended {other:?}"),
            }
        };
        let role = match turn {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        tenure_by_margin(&plan, config.volume_bytes, (role, &volume), 1, script);
        volume = cut.expect("the power was cut at the journal's bound");
        fills.push(published);
    }
    fills
}

#[test]
fn a_full_owner_publishes_two_fills_for_each_journal_block_at_a_pause_of_five_and_of_six_rounds() {
    let _memory = holding_mib(270);
    let _pace = AskedTwice::held();
    on_threads([5, 6], |pause| {
        assert_eq!(
            fills_a_tenure(pause, 2),
            [2 * 16_350; 2],
            "a pause of {pause} rounds between a publication and the next PUT: the owner is full inside the \
             first tenure, the REMOVE and the INSERT of two later fills share one of the 16,387 blocks, and the last \
             37 blocks take no PUT"
        );
    });
}

#[test]
fn a_tenure_takes_three_times_the_room_of_1_027_blocks_in_records_behind_one_publication() {
    use crate::storage::SuffixRefusal;
    const ROOM: u64 = 4_087_460 / 73;
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4096,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut taken, mut refused, mut other) = (0_u64, 0_u64, None);
    let (mut rounds, mut open, mut head) = (0_u64, false, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        for _ in 0..8 {
            match round.storage.probe_append(round.now * 1_000) {
                Some(Ok(_)) => taken += 1,
                Some(Err(SuffixRefusal::Capacity)) => refused += 1,
                Some(Err(SuffixRefusal::Reserved | SuffixRefusal::Uncertified)) => {}
                verdict => other = other.or(Some(verdict)),
            }
        }
        if taken >= 3 * ROOM || other.is_some() || refused > ROOM {
            head = round.storage.with_suffix(|log| log.head()).unwrap_or(0);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    assert_eq!(
        (other, refused),
        (None, 0),
        "{taken} REMOVEs of 73 bytes taken"
    );
    assert!(taken >= 3 * ROOM, "{taken} taken");
    let record = volume.shard();
    assert!(
        (1_027 * 3..16_387 - 32).contains(&head),
        "{head} blocks hold the {taken} records: more than the bytes fill, and fewer than the region"
    );
    let named = record.checkpoint.expect("the tenure names a checkpoint");
    assert_eq!(
        (named.slot, named.capture, record.cut),
        (0, 1, 0),
        "the open's publication alone: eight records a round fill a block of 54 in seven rounds, 0.7 of the two \
         milliseconds it may gather, so the 167,976 records take some 3,111 blocks, and the next pass starts at \
         block 8,194: {head}"
    );
}
fn lab() -> (Config, Plan) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    (config, plan)
}

fn opened(volume: &Volume) -> bool {
    let record = volume.shard();
    record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty()
}

fn put_each(
    round: &mut Round<'_, '_>,
    uploads: &mut [Upload],
    sent: &mut [u64],
    (object, keys, behind): (&[u8], u64, u64),
) -> (u64, u64) {
    let (mut published, mut refused) = (0, 0);
    let threaded = round.threaded;
    for (peer, client) in round.clients.iter_mut().enumerate() {
        if behind < 3 * peer as u64 {
            continue;
        }
        let n = sent[peer];
        let named = (
            object_key((peer as u64 * keys + n % keys) as u8 + 1),
            n / keys,
        );
        match put(client, &mut uploads[peer], named, object, round.now).0 {
            None => continue,
            Some(UploadOutcome::Published) => published += 1,
            Some(UploadOutcome::Failed(Status::ObjectPressure)) => refused += 1,
            // Publication returns `Contended` if the capture mutex stays busy through all `tries` attempts.
            Some(UploadOutcome::Failed(Status::Contended)) if threaded => refused += 1,
            Some(other) => panic!("client {peer}'s PUT {n} ended {other:?}"),
        }
        sent[peer] += 1;
    }
    (published, refused)
}

fn loaded(config: &Config, peers: usize, stepping: Stepping) -> (u64, u64, Option<u64>) {
    loaded_beside(config, peers, stepping, None)
}

fn loaded_beside(
    config: &Config,
    peers: usize,
    stepping: Stepping,
    rewrite_at: Option<u64>,
) -> (u64, u64, Option<u64>) {
    assert!(
        rewrite_at.is_none() || !stepping.threaded,
        "a rewrite goes to the volume's store, and a threaded lane reads its copy"
    );
    assert!(
        stepping.lost.is_none() || stepping.threaded,
        "the threaded lane's store answers a write unknown"
    );
    let plan = planned(config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 8192];
    let keys = config.keys_max / 2;
    let (mut uploads, mut sent) = (vec![None; peers], vec![0_u64; peers]);
    let (mut published, mut refused, mut rounds) = (0_u64, 0_u64, 0_u64);
    let (mut began, mut ahead) = (None::<u64>, None::<u64>);
    let mut admitted = None::<u64>;
    let script = &mut |round: &mut Round<'_, '_>| {
        round.write_journal_once();
        rounds += 1;
        let open = match stepping.threaded {
            true => began.is_some() || round.storage.with_suffix(|log| log.is_open()) == Ok(true),
            false => opened(&volume),
        };
        if !open {
            if rounds == CEILING_ROUNDS + 5_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let room = match admitted {
            Some(admitted) => Ok(admitted.saturating_sub(published)),
            None if stepping.threaded && !round.storage.strayed() => Ok(u64::MAX),
            None => round.storage.with_suffix(|log| {
                log.bound()
                    .saturating_sub(log.head() + 2 * plan.suffix.step)
            }),
        };
        if !matches!(room, Ok(1..)) || rounds > CEILING_ROUNDS + 100_000 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        // The threaded load fixes its PUT budget in the first open round on which the storage reads `strayed`, and
        // charges one unit per published PUT.
        if stepping.threaded && admitted.is_none() && round.storage.strayed() {
            admitted = room.ok().map(|room| published + room);
        }
        let began = *began.get_or_insert(rounds + stepping.load_after);
        if rounds < began {
            return;
        }
        if rewrite_at == Some(rounds - began) {
            crate::failover::takeover::tests::rewrite(&volume.store, |record| record);
        }
        let each = (&object[..], keys.min(8), rounds - began);
        let (more, fewer) = put_each(round, &mut uploads, &mut sent, each);
        if fewer > 0 && ahead.is_none() {
            ahead = Some(published + more);
        }
        (published, refused) = (published + more, refused + fewer);
    };
    let fresh = (Role::Fresh, &volume);
    let serving = (peers, Some(stepping));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    assert_eq!(exit, Exit::Stopped);
    (published, refused, ahead)
}

#[test]
fn two_clients_puts_below_the_journals_bound_are_each_published_at_the_lab_s_view_period() {
    let (published, refused, _) = loaded(&six_keys(), 2, LAB);
    assert_eq!(refused, 0, "{published} published");
    assert!(published >= 90, "{published} published");
}

/// The stream of two clients at the reserved end: the duties step at the view period alone, so the head reaches the
/// reserved end between two steps. The wrong form grants each PREPARE at once, and ten PUTs or more are received
/// whole, written and then refused their record.
#[test]
fn duties_that_step_at_the_period_alone_hold_two_clients_puts_for_the_step_and_fail_none_behind_its_bytes()
 {
    let _pace = BlockAChange::held();
    let stepping = Stepping {
        period_only: true,
        ..LAB
    };
    let (published, refused, _) = loaded(&six_keys(), 2, stepping);
    let puts = PUTS.take().expect("the tenure's owner reported its PUTs");
    assert_eq!(
        (puts.failed_publish, refused, puts.journal_waits),
        (0, 0, 0),
        "{published} published: {puts:?}"
    );
    assert!(
        puts.room_waits >= 1 && published >= 90,
        "4 MiB hold 64 removed units until a step certifies their end, 21 replaced objects of three units, so a \
         PUT waits for its room ahead of the journal's: {published} published: {puts:?}"
    );

    let small = planned(&six_keys()).expect("the configuration plans");
    assert_eq!(small.storage.geometry().payload_units() / 32, 23);
    let held = small
        .storage
        .volume()
        .maintenance
        .expect("watermarks")
        .retired_units;
    assert_eq!(
        held,
        2 * 4 * 5 + 1 + 23,
        "two objects of five units for each of 4 PUTs and one unit, and one part in 32 of the payload"
    );
    let roomy = Config {
        volume_bytes: 1 << 28,
        ..six_keys()
    };
    let plan = planned(&roomy).expect("the configuration plans");
    let held = plan
        .storage
        .volume()
        .maintenance
        .expect("watermarks")
        .retired_units;
    assert!(
        held > 3 * (plan.suffix.step + 2),
        "premise: the pool holds the {held} units that a step's {} PUTs and the two in flight replace",
        plan.suffix.step
    );
    let (published, refused, _) = loaded(&roomy, 2, stepping);
    let puts = PUTS.take().expect("the tenure's owner reported its PUTs");
    assert_eq!(
        (puts.failed_publish, refused),
        (0, puts.refused_journal),
        "{published} published, and each refused PUT ended at its wait's end: {puts:?}"
    );
    assert!(
        puts.journal_waits >= 1 && refused <= 2 && published >= 90,
        "{published} published: {puts:?}"
    );
}

/// What a tenure under PUTs alone showed of its journal's room.
#[derive(Debug)]
struct Stream {
    published: u64,
    /// The PUTs that ended `ObjectPressure`.
    refused: u64,
    report: crate::net::PutReport,
    lent: (u64, u64),
    /// The blocks the journal's head passed from the stream's first round.
    blocks: u64,
    /// The PUT places of the plan, and the blocks of one store step.
    plan: (u32, u64),
}

/// A tenure of `kind`'s own plan for `keys_max` keys under PUTs alone. From the round that finds the journal open,
/// each of two clients keeps a PUT of `body` bytes in flight on each PUT place the plan gives it, each place on a
/// key of its own, until the journal's head has passed four store steps, and for 20,000 rounds, 2 s, at the most.
/// A store call takes ten milliseconds and a view comes each half second.
fn puts_alone(kind: DeviceKind, keys_max: u64, body: usize) -> Stream {
    puts_keyed(kind, keys_max, body, u64::MAX)
}

/// Each PUT that begins once `published > replacing` uses a fresh key.
fn puts_keyed(kind: DeviceKind, keys_max: u64, body: usize, replacing: u64) -> Stream {
    let lab = Config {
        keys_max,
        ..lab().0
    };
    let (plan, volume) = match kind {
        DeviceKind::Nvme => {
            let plan = planned_on(&lab, kind).expect("the configuration plans");
            let record = VolumeRecord {
                layout: plan.layout(),
                ..volume_record()
            };
            let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
            let volume = Volume {
                store: created(shard, |shared| fresh_tests::store(shared, record)),
                media: media(lab.volume_bytes),
                registry: shared_table(Vec::new()),
            };
            (plan, volume)
        }
        _ => {
            let rated = Config {
                volume_iops: Some(64_000),
                ..lab.clone()
            };
            let plan = planned(&rated).expect("the configuration plans");
            let volume = Volume::fresh(&plan, lab.volume_bytes);
            (plan, volume)
        }
    };
    let (each, step) = (plan.owner.put.peer_puts as usize, plan.suffix.step);
    SLOTS.set(Some(each as u32));
    LIMITS.set(Some(lab.limits));
    let object = vec![0x5A_u8; body];
    let mut uploads = vec![vec![None; each]; 2];
    let mut sent = vec![vec![0_u64; each]; 2];
    let (mut published, mut refused) = (0_u64, 0_u64);
    let (mut turns, mut began, mut head) = (0_u64, None::<(u64, u64)>, 0_u64);
    let mut fresh = 0_u32;
    let mut keys: Vec<Vec<[u8; 32]>> = (0..2_u32)
        .map(|peer| {
            (0..each as u32)
                .map(|place| turning_key(peer << 20 | place))
                .collect()
        })
        .collect();
    let script = &mut |round: &mut Round<'_, '_>| {
        turns += 1;
        let read = (round.storage).with_suffix(|log| log.is_open().then(|| log.head()));
        if let Ok(Some(read)) = read {
            head = read;
            began.get_or_insert((turns, read));
        }
        let Some((from, first)) = began else {
            return;
        };
        if head - first >= 4 * step || turns - from >= 20_000 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                if upload.is_none() && published > replacing {
                    fresh += 1;
                    keys[peer][place] = turning_key(1 << 24 | fresh);
                    sent[peer][place] = 0;
                }
                let named = (keys[peer][place], sent[peer][place]);
                match put(client, upload, named, &object, round.now).0 {
                    None => continue,
                    Some(UploadOutcome::Published) => published += 1,
                    Some(UploadOutcome::Failed(Status::ObjectPressure)) => refused += 1,
                    Some(other) => panic!("client {peer}'s PUT on place {place} ended {other:?}"),
                }
                sent[peer][place] += 1;
            }
        }
    };
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 10_000,
        ..LAB
    };
    let serving = (2, Some(stepping));
    let exit = match kind {
        DeviceKind::Nvme => {
            let device = (kind, nvme_facts(lab.volume_bytes));
            single_reach_serving(device, &plan, (lab.volume_bytes, &volume), serving, script)
        }
        _ => {
            tenure_under(
                &plan,
                lab.volume_bytes,
                (Role::Fresh, &volume),
                serving,
                script,
            )
            .0
        }
    };
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    Stream {
        published,
        refused,
        report: PUTS.take().expect("the tenure's owner reported its PUTs"),
        lent: LENDS.take(),
        blocks: head - began.expect("the journal opened").1,
        plan: (plan.owner.put.puts, step),
    }
}

/// Two clients fill every PUT place they get of the kind's own plan, 32 on a shared volume and 22 of the 23 on an
/// instance drive, with PUTs of one block each while a store call takes ten milliseconds and the journal's region
/// is free. The plan for 1,024 keys runs at its own step; the plan for 128 keys has a region of 515 blocks, which
/// keeps the step of 64. The wrong form counts a record for every PUT that holds a place, the waiting ones among
/// them, and asks no step for them: 32 PUTs ask 161 blocks where a step reserves 64, so each waits its span and
/// ends `ObjectPressure`, and the head stands.
#[test]
fn an_owner_whose_puts_fill_every_place_of_its_kind_s_plan_refuses_none_and_its_journal_passes_three_steps()
 {
    let plans = [
        (DeviceKind::Ebs, 1_024, 32),
        (DeviceKind::Ebs, 128, 32),
        (DeviceKind::Nvme, 1_024, 23),
    ];
    on_threads(plans, |(kind, keys_max, places)| {
        let stream = puts_alone(kind, keys_max, 4_096);
        let (puts, step) = stream.plan;
        assert_eq!(
            puts, places,
            "{kind:?}, {keys_max} keys: the plan's PUT places"
        );
        assert!(
            keys_max == 1_024 || step == SUFFIX_SMALL.step,
            "{kind:?}, {keys_max} keys: a region under 1,024 blocks keeps the step of 64: {step}"
        );
        assert_eq!(
            (stream.refused, stream.report.failed_publish),
            (0, 0),
            "{kind:?}, {keys_max} keys: {stream:?}"
        );
        assert!(
            stream.blocks >= 3 * step,
            "{kind:?}, {keys_max} keys: {stream:?}"
        );
    });
}

#[derive(Debug, Default)]
struct Taken {
    published: u64,
    refused: Vec<(UploadOutcome, u64)>,
    waited: u32,
    steps: u64,
    least_gap_us: u64,
    full: (u64, u64, u64),
}

fn turned_to_the_largest(store_us: u64) -> (Exit, Taken) {
    let _memory = holding_mib(230);
    const SECOND: u64 = 1_000_000 / ROUND_US;
    const FILL: u64 = 140_000;
    const EACH: usize = 16;
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 512 << 20,
        keys_max: 150_000,
        volume_iops: Some(16_000),
        volume_bytes_per_sec: Some(4_000 << 20),
        ..configured()
    };
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    LIMITS.set(Some(config.limits));
    SLOTS.set(Some(EACH as u32));
    let object = vec![0x5A_u8; LARGEST];
    let size = |n: u64| match n < FILL {
        true => 1_000,
        false => LARGEST,
    };
    let mut uploads: Vec<(Upload, Option<u64>)> = vec![(None, None); 2 * EACH];
    let (mut rounds, mut sent, mut ended) = (0_u64, 0_u64, (0_u64, 0_u64));
    let (mut from, mut taken) = (None::<u64>, Taken::default());
    let mut step = (0, None::<u64>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            assert!(rounds < 20 * SECOND, "the suffix never opened");
            return;
        }
        volume.blank_behind(&plan.layout(), round.now);
        if ended.0 == FILL && from.is_none() {
            from = Some(rounds);
            let domain = round.storage.domain_report().expect("the domain reads");
            let evicted = round.storage.maintain_totals().evicted;
            taken.full = (evicted, domain.free_units, domain.low_units);
            step.0 = shard_commits(&volume);
            taken.least_gap_us = u64::MAX;
        }
        if let Some(from) = from {
            taken.waited = (taken.waited).max(PUTS.get().map_or(0, |puts| puts.run_waiters));
            let steps = shard_commits(&volume);
            if steps != step.0 {
                let gap = (step.1).map_or(u64::MAX, |last| (rounds - last) * ROUND_US);
                taken.least_gap_us = taken.least_gap_us.min(gap);
                taken.steps += steps - step.0;
                step = (steps, Some(rounds));
            }
            if rounds >= from + 3 * SECOND {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
        }
        for turn in 0..2 * EACH {
            let at = (turn + rounds as usize) % (2 * EACH);
            let (upload, named) = &mut uploads[at];
            let n = *named.get_or_insert_with(|| {
                sent += 1;
                sent - 1
            });
            let client = &mut round.clients[at % 2];
            let key = (turning_key(n as u32), 0);
            let body = (&object[..size(n)], 3_600_000);
            let Some(outcome) = put_for(client, upload, key, body, round.now).0 else {
                continue;
            };
            // The counts stand over the seconds behind `from`; a large PUT can end while the last small one tries again.
            if n < FILL || from.is_none() {
            } else if outcome == UploadOutcome::Published {
                taken.published += 1;
            } else {
                match taken.refused.iter_mut().find(|(kind, _)| *kind == outcome) {
                    Some((_, count)) => *count += 1,
                    None => taken.refused.push((outcome, 1)),
                }
            }
            if outcome != UploadOutcome::Failed(Status::RequestPressure) {
                *named = None;
                let small = u64::from(n < FILL);
                ended.0 += small;
                ended.1 += small * u64::from(outcome == UploadOutcome::Published);
            }
        }
    };
    let stepping = Stepping { store_us, ..LAB };
    let fresh = (Role::Fresh, &volume);
    let bytes = config.volume_bytes;
    let (exit, _) = tenure_under(&plan, bytes, fresh, (2, Some(stepping)), script);
    LIMITS.set(None);
    SLOTS.set(None);
    let (evicted, free, low) = taken.full;
    assert!(
        evicted > 0 && free <= 2 * low,
        "premise: a full volume: {taken:?}"
    );
    assert!(
        ended.1 + 2 * EACH as u64 >= FILL,
        "premise: the volume was filled by objects of one unit, {} of {FILL} published",
        ended.1
    );
    (exit, taken)
}

#[test]
fn a_full_volume_takes_four_fifths_of_the_large_puts_at_a_store_of_20_milliseconds_that_it_takes_at_one_that_answers_at_once()
 {
    let [(first, at_once), (second, slow)] = on_threads([0, 20_000], turned_to_the_largest);
    let stated = format!("at once {at_once:?}, at 20 ms {slow:?}");
    println!("{stated}");
    assert!(
        slow.steps > 0 && slow.least_gap_us >= 20_000 && at_once.least_gap_us < 20_000,
        "premise: at 20 ms no two steps end inside one call: {stated}"
    );
    assert_eq!(
        slow.waited, 22,
        "premise: an upload waits for its run in each of the plan's large places: {stated}"
    );
    assert!(
        slow.published >= 3_000 && 5 * slow.published >= 4 * at_once.published,
        "{stated}"
    );
    for taken in [&at_once, &slow] {
        let [(UploadOutcome::Failed(Status::RequestPressure), refused)] = taken.refused[..] else {
            panic!("an upload is refused a place and nothing else: {stated}");
        };
        assert!(
            20 * refused <= taken.published,
            "ten uploads stand over the places, and one in twenty ends for it at the most: {stated}"
        );
    }
    assert_eq!([first, second], [Exit::Stopped, Exit::Stopped], "{stated}");
}

const CLASSED_KEYS: u64 = 524_224;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Classed {
    Hdd,
    Ebs,
    EbsRated,
}

fn rotating(plan: &Plan, bytes: u64) -> Volume {
    let entry = mapped(DeviceKind::Hdd);
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let reach = crate::bind::identity_reach(entry.kind, entry.pci);
    let shard = first_generation(single(fresh_tests::shard_record(0), reach));
    Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(bytes),
        registry: shared_table(Vec::new()),
    }
}

fn classed(of: Classed, keys_max: u64) -> (Classed, Config, Plan, Volume) {
    let config = Config {
        keys_max,
        endpoint: OWNER.endpoint,
        volume_iops: (of == Classed::EbsRated).then_some(64_000),
        ..configured()
    };
    let planned = match of {
        Classed::Hdd => planned_on(&config, DeviceKind::Hdd),
        Classed::Ebs | Classed::EbsRated => planned(&config),
    };
    let plan = planned.expect("the configuration plans");
    let volume = match of {
        Classed::Hdd => rotating(&plan, config.volume_bytes),
        Classed::Ebs | Classed::EbsRated => Volume::fresh(&plan, config.volume_bytes),
    };
    (of, config, plan, volume)
}

fn hdd_puts() -> u32 {
    let puts = AttachShape::facts(DeviceKind::Hdd).puts_all;
    puts.expect("the row of hdd holds small PUTs")
}

fn classed_hdd() -> (Classed, Config, Plan, Volume) {
    classed(Classed::Hdd, CLASSED_KEYS)
}

fn classed_tenure(
    classed: &(Classed, Config, Plan, Volume),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> crate::net::PutReport {
    classed_serving(classed, None, script)
}

fn classed_serving(
    (of, config, plan, volume): &(Classed, Config, Plan, Volume),
    stepping: Option<Stepping>,
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> crate::net::PutReport {
    let (each, bytes) = (plan.owner.put.peer_puts, config.volume_bytes);
    SLOTS.set(Some(each));
    SOURCES.set(Some(each));
    let exit = match of {
        Classed::Hdd => {
            let device = (DeviceKind::Hdd, hdd_facts(bytes));
            single_reach_serving(device, plan, (bytes, volume), (2, stepping), script)
        }
        Classed::Ebs | Classed::EbsRated => {
            LIMITS.set(Some(config.limits));
            let fresh = (Role::Fresh, volume);
            let (exit, _) = tenure_under(plan, bytes, fresh, (2, stepping), script);
            LIMITS.set(None);
            exit
        }
    };
    SLOTS.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    PUTS.take().expect("the tenure's owner reported its PUTs")
}

#[test]
fn a_turn_of_an_ebs_owner_writes_the_bodies_of_a_whole_receive_batch_where_they_join_past_its_eight_commands()
 {
    use crate::storage::device::sim::Captured;
    let classed = classed(Classed::EbsRated, CLASSED_KEYS);
    let planned = classed.2.owner.put;
    assert_eq!(
        (planned.commands, classed.2.owner.batch),
        (8, 16),
        "premise: a turn's eight commands and its receive batch of sixteen datagrams"
    );
    let each = planned.peer_small_puts as usize;
    let object = vec![0x5A_u8; 1_000];
    let mut uploads = vec![vec![None; each]; 2];
    let mut ended = vec![vec![false; each]; 2];
    let (mut published, mut failed) = (0_usize, Vec::new());
    let (mut written, mut most) = (0_u64, 0_u64);
    let payload = classed.2.layout().units * IO_UNIT as u64;
    let mut elsewhere = Vec::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = PUTS.get().map_or(0, |puts| puts.write_commands);
        round.control.set_capture_bound(1 << 16);
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        let sent = (capture.events.iter()).filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } if device.start() >= payload => Some(u64::from(device.byte_len()) / IO_UNIT as u64),
            _ => None,
        });
        let sent: u64 = sent.sum();
        round.control.clear_capture();
        if sent != now - written {
            elsewhere.push((now - written, sent));
        }
        most = most.max(now - written);
        written = now;
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                if ended[peer][place] {
                    continue;
                }
                let named = (turning_key((peer as u32) << 20 | place as u32), 0);
                match put(client, upload, named, &object, round.now).0 {
                    None => continue,
                    Some(UploadOutcome::Published) => published += 1,
                    Some(other) => failed.push((peer, place, other)),
                }
                ended[peer][place] = true;
            }
        }
        if published + failed.len() == 2 * each {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let report = classed_tenure(&classed, script);
    assert_eq!(failed, [], "{report:?}");
    assert_eq!(published, 2 * each, "{report:?}");
    assert_eq!(
        most, 16,
        "the bodies one turn wrote at the most: a body of 1,000 bytes is one datagram, so a batch holds sixteen"
    );
    assert_eq!(
        elsewhere,
        [],
        "each turn sends the device the one unit of each body that it took: (bodies, units) of the turns that did not"
    );
}

#[test]
fn an_hdd_start_on_a_queue_of_64_entries_holds_16_writes_open_and_on_one_of_256_its_whole_plan() {
    let (_, config, plan, _) = classed_hdd();
    let (asked, bytes) = (plan.run_bounds(), config.volume_bytes);
    assert_eq!(
        (asked.open_writes, plan.short_open_writes()),
        (29, Some(16))
    );
    for (commands, open_writes) in [(48, 16), (192, 29), (896, 29)] {
        let mut facts = hdd_facts(bytes);
        let shares = AttachShape::shares(DeviceKind::Hdd, commands);
        facts.identify.share(shares);
        let mut read = None;
        let script = &mut |round: &mut Round<'_, '_>| {
            read = Some((round.bounds, round.write_room));
            round.stop.store(true, Ordering::Relaxed);
        };
        let (device, volume) = ((DeviceKind::Hdd, facts), rotating(&plan, bytes));
        let exit = single_reach_serving(device, &plan, (bytes, &volume), (2, None), script);
        assert_eq!(exit, Exit::Stopped, "{commands} commands");
        let bounds = crate::storage::RunBounds {
            open_writes,
            ..asked
        };
        assert_eq!(read, Some((bounds, open_writes as usize)), "{commands}");
    }
}

#[test]
fn an_hdd_plan_of_524_224_keys_holds_32_large_and_352_small_puts_and_a_plan_of_1_024_keys_no_small_one()
 {
    const SMALL: u32 = 352;
    let (_, _, plan, _) = classed_hdd();
    let shaped = plan.shaped();
    assert_eq!((shaped.puts, shaped.small_puts), (32, SMALL));
    assert_eq!((shaped.gets, shaped.open_writes), (8, 29));
    let put = plan.owner.put;
    assert_eq!(
        (put.puts, put.peer_puts, put.small_puts, put.peer_small_puts),
        (32 + SMALL, 16 + SMALL / 2, SMALL, SMALL / 2)
    );
    assert_eq!((put.run_waiters, put.run_wait_us), (32 + SMALL, 60_000));
    let owner = plan.owner;
    assert_eq!(
        (owner.request_slots, owner.serve.replies),
        (40 + SMALL, 40 + SMALL)
    );
    assert_eq!(
        (owner.peer_requests, owner.peer_put_reserve),
        (18 + SMALL / 2, 16 + SMALL / 2)
    );
    assert_eq!(
        (owner.caps.slots, owner.serve.slots),
        (22 + SMALL / 2, 22 + SMALL / 2)
    );
    let records = (32 + SMALL) as usize;
    assert_eq!(
        (plan.configured.lease_limit, plan.configured.object_rights),
        (2 * (8 + records) + 16, 8 + records + 2)
    );
    assert_eq!(plan.index.fills(), [records]);
    assert!(crate::storage::begin_most(records, owner.lookup_retries) <= owner.lookup_work);
    let dataplane = plan.dataplane();
    let arena = dataplane.arena.validate().expect("the arena validates");
    let pool = |kind| (arena.pool(kind).count, arena.pool(kind).buffer_len);
    assert_eq!(pool(PoolKind::ReceiveWrite), (96, 262_144));
    assert_eq!(pool(PoolKind::ReceiveSmall), (SMALL, 16_384));
    assert_eq!(
        pool(PoolKind::PacketReceive),
        (600 + 32 * 16 + SMALL * 2, 16_384)
    );
    let marks = plan.storage.volume().maintenance;
    let marks = marks.expect("the plan's watermarks");
    assert_eq!(plan.storage.largest_geometry().total_units(), 63);
    let rest = plan.rest;
    assert_eq!((rest.units, rest.slots), (9_047, 7_016));
    assert_eq!(marks.min_free_slots, 524_288 / 256 + rest.slots);
    let promised = 32 * 63 + u64::from(SMALL) * 4;
    assert_eq!(
        (marks.retired_units, marks.low_units),
        (
            2 * promised + 1 + rest.units,
            1 + promised + 2 * promised + 1 + rest.units
        )
    );
    let small_of = |kind, keys_max| {
        let config = Config {
            keys_max,
            ..configured()
        };
        let plan = planned_on(&config, kind).expect("the configuration plans");
        (plan.shaped().puts, plan.shaped().small_puts)
    };
    let full = 256 * (64 + 2 * u64::from(SMALL)) - 64;
    let rows = [
        (DeviceKind::Hdd, 1_024, (32, 0)),
        (DeviceKind::Hdd, 17_343, (32, 0)),
        (DeviceKind::Hdd, 17_344, (32, 2)),
        (DeviceKind::Hdd, 65_536, (32, 96)),
        (DeviceKind::Hdd, 131_007, (32, 223)),
        (DeviceKind::Hdd, 131_008, (32, 224)),
        (DeviceKind::Hdd, full - 1, (32, SMALL - 1)),
        (DeviceKind::Hdd, full, (32, SMALL)),
        (DeviceKind::Hdd, 1_000_000, (32, SMALL)),
        (DeviceKind::Nvme, CLASSED_KEYS, (23, 0)),
    ];
    for (kind, keys_max, puts) in rows {
        assert_eq!(small_of(kind, keys_max), puts, "{kind} {keys_max}");
    }
}

#[test]
fn an_ebs_plan_holds_its_small_puts_beside_4_large_ones_with_no_stated_rate_and_beside_48_with_one()
{
    let (_, _, plan, _) = classed(Classed::Ebs, 581_568);
    let shaped = plan.shaped();
    assert_eq!((shaped.puts, shaped.small_puts), (4, 252));
    assert_eq!((shaped.write_buffers, shaped.open_writes), (8, 13));
    let put = plan.owner.put;
    assert_eq!(
        (put.puts, put.peer_puts, put.small_puts, put.peer_small_puts),
        (256, 128, 252, 126)
    );
    assert_eq!(plan.owner.request_slots, 8 + 256);
    assert_eq!(plan.index.fills(), [256]);
    let dataplane = plan.dataplane();
    let arena = dataplane.arena.validate().expect("the arena validates");
    let pool = |kind| (arena.pool(kind).count, arena.pool(kind).buffer_len);
    assert_eq!(pool(PoolKind::ReceiveWrite), (8, 262_144));
    assert_eq!(pool(PoolKind::ReceiveSmall), (252, 16_384));
    assert_eq!(
        pool(PoolKind::PacketReceive),
        (600 + 4 * 32 + 252 * 2, 16_384)
    );
    let marks = plan.storage.volume().maintenance;
    let marks = marks.expect("the plan's watermarks");
    let promised = 4 * 63 + 252 * 4;
    assert_eq!(
        (marks.retired_units, marks.low_units),
        (
            2 * promised + 1 + 1_638,
            1 + promised + 2 * promised + 1 + 1_638
        )
    );
    let (_, _, rated, _) = classed(Classed::EbsRated, CLASSED_KEYS);
    // 524,288 slots keep 512 free: 48 large PUTs take 96 of them, and the other 416 back the 208 places
    // that 48 leave of 256.
    let shaped = rated.shaped();
    assert_eq!((shaped.puts, shaped.small_puts), (48, 208));
    assert_eq!((shaped.write_buffers, shaped.open_writes), (96, 48));
    let put = rated.owner.put;
    assert_eq!(
        (put.puts, put.peer_puts, put.small_puts, put.peer_small_puts),
        (256, 128, 208, 104)
    );
    assert_eq!(rated.owner.request_slots, 128 + 256);
    let dataplane = rated.dataplane();
    let arena = dataplane.arena.validate().expect("the arena validates");
    let pool = |kind| (arena.pool(kind).count, arena.pool(kind).buffer_len);
    assert_eq!(pool(PoolKind::ReceiveWrite), (96, 262_144));
    assert_eq!(pool(PoolKind::ReceiveSmall), (208, 16_384));
    assert_eq!(
        pool(PoolKind::PacketReceive),
        (600 + 48 * 32 + 208 * 2, 16_384)
    );
    let rows = [
        (Classed::Ebs, 1_024, (4, 0)),
        (Classed::Ebs, 69_567, (4, 0)),
        (Classed::Ebs, 69_568, (4, 2)),
        (Classed::Ebs, CLASSED_KEYS, (4, 224)),
        (Classed::Ebs, 581_567, (4, 251)),
        (Classed::Ebs, 1_000_000, (4, 252)),
        (Classed::EbsRated, 1_024, (32, 0)),
        (Classed::EbsRated, 69_567, (33, 0)),
        (Classed::EbsRated, 69_568, (34, 0)),
        (Classed::EbsRated, 98_240, (48, 0)),
        (Classed::EbsRated, 100_288, (48, 0)),
        (Classed::EbsRated, 102_336, (48, 2)),
        (Classed::EbsRated, 1_000_000, (48, 208)),
    ];
    for (of, keys_max, puts) in rows {
        let shaped = classed(of, keys_max).2.shaped();
        assert_eq!((shaped.puts, shaped.small_puts), puts, "{of:?} {keys_max}");
    }
}

#[test]
fn a_plan_s_receive_pools_hold_each_put_class_of_its_caps_and_one_buffer_fewer_is_short() {
    use crate::storage::PutClass;
    let small = Config {
        keys_max: 1_834_944,
        object_bytes: 4 * KIB,
        ..configured()
    };
    let rows = [
        (Some(DeviceKind::Ebs), configured(), (4, 0)),
        (Some(DeviceKind::Nvme), configured(), (23, 0)),
        (Some(DeviceKind::Hdd), configured(), (32, 0)),
        (None, small.clone(), (4, 252)),
        (Some(DeviceKind::Hdd), small, (32, hdd_puts() - 32)),
    ];
    for (kind, config, (large, small_puts)) in rows {
        let entry = kind.map(mapped);
        let plan = Plan::of(&config, cpus(), entry.as_ref()).expect("the configuration plans");
        let put = plan.owner.put;
        assert_eq!(
            (put.puts - put.small_puts, put.small_puts),
            (large, small_puts),
            "{kind:?}"
        );
        let count = |of| plan.pools.iter().find(|pool| pool.kind == of);
        let write = count(PoolKind::ReceiveWrite).map_or(0, |pool| pool.count);
        let held = count(PoolKind::ReceiveSmall).map(|pool| pool.count);
        assert_eq!(held, (small_puts > 0).then_some(small_puts), "{kind:?}");
        let records = put.puts as usize;
        assert_eq!(put.short_class(records, (write, held)), None, "{kind:?}");
        let short = Some((PutClass::Large, large, large + 1));
        assert_eq!(put.short_class(records, (large, held)), short, "{kind:?}");
        if small_puts > 0 {
            let short = Some((PutClass::Small, small_puts - 1, small_puts));
            assert_eq!(
                put.short_class(records, (write, Some(small_puts - 1))),
                short,
                "{kind:?}"
            );
        }
    }
}

#[test]
fn the_most_keys_of_four_volumes_plan_on_ebs_and_on_hdd_with_the_small_puts_the_engine_budget_leaves()
 {
    let rows = [
        (None, 1 << 30, 1_834_944, (4, 252)),
        (None, 16 << 30, 1_831_821, (4, 26)),
        (None, 128 << 30, 1_798_700, (4, 26)),
        (None, TIB, 1_533_878, (4, 26)),
        (
            Some(DeviceKind::Hdd),
            1 << 30,
            1_834_944,
            (32, hdd_puts() - 32),
        ),
        (Some(DeviceKind::Hdd), 16 << 30, 1_831_846, (32, 40)),
        (Some(DeviceKind::Hdd), 128 << 30, 1_798_725, (32, 40)),
        (Some(DeviceKind::Hdd), TIB, 1_533_902, (32, 40)),
    ];
    for (kind, volume_bytes, most, puts) in rows {
        let entry = kind.map(mapped);
        let config = |keys_max| Config {
            volume_bytes,
            keys_max,
            object_bytes: 4 * KIB,
            ..configured()
        };
        let region = AttachShape::least_region(kind.unwrap_or(AttachShape::UNMAPPED));
        let new_or_standing = |config: &Config| match kind {
            Some(kind) => planned_on(config, kind),
            None => standing(config),
        };
        let among = super::Form {
            most: region,
            top: false,
        };
        let with = |keys, free| Plan::with_free(&config(keys), cpus(), entry.as_ref(), among, free);
        assert!(
            with(most, None).is_ok() && with(most + 1, None).is_err(),
            "{kind:?} {volume_bytes}: the most keys of the plan with no small PUT"
        );
        let plan = new_or_standing(&config(most));
        let plan = plan.expect("the most keys plan");
        let above = super::Form {
            most: region,
            top: true,
        };
        let wider = Plan::regioned(&config(most), cpus(), entry.as_ref(), above);
        let refusal = wider.expect_err("the slots above the most keys").refusal;
        assert!(
            refusal.starts_with(ENGINE) && plan.layout() == laid(most, region),
            "{kind:?} {volume_bytes}: the most keys plan with their removal slots among them: {refusal}"
        );
        let fewer = new_or_standing(&config(most / 2));
        assert_eq!(
            fewer.expect("half the keys plan").layout(),
            topped(most / 2, region),
            "{kind:?} {volume_bytes}"
        );
        let shaped = plan.shaped();
        assert_eq!(
            (shaped.puts, shaped.small_puts),
            puts,
            "{kind:?} {volume_bytes}"
        );
        let all = AttachShape::facts(kind.unwrap_or(AttachShape::UNMAPPED)).puts_all;
        if all > Some(puts.0 + puts.1) {
            let more = with(most, Some(super::SPARE + 2 * (puts.1 + 1)));
            let refusal = more.expect_err("one small PUT more").refusal;
            assert!(
                refusal.starts_with(ENGINE),
                "{kind:?} {volume_bytes}: {refusal}"
            );
        }
        let past = new_or_standing(&config(most + 1));
        let refusal = past.expect_err("one key more").refusal;
        assert!(
            refusal.starts_with(ENGINE),
            "{kind:?} {volume_bytes}: {refusal}"
        );
    }
}

#[test]
fn an_hdd_configuration_plans_at_every_engine_budget_and_holds_the_small_puts_whose_records_it_pays()
 {
    let config = Config {
        keys_max: CLASSED_KEYS,
        ..configured()
    };
    let entry = mapped(DeviceKind::Hdd);
    let full = planned_on(&config, DeviceKind::Hdd).expect("the configuration plans");
    let form = full.region.0;
    let charge = |plan: &Plan| {
        let charges = crate::storage::StorageCharges::of(&plan.storage, Some(&plan.index));
        charges
            .ok()
            .and_then(|charges| charges.total())
            .expect("the plan's charge") as u64
    };
    let of = |engine_bytes, small: Option<u32>| {
        let config = Config {
            engine_bytes,
            ..config.clone()
        };
        let free = small.map(|small| super::SPARE + 2 * small);
        Plan::with_free(&config, cpus(), Some(&entry), form, free)
    };
    let small_of = |plan: &Plan| plan.shaped().small_puts;
    let bare = of(config.engine_bytes, None).expect("the plan with no small PUT");
    assert_eq!((small_of(&bare), small_of(&full)), (0, hdd_puts() - 32));
    let without_tables = |plan: &Plan, small| {
        let plan = of(charge(plan) - 1, small).expect("the plan with no tables");
        assert!(!plan.shares_tails());
        charge(&plan)
    };
    let least = without_tables(&bare, None);
    let every_small = without_tables(&full, Some(small_of(&full)));
    let mut counts = Vec::new();
    for engine_bytes in (least..every_small).step_by(1_024) {
        let config = Config {
            engine_bytes,
            ..config.clone()
        };
        let plan = planned_on(&config, DeviceKind::Hdd);
        let plan = plan.unwrap_or_else(|refused| panic!("{engine_bytes} bytes: {refused}"));
        let small = small_of(&plan);
        assert!(
            charge(&plan) <= engine_bytes && small < small_of(&full),
            "{engine_bytes}: {small}"
        );
        let more = of(engine_bytes, Some((small + 1).max(2))).expect_err("a small PUT more");
        assert!(
            more.refusal.starts_with("storage: EngineBudgetExceeded"),
            "{engine_bytes}: {}",
            more.refusal
        );
        counts.push(small);
    }
    assert!(
        counts.is_sorted() && counts.first() < counts.last(),
        "{counts:?}"
    );
    for (engine_bytes, tables) in [(every_small, false), (charge(&full), true)] {
        let last = Config {
            engine_bytes,
            ..config.clone()
        };
        let last = planned_on(&last, DeviceKind::Hdd).expect("the full row's charge plans");
        assert_eq!(
            (small_of(&last), last.shares_tails()),
            (small_of(&full), tables)
        );
    }
}

#[test]
fn two_clients_hold_every_small_place_of_an_hdd_and_of_an_ebs_plan_at_once_and_none_is_published_ahead_of_its_write()
 {
    let plans = [
        (Classed::Hdd, CLASSED_KEYS, (hdd_puts() - 32) as usize / 2),
        (Classed::Ebs, 581_568, 126),
        (Classed::EbsRated, CLASSED_KEYS, 104),
    ];
    for (of, keys_max, places) in plans {
        let classed = classed(of, keys_max);
        let each = classed.2.owner.put.peer_small_puts as usize;
        assert_eq!(each, places, "{of:?}");
        let object = vec![0x5A_u8; 1_000];
        let mut uploads = vec![vec![None; each]; 2];
        let (mut published, mut failed) = (0_u64, Vec::new());
        let (mut held, mut early) = (0_u64, None::<(u64, usize)>);
        let mut bootstrap = None::<usize>;
        let script = &mut |round: &mut Round<'_, '_>| {
            let writes = round.control.delivered(Operation::Write);
            let bootstrap = *bootstrap.get_or_insert(writes);
            let supplied = uploads.iter().flatten();
            let supplied = supplied.filter(|upload| matches!(upload, Some((_, true, 1))));
            let supplied = supplied.count();
            if early.is_none() {
                round.pace.set(u64::MAX);
                held += u64::from(supplied == 2 * each);
                if held == 200 {
                    early = Some((published, writes - bootstrap));
                    round.pace.set(1);
                }
            }
            for (peer, client) in round.clients.iter_mut().enumerate() {
                for (place, upload) in uploads[peer].iter_mut().enumerate() {
                    if upload.is_none() && early.is_some() {
                        continue;
                    }
                    let named = (turning_key((peer as u32) << 20 | place as u32), 0);
                    match put(client, upload, named, &object, round.now).0 {
                        None => {}
                        Some(UploadOutcome::Published) => published += 1,
                        Some(other) => failed.push((peer, place, other)),
                    }
                }
            }
            if published as usize + failed.len() == 2 * each {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let report = classed_tenure(&classed, script);
        assert_eq!(failed, [], "{of:?}: {report:?}");
        assert_eq!(
            early,
            Some((0, 0)),
            "{of:?}: 200 rounds behind the last body no PUT is published while the device has answered no \
             write"
        );
        let all = 2 * each as u64;
        assert_eq!(
            (published, u64::from(report.live_peak)),
            (all, all),
            "{of:?}: {report:?}"
        );
        assert_eq!((report.refused_class, report.refused_live), (0, 0));
    }
}

#[test]
fn an_hdd_owner_on_a_driver_that_keeps_24_of_48_commands_holds_no_more_small_puts_than_its_arena_has_small_buffers()
 {
    let classed = classed_hdd();
    let asked = classed.2.shaped();
    let (all, small) = (hdd_puts(), hdd_puts() - 32);
    assert_eq!((asked.puts, asked.small_puts), (32, small));
    let offered = (7 + small / 2 + 1) as usize;
    assert!(
        2 * offered <= (all - 15) as usize,
        "premise: the rule under the driver's queue alone admits every offered PUT"
    );
    let composed = Composed::over(&classed.1, &mapped(DeviceKind::Hdd));
    assert_eq!(
        composed.arena.config().pool(PoolKind::ReceiveSmall).count,
        small
    );
    let kept = composed.kept(DeviceKind::Hdd, 24);
    let kept = kept.expect("the gate derives a shape").expect("a shape");
    assert_eq!((kept.puts, kept.small_puts), (15, small));
    let object = vec![0x5A_u8; 1_000];
    let mut uploads = vec![vec![None; offered]; 2];
    let (mut published, mut failed) = (0_u64, Vec::new());
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        // The device answers no write for 400 rounds, so every PUT the owner admits stands open at once.
        let held = rounds < 400;
        round.pace.set(if held { u64::MAX } else { 1 });
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                if upload.is_none() && (!held || failed.len() + published as usize > 0) {
                    continue;
                }
                let named = (turning_key((peer as u32) << 20 | place as u32), 0);
                match put(client, upload, named, &object, round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => published += 1,
                    Some(other) => failed.push(other),
                }
            }
        }
        if published as usize + failed.len() == 2 * offered {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    QUEUE.set(Some(24));
    let report = classed_tenure(&classed, script);
    QUEUE.set(None);
    assert_eq!(
        (published, failed.len()),
        (u64::from(small), 16),
        "{report:?}"
    );
    let pressed = UploadOutcome::Failed(crate::net::Status::RequestPressure);
    assert!(failed.iter().all(|end| *end == pressed), "{failed:?}");
    assert_eq!(
        (report.refused_peer_share, report.refused_class),
        (2, 14),
        "{report:?}"
    );
    assert_eq!(
        (report.write_commands, report.receive_waits),
        (u64::from(small), 0),
        "{report:?}"
    );
}

/// The plan's data packets hold 32 for each large PUT once the driver's queue lowers those to 15, 11 or 7, and not at
/// the plan's own 32. The writes of the volume join and list no packet, so the owner lends no fragment at any of the
/// four: it copies each one, which the copy budget of its turn pays for. An owner that asks for the packets alone
/// lends at the three shorter queues.
#[test]
fn an_hdd_owner_lends_no_fragment_at_its_plan_s_queue_or_at_a_shorter_one_whose_large_puts_its_packets_hold()
 {
    for (queue, large, held) in [
        (48, 32, false),
        (24, 15, true),
        (20, 11, true),
        (16, 7, true),
    ] {
        let classed = classed_hdd();
        let plan = &classed.2;
        let reserve = plan.dataplane().reserve;
        let data = plan.receive() - reserve;
        assert!(!plan.lends(), "the word that the owner's start prints");
        let composed = Composed::over(&classed.1, &mapped(DeviceKind::Hdd));
        let kept = composed.kept(DeviceKind::Hdd, queue);
        let kept = kept.expect("the gate derives a shape").expect("a shape");
        let put = lowered(plan.owner, &kept, 2).expect("two clients").put;
        assert_eq!(
            (put.puts - put.small_puts, put.lends(data, 8_192)),
            (large, held),
            "premise, {queue} commands: the large PUTs, and whether {data} data packets hold 32 for each"
        );
        let mut rounds = 0;
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            round.stop.store(rounds > 1, Ordering::Relaxed);
        };
        QUEUE.set(Some(queue));
        KEPT.set(Some(reserve));
        let report = classed_tenure(&classed, script);
        KEPT.set(None);
        QUEUE.set(None);
        assert!(!report.lends, "{queue} commands: {report:?}");
    }
}

#[test]
fn behind_an_open_journal_each_small_put_that_one_step_s_blocks_hold_finds_its_room_at_its_prepare_on_hdd()
 {
    const WIDEST: usize = 5;
    const STEP: usize = 2_048;
    let classed = classed_hdd();
    let volume = &classed.3;
    assert_eq!(classed.2.suffix.step, STEP as u64);
    let grants = (STEP - 1) / WIDEST;
    let each = (classed.2.owner.put.peer_small_puts as usize).min(grants / 2);
    let object = vec![0x5A_u8; 1_000];
    let mut uploads = vec![vec![None; each]; 2];
    let (mut published, mut failed) = (0_u64, Vec::new());
    let (mut rounds, mut open) = (0_u64, false);
    let (mut held, mut waited, mut early) = (0_u64, 0_u64, None::<u64>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            let log = round.storage.with_suffix(|log| log.is_open());
            open = opened(volume) && log.unwrap_or(false);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            return;
        }
        let supplied = uploads.iter().flatten();
        let supplied = supplied.filter(|upload| matches!(upload, Some((_, true, 1))));
        let supplied = supplied.count();
        if early.is_none() {
            round.pace.set(u64::MAX);
            waited += 1;
            assert!(
                waited < 2_000,
                "{supplied} of {} PUTs sent their body in 200 ms: the others wait for the journal's room",
                2 * each
            );
            held += u64::from(supplied == 2 * each);
            if held == 200 {
                early = Some(published);
                round.pace.set(1);
            }
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                if upload.is_none() && early.is_some() {
                    continue;
                }
                let named = (turning_key((peer as u32) << 20 | place as u32), 0);
                match put(client, upload, named, &object, round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => published += 1,
                    Some(other) => failed.push((peer, place, other)),
                }
            }
        }
        if published as usize + failed.len() == 2 * each {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let report = classed_serving(&classed, Some(LAB), script);
    assert_eq!(failed, [], "{report:?}");
    assert_eq!(
        early,
        Some(0),
        "premise: 200 rounds behind the last body no PUT is published, so they hold their places at once"
    );
    assert_eq!(
        (published as usize, report.live_peak as usize),
        (2 * each, 2 * each),
        "{report:?}"
    );
    assert_eq!(
        report.journal_waits, 0,
        "no PREPARE finds the journal short of the room for its grant: {report:?}"
    );
}

#[test]
fn every_small_put_that_finds_the_journal_short_of_room_on_hdd_waits_for_a_store_step_and_is_published()
 {
    let _memory = holding_mib(500);
    const STORE_US: u64 = 20_000;
    const OFFERS: u64 = 4_000;
    let classed = classed_hdd();
    let each = classed.2.owner.put.peer_small_puts as usize;
    let object = vec![0x5A_u8; 1_000];
    let mut uploads = vec![vec![None; each]; 2];
    let mut lanes = vec![vec![(0_u32, 0_u64); each]; 2];
    let (mut rounds, mut open) = (0_u64, false);
    let (mut published, mut longest_us) = (0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        if !open {
            let log = round.storage.with_suffix(|log| log.is_open());
            open = opened(&classed.3) && log.unwrap_or(false);
            return;
        }
        rounds += 1;
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for _ in 1..TURNS.get() {
                client.poll(round.now);
            }
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                let (sent, since_us) = &mut lanes[peer][place];
                if upload.is_none() {
                    if rounds > OFFERS {
                        continue;
                    }
                    *since_us = round.now;
                }
                let name = (peer as u32) << 20 | (*sent % 64) << 10 | place as u32;
                let named = (turning_key(name), u64::from(*sent));
                match put(client, upload, named, &object, round.now).0 {
                    None => continue,
                    Some(UploadOutcome::Published) => published += 1,
                    Some(other) => {
                        panic!("client {peer}'s upload on place {place} ended {other:?}")
                    }
                }
                longest_us = longest_us.max(round.now - *since_us);
                *sent += 1;
            }
        }
        if rounds > OFFERS && uploads.iter().flatten().all(Option::is_none) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: STORE_US,
        ..LAB
    };
    TURNS.set(4);
    let report = classed_serving(&classed, Some(stepping), script);
    TURNS.set(1);
    assert!(
        report.journal_waits > 0,
        "premise: the uploads pass the journal's room: {report:?}"
    );
    assert_eq!(report.live_peak as usize, 2 * each, "{report:?}");
    assert_eq!(
        (report.published, report.begun),
        (published, published),
        "{report:?}"
    );
    assert!(
        longest_us < classed.2.owner.put.run_wait_us,
        "an upload ends inside the wait that its PREPARE may take: {longest_us} us, {report:?}"
    );
}

#[test]
fn a_power_cut_on_hdd_behind_more_than_256_blocks_above_the_certified_end_loses_no_fill_published_217_ms_ahead_of_it()
 {
    let _memory = holding_mib(280);
    const WAIT_ROUNDS: u64 = 215_000 / ROUND_US;
    const COMMANDS_ROUNDS: u64 = 20;
    let classed = classed_hdd();
    let (_, config, plan, volume) = &classed;
    let facts = hdd_facts(config.volume_bytes);
    let each = plan.owner.put.peer_small_puts as usize;
    let object = |n: u64| {
        let mut bytes = vec![0x5A_u8; 1_000];
        bytes[..8].copy_from_slice(&n.to_le_bytes());
        bytes
    };
    let mut uploads: Vec<Vec<(Upload, u64)>> = vec![vec![(None, 0); each]; 2];
    let mut published = Vec::<(u64, u64)>::new();
    let (mut rounds, mut open, mut next) = (0_u64, false, 0_u64);
    let mut cut = None::<(Volume, u64, u64)>;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if cut.is_some() {
            return;
        }
        if !open {
            let log = round.storage.with_suffix(|log| log.is_open());
            open = opened(volume) && log.unwrap_or(false);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            STORE_STOPPED.set(open);
            return;
        }
        let head = round.storage.with_suffix(|log| log.head()).unwrap_or(0);
        let certified = (volume.shard().ancestry.as_slice().last()).map_or(0, |own| own.certified);
        if head.saturating_sub(certified) > 300 {
            round.control.cut(7);
            cut = Some((volume.copied(), rounds, head - certified));
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (upload, n) in uploads[peer].iter_mut() {
                if upload.is_none() {
                    (*n, next) = (next, next + 1);
                }
                let named = (turning_key(*n as u32), 0);
                match put(client, upload, named, &object(*n), round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => published.push((*n, rounds)),
                    Some(other) => panic!("PUT {n} ends {other:?}"),
                }
            }
        }
    };
    let each = plan.owner.put.peer_puts;
    SLOTS.set(Some(each));
    SOURCES.set(Some(each));
    let device = || (DeviceKind::Hdd, facts.clone());
    let stepping = Stepping {
        store_us: 5_000,
        ..LAB
    };
    let (bytes, serving) = (config.volume_bytes, (2, Some(stepping)));
    let fresh = (Role::Fresh, volume);
    single_reach_served(device(), plan, bytes, fresh, serving, script);
    STORE_STOPPED.set(false);
    let (cut, at, above) = cut.expect("the power was cut");
    assert!(
        above > 256,
        "premise: the cut finds {above} blocks above the certified end, more than a volume's row holds"
    );
    let old: Vec<u64> = (published.iter())
        .filter(|&&(_, round)| round + WAIT_ROUNDS + COMMANDS_ROUNDS <= at)
        .map(|&(n, _)| n)
        .collect();
    assert!(
        old.len() >= 1_000 && old.len() < published.len(),
        "premise: of {} published fills {} are older than the wait of a sealed block",
        published.len(),
        old.len()
    );
    type Fetch = Option<(RequestId, Vec<u8>)>;
    let mut fetches: [(Fetch, usize); 2] = [(None, 0), (None, 1)];
    let (mut served, mut wrong, mut installed) = (0_usize, Vec::new(), 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        let mut left = false;
        for (client, (fetch, at)) in round.clients.iter_mut().zip(fetches.iter_mut()) {
            let Some(&n) = old.get(*at) else {
                continue;
            };
            left = true;
            let Some((outcome, bytes)) = get(client, fetch, turning_key(n as u32), round.now)
            else {
                continue;
            };
            if (outcome, &bytes) == (Fetched::Complete, &object(n)) {
                served += 1;
            } else {
                wrong.push((n, outcome, bytes.len()));
            }
            *at += 2;
        }
        if !left {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let restart = (Role::Restart, &cut);
    let exit = single_reach_served(device(), plan, bytes, restart, serving, script);
    SLOTS.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert!(installed > 0, "the restart opens warm");
    assert_eq!(
        (served, wrong),
        (old.len(), Vec::new()),
        "the restart serves each fill published {} rounds or more ahead of the cut",
        WAIT_ROUNDS + COMMANDS_ROUNDS
    );
}

/// A start asks for a free-slot floor one slot or more above the kind's rest. A table of fewer slots than the
/// kind's share takes no slot by the share, so where its spare slots lie inside the rest the floor is the rest and
/// one slot.
#[test]
fn a_table_of_81_slots_with_one_spare_keeps_a_free_slot_above_what_its_kind_rests() {
    let floors = |kind, slots: usize, spare: usize| {
        let rest = AttachShape::rest(kind, 1 << 20, slots).slots;
        let share = AttachShape::free_slot_share(kind);
        (rest, free_slots(slots, slots - spare, share, rest))
    };
    for kind in [DeviceKind::Nvme, DeviceKind::Ebs, DeviceKind::Hdd] {
        assert_eq!(floors(kind, 81, 1), (5, Some(6)), "81 slots on {kind}");
        for slots in 32..=2_048 {
            let (rest, _) = floors(kind, slots, 1);
            for spare in 1..=rest {
                let (_, floor) = floors(kind, slots, spare);
                assert!(
                    floor.is_some_and(|floor| floor > rest),
                    "{slots} slots on {kind} with {spare} spare rest {rest} under a floor of {floor:?}"
                );
            }
        }
    }
}

#[test]
fn a_small_put_of_each_client_is_published_where_the_free_slots_give_one_small_place_and_where_they_give_two()
 {
    let plans = [
        (Classed::Hdd, 16_832, 0),
        (Classed::Hdd, 17_344, 2),
        (Classed::Ebs, 67_520, 0),
        (Classed::Ebs, 69_568, 2),
        (Classed::EbsRated, 100_288, 0),
        (Classed::EbsRated, 102_336, 2),
    ];
    let object = vec![0x5A_u8; 1_000];
    for (of, keys_max, places) in plans {
        let classed = classed(of, keys_max);
        assert_eq!(classed.2.shaped().small_puts, places, "{of:?} {keys_max}");
        let mut uploads: [Upload; 2] = [None; 2];
        let mut ended = [None; 2];
        let script = &mut |round: &mut Round<'_, '_>| {
            for (client, link) in round.clients.iter_mut().enumerate() {
                if ended[client].is_none() {
                    let named = (turning_key(client as u32), 0);
                    ended[client] = put(link, &mut uploads[client], named, &object, round.now).0;
                }
            }
            if ended.iter().all(Option::is_some) {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let report = classed_tenure(&classed, script);
        assert_eq!(
            (ended, report.refused_class),
            ([Some(UploadOutcome::Published); 2], 0),
            "{of:?} {keys_max}: {report:?}"
        );
    }
}

#[test]
fn a_client_that_holds_its_share_of_the_small_puts_open_leaves_the_other_its_own_and_a_large_put_its_buffer()
 {
    let classed = classed_hdd();
    let each = classed.2.owner.put.peer_small_puts as usize;
    let (small, large) = (vec![0x5A_u8; 1_000], vec![0xA5_u8; 100_000]);
    let mut stalled: Vec<Upload> = vec![None; each + 1];
    let mut uploads: Vec<Upload> = vec![None; each + 1];
    let (mut refused, mut ended, mut published) = (Vec::new(), Vec::new(), [0_u64; 2]);
    let script = &mut |round: &mut Round<'_, '_>| {
        let (slow, other) = round.clients.split_at_mut(1);
        for (place, upload) in stalled.iter_mut().enumerate() {
            let key = turning_key(place as u32);
            *upload = match *upload {
                None if refused.is_empty() => {
                    let begun = slow[0].put(key, CacheVersion(0), round.now, 2_000_000);
                    begun.ok().map(|id| (id, false, 0))
                }
                Some((id, false, _)) => {
                    let prepared = slow[0].prepare(id, 0, small.len() as u32, 60_000);
                    Some((id, prepared.is_ok(), 0))
                }
                Some((id, true, supplied)) => match slow[0].put_outcome(id) {
                    Some(outcome) => {
                        refused.push((outcome, supplied));
                        assert!(slow[0].retire(id));
                        None
                    }
                    None => Some((id, true, supplied)),
                },
                held => held,
            };
        }
        let holding = stalled.iter().flatten().filter(|upload| upload.1).count();
        if refused.is_empty() || holding < each {
            return;
        }
        for (place, upload) in uploads.iter_mut().enumerate() {
            let object = if place == each { &large } else { &small };
            if ended.contains(&place) {
                continue;
            }
            let named = (turning_key(1 << 20 | place as u32), 0);
            match put(&mut other[0], upload, named, object, round.now).0 {
                None => continue,
                Some(UploadOutcome::Published) => published[usize::from(place == each)] += 1,
                Some(other) => panic!("the PUT on place {place} ended {other:?}"),
            }
            ended.push(place);
        }
        if ended.len() == each + 1 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let report = classed_tenure(&classed, script);
    assert_eq!(
        refused,
        [(UploadOutcome::Failed(Status::RequestPressure), 0)],
        "the first client's small PUT past its share is refused at its PREPARE, ahead of its body: {report:?}"
    );
    assert_eq!(published, [each as u64, 1], "{report:?}");
    assert_eq!(report.refused_class, 1);
    assert!(report.live_peak as usize > 2 * each, "{report:?}");
}

#[test]
fn every_fill_of_the_nvme_plan_s_own_puts_lends_over_the_plan_s_data_buffers_and_none_over_one_fewer()
 {
    let plan = planned_on(&lab().0, DeviceKind::Nvme).expect("the configuration plans");
    let dataplane = plan.dataplane();
    let planned = plan.receive() - dataplane.reserve;
    let bodies = plan.owner.put.puts * plan.owner.put.window;
    assert_eq!(
        (plan.owner.put.puts, bodies, planned),
        (23, 736, 992),
        "the plan's PUT places, the fragments of a whole body in each and the data buffers of its receive pool"
    );
    assert!(
        plan.owner.put.lends(bodies, 8_192) && !plan.owner.put.lends(bodies - 1, 8_192),
        "{bodies} data buffers lend, and one fewer do not"
    );
    for data in [planned, bodies] {
        KEPT.set(Some(plan.receive() - data));
        let stream = puts_alone(DeviceKind::Nvme, 1_024, 20_000);
        KEPT.set(None);
        let (lends, checked) = stream.lent;
        assert!(stream.published >= 1_000, "{data} data buffers: {stream:?}");
        let fills = stream.published..=stream.published + 23;
        assert!(
            fills.contains(&lends),
            "{data} data buffers: the fill of each published PUT lends, and at most the 23 in flight at the \
             stop beside them: {stream:?}"
        );
        eprintln!("{data}: lends {lends} checked {checked} {stream:?}");
    }
}

#[test]
fn no_fill_of_the_nvme_plan_over_a_replaced_objects_units_waits_for_its_check() {
    let _memory = holding_mib(420);
    let stream = puts_keyed(DeviceKind::Nvme, 16_384, 20_000, 2_000);
    let (lends, checked) = stream.lent;
    assert!(
        lends >= stream.published && stream.published >= 10_000,
        "premise: the fill of each published PUT lends: {stream:?}"
    );
    assert_eq!(
        checked, 0,
        "a removal returns its units once the certified end stands above it, so no fill lies on units a \
         restart could still name: {stream:?}"
    );
}

#[test]
fn one_client_s_puts_below_the_journals_bound_are_each_published_at_a_view_period_of_half_a_second()
{
    let stepping = Stepping {
        view_us: 500_000,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    assert_eq!(refused, 0, "{published} published");
    assert!(published >= 800, "{published} published");
}

#[test]
fn duties_that_step_at_the_period_alone_hold_a_client_s_puts_past_a_step_of_blocks_a_view_period() {
    let _pace = BlockAChange::held();
    let stepping = Stepping {
        view_us: 500_000,
        period_only: true,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    let puts = PUTS.take().expect("the tenure's owner reported its PUTs");
    assert!(
        puts.journal_waits > 0 && refused == 0,
        "{refused} refused beside {published} published: {puts:?}"
    );
}

#[test]
fn under_a_store_of_ten_milliseconds_fewer_than_one_put_in_thirty_is_refused_at_a_view_period_of_half_a_second()
 {
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 10_000,
        load_after: 2_000,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    assert!(
        refused * 30 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

#[test]
fn on_the_lane_thread_under_a_store_of_ten_milliseconds_fewer_than_one_put_in_ten_is_refused_at_a_view_period_of_half_a_second()
 {
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 10_000,
        threaded: true,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    assert!(
        refused * 10 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

#[test]
fn on_the_lane_thread_under_a_store_of_eight_milliseconds_fewer_than_one_put_in_ten_of_two_clients_is_refused_at_a_view_period_of_half_a_second()
 {
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 8_000,
        threaded: true,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 2, stepping);
    assert!(
        refused * 10 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

#[test]
fn on_the_lane_thread_under_a_store_of_ten_milliseconds_fewer_than_one_put_in_ten_is_refused_at_the_lab_s_view_period()
 {
    let stepping = Stepping {
        store_us: 10_000,
        threaded: true,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    assert!(
        refused * 10 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

#[test]
fn on_the_lane_thread_under_a_store_of_ten_milliseconds_fewer_than_one_put_in_four_of_two_clients_is_refused_at_the_lab_s_view_period()
 {
    let stepping = Stepping {
        store_us: 10_000,
        threaded: true,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 2, stepping);
    assert!(
        refused * 4 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

#[test]
fn on_the_lane_thread_one_step_the_store_leaves_unanswered_refuses_fewer_than_one_put_in_ten_at_a_view_period_of_half_a_second()
 {
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 10_000,
        threaded: true,
        lost: Some((3, false)),
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    assert!(
        refused * 10 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

#[test]
fn on_the_lane_thread_one_step_the_store_leaves_unanswered_refuses_fewer_than_one_put_in_five_of_two_clients_at_a_view_period_of_half_a_second()
 {
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 10_000,
        threaded: true,
        lost: Some((3, false)),
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 2, stepping);
    assert!(
        refused * 5 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

#[test]
fn one_client_s_puts_below_the_journals_bound_are_each_published_beside_one_rewrite_of_the_shard_record()
 {
    let (published, refused, _) = loaded_beside(&lab().0, 1, LAB, Some(1_000));
    assert_eq!(refused, 0, "{published} published");
    assert!(published >= 800, "{published} published");
}

#[test]
fn under_a_store_of_twenty_milliseconds_a_view_due_as_the_head_nears_its_end_refuses_fewer_than_one_put_in_20()
 {
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 20_000,
        margin_only: true,
        ..SMALL
    };
    let (published, refused, ahead) = loaded(&lab().0, 1, stepping);
    let puts = PUTS.take().expect("the tenure's owner reported its PUTs");
    assert_eq!(
        (refused, ahead),
        (0, None),
        "the load starts at the open, and the first view period ends as the head stands within the margin of the \
         reserved end, so the view holds the lane ahead of the step; the PUT that asks at the reserved end waits for \
         that step inside its run wait: {puts:?}"
    );
    assert!(
        puts.journal_waits >= 1 && puts.failed_publish == 0 && published >= 800,
        "{published} published: {puts:?}"
    );
}

#[test]
fn under_a_store_of_five_milliseconds_a_client_s_puts_are_each_published_at_the_lab_s_view_period()
{
    let stepping = Stepping {
        store_us: 5_000,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    assert_eq!(refused, 0, "{published} published");
    assert!(published >= 800, "{published} published");
}

#[test]
fn on_the_lane_thread_under_a_store_of_five_milliseconds_fewer_than_one_put_in_thirty_is_refused_at_the_lab_s_view_period()
 {
    let stepping = Stepping {
        store_us: 5_000,
        threaded: true,
        ..LAB
    };
    let (published, refused, _) = loaded(&lab().0, 1, stepping);
    assert!(
        refused * 30 <= published,
        "{refused} refused beside {published} published"
    );
    assert!(published >= 800, "{published} published");
}

fn shard_commits(volume: &Volume) -> u64 {
    commits_of(&volume.store)
}

fn commits_of(store: &Shared) -> u64 {
    let key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
    store.0.borrow().commit_count(&key) as u64
}

fn blocks_and_commits(stepping: Stepping) -> (u64, u64) {
    let (config, plan) = lab();
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut uploads, mut sent) = (vec![None; 1], vec![0_u64; 1]);
    let (mut rounds, mut refused) = (0_u64, 0_u64);
    let (mut began, mut ended) = (None::<(u64, u64, u64)>, (0_u64, 0_u64));
    let script = &mut |round: &mut Round<'_, '_>| {
        round.write_journal_once();
        rounds += 1;
        if !opened(&volume) {
            if rounds == CEILING_ROUNDS + 5_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let Ok((head, bound)) = round.storage.with_suffix(|log| (log.head(), log.bound())) else {
            return;
        };
        let commits = shard_commits(&volume);
        let (first, ..) = *began.get_or_insert((rounds, head, commits));
        ended = (head, commits);
        if head + 2 * plan.suffix.step >= bound || rounds > CEILING_ROUNDS + 100_000 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let each = (&object[..], 8, rounds - first);
        refused += put_each(round, &mut uploads, &mut sent, each).1;
    };
    let fresh = (Role::Fresh, &volume);
    let serving = (1, Some(stepping));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    assert_eq!((exit, refused), (Exit::Stopped, 0));
    let (_, head, commits) = began.expect("the record opened");
    let blocks = ended.0 - head;
    assert!(
        (3 * blocks..=4 * blocks).contains(&sent[0]),
        "premise: a block gathers three PUTs or four in its two milliseconds: {} in {blocks}",
        sent[0]
    );
    (blocks, ended.1 - commits)
}

#[test]
fn one_client_s_puts_commit_the_shard_record_at_most_once_in_four_blocks() {
    let _pace = AskedTwice::held();
    let (blocks, commits) = blocks_and_commits(LAB);
    assert!(blocks >= 800, "{blocks} blocks");
    assert!(
        commits * 4 <= blocks,
        "{commits} commits in {blocks} blocks: the storage asks a step once 17 replaced objects' slots wait, \
         half of the 34 that 1,088 slots rest. A block gathers four PUTs at the most, so those slots stand in \
         17 / 4 = 4.25 blocks, and the margin asks one step in each 128 blocks: 4.25 x 128 / 132.25 = 4.1"
    );
}

#[test]
fn duties_that_step_at_the_period_alone_commit_the_shard_record_at_most_once_in_twenty_blocks() {
    let stepping = Stepping {
        period_only: true,
        ..LAB
    };
    let (blocks, commits) = blocks_and_commits(stepping);
    assert!(blocks >= 800, "{blocks} blocks");
    assert!(
        commits * 20 <= blocks,
        "{commits} commits in {blocks} blocks: a block seals 2 ms behind its first record, and the next PUT's record opens the \
         next within 0.5 ms, so a view period of 50 ms holds 50 / 2.5 = 20 blocks or more"
    );
}

const CHANGE_ROUNDS: u64 = 200;
const CACHED_ROUNDS: u64 = 630;
const CHANGE_SECONDS: u64 = 6;

fn changed(stepping: Stepping) -> (u64, u64) {
    changed_over(lab().0, (1, CHANGE_SECONDS), stepping)
}

fn changed_over(config: Config, span: (u64, u64), stepping: Stepping) -> (u64, u64) {
    let left = changed_each(config, span, (CHANGE_ROUNDS, stepping));
    (left.acknowledged, left.refused)
}

#[derive(Debug)]
struct Changed {
    published: u64,
    acknowledged: u64,
    late: u64,
    refused: u64,
    record: ShardRecord,
}

/// [`object_key`] with the four bytes behind its first eight counted up until the key lies on page `n % pages`:
/// objects in a row take pages in a row. The count stops at 2^20, so a page function that never gives the page
/// fails the case and does not hold it.
fn object_key_on(n: u8, pages: NonZeroU16) -> [u8; 32] {
    let page = u16::from(n) % pages.get();
    let mut key = object_key(n);
    let found = (0_u32..1 << 20).any(|salt| {
        key[8..12].copy_from_slice(&salt.to_le_bytes());
        page_of(&key, pages) == page
    });
    assert!(found, "a key of page {page}");
    key
}

fn changed_each(
    config: Config,
    (tenures, seconds): (u64, u64),
    (pace, stepping): (u64, Stepping),
) -> Changed {
    let plan = planned(&config).expect("the configuration plans");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let changes = seconds * 10_000 / pace;
    let pages = volume.shard().pages;
    let keys: Vec<[u8; 32]> = (1..=16).map(|n| object_key_on(n, pages)).collect();
    let named = |change: u64| (keys[(change % 16) as usize], 1 + change / 16);
    let (mut put_next, mut refused, mut acknowledged) = (0_u64, 0_u64, 0_u64);
    let (mut published, mut late) = (0_u64, 0_u64);
    let mut cached: Vec<u64> = Vec::new();
    for tenure in 0..tenures {
        let (first, last) = (tenure * changes, tenure + 1 == tenures);
        let (mut upload, mut rounds, mut began) = (None, 0_u64, None::<u64>);
        let mut waiting: Vec<(u64, u64, Option<u64>)> =
            (cached.drain(..)).map(|change| (change, 0, None)).collect();
        let mut cut = None::<Volume>;
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            let open = matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true));
            if (!opened(&volume) || !open) && began.is_none() {
                if rounds == CEILING_ROUNDS + 5_000 {
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            let began = *began.get_or_insert(rounds);
            let at_rest = journal_at_rest(round);
            let client = &mut round.clients[0];
            while let Some(invalidated) = client.take_invalidated() {
                waiting.retain(|&(change, from, sent)| {
                    let left = named(change) != (invalidated.key, invalidated.high);
                    acknowledged += u64::from(!left);
                    late += u64::from(!left && sent >= Some(from + CHANGE_ROUNDS));
                    left
                });
            }
            for (change, from, sent) in &mut waiting {
                let due = sent.is_none_or(|sent| rounds >= sent + CHANGE_ROUNDS);
                let (key, version) = named(*change);
                if rounds >= *from && due && client.invalidate(key, 0, version).is_ok() {
                    *sent = Some(rounds);
                }
            }
            let ended = rounds >= began + seconds * 10_000;
            if ended && (last || cut.is_some()) {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            if ended && upload.is_none() && at_rest {
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            let due = rounds >= began + (put_next - first) * pace;
            if put_next == first + changes || (upload.is_none() && (ended || !due)) {
                return;
            }
            match put(client, &mut upload, named(put_next), &object, round.now).0 {
                None => return,
                Some(UploadOutcome::Published) => {
                    published += 1;
                    waiting.push((put_next, rounds + CACHED_ROUNDS, None));
                }
                Some(UploadOutcome::Failed(Status::ObjectPressure)) => refused += 1,
                Some(other) => panic!("the PUT of change {put_next} ended {other:?}"),
            }
            put_next += 1;
        };
        let role = match tenure {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        let serving = (1, Some(stepping));
        let (exit, _) = tenure_under(&plan, config.volume_bytes, (role, &volume), serving, script);
        assert!(
            exit == Exit::Stopped || cut.is_some(),
            "tenure {tenure}: {exit:?}"
        );
        cached = waiting.iter().map(|&(change, ..)| change).collect();
        if let Some(cut) = cut {
            volume = cut;
        }
    }
    Changed {
        published,
        acknowledged,
        late,
        refused,
        record: volume.shard(),
    }
}

#[test]
fn fifty_changes_a_second_of_cached_keys_are_acknowledged_at_a_store_of_ten_milliseconds() {
    let stepping = Stepping {
        view_us: 1_000_000,
        store_us: 10_000,
        ..LAB
    };
    let (acknowledged, refused) = changed(stepping);
    assert_eq!(refused, 0, "{acknowledged} acknowledged");
    assert!(
        acknowledged >= 45 * CHANGE_SECONDS,
        "{acknowledged} acknowledged in {CHANGE_SECONDS} s"
    );
}

#[test]
fn duties_that_step_at_the_period_alone_acknowledge_fewer_than_45_changes_a_second() {
    let stepping = Stepping {
        view_us: 1_000_000,
        store_us: 10_000,
        period_only: true,
        ..SMALL
    };
    let (acknowledged, refused) = changed(stepping);
    assert!(
        acknowledged < 45 * CHANGE_SECONDS,
        "{acknowledged} acknowledged in {CHANGE_SECONDS} s, {refused} PUTs refused"
    );
}

#[test]
fn an_open_load_of_fifty_changes_a_second_is_acknowledged_through_two_tenures_of_fifty_seconds() {
    const TENURES: u64 = 2;
    let seconds = super::ROLL_LEAST_US / 1_000_000;
    let stepping = Stepping {
        view_us: 1_000_000,
        store_us: 10_000,
        ..LAB
    };
    let config = Config {
        keys_max: 4_096,
        ..lab().0
    };
    let plan = planned(&config).expect("the configuration plans");
    assert_eq!((seconds, delta_blocks(&plan.layout())), (50, 16_387));
    let (acknowledged, refused) = changed_over(config, (TENURES, seconds), stepping);
    assert_eq!(refused, 0, "{acknowledged} acknowledged");
    assert!(
        acknowledged >= 49 * TENURES * seconds,
        "{acknowledged} acknowledged in {TENURES} tenures of {seconds} s"
    );
}

#[test]
fn two_clients_half_a_put_apart_publish_each_put_ahead_of_the_journals_bound() {
    let _pace = BlockAChange::held();
    const KEYS: u64 = 8;
    let (config, plan) = lab();
    assert_eq!(delta_blocks(&plan.layout()), 4099);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let mut uploads: [Upload; 2] = [None, None];
    let mut sent = [0_u64; 2];
    let (mut published, mut refused) = (0_u64, 0_u64);
    let (mut open, mut rounds) = (false, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        round.write_journal_once();
        if !open {
            open = opened(&volume);
            return;
        }
        rounds += 1;
        if published + refused >= 4099 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for peer in 0..2 {
            if peer == 1 && rounds <= 4 {
                continue;
            }
            let key = object_key((peer as u64 * KEYS + sent[peer] % KEYS) as u8 + 1);
            let named = (key, sent[peer] / KEYS);
            let client = &mut round.clients[peer];
            match put(client, &mut uploads[peer], named, &object, round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => {
                    published += 1;
                    sent[peer] += 1;
                }
                Some(UploadOutcome::Failed(Status::ObjectPressure)) => {
                    refused += 1;
                    sent[peer] += 1;
                }
                Some(other) => panic!("a PUT ended {other:?} behind {published} publications"),
            }
        }
    };
    let fresh = (Role::Fresh, &volume);
    let close = Stepping { close: true, ..LAB };
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, (2, Some(close)), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        (published, refused),
        (4063, 36),
        "the PUTs published, and the PUTs that found the tenure's last 37 blocks short of a widest record's room \
         and ended ahead of their bytes"
    );
}

const BURST: u64 = 70;

fn burst_behind_an_idle_ceiling(period_only: bool) -> (u64, u64) {
    let (config, plan) = lab();
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut residents, mut cut) = (None, 0_u64, None::<Volume>);
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !opened(&volume) {
            if rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if residents == 8 {
            if cut.is_none() && journal_at_rest(round) {
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let named = (object_key(residents as u8 + 101), 0);
        match put(
            &mut round.clients[0],
            &mut upload,
            named,
            &object,
            round.now,
        )
        .0
        {
            None => {}
            Some(UploadOutcome::Published) => residents += 1,
            Some(other) => panic!("the first tenure's PUT ended {other:?}"),
        }
    };
    let fresh = (Role::Fresh, &volume);
    tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    let cut = cut.expect("the first tenure stopped with its journal at rest");
    let first = cut.shard().checkpoint.map(|named| named.session);

    let (mut uploads, mut sent) = (vec![None; 1], vec![0_u64; 1]);
    let (mut published, mut refused) = (0_u64, 0_u64);
    let (mut own, mut rounds) = (None::<u64>, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if own.is_none() {
            let named = cut.shard().checkpoint.map(|named| named.session);
            if named != first && opened(&cut) && journal_at_rest(round) {
                own = Some(rounds);
            }
            if rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if own.is_some_and(|own| rounds < own + CEILING_ROUNDS + 1_000) {
            return;
        }
        if published + refused >= BURST {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let (more, fewer) = put_each(round, &mut uploads, &mut sent, (&object, 8, 0));
        (published, refused) = (published + more, refused + fewer);
    };
    let stepping = Stepping {
        view_us: 1_000_000,
        period_only,
        ..LAB
    };
    let restart = (Role::Restart, &cut);
    let serving = (1, Some(stepping));
    let (exit, warm) = tenure_under(&plan, config.volume_bytes, restart, serving, script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    assert!(
        own.is_some(),
        "the successor named no checkpoint of its own"
    );
    (published, refused)
}

#[test]
fn a_warm_successor_idle_past_the_capture_ceiling_takes_a_burst_of_seventy_puts_whole() {
    assert_eq!(burst_behind_an_idle_ceiling(false), (BURST, 0));
}

#[test]
fn a_successor_that_steps_at_the_period_alone_refuses_the_burst_past_its_sixty_four_blocks() {
    let (published, refused) = burst_behind_an_idle_ceiling(true);
    assert_eq!(published + refused, BURST);
    assert!(published <= SUFFIX.limits.uncertified, "{published}");
}

#[test]
fn a_successor_at_its_capacity_publishes_each_put_two_lane_jobs_behind_its_own_publication() {
    const STORE_US: u64 = 10_000;
    const FEW: u64 = 2 * (2 * STORE_US / ROUND_US) + 50;
    const PERIOD_ROUNDS: u64 = 10_000;
    let (config, plan) = lab();
    let region = delta_blocks(&plan.layout());
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let reserved = |volume: &Volume| {
        let record = volume.shard();
        record.ancestry.as_slice().last().map_or(0, |last| last.end)
    };
    let (mut uploads, mut sent) = (vec![None; 1], vec![0_u64; 1]);
    let (mut cut, mut rounds) = (None::<Volume>, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !opened(&volume) {
            if rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if reserved(&volume) + 3 * plan.suffix.step > region && uploads[0].is_none() {
            if cut.is_none() && journal_at_rest(round) {
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let (_, refused) = put_each(round, &mut uploads, &mut sent, (&object, 8, 0));
        assert_eq!(refused, 0, "the first tenure refused a PUT");
    };
    let fresh = (Role::Fresh, &volume);
    tenure_by_margin(&plan, config.volume_bytes, fresh, 1, script);
    let cut = cut.expect("the first tenure stopped with its journal at rest");
    let stored = cut.shard();
    let first = stored.checkpoint.map(|named| named.session);
    let room = (stored.cut + region).saturating_sub(reserved(&cut));
    assert!(
        (plan.suffix.step..3 * plan.suffix.step).contains(&room),
        "the successor's capacity stands {room} blocks past its start"
    );

    let (mut upload, mut sent, mut begun) = (None, 0_u64, 0_u64);
    let (mut ahead, mut behind, mut refused) = (0_u64, 0_u64, 0_u64);
    let (mut named_at, mut own, mut rounds) = (None::<u64>, false, 0_u64);
    let last = |record: &ShardRecord| (record.ancestry.as_slice().last()).map(|last| last.session);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let record = cut.shard();
        if named_at.is_none() && record.checkpoint.map(|named| named.session) != first {
            named_at = Some(rounds);
        }
        if behind + refused >= BURST || rounds == 3 * PERIOD_ROUNDS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        own |= last(&record) != last(&stored);
        if !own {
            return;
        }
        if upload.is_none() {
            begun = rounds;
        }
        let named = (object_key((sent % 8) as u8 + 1), 1_000 + sent / 8);
        let client = &mut round.clients[0];
        let late = named_at.is_some_and(|at| begun >= at + FEW);
        match put(client, &mut upload, named, &object, round.now).0 {
            None => return,
            Some(UploadOutcome::Published) if late => behind += 1,
            Some(UploadOutcome::Published) => ahead += 1,
            Some(UploadOutcome::Failed(Status::ObjectPressure)) if late => refused += 1,
            Some(UploadOutcome::Failed(Status::ObjectPressure)) => {}
            Some(other) => panic!("the successor's PUT {sent} ended {other:?}"),
        }
        sent += 1;
    };
    let stepping = Stepping {
        view_us: PERIOD_ROUNDS * ROUND_US,
        store_us: STORE_US,
        margin_only: true,
        ..LAB
    };
    let restart = (Role::Restart, &cut);
    let serving = (1, Some(stepping));
    let (exit, warm) = tenure_under(&plan, config.volume_bytes, restart, serving, script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    assert!(
        named_at.is_some(),
        "the successor named no checkpoint of its own"
    );
    assert!(
        ahead + plan.suffix.margin >= room,
        "the publication stood {ahead} blocks into the {room} the successor loaded"
    );
    assert_eq!(
        (behind, refused),
        (BURST, 0),
        "the PUTs begun {FEW} rounds or more behind the publication, published and refused"
    );
}

#[test]
fn a_plan_of_a_larger_object_starts_warm_over_the_volume_of_a_plan_of_the_equal_layout() {
    const OBJECTS: u8 = 10;
    let filling = Config {
        volume_bytes: 1 << 23,
        keys_max: 12,
        ..six_keys()
    };
    let starting = Config {
        volume_bytes: 1 << 23,
        keys_max: 12,
        object_bytes: 253_888,
        engine_bytes: 2 * ENGINE_BYTES,
        ..six_keys()
    };
    let (small, large) = (planned(&filling), planned(&starting));
    let (small, large) = (
        small.expect("twelve keys of 16 KiB plan"),
        large.expect("twelve keys at the limit plan"),
    );
    let limits = (small.storage.engine_budget(), large.storage.engine_budget());
    assert_eq!(
        (limits.0.limit(), limits.1.limit()),
        (1 << 28, 1 << 29),
        "the restart's engine budget is twice the filling tenure's"
    );
    assert_eq!(small.layout().entries, 12 + 64 + 4);
    let floor = large.storage.volume().maintenance;
    assert_eq!(floor.map(|marks| marks.min_free_slots), Some(68));
    let volume = Volume::fresh(&small, filling.volume_bytes);
    let record = VolumeRecord {
        layout: small.layout(),
        ..volume_record()
    };
    let shard = fresh_tests::shard_record(0);
    assert_eq!(
        (small.vet(&record, &shard), large.vet(&record, &shard)),
        (Ok(()), Ok(()))
    );
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut published, mut cut) = (None, 0_u8, None::<Volume>);
    let (mut rounds, mut open) = (0_u64, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        rounds += 1;
        if !open && rounds % 100 == 0 {
            let record = volume.shard();
            open = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
        }
        if !open {
            if rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if published < OBJECTS {
            let (key, client) = (object_key(published + 1), &mut round.clients[0]);
            match put(client, &mut upload, (key, 0), &object, round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => published += 1,
                Some(other) => panic!("a PUT ended {other:?} behind {published} publications"),
            }
            return;
        }
        if journal_at_rest(round) {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    tenure(&small, filling.volume_bytes, fresh, (1, true), script);
    let cut = cut.expect("the power was cut behind the ten PUTs");

    let (mut rounds, mut fetch, mut fetched) = (0_u32, None, Vec::new());
    let (mut installed, mut removed) = (None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        installed = Some(round.installed);
        if rounds <= 2_000 {
            return;
        }
        if fetched.len() == usize::from(OBJECTS) {
            let totals = round.storage.maintain_totals();
            removed = Some((totals.evicted, totals.expired));
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let key = object_key(fetched.len() as u8 + 1);
        fetched.extend(get(&mut round.clients[0], &mut fetch, key, round.now));
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = tenure(&large, starting.volume_bytes, restart, (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    assert_eq!(installed, Some(10));
    assert_eq!(removed, Some((0, 0)));
    let served = (Fetched::Complete, object);
    assert_eq!(fetched, vec![served; usize::from(OBJECTS)]);
}

/// Attach accepts a planned volume on a device twice its size.
#[test]
fn an_owner_from_a_plan_of_a_smaller_volume_than_its_device_writes_nothing_past_the_volume() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let device = 2 * config.volume_bytes;
    let volume = Volume::fresh(&plan, device);
    let (key, object) = (object_key(1), vec![0x5A_u8; 8192]);
    let (mut upload, mut outcome) = (None, None);
    let (mut fetch, mut fetched) = (None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let client = &mut round.clients[0];
        if outcome.is_none() {
            (outcome, _) = put(client, &mut upload, (key, 0), &object, round.now);
            return;
        }
        if fetched.is_some() {
            return;
        }
        fetched = get(client, &mut fetch, key, round.now);
        if fetched.is_some() {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, device, fresh, (1, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(outcome, Some(UploadOutcome::Published));
    assert_eq!(fetched, Some((Fetched::Complete, object)));
    let media = volume.media.borrow();
    let (used, rest) = media.split_at(config.volume_bytes as usize);
    assert!(used.iter().any(|&byte| byte != 0));
    assert!(rest.iter().all(|&byte| byte == 0));
}

#[test]
fn an_owner_from_a_plan_of_eight_keys_keeps_eight_of_ten_objects_at_rest() {
    const OBJECTS: u8 = 10;
    let config = Config {
        keys_max: 8,
        ..six_keys()
    };
    let plan = planned(&config).expect("eight keys plan");
    let floor = plan.storage.volume().maintenance;
    assert_eq!(floor.map(|marks| marks.min_free_slots), Some(68));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut published, mut idle) = (None, 0_u8, 0_u32);
    let (mut fetch, mut fetched, mut removed) = (None, Vec::new(), None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if published < OBJECTS {
            let (key, client) = (object_key(published + 1), &mut round.clients[0]);
            match put(client, &mut upload, (key, 0), &object, round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => published += 1,
                Some(other) => panic!("a PUT ended {other:?} behind {published} publications"),
            }
            return;
        }
        idle += 1;
        if idle <= 2_000 {
            return;
        }
        if fetched.len() == usize::from(OBJECTS) {
            let totals = round.storage.maintain_totals();
            removed = Some((totals.evicted, totals.expired));
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let key = object_key(fetched.len() as u8 + 1);
        fetched.extend(get(&mut round.clients[0], &mut fetch, key, round.now));
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        removed,
        Some((2, 0)),
        "maintenance evicts for the free-slot floor alone"
    );
    let served = |kept: &(Fetched, Vec<u8>)| *kept == (Fetched::Complete, object.clone());
    let kept = fetched.iter().filter(|fetched| served(fetched)).count();
    let missed = fetched
        .iter()
        .filter(|(outcome, _)| *outcome == Fetched::Missing);
    assert_eq!((kept, missed.count()), (8, 2));
}

/// The delta region's ceiling holds a full journal's replay inside the start's budget beside the warm attach's
/// other bounds that follow from the plan and the capture policy's largest side list. Each term stands at its
/// bound for the entries the engine budget admits, so no sizing of that many entries or fewer reaches the sum.
///
/// - The slot decode and the replay: the storage's own estimate, which the warm attach charges, for a slot whose
///   every unit is written, and a suffix of the
///   region's every block behind the record's cut. Its limits hold the sizing's slots and, for the guard it
///   counts, the most payload units the plan's guard limit admits beside them: 2^23 words less the 28,672 of
///   the slots, at 64 units a word.
/// - The warm attach's estimate beside the decode: 136 bytes an entry, a reading of an estimate the storage
///   states to no caller, so the case would not see it grow; that estimate's terms beside the 136 bytes an
///   entry stand outside the sum.
/// - The side list: the charge of the plan's own policy, an entry for each of those entries.
#[test]
fn a_full_journal_at_the_ceiling_fits_the_starts_budget_beside_the_warm_attachs_bounds() {
    let sized = |keys_max| Config {
        keys_max,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = standing(&sized(1_834_944)).expect("the sizing plans");
    let over = "storage: EngineBudgetExceeded { limit: 268435456, used: 0, requested: ";
    let (_, words) = refusal(&sized(1_834_945));
    assert!(words.starts_with(over), "{words}");
    let layout = plan.layout();
    let (entries, blocks) = (layout.entries, delta_blocks(&layout));
    assert_eq!(entries, 1_835_008);
    // The storage's estimate of the slot decode and the replay, as the warm attach asks it: the sizing's slots
    // with the most payload units the guard's limit admits beside them, a slot whose every unit is written, and
    // one suffix of the region's every block behind a cut at its start.
    let limits = LoadLimits {
        payload_start: 0,
        payload_end: ((1 << 23) - 28_672) * 64,
        reserve_units: 1,
        slot_count: 1_835_008,
        n_max: 1_835_008,
        record_chunk_len: 8192,
        extents: 1,
        tails: false,
    };
    let named = NamedCheckpoint {
        units: layout.slot_units,
        ..NamedCheckpoint::default()
    };
    let full = Suffix {
        session: 1,
        start: 0,
        certified: blocks,
        end: blocks,
    };
    let manifest = (named, 0, &[full][..]);
    // The estimate reads in windows of the plan's maintenance buffer, which has the attach shape's length. The
    // pool holds a buffer for each of the 16 reads a warm load keeps outstanding at the most, and the plan funds
    // two windows of them.
    let arena = plan.dataplane().arena.validate();
    let window = arena
        .expect("the arena validates")
        .pool(PoolKind::Maintenance);
    assert_eq!((window.count, window.buffer_len), (16, 262_144));
    // The plan budgets two 256 KiB input windows at 24 output bytes per input byte.
    let funds = super::recovery(cpus(), 12, 0, (262_144, 64 << 20), 1).expect("the smallest guard");
    assert_eq!(
        (funds.input_bytes, funds.output_bytes),
        (524_296, 12_582_912)
    );
    let read = SlotReader::estimate(&layout, manifest, (&limits, 1), (262_144, 2));
    let read = read.expect("an estimate inside its type");
    let warm = 1_835_008 * 136 + 2 * (1 << 26) + 2 * 262_144;
    let mut side = EngineBudget::new(BUDGET);
    // The side list is the plan's own policy, an entry for each of the layout's entries.
    let widest = plan.capture;
    let bounds = (
        widest.n_max,
        widest.slot_bound,
        widest.q_cap,
        widest.extent_words,
    );
    assert_eq!(bounds, (1_835_008, 1_835_008, 1_835_008, 1_835_008));
    CapturePolicy::new(widest, 0, &mut side).expect("the largest side list alone");
    let sum = read + warm + side.used();
    assert_eq!(blocks, 16_387);
    // The replay of a region of runs takes the sum past the budget, and the plan's allowance follows it there.
    let bound = BUDGET + (144 << 20);
    assert!(
        sum <= bound && bound <= plan.allowance(),
        "{read} + {warm} + {}",
        side.used()
    );
    assert!(bound - sum < 32 << 20, "{sum}");
}

/// The shard's pages, each full to the record's page cap, as encoded pages: the counted keys in their order, each on
/// the page of its key. The premise, asserted first: the cap is the encoded empty page and a whole number of
/// entries, since a page under any other cap ends short of it and is not full to the cap. A cap that holds no entry
/// gives empty pages with no key drawn. The keys are bounded at
/// sixteen times the entries the pages hold and 2^20 more, far past the draws that fill the last page at the sizes
/// the cases use, so a page function that leaves a page short fails the case and does not hold it.
fn full_pages(record: &ShardRecord) -> Vec<Vec<u8>> {
    let cap = usize::try_from(record.page_cap.get()).unwrap();
    let full = cap.saturating_sub(page_len(0)) / ENTRY_LEN * ENTRY_LEN;
    assert_eq!(
        page_len(0) + full,
        cap,
        "a cap of {cap} bytes is not the empty page and a whole number of entries"
    );
    let count = usize::from(record.pages.get());
    let mut pages: Vec<Vec<u8>> = (0..count).map(|_| Vec::with_capacity(full)).collect();
    let mut short = if full == 0 { 0 } else { count };
    let draws = 16 * (count * (full / ENTRY_LEN)) as u64 + (1 << 20);
    let mut counted = 0..draws;
    while short != 0 {
        let Some(n) = counted.next() else {
            panic!("{short} pages are short behind {draws} keys");
        };
        let mut chunk = [0; ENTRY_LEN];
        chunk[..8].copy_from_slice(&n.to_le_bytes());
        chunk[32..40].copy_from_slice(&1_u64.to_le_bytes());
        chunk[40..].copy_from_slice(&1_u64.to_le_bytes());
        let page = page_of(chunk.first_chunk().unwrap(), record.pages);
        let entries: &mut Vec<u8> = &mut pages[usize::from(page)];
        if entries.len() < full {
            entries.extend_from_slice(&chunk);
            short -= usize::from(entries.len() == full);
        }
    }
    let encoded = |(page, entries): (usize, Vec<u8>)| {
        let value = CoveragePage {
            entries,
            ..CoveragePage::default()
        };
        let encoded = value.encode();
        assert_eq!(encoded.len(), cap, "page {page} is full");
        encoded
    };
    pages.into_iter().enumerate().map(encoded).collect()
}

#[test]
fn a_shard_created_at_the_coverage_ceiling_loads_every_page_full_inside_a_warm_starts_budget() {
    let _memory = holding_mib(1_470);
    let ceiling: u64 = 7 * (1 << 19) - 1;
    let products = (5 * 734_003, 2_048 * 1_792);
    assert_eq!(
        (coverage_ceiling(), products),
        (ceiling, (ceiling, ceiling + 1))
    );
    let sized = |keys_max| Config {
        keys_max,
        ..configured()
    };
    let (_, words) = refusal(&sized(1_834_945));
    assert!(words.contains("EngineBudgetExceeded"), "{words}");
    let plan = planned(&sized(1_834_944)).expect("the largest sizing plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    let pools = plan.dataplane().arena.validate();
    let mut unbounded = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(
        &pools.expect("the arena validates"),
        TestPlatform::heap(4096),
        &mut unbounded,
    );
    let arena = arena.expect("the arena initializes");
    let bytes = configured().volume_bytes;
    let device = || {
        let sim = SimConfig {
            seed: 7,
            capacity: bytes,
            queue_depth: 16,
            max_transfer: 262_144,
            form: StatusForm::Kernel,
            mode: Mode::Direct,
            script: SCRIPT,
        };
        sim_attached(sim, media(bytes), facts_for(bytes, 262_144)).0
    };
    let disk = device();
    let layout = plan.layout();
    let blocks = delta_blocks(&layout);
    let chained = Cell::new(false);
    let four = four_suffixes(blocks);
    let one = [Suffix {
        session: 1,
        start: 0,
        certified: blocks,
        end: blocks,
    }];
    let clock = ScriptedClock::trusted();
    let opened = |pages: u16, entries: usize| {
        let authority = ServingAuthority::fixture();
        let session = authority.session();
        let record = ShardRecord {
            shard: session.shard(),
            generation: session.generation(),
            spare: None,
            pages: NonZeroU16::new(pages).unwrap(),
            page_cap: NonZeroU32::new(u32::try_from(page_len(entries)).unwrap()).unwrap(),
            ..store_record()
        };
        let store = Shared::new();
        let limit = store.0.borrow().limit.max(page_len(entries));
        store.0.borrow_mut().limit = limit;
        let provisioner = StoreClient::open(AsProvisioner(store.clone()), MemLog::default());
        let created = Reconciler::new(provisioner.unwrap()).create_first(record, layout, ERA, None);
        let created = created.map(|read| *read.value());
        let mut raw = store.clone();
        let mut commit = |key, write: Write| {
            let written = raw.write(&key, &write);
            assert!(
                matches!(written, Outcome::Committed(_)),
                "{key:?}: {written:?} behind {created:?}"
            );
        };
        for (page, value) in (0..).zip(full_pages(&record)) {
            let expect = Version::FIRST;
            let write = match created {
                Ok(_) => Write::Exact { expect, value },
                Err(_) => Write::Create(value),
            };
            commit(Key::Page(record.shard, page), write);
        }
        if created.is_err() {
            commit(Key::Shard(record.shard), Write::Create(record.encode()));
        }
        let mut reader = client(&store);
        let fenced = Fencing::fenced(&mut reader, &record, session, INTERVALS, FENCE_ROUNDS);
        let fencing = fenced.expect("the fence completes");
        let coverage = fencing.shared().expect("a complete fencing");
        let manifest = ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                units: layout.slot_units,
                ..NamedCheckpoint::default()
            }),
            ancestry: match chained.get() {
                true => Ancestry::new(&four).unwrap(),
                false => Ancestry::new(&one).unwrap(),
            },
            ..record
        };
        let source = WarmSource::new(&manifest, layout, session, coverage).unwrap();
        let heap = coverage.heap_bytes();
        let authority = carrying(authority, source);
        let charge = Attached::attach_charge(
            &storage,
            &arena,
            &disk,
            &*clock,
            &authority,
            plan.depth(),
            TICK,
        );
        (created, heap, charge.unwrap(), authority)
    };
    let (created, heap, full, _) = opened(5, 734_003);
    assert_eq!(created.map(|record| record.pages.get()), Ok(5));
    assert_eq!(heap, (1 << 19) * 392 + 5 * 9);
    let (stored, held, within, _) = opened(678, 5_413);
    assert!(page_len(5_413) <= ITEM_LIMIT && page_len(734_003) > ITEM_LIMIT);
    assert_eq!(stored.map(|record| record.pages.get()), Ok(678));
    assert_eq!(held, (1 << 19) * 392 + 678 * 9);
    let (refused, doubled, past, stale) = opened(2_048, 1_792);
    let over = CodecError::Coverage {
        entries: ceiling + 1,
        ceiling,
    };
    let over = ReconcileError::Store(StoreError::Codec(over));
    assert_eq!(refused.map(drop), Err(over));
    assert_eq!(doubled, (1 << 20) * 392 + 2_048 * 9);
    chained.set(true);
    let (_, _, shares, _) = opened(678, 5_413);
    chained.set(false);

    let mut side = EngineBudget::new(BUDGET);
    CapturePolicy::new(plan.capture, 0, &mut side).expect("the side list alone");
    let volume = Attached::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        plan.depth(),
        TICK,
        &mut EngineBudget::new(BUDGET),
    );
    let volume = volume.map_err(|(error, _)| error).expect("a cold attach");
    let caps = plan.owner(&storage).expect("the plan's caps");
    let endpoint = Owner::<'_, '_, '_, _, _, Mux<'_>>::charges(&caps, &volume, 2);
    let endpoint = endpoint.and_then(|charges| charges.total()).unwrap();
    let beside = arena.config().charge() + endpoint + side.used();
    assert_eq!(
        (full, within),
        (past, past),
        "the pages' entries add no byte to the attach's charge"
    );
    assert!(past + beside <= plan.allowance(), "{past} + {beside}");
    assert_eq!(within, shares, "the split of the blocks over suffixes");
    assert!(
        shares + beside <= plan.allowance(),
        "four suffixes: {shares} + {beside}"
    );
    let again = plan.storage(TestPlatform::heap(4096));
    let again = again.expect("a second storage initializes");
    let unsourced = ServingAuthority::fixture();
    let cold = Attached::attach_charge(
        &again,
        &arena,
        &device(),
        &*clock,
        &unsourced,
        plan.depth(),
        TICK,
    );
    let mut left = EngineBudget::new(plan.allowance() - beside);
    let clock = ScriptedClock::trusted();
    let start = Attached::attach(
        &again,
        &arena,
        device(),
        clock,
        stale,
        plan.depth(),
        TICK,
        &mut left,
    );
    let start = start.map(drop).map_err(|(error, _)| error);
    assert_eq!((start, left.used()), (Ok(()), past), "the warm plan");
    assert!(cold.is_ok_and(|cold| cold < past), "{cold:?} < {past}");
    let other = full + beside;
    assert!(
        other <= plan.allowance() - BUDGET / COVERAGE_SHARE,
        "{other}"
    );
}

#[test]
fn an_nvme_start_over_a_full_journal_holds_a_coverage_of_3_670_015_entries_in_its_budget() {
    let _memory = holding_mib(920);
    let sized = |keys_max| Config {
        keys_max,
        ..configured()
    };
    let over = planned_on(&sized(1_834_945), DeviceKind::Nvme).expect_err("one key more");
    assert!(over.refusal.contains("EngineBudgetExceeded"), "{over}");
    let Composed {
        plan,
        storage,
        arena,
    } = Composed::over(&sized(1_834_944), &mapped(DeviceKind::Nvme));
    let bytes = configured().volume_bytes;
    let config = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: 192,
        max_transfer: 131_072,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let facts = nvme_facts(bytes);
    let device = || sim_attached(config, media(bytes), facts.clone()).0;
    let disk = device();
    let layout = plan.layout();
    let blocks = delta_blocks(&layout);
    let journal = four_suffixes(blocks);
    let clock = ScriptedClock::trusted();
    let warm = |coverage: Coverage| {
        let authority = ServingAuthority::fixture();
        let session = authority.session();
        let record = ShardRecord {
            shard: session.shard(),
            generation: session.generation(),
            checkpoint: Some(NamedCheckpoint {
                units: layout.slot_units,
                ..NamedCheckpoint::default()
            }),
            ancestry: Ancestry::new(&journal).unwrap(),
            ..fresh_tests::shard_record(0)
        };
        let source = WarmSource::new(&record, layout, session, &Arc::new(coverage)).unwrap();
        carrying(authority, source)
    };
    let charge = |authority: &ServingAuthority| {
        let depth = plan.depth();
        Attached::attach_charge(&storage, &arena, &disk, &*clock, authority, depth, TICK).unwrap()
    };
    let pages = NonZeroU16::new(2_691).unwrap();
    let covered = |entries: u64| {
        let mut values = vec![CoveragePage::default(); usize::from(pages.get())];
        for entry in 0..entries {
            let mut bytes = [0; ENTRY_LEN];
            bytes[8..16].copy_from_slice(&entry.to_le_bytes());
            let page = page_of(bytes.first_chunk().unwrap(), pages);
            (values[usize::from(page)].entries).extend_from_slice(&bytes);
        }
        Coverage::of_pages(pages, &values)
    };
    let (small, doubled) = (covered(3_670_015), covered(3_670_016));
    assert!(
        2 * doubled.heap_bytes() > 3 * small.heap_bytes(),
        "premise: one entry more doubles the coverage's table: {} and {} bytes",
        small.heap_bytes(),
        doubled.heap_bytes()
    );
    let (held, over) = (warm(small), warm(doubled));
    let (full, past) = (charge(&held), charge(&over));
    let cold = charge(&ServingAuthority::fixture());

    let mut side = EngineBudget::new(BUDGET);
    CapturePolicy::new(plan.capture, 0, &mut side).expect("the side list alone");
    let volume = Attached::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        plan.depth(),
        TICK,
        &mut EngineBudget::new(BUDGET),
    );
    let volume = volume.map_err(|(error, _)| error).expect("a cold attach");
    let dataplane = plan.dataplane();
    let peers = dataplane.peers.len();
    let clients = u16::try_from(peers).unwrap();
    let caps = plan.owner(&storage).expect("the plan's caps");
    let endpoint = Owner::<'_, '_, '_, _, _, Mux<'_>>::charges(&caps, &volume, clients);
    let endpoint = endpoint.and_then(|charges| charges.total()).unwrap();
    let responses = arena.config().pool(PoolKind::ReadResponse).count as usize;
    let native = 2 * PacketMempool::ARENA_CHARGE
        + PacketMempool::payload_charge(dataplane.descriptors).unwrap()
        + Addressing::charge(peers).unwrap()
        + peers * size_of::<Station>()
        + Burst::<EnaPort<'_>>::charge(responses, peers, dataplane.batch).unwrap();
    let beside = arena.config().charge() + native + endpoint + side.used();
    assert_eq!(
        full, past,
        "one entry more adds no byte to the attach's charge"
    );
    assert!(past + beside <= plan.allowance(), "{past} + {beside}");
    let started = |authority: ServingAuthority| {
        let storage = plan.storage(TestPlatform::heap(4096));
        let storage = storage.expect("the storage of a start");
        let mut left = EngineBudget::new(plan.allowance() - beside);
        let (clock, depth) = (ScriptedClock::trusted(), plan.depth());
        let device = device();
        let volume = Attached::attach(
            &storage, &arena, device, clock, authority, depth, TICK, &mut left,
        );
        volume
            .map_err(|(error, _)| error)
            .expect("the start attaches");
        left.used()
    };
    let (warm, more) = (started(held), started(over));
    assert!(warm > cold, "the warm plan: {warm} over {cold}");
    assert_eq!(more, warm, "the warm plan with one entry more");
}

#[test]
fn two_clients_with_four_gets_in_flight_each_are_refused_none() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut published, mut rounds) = (None, 0_u8, 0_u32);
    let mut flights: [Vec<RequestId>; 2] = [Vec::new(), Vec::new()];
    // Each client's ends, and the most GETs it held in flight at the end of a round.
    let mut ends: [Vec<Fetched>; 2] = [Vec::new(), Vec::new()];
    let (mut sent, mut peaks) = (0_u8, [0_usize; 2]);
    let script = &mut |round: &mut Round<'_, '_>| {
        if published < 4 {
            let key = object_key(published + 1);
            let client = &mut round.clients[0];
            let (outcome, _) = put(client, &mut upload, (key, 0), &object, round.now);
            published += u8::from(outcome == Some(UploadOutcome::Published));
            return;
        }
        rounds += 1;
        // GETs are sent for 400 rounds, and the tenure stops once each GET sent has ended.
        let sending = rounds <= 400;
        for (peer, client) in round.clients.iter_mut().enumerate() {
            let flights = &mut flights[peer];
            flights.retain(|&id| {
                while client.take(id).is_some() {}
                let outcome = client.outcome(id);
                ends[peer].extend(outcome);
                outcome.is_none() || !client.retire(id)
            });
            while sending && flights.len() < 4 {
                let key = object_key(sent % 4 + 1);
                let Ok(id) = client.get(key, 1 << 16, 1 << 20, round.now, 2_000_000) else {
                    break;
                };
                sent = sent.wrapping_add(1);
                flights.push(id);
            }
            peaks[peer] = peaks[peer].max(flights.len());
        }
        if !sending && flights.iter().all(Vec::is_empty) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(peaks, [4, 4]);
    for ends in &ends {
        assert!(ends.len() > 100, "{}", ends.len());
        assert_eq!(*ends, vec![Fetched::Complete; ends.len()]);
    }
}

/// The configuration of the PUT cases over a volume that states `operations` a second, under a Report deadline
/// of 10,100 microseconds: half of it less the 5,000 of a Report's own service is 50 microseconds, half a
/// round. The cases' driver states the same limits ([`LIMITS`]).
fn rated(operations: u64) -> Config {
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 10_100, 100).unwrap();
    LIMITS.set(Some(limits));
    Config {
        volume_iops: Some(operations),
        limits,
        ..six_keys()
    }
}

/// Under a stated rate the plan takes its GETs from the shape. In
/// the 50 microseconds that half the Report deadline leaves a volume of 640,000 operations a second ends 32
/// commands: a table of 32 with 22 reads, a GET for each. Each client sends 11 GETs while the device answers
/// nothing. 300 rounds on, no GET has ended, so none was refused, and the device holds 22 read commands at
/// once. Behind the hold each GET reads its object: one poll takes the terminals of all 22 reads. A plan that
/// kept 8 GETs beside the raised table would refuse 14 of them, and a shape that kept 8 read commands beside
/// the raised plan would be refused by the gate.
#[test]
fn two_clients_with_half_the_gets_of_a_rated_plan_each_are_refused_none_and_the_device_holds_as_many_reads()
 {
    const EACH: usize = 11;
    SLOTS.set(Some(EACH as u32));
    let config = rated(640_000);
    let plan = planned(&config).expect("the configuration plans");
    assert_eq!((plan.shaped().gets, plan.depth()), (22, 32));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut seeded, mut seed) = (None, None);
    type Fetch = Option<(RequestId, Vec<u8>)>;
    type Got = Option<(Fetched, Vec<u8>)>;
    let mut fetches: [Vec<Fetch>; 2] = [vec![None; EACH], vec![None; EACH]];
    let mut gets: [Vec<Got>; 2] = [vec![None; EACH], vec![None; EACH]];
    let (mut held, mut standing) = (0_u64, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if seeded.is_none() {
            let client = &mut round.clients[0];
            seeded = put(client, &mut seed, (object_key(1), 0), &object, round.now).0;
            return;
        }
        round.pace.set(u64::MAX);
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (get, fetch) in gets[peer].iter_mut().zip(&mut fetches[peer]) {
                if get.is_none() {
                    *get = self::get(client, fetch, object_key(1), round.now);
                }
            }
        }
        held += 1;
        if held == 300 {
            let ended: Vec<_> = gets.iter().flatten().flatten().collect();
            let ended = ended.iter().map(|(end, _)| *end).collect::<Vec<_>>();
            let control = round.control;
            let reads = control.accepted(Operation::Read) - control.delivered(Operation::Read);
            standing = Some((ended, reads));
        }
        if held >= 300 {
            round.pace.set(1);
        }
        if gets.iter().flatten().all(Option::is_some) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        standing,
        Some((Vec::new(), 2 * EACH)),
        "while the device answers nothing no GET has ended, and each stands at the device"
    );
    let read = (Fetched::Complete, object);
    for (peer, gets) in gets.iter().enumerate() {
        let complete = gets.iter().flatten().filter(|got| **got == read).count();
        assert_eq!(complete, EACH, "client {peer}");
    }
}

/// What a tenure under a load of GETs showed of its Reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Behind {
    /// The most rounds a Report took from the poll that submitted it to the poll that applied it.
    waited: u64,
    /// The Reports the load's rounds applied.
    reports: usize,
    /// The most reads the device held at once.
    held: usize,
    /// The GETs that ended, and those of them that read the object.
    ended: (usize, usize),
}

/// A tenure of 400 rounds under `config`'s plan in which each of two clients keeps `each` GETs of one object in
/// flight. The device ends up to 64 commands every `pace` rounds, and a Report waits behind the reads and
/// writes the device held when the driver took it. The driver states `config`'s reservation limits.
fn reports_behind_a_load(config: &Config, each: usize, pace: u64) -> Behind {
    const LOAD: u64 = 400;
    SLOTS.set(Some(each as u32));
    LIMITS.set(Some(config.limits));
    let plan = planned(config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut seeded, mut seed) = (None, None);
    type Fetch = Option<(RequestId, Vec<u8>)>;
    let mut fetches: [Vec<Fetch>; 2] = [vec![None; each], vec![None; each]];
    let mut seen = Behind {
        waited: 0,
        reports: 0,
        held: 0,
        ended: (0, 0),
    };
    // The Reports the driver had taken when the load began, the round each later one was first seen taken, and
    // the answers counted so far. The driver answers its Reports in the order it took them.
    let (mut before, mut taken, mut counted) = (None, Vec::<u64>::new(), 0_usize);
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        if seeded.is_none() {
            let client = &mut round.clients[0];
            seeded = put(client, &mut seed, (object_key(1), 0), &object, round.now).0;
            return;
        }
        let mut registry = volume.registry.borrow_mut();
        let (sent, answered) = (registry.reports(), registry.answered);
        let first = *before.get_or_insert_with(|| {
            registry.behind = Some(round.control.clone());
            round.pace.set(pace);
            counted = answered;
            sent
        });
        drop(registry);
        while first + taken.len() < sent {
            taken.push(rounds);
        }
        while counted < answered {
            if let Some(at) = counted.checked_sub(first) {
                seen.waited = seen.waited.max(rounds - taken[at]);
                seen.reports += 1;
            }
            counted += 1;
        }
        for (client, fetches) in round.clients.iter_mut().zip(&mut fetches) {
            for fetch in fetches {
                if let Some((end, bytes)) = get(client, fetch, object_key(1), round.now) {
                    seen.ended.0 += 1;
                    seen.ended.1 += usize::from(end == Fetched::Complete && bytes == object);
                }
            }
        }
        let control = round.control;
        let reads = control.accepted(Operation::Read) - control.delivered(Operation::Read);
        seen.held = seen.held.max(reads);
        rounds += 1;
        if rounds == LOAD {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    seen
}

/// A Report behind every read the table holds returns inside half its deadline on a volume that ends commands
/// at its stated rates, counted from the poll that submits it to the poll that applies it.
///
/// The driver states a Report deadline of 11,600 microseconds. Half of it less the 5,000 of a Report's own
/// service is 800 microseconds, 8 rounds, in which a volume of 80,000 operations a second ends 64 commands, so
/// the table is 64: 61 beside the metadata command and the two reservation
/// commands, of which the writes keep 61 / 4 = 15 and the reads take 46, a GET for each. The second
/// plan states ten times the operations and 80,000 commands of 262,144 bytes a second, 20,971,520,000 bytes, so
/// the bytes bind it to the same table. The device ends 64 commands every 8 rounds, which is 80,000 a second,
/// and a Report waits behind the commands the device held when the driver took it.
#[test]
fn each_report_behind_a_full_read_share_returns_inside_half_its_deadline_at_the_stated_rates() {
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 11_600, 100).unwrap();
    let half = (limits.report_timeout() / 2 - REPORT_SERVICE_US) / ROUND_US;
    assert_eq!(half, 8);
    let stating = |operations: u64, bytes: Option<u64>| Config {
        limits,
        volume_bytes_per_sec: bytes,
        ..rated(operations)
    };
    let by_operations = stating(80_000, None);
    let by_bytes = stating(800_000, Some(20_971_520_000));
    for config in [&by_operations, &by_bytes] {
        let plan = planned(config).expect("the configuration plans");
        assert_eq!((plan.shaped().gets, plan.depth()), (46, 64));
        let seen = reports_behind_a_load(config, 23, 8);
        assert_eq!(seen.held, 46, "the device holds every read of the table");
        assert!(seen.waited <= half && seen.reports >= 100, "{seen:?}");
        assert!(
            seen.ended.0 >= 1_000 && seen.ended.0 == seen.ended.1,
            "{seen:?}"
        );
    }
    let slow = reports_behind_a_load(&by_operations, 23, 16);
    assert_eq!(
        (slow.held, slow.waited),
        (46, 13),
        "the fresh open reads its delta region twice, and those rounds place each Report's submit 13 rounds ahead of the device's next sixteenth round: {slow:?}"
    );
}

/// Of the 192 commands a start asks, its driver keeps 48. The start keeps its storage, its index and its
/// arena, attaches once and serves with the counts of 48: 45 slots beside the metadata command and the two
/// reservation commands, of which the writes keep 45 / 4 = 11 and the reads take 34, a GET for each. The volume has room for
/// the 11 writes of its 11 PUTs. Behind the hold each of the 34 reads its object. A start that kept the counts
/// of 192 over that driver would end at the gate, for a table the driver does not hold, one that lowered the
/// table alone would refuse no GET, and one that kept the plan's bursts of 192 would be refused by the attach
/// for a burst above its table.
#[test]
fn a_driver_that_keeps_48_of_192_commands_serves_with_the_counts_of_48_over_the_same_storage() {
    const EACH: usize = 18;
    SLOTS.set(Some(EACH as u32));
    QUEUE.set(Some(48));
    let config = rated(4_000_000);
    let plan = planned(&config).expect("the kind's row plans");
    assert_eq!(
        (plan.depth(), plan.spdk().queue_depth, plan.shaped().gets),
        (192, 192, 128)
    );
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut seeded, mut seed) = (None, None);
    type Fetch = Option<(RequestId, Vec<u8>)>;
    type Got = Option<(Fetched, Vec<u8>)>;
    let mut fetches: [Vec<Fetch>; 2] = [vec![None; EACH], vec![None; EACH]];
    let mut gets: [Vec<Got>; 2] = [vec![None; EACH], vec![None; EACH]];
    let (mut held, mut standing, mut room) = (0_u64, None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        room = Some(round.write_room);
        if seeded.is_none() {
            let client = &mut round.clients[0];
            seeded = put(client, &mut seed, (object_key(1), 0), &object, round.now).0;
            return;
        }
        round.pace.set(u64::MAX);
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (get, fetch) in gets[peer].iter_mut().zip(&mut fetches[peer]) {
                if get.is_none() {
                    *get = self::get(client, fetch, object_key(1), round.now);
                }
            }
        }
        held += 1;
        if held == 300 {
            let ended = gets.each_ref().map(|gets| {
                let ended = gets.iter().flatten();
                ended.map(|(end, _)| *end).collect::<Vec<_>>()
            });
            let control = round.control;
            let reads = control.accepted(Operation::Read) - control.delivered(Operation::Read);
            standing = Some((ended, reads));
        }
        if held >= 300 {
            round.pace.set(1);
        }
        if gets.iter().flatten().all(Option::is_some) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    QUEUE.set(None);
    assert_eq!(exit, Exit::Stopped);
    let standing = standing.map(|(ended, reads)| (ended.concat(), reads));
    assert_eq!(
        standing,
        Some((vec![Fetched::Pressure(Status::RequestPressure); 2], 34)),
        "34 of the 36 GETs stand at the device and the other two are refused"
    );
    assert_eq!(room, Some(11), "the writes of 11 PUTs");
    // Behind the hold the 17 read their object: the tick's bursts are lowered with the counts, to the table of 48.
    let read = (Fetched::Complete, object);
    let complete = |gets: &Vec<Got>| gets.iter().flatten().filter(|got| **got == read).count();
    let [first, second] = gets.each_ref().map(complete);
    assert_eq!(first + second, 34);
    assert!(
        first.min(second) >= 9,
        "a client's own places: {first} and {second}"
    );
}

/// An owner over a volume with no stated rate runs 8 reads in a table of 16 and no checking thread. One that asked
/// a table of 192 over a driver that keeps 48 runs the counts of 48: 34 reads and 11 writes beside the metadata
/// command and the two reservation commands. Bounds taken from the plan would state 192 and 128 reads there.
/// The plan states what it asks, so its bounds equal the owner's at the first start and differ at the second.
#[test]
fn an_owner_s_run_bounds_are_its_volume_s_where_no_rate_is_stated_and_where_the_driver_keeps_fewer_commands()
 {
    let under = |config: &Config, queue: Option<u32>| {
        QUEUE.set(queue);
        let plan = planned(config).expect("the configuration plans");
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let mut read = None;
        let script = &mut |round: &mut Round<'_, '_>| {
            read = Some((round.bounds, round.checks));
            round.stop.store(true, Ordering::Relaxed);
        };
        let fresh = (Role::Fresh, &volume);
        let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
        QUEUE.set(None);
        assert_eq!(exit, Exit::Stopped);
        let (bounds, checks) = read.expect("a round of the tenure");
        let table = (bounds.table_depth, bounds.read_ops, bounds.write_commands);
        let as_planned = bounds == plan.run_bounds();
        (table, bounds.queue_pairs, checks, as_planned)
    };
    let ((depth, reads, _), pairs, checks, as_planned) = under(&six_keys(), None);
    assert_eq!(
        (depth, reads, pairs, checks, as_planned),
        (16, 8, 1, 0, true),
        "no stated rate"
    );
    let (table, pairs, checks, as_planned) = under(&rated(4_000_000), Some(48));
    assert_eq!(
        (table, pairs, checks, as_planned),
        ((48, 34, 11), 1, 0, false),
        "a driver of 48"
    );
}

/// The bring-up holds the attached volume to the open writes of the shape its gate derived. The plan of a
/// table of 32 holds 7 PUTs, each of one write command, so its owner's volume starts with room for 7 writes
/// of the 29 its lending would give: 7 write slots, the metadata slot and 21 of its 22 read slots. The same
/// plan under a host's bound of 5 open writes starts with room for 5. A bring-up that set no bound would
/// leave 29.
#[test]
fn the_bring_up_holds_the_volume_s_write_room_to_the_open_writes_of_the_gate_s_shape() {
    let config = rated(640_000);
    let room = |most: Option<u32>| {
        let mut plan = planned(&config).expect("the configuration plans");
        plan.grant.open_writes = most;
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let mut room = None;
        let script = &mut |round: &mut Round<'_, '_>| {
            room = Some(round.write_room);
            round.stop.store(true, Ordering::Relaxed);
        };
        let fresh = (Role::Fresh, &volume);
        let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
        assert_eq!(exit, Exit::Stopped);
        room
    };
    assert_eq!((room(None), room(Some(5))), (Some(7), Some(5)));
}

/// What a stop left that met a PUT whose write stood at the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stopped {
    /// The writes the device held at the stop, those it delivered behind it and those it accepted behind it.
    writes: (usize, usize, usize),
    /// The rounds from the stop's request to the teardown's end.
    rounds: u64,
    /// Whether the PUT's client read it published.
    published: bool,
    /// What the next tenure read of the object published ahead of the stop, and of the PUT's; `None` for a
    /// tenure whose duties did not run, which names no checkpoint for a next one to load.
    next: Option<[Fetched; 2]>,
    /// The PUTs the owner counted published at its last turn ahead of the stop's request, and in the report of
    /// its shutdown.
    counted: (u64, Option<u64>),
}

/// A tenure that publishes one object, takes a PUT of a second while its device answers nothing, and is
/// stopped once that PUT's write stands at the device. With `ends` the device ends the write 10 rounds behind
/// the stop's request; else it never does, and the stop of its driver drops the command. With `duties` the
/// tenure runs its duties and publishes the first object into the suffix behind its first checkpoint, and a
/// restart over the same volume then loads warm and reads both keys. The script sends the second PUT once
/// the first object's record is durable, so the one write open at the stop is the second PUT's.
fn stopped_over_an_open_write(plan: &Plan, config: &Config, ends: bool, duties: bool) -> Stopped {
    let volume = Volume::fresh(plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut first, mut seeded): (Upload, Option<UploadOutcome>) = (None, None);
    let (mut upload, mut outcome): (Upload, Option<UploadOutcome>) = (None, None);
    // The round of the stop's request, the writes the device held then and its writes' counts.
    let mut asked = None::<(u64, usize, [usize; 2])>;
    let (mut rounds, mut warm, mut device) = (0_u64, !duties, None);
    let mut counted = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        // The store's record is read each hundredth round: a round holds no more than a part of a pass.
        if !warm && rounds % 100 == 0 {
            let record = volume.shard();
            warm = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
        }
        assert!(warm || rounds < 100_000, "no checkpoint was named");
        if !warm {
            return;
        }
        let client = &mut round.clients[0];
        if seeded.is_none() {
            seeded = put(client, &mut first, (object_key(1), 0), &object, round.now).0;
            return;
        }
        if outcome.is_none() {
            let durable = round.storage.with_suffix(|log| log.idle()) == Ok(true);
            if upload.is_none() && !durable {
                return;
            }
            outcome = put(client, &mut upload, (object_key(2), 0), &object, round.now).0;
        }
        let control = round.control;
        let Some((at, _, _)) = asked else {
            counted = PUBLISHED.get().0;
            round.pace.set(u64::MAX);
            let write = Operation::Write;
            let counts = [control.accepted(write), control.delivered(write)];
            let open = counts[0] - counts[1];
            if open > 0 {
                control.set_quiesce(QuiesceMode::Reset);
                round.stop.store(true, Ordering::Relaxed);
                asked = Some((rounds, open, counts));
                device = Some(control.clone());
            }
            return;
        };
        if ends && rounds == at + 10 {
            round.pace.set(1);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(plan, config.volume_bytes, fresh, (1, duties), script);
    assert_eq!(exit, Exit::Stopped);
    let counted = (counted, PUBLISHED.get().1);
    assert_eq!(seeded, Some(UploadOutcome::Published), "premise");
    let (at, open, [accepted, delivered]) = asked.expect("the PUT's write reached the device");
    let device = device.expect("the stop's round kept the device's control");
    let writes = (
        open,
        device.delivered(Operation::Write) - delivered,
        device.accepted(Operation::Write) - accepted,
    );
    let stopped = rounds - at;

    let next = duties.then(|| {
        let mut fetches: [Option<(RequestId, Vec<u8>)>; 2] = [None, None];
        let mut next: [Option<Fetched>; 2] = [None, None];
        let script = &mut |round: &mut Round<'_, '_>| {
            for (key, (fetch, read)) in (1..).zip(fetches.iter_mut().zip(&mut next)) {
                if read.is_none() {
                    let got = get(&mut round.clients[0], fetch, object_key(key), round.now);
                    *read = got.map(|(end, _)| end);
                }
            }
            if next.iter().all(Option::is_some) {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let restart = (Role::Restart, &volume);
        let (exit, loaded) = tenure(plan, config.volume_bytes, restart, (1, true), script);
        assert_eq!(
            (exit, loaded),
            (Exit::Stopped, true),
            "the restart loads warm"
        );
        next.map(|read| read.expect("the restart read both keys"))
    });
    Stopped {
        writes,
        rounds: stopped,
        published: outcome == Some(UploadOutcome::Published),
        next,
        counted,
    }
}

/// STOP-TAKES-TERMINALS keeps a stop's refusals whole (I3): a write that ends in the stop's wait answers no PUT
/// and publishes nothing.
///
/// A PUT's one write stands at the device when the owner is stopped. In the first history the device ends the
/// write 1 ms behind the stop's request, inside the wait of 500 ms: the stop takes that terminal and ends
/// within the next few rounds, with no stop asked of a driver that holds a command. In the second the write
/// never ends: the stop asks its driver's stop 5,000 rounds of 100 microseconds behind its request, with the
/// write open, and the device delivers nothing. In both the device accepts no write behind the stop's
/// request, so no metadata command follows the taken terminal, and the PUT's client never reads it published.
/// In both the owner counts one PUT published at the stop's request, the object's ahead of the stop, and the
/// report of its shutdown counts that one (`Shutdown::puts`). Each history runs twice: over an owner that
/// publishes in its own turns, and over one whose duties run, where the next tenure loads warm, reads the
/// object published ahead of the stop and misses the PUT's.
///
/// The owner ends every request ahead of the volume's close, so the PUT is no longer there when its write's
/// terminal comes: a taken terminal can acknowledge nothing. An owner that kept serving through the wait in
/// place of closing would end its stop 5,000 rounds behind its request in the first history, where this one
/// ends inside 20.
#[test]
fn a_write_that_ends_in_a_stop_s_wait_answers_no_put_and_publishes_nothing() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let wait = crate::host::serve::STOP_WAIT_US / ROUND_US;
    assert_eq!(wait, 5_000);
    for duties in [false, true] {
        let read = duties.then_some([Fetched::Complete, Fetched::Missing]);
        let taken = stopped_over_an_open_write(&plan, &config, true, duties);
        assert_eq!(
            (taken.writes, taken.published, taken.next),
            ((1, 1, 0), false, read),
            "duties {duties}"
        );
        assert!(taken.rounds <= 20, "duties {duties}: {taken:?}");
        let dropped = stopped_over_an_open_write(&plan, &config, false, duties);
        assert_eq!(
            (dropped.writes, dropped.published, dropped.next),
            ((1, 0, 0), false, read),
            "duties {duties}"
        );
        // The owner counted one PUT published at the stop's request, the object's ahead of the stop, and its
        // shutdown's report counts that one.
        for stopped in [taken, dropped] {
            assert_eq!(
                stopped.counted,
                (1, Some(1)),
                "duties {duties}: {stopped:?}"
            );
        }
        assert!(
            (wait..wait + 20).contains(&dropped.rounds),
            "duties {duties}: {dropped:?}"
        );
    }
}

/// An owner planned under a stated rate starts with 32 PUTs at once and answers each. Each client
/// sends 16 PUTs of 1,024 bytes, each of a key of its own, in one round, and each of the 32 is published. A
/// reply ring of the 12 entries a plan with no stated rate holds would leave a client's thirteenth reply no
/// entry.
#[test]
fn an_owner_of_a_rated_plan_publishes_the_sixteen_puts_each_of_two_clients_sends_at_once() {
    const EACH: usize = 16;
    let (lab, _) = lab();
    let config = Config {
        volume_iops: Some(64_000),
        ..lab
    };
    let plan = planned(&config).expect("the configuration plans");
    let caps = (plan.owner.put.puts, plan.owner.put.peer_puts);
    assert_eq!((plan.shaped().puts, caps), (32, (32, 16)));
    assert_eq!(plan.owner.serve.replies, 160);
    SLOTS.set(Some(EACH as u32));
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let mut uploads: [[Upload; EACH]; 2] = [[None; EACH]; 2];
    let mut ended: [[Option<UploadOutcome>; EACH]; 2] = [[None; EACH]; 2];
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        for (peer, client) in round.clients.iter_mut().enumerate() {
            let puts = uploads[peer].iter_mut().zip(&mut ended[peer]);
            for (fill, (upload, end)) in (0_u32..).zip(puts) {
                if end.is_none() {
                    let key = turning_key((peer as u32) << 20 | fill);
                    *end = put(client, upload, (key, 0), &object, round.now).0;
                }
            }
        }
        if ended.iter().flatten().all(Option::is_some) || rounds == 100_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        ended,
        [[Some(UploadOutcome::Published); EACH]; 2],
        "{rounds} rounds"
    );
}

#[test]
#[should_panic(expected = "owner start: Batch")]
fn an_owner_from_the_plan_is_refused_over_a_receive_pool_that_keeps_eight_control_buffers() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    KEPT.set(Some(8));
    let script = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let fresh = (Role::Fresh, &volume);
    tenure(&plan, config.volume_bytes, fresh, (1, false), script);
}

const FOLLOWED: u32 = 120;

fn four_fills_at_once(body: usize, join: bool) -> (Vec<UploadOutcome>, u32, [u32; 2]) {
    const HELD: u64 = 6;
    let (config, plan) = lab();
    let caps = (plan.owner.put.puts, plan.owner.put.peer_puts);
    assert_eq!(caps, (4, 2), "two fills a client");
    assert_eq!(plan.index.fills(), [4], "a fill record for each PUT");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; body];
    let followed_key = |peer: usize, fill: u32| turning_key((peer as u32) << 20 | fill);
    let plain_key = |peer: usize, fill: u32| turning_key(1 << 22 | (peer as u32) << 20 | fill);
    let mut followed: [Upload; 2] = [None, None];
    let mut plain: [Upload; 2] = [None, None];
    let mut fetches: [Option<(RequestId, Vec<u8>)>; 2] = [None, None];
    let (mut filled, mut extra) = ([0_u32; 2], [0_u32; 2]);
    let mut asked: [Option<(u32, u64)>; 2] = [None, None];
    let (mut published, mut joined, mut refused) = (0_u32, [0_u32; 2], Vec::new());
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let now = round.now;
        let mut tally = |outcome: Option<UploadOutcome>| match outcome {
            None => false,
            Some(UploadOutcome::Published) => {
                published += 1;
                true
            }
            Some(other) => {
                refused.push(other);
                true
            }
        };
        for peer in 0..2 {
            let reader = 1 - peer;
            let fill = filled[peer];
            if fill < FOLLOWED {
                let key = followed_key(peer, fill);
                let prepared = matches!(followed[peer], Some((_, true, 0)));
                if join && prepared && asked[reader].is_none() {
                    asked[reader] = Some((fill, rounds));
                }
                let held = asked[reader].is_some_and(|(of, at)| of == fill && rounds >= at + HELD);
                if !join || !prepared || held {
                    let client = &mut round.clients[peer];
                    let (outcome, _) = put(client, &mut followed[peer], (key, 0), &object, now);
                    filled[peer] += u32::from(tally(outcome));
                }
            }
            if let Some((of, _)) = asked[reader] {
                let (key, client) = (followed_key(peer, of), &mut round.clients[reader]);
                if let Some(read) = get(client, &mut fetches[reader], key, now) {
                    assert_eq!(read, (Fetched::Complete, object.clone()), "fill {of}");
                    joined[reader] += 1;
                    asked[reader] = None;
                }
            }
            if filled[peer] < FOLLOWED || plain[peer].is_some() {
                let key = plain_key(peer, extra[peer]);
                let client = &mut round.clients[peer];
                let (outcome, _) = put(client, &mut plain[peer], (key, 0), &object, now);
                extra[peer] += u32::from(tally(outcome));
            }
        }
        let ended = filled == [FOLLOWED; 2] && plain == [None, None] && asked == [None, None];
        if ended || rounds == 400_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(filled, [FOLLOWED; 2], "{body} bytes: {refused:?}");
    assert!(extra[0] >= FOLLOWED && extra[1] >= FOLLOWED, "{extra:?}");
    (refused, published, joined)
}

#[test]
fn two_clients_with_two_fills_each_beside_a_joined_get_are_refused_no_fill_record() {
    for body in [1_024, 100_000] {
        let (refused, published, joined) = four_fills_at_once(body, true);
        assert_eq!(refused, Vec::new(), "{body} bytes: {published} published");
        assert_eq!(joined, [FOLLOWED; 2], "{body} bytes: a GET read each fill");
        assert!(published >= 4 * FOLLOWED, "{body} bytes: {published}");
    }
}

#[test]
fn two_clients_with_two_fills_each_and_no_get_are_refused_no_fill_record() {
    for body in [1_024, 100_000] {
        let (refused, published, joined) = four_fills_at_once(body, false);
        assert_eq!(refused, Vec::new(), "{body} bytes: {published} published");
        assert_eq!(joined, [0, 0]);
        assert!(published >= 4 * FOLLOWED, "{body} bytes: {published}");
    }
}

fn domain(round: &Round<'_, '_>) -> (usize, usize, usize, u64, u64) {
    let domain = round.storage.domain_report();
    let domain = domain.expect("the domain reads");
    let totals = round.storage.maintain_totals();
    (
        domain.members,
        domain.free_slots,
        domain.in_flight,
        totals.evicted,
        totals.expired,
    )
}

#[test]
fn the_residents_reach_the_key_count_while_puts_of_new_keys_go_on() {
    const PUTS: usize = 24;
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut outcomes) = (None, Vec::new());
    let (mut most, mut idle, mut rest) = (0_usize, 0_u32, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let read = domain(round);
        most = most.max(read.0);
        if outcomes.len() < PUTS {
            let key = object_key(outcomes.len() as u8 + 1);
            let client = &mut round.clients[0];
            outcomes.extend(put(client, &mut upload, (key, 0), &object, round.now).0);
            return;
        }
        idle += 1;
        if idle == 200 {
            rest = Some(read);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(outcomes, [UploadOutcome::Published; PUTS]);
    assert_eq!(most, 6);
    assert_eq!(rest, Some((6, 68, 0, 18, 0)));
}

#[test]
fn four_puts_at_once_on_a_full_cache_take_a_slot_each_and_a_fifth_beside_them_is_refused() {
    let config = six_keys();
    let mut plan = planned(&config).expect("the configuration plans");
    plan.owner.put.ahead = 1;
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut filled, mut idle) = (None, 0_u8, 0_u32);
    let mut four: [Option<RequestId>; 4] = [None; 4];
    let (mut prepared, mut ends) = ([false; 4], [None; 4]);
    let (mut fifth, mut refused) = (None, None);
    let (mut full, mut least, mut held, mut rest) = (None, usize::MAX, None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let read = domain(round);
        if filled < 6 {
            let (key, client) = (object_key(filled + 1), &mut round.clients[0]);
            let (outcome, _) = put(client, &mut upload, (key, 0), &object, round.now);
            filled += u8::from(outcome == Some(UploadOutcome::Published));
            return;
        }
        idle += 1;
        if idle < 200 {
            return;
        }
        if idle == 200 {
            full = Some(read);
        }
        least = least.min(read.1);
        for (at, begun) in four.iter_mut().enumerate() {
            let client = &mut round.clients[at % 2];
            match *begun {
                None => {
                    let key = object_key(7 + at as u8);
                    *begun = client.put(key, CacheVersion(0), round.now, 2_000_000).ok();
                }
                Some(id) if !prepared[at] => {
                    prepared[at] = client.prepare(id, 0, 1024, 60_000).is_ok();
                }
                Some(_) => {}
            }
        }
        if prepared != [true; 4] || idle < 240 {
            return;
        }
        if fifth.is_none() {
            held = Some(read);
            let begun = round.clients[0].put(object_key(11), CacheVersion(0), round.now, 2_000_000);
            fifth = Some(begun.expect("the client sends a fifth BEGIN"));
        }
        refused = refused.or(fifth.and_then(|id| round.clients[0].put_outcome(id)));
        if refused.is_none() {
            return;
        }
        for (at, id) in four.iter().flatten().enumerate() {
            if ends[at].is_none() {
                let client = &mut round.clients[at % 2];
                let _ = client.supply(*id, 0, &object);
                ends[at] = client.put_outcome(*id);
            }
        }
        if ends.iter().all(Option::is_some) {
            idle += 1_000;
        }
        if idle > 200_000 {
            rest = Some(read);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(full, Some((6, 68, 0, 0, 0)));
    assert_eq!(least, 64);
    assert_eq!(held, Some((6, 64, 0, 0, 0)));
    let pressure = UploadOutcome::Failed(Status::RequestPressure);
    assert_eq!(refused, Some(pressure));
    assert_eq!(ends, [Some(UploadOutcome::Published); 4]);
    assert_eq!(rest, Some((6, 68, 0, 4, 0)));
}

#[test]
fn an_eviction_a_replacement_and_an_expiry_on_a_full_cache_each_leave_it_inside_its_key_count() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = |tag: u8| vec![tag; 1024];
    let (mut upload, mut step, mut idle) = (None, 0_u8, 0_u32);
    let (mut ends, mut reads) = (Vec::new(), Vec::new());
    let (mut fetch, mut fetched) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let read = domain(round);
        let client = &mut round.clients[0];
        let (named, bytes, lasting) = match step {
            0..=6 => ((object_key(step + 1), 0), object(1), 60_000),
            7 => ((object_key(7), 1), object(2), 60_000),
            8 => ((object_key(8), 0), object(3), 1_000),
            10 => ((object_key(9), 0), object(4), 60_000),
            9 => {
                idle += 1;
                if idle == 30_000 {
                    assert_eq!(round.storage.expired_in_place(), Some(1));
                    (step, idle) = (10, 0);
                }
                return;
            }
            _ => {
                idle += 1;
                if idle == 200 {
                    reads.push(read);
                }
                if idle < 200 {
                    return;
                }
                if fetched.len() == 3 {
                    round.stop.store(true, Ordering::Relaxed);
                    return;
                }
                let key = object_key(fetched.len() as u8 + 7);
                fetched.extend(get(client, &mut fetch, key, round.now));
                return;
            }
        };
        idle += 1;
        if idle < 200 && step > 6 {
            return;
        }
        if idle == 200 && step > 6 {
            reads.push(read);
        }
        match upload {
            None => {
                let begun = client.put(named.0, CacheVersion(named.1), round.now, 2_000_000);
                upload = begun.ok().map(|id| (id, false, false));
            }
            Some((id, false, _)) => {
                let prepared = client.prepare(id, 0, 1024, lasting).is_ok();
                upload = Some((id, prepared, false));
            }
            Some((id, true, false)) => {
                let supplied = client.supply(id, 0, &bytes).is_ok();
                upload = Some((id, true, supplied));
            }
            Some((id, true, true)) => {
                if let Some(outcome) = client.put_outcome(id) {
                    assert!(client.retire(id), "an ended upload retires");
                    ends.push(outcome);
                    (upload, step, idle) = (None, step + 1, 0);
                }
            }
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(ends, [UploadOutcome::Published; 10]);
    let rests = [
        (6, 68, 0, 1, 0),
        (6, 68, 0, 1, 0),
        (6, 68, 0, 2, 0),
        (6, 68, 0, 2, 1),
    ];
    assert_eq!(
        reads, rests,
        "the members, the free slots, the claims in flight, the evictions and the expiries behind the seventh \
         key, the replacement, the short-lived key and the key behind its expiry. At four times the least work \
         a turn the replacement evicts no resident, and the expired object leaves by the Expiry stage where \
         the hand took it at the least work"
    );
    let served = [
        (Fetched::Complete, object(2)),
        (Fetched::Missing, Vec::new()),
        (Fetched::Complete, object(4)),
    ];
    assert_eq!(fetched, served);
}

#[test]
fn keys_replaced_under_a_store_of_twenty_milliseconds_on_a_cache_one_key_under_its_count_evict_no_resident()
 {
    const KEYS: u64 = 5;
    const TURNS: u64 = 12;
    const SECOND: u64 = 1_000_000 / ROUND_US;
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = |n: u64, version: u64| vec![(16 * n + version) as u8; 1024];
    let (mut rounds, mut upload, mut sent) = (0_u64, None, 0_u64);
    let (mut waited, mut fewest, mut evicted) = (0_usize, usize::MAX, 0_u64);
    let (mut fetch, mut fetched) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            assert!(rounds < 20 * SECOND, "the suffix never opened");
            return;
        }
        let client = &mut round.clients[0];
        if sent < KEYS * (1 + TURNS) {
            let (n, version) = (sent % KEYS + 1, sent / KEYS);
            let named = (object_key(n as u8), version);
            match put(client, &mut upload, named, &object(n, version), round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => sent += 1,
                Some(other) => panic!("the PUT of key {n} at version {version} ended {other:?}"),
            }
            if sent >= KEYS {
                let domain = round.storage.domain_report().expect("the domain reads");
                waited = waited.max(domain.detached);
                fewest = fewest.min(domain.members);
            }
            return;
        }
        if fetched.len() as u64 == KEYS {
            evicted = round.storage.maintain_totals().evicted;
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let key = object_key(fetched.len() as u8 + 1);
        fetched.extend(get(client, &mut fetch, key, round.now));
    };
    let stepping = Stepping {
        store_us: 20_000,
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(
        &plan,
        config.volume_bytes,
        fresh,
        (1, Some(stepping)),
        script,
    );
    assert_eq!(exit, Exit::Stopped);
    assert!(
        waited >= 2,
        "premise: the slots of two replaced objects or more waited for the journal's certified end at once: {waited}"
    );
    let served = (fetched.iter().zip(1..))
        .filter(|((end, bytes), n)| *end == Fetched::Complete && *bytes == object(*n, TURNS))
        .count();
    assert_eq!(
        (evicted, fewest, served, fetched.len()),
        (0, KEYS as usize, KEYS as usize, KEYS as usize),
        "the evictions of the tenure, the fewest residents read behind the fill and the keys served at their \
         last version of the five read: a replaced object's slot returns behind the certified end, so the \
         cache stays one key under its count and no PUT needs a victim; {waited} replaced slots waited at once"
    );
}

/// For ready `Stage::Post` commands, `answer_late` measures `late_us` from the previous round's timestamp.
fn answer_late(round: &Round<'_, '_>, late_us: u64) {
    round.control.advance_to(round.now);
    for token in round.control.ready(Stage::Post) {
        let _already_delayed = (round.control).try_delay(token, round.now - ROUND_US + late_us);
    }
}

/// `Waits` checks that the outstanding slot count covers all victims whose REMOVE ranges start at or above the
/// certified end, even after those ranges become durable.
#[derive(Debug, Default)]
struct Waits {
    head: Option<u64>,
    evicted: u64,
    /// Each entry gives the inclusive block range that may contain one round's REMOVE records, followed by the
    /// victim count.
    removed: Vec<(u64, u64, usize)>,
    behind_flush: usize,
}

impl Waits {
    fn read(&mut self, round: &Round<'_, '_>, volume: &Volume) {
        let ends =
            (round.storage).with_suffix(|log| (log.recorded().session, log.head(), log.durable()));
        let Ok((session, head, durable)) = ends else {
            return;
        };
        let (_, _, out, evicted, _) = domain(round);
        let victims = (evicted - self.evicted) as usize;
        self.evicted = evicted;
        if let Some(first) = self.head.replace(head).filter(|_| victims > 0) {
            self.removed.push((first, head, victims));
        }
        let certified = crate::storage::checkpoint::certain_end(&volume.shard(), session);
        self.removed.retain(|(_, last, _)| *last >= certified);
        let above = (self.removed.iter()).filter(|(first, ..)| *first >= certified);
        let (mut waiting, mut flushed) = (0, 0);
        for (_, last, victims) in above {
            waiting += victims;
            flushed += if *last < durable { *victims } else { 0 };
        }
        assert!(
            out >= waiting,
            "{waiting} slots whose REMOVE lies at or above the store's certified block {certified} and {out} \
             removed slots out: a slot came back behind the durable block {durable} alone"
        );
        self.behind_flush = self.behind_flush.max(flushed);
    }
}

/// Returns the PUT outcomes of two clients on a full cache, the fewest free slots read during their PUTs and
/// [`Waits::behind_flush`].
/// With `warm`, the harness cuts power after the fill, when the journal is at rest. Clients start PUTs on the
/// 400th round after the restart detects a checkpoint session change.
fn back_to_back(
    config: &Config,
    late_us: u64,
    body: usize,
    (each, warm): (usize, bool),
) -> (Vec<UploadOutcome>, usize, usize) {
    const HOUR_MS: u32 = 3_600_000;
    let plan = planned(config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let keys = config.keys_max as usize;
    let object = vec![0x5A_u8; body];
    let named = |n: usize| {
        let mut key = object_key(n as u8);
        key[1] = (n >> 8) as u8;
        key
    };
    let lanes = plan.owner.put.peer_puts as usize;
    let (mut uploads, mut next) = (vec![(None, 0_usize); 2 * lanes], keys);
    let (mut ends, mut begun, mut done) = (Vec::new(), [0_usize; 2], [0_usize; 2]);
    let mut least = usize::MAX;
    let mut waits = Waits::default();
    let refused = UploadOutcome::Failed(Status::ObjectPressure);
    let mut puts = |round: &mut Round<'_, '_>, volume: &Volume| {
        least = least.min(domain(round).1);
        waits.read(round, volume);
        if done == [each; 2] || (warm && ends.last() == Some(&refused)) {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (upload, name) in &mut uploads[peer * lanes..][..lanes] {
                let idle = upload.is_none();
                if idle && begun[peer] == each {
                    continue;
                }
                if idle {
                    next += 1;
                    *name = next;
                }
                let key = (named(*name), 0);
                let end = put_for(client, upload, key, (&object, HOUR_MS), round.now).0;
                begun[peer] += usize::from(idle && upload.is_some());
                done[peer] += usize::from(end.is_some());
                ends.extend(end);
            }
        }
    };
    let (mut open, mut filled, mut fill, mut idle) = (false, 0_usize, None, 0_u32);
    let (mut rounds, mut cut) = (0_u32, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        answer_late(round, late_us);
        if !open {
            open = opened(&volume);
            rounds += 1;
            assert!(rounds < 4_000, "the suffix never opened");
            return;
        }
        if filled < keys {
            let key = (named(filled + 1), 0);
            let client = &mut round.clients[0];
            match put_for(client, &mut fill, key, (&object, HOUR_MS), round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => filled += 1,
                Some(other) => panic!("a PUT of the fill ended {other:?} behind {filled}"),
            }
            return;
        }
        idle += 1;
        if idle < 400 || cut.is_some() {
            return;
        }
        if !warm {
            puts(round, &volume);
        } else if journal_at_rest(round) {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, true), script);
    let Some(cut) = cut else {
        assert_eq!(exit, Exit::Stopped);
        return (ends, least, waits.behind_flush);
    };
    let session = |volume: &Volume| volume.shard().checkpoint.map(|named| named.session);
    let before = session(&cut);
    let (mut open, mut idle, mut rounds) = (false, 0_u32, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        answer_late(round, late_us);
        if !open {
            open = session(&cut) != before;
            rounds += 1;
            assert!(
                rounds < CEILING_ROUNDS + 1_000,
                "the restart named no checkpoint"
            );
            return;
        }
        idle += 1;
        if idle >= 400 {
            puts(round, &cut);
        }
    };
    let restart = (Role::Restart, &cut);
    let (exit, loaded) = tenure(&plan, config.volume_bytes, restart, (2, true), script);
    assert_eq!((exit, loaded), (Exit::Stopped, true));
    (ends, least, waits.behind_flush)
}

#[test]
fn two_clients_that_put_back_to_back_on_a_full_cache_find_a_slot_while_evictions_wait_for_the_journal()
 {
    let _pace = AskedTwice::held();
    let config = Config {
        keys_max: 256,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the configuration plans");
    let spare = plan.storage.volume().slot_count - 256;
    let puts = plan.owner.put.puts as usize;
    assert_eq!(
        (spare, puts, plan.rest.slots),
        (84, 4, 10),
        "64 spare slots and 20 above the keys, and one part in 32 of the 320 slots rested"
    );
    let delays: &[u64] = &[250, 500, 1_000, 2_000];
    let rows = [
        (100, 4_096, delays),
        (100, 253_888, delays),
        (380, 253_888, &[2_000]),
    ];
    let out = on_threads(rows, |(each, body, delays)| {
        let run = |&late_us: &u64| {
            let (ends, least, behind_flush) = back_to_back(&config, late_us, body, (each, false));
            let count = |end| ends.iter().filter(|ended| **ended == end).count();
            let published = count(UploadOutcome::Published);
            let journal = count(UploadOutcome::Failed(Status::ObjectPressure));
            let words = format!("{body} bytes at {late_us} us: {ends:?}");
            assert_eq!(
                count(UploadOutcome::Failed(Status::StoragePressure)),
                0,
                "{words}"
            );
            assert_eq!(published + journal, 2 * each, "{words}");
            assert!(published > each, "{words}");
            (spare - least, behind_flush)
        };
        delays.iter().map(run).collect::<Vec<_>>()
    })
    .concat();
    let moving = filling_and_evicted_slots(&plan);
    assert!(
        (out.iter()).all(|(out, flushed)| (2 * puts..=moving).contains(out) && *flushed >= puts),
        "{out:?}: of {spare} spare slots those out at once, and the most of them whose REMOVE stood in a durable \
         block at or above the certified end. The storage rests 10 slots and asks for a certified end once 5 \
         wait, so the 4 victims of one round of PUTs wait behind their flushed block for the step that the next \
         round's victims ask for: 4 PUTs fill a slot each beside those 4, and their own 4 victims make 12. A slot \
         that came back behind the flush alone fails the reading of its round"
    );
}

/// The slots of the PUTs that fill at once, and of the victims of two rounds of those PUTs: a round's victims leave
/// in two maintenance calls, so they wait for two journal blocks.
fn filling_and_evicted_slots(plan: &Plan) -> usize {
    3 * plan.owner.put.puts as usize
}

fn slots_out_at_most(plan: &Plan) -> usize {
    let marks = plan.storage.volume().maintenance.expect("watermarks");
    marks.min_free_slots / 2 + filling_and_evicted_slots(plan)
}

#[test]
fn two_clients_puts_of_each_cap_s_size_through_a_warm_tenure_s_journal_are_refused_no_slot() {
    let rows = [
        (1 << 30, 4_096, 4_000),
        (1 << 30, 16_384, 1_000),
        (1 << 30, 16_384, 3_000),
        (1 << 30, 20_000, 2_000),
        (1 << 30, 253_888, 3_000),
        (1 << 26, 253_888, 3_000),
    ];
    on_threads(rows, |(volume_bytes, object_bytes, late_us)| {
        let config = Config {
            keys_max: 256,
            volume_bytes,
            object_bytes,
            endpoint: OWNER.endpoint,
            ..configured()
        };
        let plan = planned(&config).expect("the configuration plans");
        assert_eq!(delta_blocks(&plan.layout()), 1027);
        let spare = plan.storage.volume().slot_count - 256;
        let (ends, least, _) = back_to_back(&config, late_us, object_bytes as usize, (700, true));
        let published = (ends.iter())
            .take_while(|end| **end == UploadOutcome::Published)
            .count();
        let bound = UploadOutcome::Failed(Status::ObjectPressure);
        let behind = &ends[published..];
        let words = format!(
            "{object_bytes} bytes at {late_us} us on {volume_bytes}: {published} published, then {behind:?}"
        );
        assert!(behind.iter().all(|end| *end == bound), "{words}");
        assert!(published > 700, "{words}");
        assert!(
            spare.saturating_sub(least) <= slots_out_at_most(&plan),
            "{words}: {least} of {spare} free, where half of them wait before the storage asks for a certified \
             end and 4 PUTs fill a slot and evict a slot each behind the request"
        );
    });
}

#[test]
fn the_recovery_s_input_holds_the_guard_beside_two_read_windows_of_the_attach_shape_s_length() {
    let plan = planned(&configured()).expect("the lab configuration plans");
    let limits = plan.storage.volume().recovery;
    assert_eq!(limits.input_bytes, 32_392 + 2 * 262_144);
    assert_eq!(limits.output_bytes, 2 * 262_144 * 24);
    let small = super::recovery(cpus(), 12, 640, (262_144, 64 << 20), 1).expect("a small guard");
    assert_eq!(small.input_bytes, 88 + 2 * 262_144);
    let pools = plan
        .dataplane()
        .arena
        .validate()
        .expect("the arena validates");
    let maintenance = pools.pool(PoolKind::Maintenance);
    assert_eq!((maintenance.count, maintenance.buffer_len), (16, 262_144));
    assert_eq!(pools.backing_len(), 21 << 21);
    assert_eq!(
        plan.backing(),
        Ok(21 << 21),
        "a `backing` that returns the arena's charge adds the bytes of its pools' metadata"
    );
}

/// The maintenance pool is the attach shape's own count and the recovery funds two read windows, on each kind.
/// A plan of `ebs` holds 16 maintenance buffers of 262,144 bytes and funds two windows of that length; a plan of
/// `nvme` holds 16 of 131,072 bytes and funds two of that length. A plan of `hdd` holds 16 of 1,048,576 bytes,
/// the bytes of one journal command of 256 blocks, and funds two windows of 262,144 bytes, one transfer each. Sixteen is the reads a warm
/// load keeps outstanding at the most, under each kind's table of 16 and of 24. A pool that held the funded
/// windows alone would hold 2, and funds that followed the pool would charge sixteen windows.
#[test]
fn each_kind_s_plan_holds_sixteen_maintenance_buffers_and_funds_two_read_windows() {
    let config = configured();
    for (kind, held, buffer) in [
        (DeviceKind::Ebs, 262_144, 262_144),
        (DeviceKind::Hdd, 1_048_576, 262_144),
        (DeviceKind::Nvme, 131_072, 131_072),
    ] {
        let plan = planned_on(&config, kind).expect("the kind plans");
        let arena = plan
            .dataplane()
            .arena
            .validate()
            .expect("the arena validates");
        let pool = arena.pool(PoolKind::Maintenance);
        assert_eq!((pool.count, pool.buffer_len), (16, held), "{kind}");
        assert_eq!(plan.shaped().maintenance_buffers(), 16, "{kind}");
        let limits = plan.storage.volume().recovery;
        let funded = 2 * buffer as usize;
        assert_eq!(limits.output_bytes, funded * 24, "{kind}: two windows");
        let guard = limits.input_bytes - funded;
        assert_eq!(guard % 8, 0, "{kind}: the guard's words");
    }
}

#[test]
fn the_recovery_s_two_bounds_fund_the_same_read_windows_at_each_window_length() {
    let rows = [
        (16_384, 16, 262_144),
        (65_536, 4, 262_144),
        (131_072, 2, 262_144),
        (262_144, 2, 524_288),
    ];
    for (buffer_bytes, count, funded) in rows {
        assert_eq!(super::warm_windows(buffer_bytes), count, "{buffer_bytes}");
        let funds = (funded, funded * 24);
        assert_eq!(super::windows(buffer_bytes), funds, "{buffer_bytes}");
    }
}

#[derive(Debug)]
struct WarmOpen {
    outcome: MetadataOutcome,
    held: (usize, u32),
    reads: u64,
    installed: u64,
    unread: (u32, Option<u32>),
    micros: u64,
    line: String,
}

fn warm_open(
    plan: &Plan,
    arena: &BufferArena<TestPlatform>,
    sized: (u64, u32),
    (hold_us, unreadable): (u64, std::ops::Range<u32>),
) -> WarmOpen {
    warm_open_failing(plan, arena, sized, (hold_us, unreadable, 1), u64::MAX)
}

fn warm_open_failing(
    plan: &Plan,
    arena: &BufferArena<TestPlatform>,
    (bytes, members): (u64, u32),
    (hold_us, unreadable, least): (u64, std::ops::Range<u32>, u32),
    until: u64,
) -> WarmOpen {
    const STEP_US: u64 = 50;
    let platform = TestPlatform::heap(4096);
    platform.ticks(&[Some(1)]);
    let mut storage = plan.storage(platform).expect("the storage");
    let (k0, k1) = HASH_PAIRS[1];
    storage.install_hasher(KeyHasher::with_key_pair(k0, k1));
    let layout = plan.layout();
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: 16,
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let store = media(bytes);
    let device = || sim_attached(sim, Rc::clone(&store), facts_for(bytes, 262_144));
    let formatter = ServingAuthority::fixture();
    let writer = formatter.session().get();
    inline(|| {
        let formatted = plan.storage(TestPlatform::heap(4096)).expect("the storage");
        let (disk, control) = device();
        let attach = Attached::attach(
            &formatted,
            arena,
            disk,
            ScriptedClock::trusted(),
            formatter,
            plan.depth(),
            TICK,
            &mut EngineBudget::new(plan.allowance()),
        );
        let mut volume = attach.map_err(|(error, _)| error).expect("the attach");
        let (mut asked, mut out) = (false, Vec::with_capacity(16));
        for round in 0..100_000 {
            match volume.metadata_outcome() {
                MetadataOutcome::Open => break,
                MetadataOutcome::Unformatted if !asked => {
                    volume.format().expect("the format");
                    asked = true;
                }
                _ => {}
            }
            control.tick(64);
            let _ = volume.poll_storage(round, &mut out);
        }
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    });
    let authority = ServingAuthority::fixture();
    let session = authority.session();
    let entry = |at: u32| {
        let mut key = [0xC7_u8; 32];
        key[..4].copy_from_slice(&at.to_le_bytes());
        CaptureEntry {
            key,
            allocation: u64::from(at) << 32 | 1,
            session: writer,
            version: 1,
            deadline_ns: TEST_EARLIEST + 1_800_000_000_000,
            lifetime_ms: 3_600_000,
            extents: vec![ExtentLocator::new(u64::from(at), 1).unwrap().bits()],
            ..CaptureEntry::default()
        }
    };
    let entries: Vec<CaptureEntry> = (0..members).map(entry).collect();
    let checkpoint = Checkpoint {
        shard: session.shard(),
        session: writer,
        capture: 1,
    };
    let units = encode(Crc32c::detect(), checkpoint, &entries, layout.slot_units);
    let units = units.expect("the entries encode");
    for (unit, encoded) in (0..).zip(&units) {
        let at = layout.prefix_unit(0, unit).expect("a unit of slot 0") as usize * IO_UNIT;
        store.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&encoded[..]);
    }
    let record = ShardRecord {
        shard: session.shard(),
        generation: session.generation(),
        checkpoint: Some(NamedCheckpoint {
            slot: 0,
            session: writer,
            capture: 1,
            units: units.len() as u32,
        }),
        ..fresh_tests::shard_record(0)
    };
    let source = WarmSource::new(&record, layout, session, &fenced(&[])).unwrap();
    let mut authority = carrying(authority, source);
    authority.capturing(Some(until));
    let byte = |unit: u32| layout.prefix_unit(0, unit).expect("a unit of slot 0") * IO_UNIT as u64;
    let unreadable = byte(unreadable.start)..byte(unreadable.end);
    let (disk, control) = device();
    inline(|| {
        let clock = ScriptedClock::trusted();
        let mut budget = EngineBudget::new(plan.allowance());
        let attach = Attached::attach(
            &storage,
            arena,
            disk,
            clock,
            authority,
            plan.depth(),
            TICK,
            &mut budget,
        );
        let mut volume = attach.map_err(|(error, _)| error).expect("the attach");
        let (mut now, mut reads, mut held) = (0_u64, 0_u64, 0_usize);
        let (mut holds, mut out, mut read_end) = (Vec::new(), Vec::with_capacity(16), 0_u64);
        while volume.readiness().initializing() {
            assert!(now < 60_000_000, "the load never ended");
            now += STEP_US;
            holds.retain(|&(token, due)| {
                let ended = now >= due;
                if ended {
                    control.release(token);
                }
                !ended
            });
            if control.outstanding() > 0 {
                read_end = now;
            }
            control.tick(64);
            set_clock(&storage, &[Some(now * 1_000)]);
            let _ = volume.poll_storage(now, &mut out);
            for event in control.capture().events {
                let Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } = event
                else {
                    continue;
                };
                reads += 1;
                let several = device.byte_len() >= least * IO_UNIT as u32;
                if several && device.start() < unreadable.end && unreadable.start < device.end() {
                    control.fault(token, Fault::Status(UNRECOVERED_READ));
                }
                if hold_us > 0 {
                    control.hold(token);
                    holds.push((token, now + hold_us));
                }
            }
            control.clear_capture();
            held = held.max(control.outstanding());
        }
        let report = volume.recovery_report();
        WarmOpen {
            outcome: volume.metadata_outcome(),
            held: (held, report.warm_reads_peak),
            reads,
            installed: report.warm.installed,
            unread: (report.warm.unread_units, report.warm.first_unread_unit),
            micros: read_end,
            line: volume.open_reason().to_string(),
        }
    })
}

#[test]
fn a_warm_start_of_the_plan_reads_its_checkpoint_slot_in_commands_of_256_kib_sixteen_at_a_time() {
    let _memory = holding_mib(290);
    let config = Config {
        keys_max: 131_072,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let sized = (config.volume_bytes, 131_072);
    let arms = [(1_000, false), (10_000, false), (10_000, true)];
    let [open, slow, one] = on_threads(arms, |(command_us, one_buffer)| {
        let arena = match one_buffer {
            true => one_maintenance_buffer(&plan),
            false => arena_of(&plan),
        };
        warm_open(&plan, &arena, sized, (command_us, 0..0))
    });
    assert_eq!(
        (open.outcome, open.reads, open.installed),
        (MetadataOutcome::Open, 53, 131_072),
        "{open:?}"
    );
    assert_eq!(open.held, (16, 16), "{open:?}");
    assert!(open.micros <= 53_000 / 8, "{open:?}");
    assert_eq!(
        (slow.outcome, slow.reads, slow.installed),
        (MetadataOutcome::Open, 53, 131_072),
        "{slow:?}"
    );
    assert_eq!(slow.held, (16, 16), "{slow:?}");
    assert!(slow.micros <= 530_000 / 8, "{slow:?}");
    assert_eq!(
        (one.outcome, one.reads, one.installed),
        (MetadataOutcome::Open, 53, 131_072),
        "{one:?}"
    );
    assert_eq!(one.held, (1, 1), "{one:?}");
    assert!(one.micros > 500_000, "{one:?}");
}

#[test]
fn a_warm_start_of_the_plan_s_one_owner_reads_in_its_commands_time_on_the_device() {
    let config = Config {
        keys_max: 131_072,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let sized = (config.volume_bytes, 131_072);
    let open = warm_open(&plan, &arena_of(&plan), sized, (1_000, 0..0));
    assert_eq!((open.reads, open.installed), (53, 131_072), "{open:?}");
    assert!(open.micros <= 53 * 1_000, "{open:?}");
}

fn one_maintenance_buffer(plan: &Plan) -> BufferArena<TestPlatform> {
    let mut pools = plan.dataplane().arena.pools.to_vec();
    for pool in &mut pools {
        if pool.kind == PoolKind::Maintenance {
            pool.count = 1;
        }
    }
    let config = BufferConfig {
        pools: &pools,
        ..plan.dataplane().arena
    };
    let config = config
        .validate()
        .expect("the arena of one maintenance buffer");
    let mut unbounded = EngineBudget::new(usize::MAX);
    BufferArena::initialize(&config, TestPlatform::heap(4096), &mut unbounded).expect("the arena")
}

const UNRECOVERED_READ: DeviceStatus = DeviceStatus::Nvme((2 << 9) | (0x81 << 1));

#[test]
fn a_unit_the_device_cannot_read_costs_its_rows_alone_in_a_command_of_64_units() {
    let config = Config {
        keys_max: 131_072,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let sized = (config.volume_bytes, 8_200);
    let lost = warm_open(&plan, &arena_of(&plan), sized, (1_000, 100..101));
    assert_eq!(lost.held.0 as u32, lost.held.1, "{lost:?}");
    assert_eq!(lost.reads, 2 + 4 + 64 + 4, "{lost:?}");
    assert_eq!(lost.installed, 8_200 - 41, "{lost:?}");
    assert_eq!(lost.outcome, MetadataOutcome::Open, "{lost:?}");
    assert_eq!(lost.unread, (1, Some(100)), "{lost:?}");
    let one = warm_open(
        &plan,
        &one_maintenance_buffer(&plan),
        sized,
        (1_000, 100..101),
    );
    assert_eq!(one.held, (1, 1), "{one:?}");
    assert_eq!(
        (one.reads, one.installed, one.unread),
        (lost.reads, lost.installed, lost.unread)
    );
    let four = warm_open(&plan, &arena_of(&plan), sized, (1_000, 100..104));
    assert_eq!(
        (four.outcome, four.installed, four.unread),
        (MetadataOutcome::Open, 8_200 - 4 * 41, (4, Some(100))),
        "{four:?}"
    );
    for above in [100..105, 55..119] {
        let held = warm_open(&plan, &arena_of(&plan), sized, (1_000, above.clone()));
        assert_eq!(
            (held.outcome, held.installed, held.unread.1),
            (
                MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
                0,
                Some(above.start)
            ),
            "units {above:?}: {held:?}"
        );
    }
}

#[test]
fn a_slot_whose_every_command_of_64_units_fails_reads_at_most_four_windows_unit_by_unit() {
    let config = Config {
        keys_max: 131_072,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let every = |members: u32, units: u32, until: u64| {
        let sized = (config.volume_bytes, members);
        let failing = (1_000, 0..units, 2);
        warm_open_failing(&plan, &arena_of(&plan), sized, failing, until)
    };
    let four = every(8_200, 201, u64::MAX);
    assert_eq!(
        (four.outcome, four.installed, four.unread),
        (MetadataOutcome::Open, 8_200, (0, None)),
        "{four:?}"
    );
    assert_eq!(four.reads, 2 + 4 + 201, "{four:?}");
    const UNTIL: u64 = 50_000;
    assert!(four.micros > UNTIL + 2_000, "premise: {four:?}");
    let slow = every(8_200, 201, UNTIL);
    assert_eq!(
        (slow.outcome, slow.installed),
        (MetadataOutcome::Unloadable(LoadRefusal::Unreadable), 0),
        "{slow:?}"
    );
    assert!(slow.unread.0 > 0 && slow.reads < four.reads, "{slow:?}");
    assert!(
        (UNTIL..=UNTIL + 2_000).contains(&slow.micros),
        "the reads under way at the deadline are the last the load waits for: {slow:?}"
    );
    assert!(
        slow.line
            .contains(" first_unit_read=Late first_lsn_read=- "),
        "the line tells the deadline from the status of the failed commands: {slow:?}"
    );
    let above = every(131_072, 3_198, u64::MAX);
    assert_eq!(
        (above.outcome, above.installed),
        (MetadataOutcome::Unloadable(LoadRefusal::Unreadable), 0),
        "{above:?}"
    );
    assert!(above.reads <= 2 + 51 + 4 * 64, "{above:?}");
}

fn of_keys(keys: u64) -> (Config, Plan) {
    let config = Config {
        keys_max: keys,
        object_bytes: 16 << 10,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    (config, plan)
}

#[test]
fn a_full_shard_of_each_sizing_passes_a_chain_in_under_one_placement_in_a_million() {
    use crate::index::tail_above;
    let rows = [
        (1_864_u64, 2_048_usize, 512_usize, 1_usize),
        (13_429, 14_336, 2_048, 1),
        (13_430, 14_337, 4_096, 2),
        (26_922, 28_672, 4_096, 2),
        (451_672, 458_752, 65_536, 2),
        (1_834_944, 1_835_008, 262_144, 2),
    ];
    for (keys, slots, base, depth) in rows {
        let (_, plan) = of_keys(keys);
        let shard = plan.index.shards()[0];
        let shape = (shard.visible, shard.base, plan.index.depth());
        assert_eq!(shape, (slots, base, depth), "{keys} keys");
        let pairs = 14 * (1 + depth as u64);
        let passes = base as f64 * tail_above(slots as u64, base as u64, pairs);
        assert!(passes <= 1e-6, "{keys} keys: {passes:e}");
        let inventory = plan.index.inventory();
        let scratch = (inventory.scratch_identities, inventory.mapping_bytes);
        assert_eq!(
            scratch,
            (pairs as usize, shard.extent + 4096),
            "{keys} keys"
        );
    }
}

fn chained(plan: &Plan, pair: (u64, u64), count: usize) -> Vec<[u8; 32]> {
    let hasher = KeyHasher::with_key_pair(pair.0, pair.1);
    let bucket = |key: &[u8; 32]| {
        let route = hasher.route_unpaid(key, &plan.index, crate::index::Prefetch::NONE);
        route.expect("an enabled shard").bucket()
    };
    let numbered = (0_u64..).map(|n| {
        let mut key = [0_u8; 32];
        key[..8].copy_from_slice(&n.to_le_bytes());
        key
    });
    let first = bucket(&[0; 32]);
    let chained = numbered.filter(|key| bucket(key) == first);
    chained.take(count).collect()
}

#[derive(Default)]
struct Requests {
    puts: Vec<([u8; 32], u64, Vec<u8>)>,
    gets: Vec<[u8; 32]>,
    upload: Upload,
    fetch: Option<(RequestId, Vec<u8>)>,
    published: Vec<UploadOutcome>,
    fetched: Vec<(Fetched, Vec<u8>)>,
}

impl Requests {
    fn turn(&mut self, round: &mut Round<'_, '_>) -> bool {
        let client = &mut round.clients[0];
        if let Some((key, version, object)) = self.puts.get(self.published.len()) {
            let (upload, named) = (&mut self.upload, (*key, *version));
            let (outcome, _) = put_for(client, upload, named, (object, 3_600_000), round.now);
            self.published.extend(outcome);
            return false;
        }
        if let Some(key) = self.gets.get(self.fetched.len()) {
            self.fetched
                .extend(get(client, &mut self.fetch, *key, round.now));
            return false;
        }
        true
    }
}

#[test]
fn a_chain_of_chosen_keys_takes_puts_past_28_pairs_and_refuses_them_at_42() {
    let (config, plan) = of_keys(14_273);
    let keys = chained(&plan, HASH_PAIRS[0], 43);
    let object = |n: usize, version: u64| [vec![n as u8; 2048], vec![version as u8; 2048]].concat();
    let put = |n: usize, version: u64| (keys[n], version, object(n, version));
    let mut requests = Requests {
        puts: (0..28)
            .map(|n| put(n, 0))
            .chain([put(0, 1)])
            .chain((28..42).map(|n| put(n, 0)))
            .chain([put(42, 0), put(1, 1)])
            .collect(),
        gets: keys.clone(),
        ..Requests::default()
    };
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let script = &mut |round: &mut Round<'_, '_>| {
        if requests.turn(round) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    assert_eq!(exit, Exit::Stopped);
    let refused = UploadOutcome::Failed(Status::ObjectPressure);
    let mut published = vec![UploadOutcome::Published; 43];
    published.extend([refused; 2]);
    assert_eq!(requests.published, published);
    let mut fetched: Vec<_> = (0..42)
        .map(|n| (Fetched::Complete, object(n, u64::from(n == 0))))
        .collect();
    fetched.push((Fetched::Missing, Vec::new()));
    assert_eq!(requests.fetched, fetched);
}

#[test]
fn a_restart_restores_a_chain_of_29_chosen_keys_from_its_checkpoint_and_its_suffix() {
    let _pace = AskedTwice::held();
    use crate::storage::READER_CAPTURE;
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            READER_CAPTURE.set(false);
        }
    }
    let (config, plan) = of_keys(14_273);
    let object = |n: usize| vec![n as u8 + 1; 4096];
    let arms = [true, false].map(|stated| [29_usize, 15, 0].map(|early| (stated, early)));
    for (stated, early) in arms.into_iter().flatten() {
        let at = format!("{early} keys ahead of a checkpoint that states a pair: {stated}");
        let keys = chained(&plan, HASH_PAIRS[usize::from(!stated)], 29);
        let puts = |range: std::ops::Range<usize>| Requests {
            puts: range.map(|n| (keys[n], 0, object(n))).collect(),
            ..Requests::default()
        };
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let (mut first, mut second) = (puts(0..early), puts(early..29));
        let (mut rounds, mut open, mut waited) = (0_u64, false, 0_u32);
        let mut cut = None::<(Volume, u64)>;
        let script = &mut |round: &mut Round<'_, '_>| {
            if cut.is_some() || !first.turn(round) {
                return;
            }
            rounds += 1;
            if !open {
                let record = volume.shard();
                let named = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
                open = named || rounds == 2 * CEILING_ROUNDS + 1_000;
                return;
            }
            if !second.turn(round) {
                return;
            }
            waited += 1;
            if journal_at_rest(round) || waited == 1_000 {
                let head = round.storage.with_suffix(|log| log.head());
                round.control.cut(7);
                cut = Some((volume.copied(), head.expect("an open suffix log")));
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let fresh = (Role::Fresh, &volume);
        {
            let _cleared = Cleared;
            READER_CAPTURE.set(!stated);
            tenure(&plan, config.volume_bytes, fresh, (1, true), script);
        }
        let published = [first.published, second.published].concat();
        assert_eq!(published, vec![UploadOutcome::Published; 29], "{at}");
        let (cut, head) = cut.expect("the power was cut behind the PUTs");
        let units = cut.shard().checkpoint.map(|named| named.units);
        let blocks = ((29 - early) as u64).div_ceil(3);
        let split = (Some(1 + u32::from(early > 0)), blocks);
        assert_eq!((units, head), split, "premise: {at}");

        let mut reads = Requests {
            gets: keys.clone(),
            ..Requests::default()
        };
        let mut loaded = None;
        let script = &mut |round: &mut Round<'_, '_>| {
            let route = |key: &[u8; 32]| round.storage.route(key).expect("an enabled shard");
            let chained = (keys.iter()).all(|key| route(key).bucket() == route(&keys[0]).bucket());
            loaded = Some((round.installed, chained));
            if reads.turn(round) {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let restart = (Role::Restart, &cut);
        let (exit, warm) = tenure(&plan, config.volume_bytes, restart, (1, true), script);
        assert_eq!((exit, warm), (Exit::Stopped, true), "{at}");
        assert_eq!(loaded, Some((29, true)), "{at}");
        let fetched: Vec<_> = (0..29).map(|n| (Fetched::Complete, object(n))).collect();
        assert_eq!(reads.fetched, fetched, "{at}");
    }
}

#[test]
fn a_wave_of_expiry_behind_the_suffixs_opening_refuses_no_miss_and_serves_no_expired_object() {
    const RESIDENTS: u32 = 254;
    const MISSES: u32 = 64;
    const LOAD_US: u64 = 2_000_000;
    const WAVE_US: u64 = 62_000_000;
    const REST: u32 = 13;
    let config = Config {
        volume_bytes: 1 << 26,
        keys_max: 256,
        object_bytes: 8_128,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let key = |n: u32| {
        let mut key = [0x4B_u8; 32];
        key[..4].copy_from_slice(&n.to_le_bytes());
        key
    };
    let object = vec![0x5A_u8; 8_128];
    let (mut upload, mut loaded, mut open) = (None, 0_u32, false);
    let (mut published, mut refused) = (0_u32, Vec::new());
    let (mut fetch, mut dead, mut counts) = (None, None, None);
    let mut rest = 0_u32;
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.now < LOAD_US {
            return;
        }
        if loaded < RESIDENTS {
            assert!(
                round.now < LOAD_US + 900_000,
                "the residents' lives end in one second"
            );
            if rest > 0 {
                rest -= 1;
                return;
            }
            let named = (key(loaded), 0);
            match put(
                &mut round.clients[0],
                &mut upload,
                named,
                &object,
                round.now,
            )
            .0
            {
                None => {}
                Some(UploadOutcome::Published) => {
                    loaded += 1;
                    rest = REST;
                }
                Some(other) => panic!("resident {loaded} ended {other:?}"),
            }
            return;
        }
        if !open {
            let record = volume.shard();
            open = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
        }
        if round.now < WAVE_US {
            return;
        }
        assert!(open, "the suffix opens ahead of the wave");
        if dead.is_none() {
            let got = get(&mut round.clients[1], &mut fetch, key(0), round.now);
            dead = got.map(|(outcome, _)| outcome);
        }
        let sent = published + refused.len() as u32;
        if sent == MISSES {
            if dead.is_some() {
                let totals = round.storage.maintain_totals();
                let standing = round.storage.expired_in_place();
                counts = Some((totals.expired, totals.evicted, standing));
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if rest > 0 {
            rest -= 1;
            return;
        }
        let named = (key(RESIDENTS + sent), 0);
        match put(
            &mut round.clients[0],
            &mut upload,
            named,
            &object,
            round.now,
        )
        .0
        {
            None => {}
            Some(UploadOutcome::Published) => {
                published += 1;
                rest = REST;
            }
            Some(UploadOutcome::Failed(status)) => {
                refused.push(status);
                rest = REST;
            }
            Some(other) => panic!("miss {sent} ended {other:?}"),
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, true), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(dead, Some(Fetched::Missing));
    assert_eq!((published, refused), (MISSES, Vec::new()));
    let (expired, evicted, standing) = counts.expect("the tenure read its counts");
    assert_eq!(evicted, 0);
    assert!(expired <= u64::from(MISSES), "{expired}");
    assert_eq!(standing, Some((u64::from(RESIDENTS) - expired) as usize));
}

const KIB: u64 = 1 << 10;
const TIB: u64 = 1 << 40;
const ENGINE: &str = "storage: EngineBudgetExceeded { limit: 268435456, ";
const OWNER_KEYS_AT_ONE_TIB: [(u64, u64); 3] = [
    (4 * KIB, 1_533_878),
    (64 * KIB, 1_533_878),
    (super::OBJECT_LIMIT, 1_533_878),
];
const OWNERS_OF_TEN_MILLION_KEYS: [u64; 3] = [7; 3];
const EARLIER_GUARD: usize = 1 << 26;
const START_COVERAGE_ENTRIES: usize = 3_670_015;
const WARM_ATTACH_BYTES_AN_ENTRY: usize = 136;
const DRIVE: u64 = 5_624_999_997_440;

fn sized(volume_bytes: u64, object_bytes: u64, keys_max: u64) -> Result<Plan, Refused> {
    standing(&Config {
        volume_bytes,
        keys_max,
        object_bytes,
        ..configured()
    })
}

#[test]
fn one_owner_s_plan_admits_the_table_s_keys_at_one_tib_and_a_payload_past_two_tib() {
    for (object, keys) in OWNER_KEYS_AT_ONE_TIB {
        let (mut admitted, mut refused) = (3_u64, 1_u64 << 32);
        assert!(sized(TIB, object, admitted).is_ok(), "{object}");
        while refused - admitted > 1 {
            let middle = admitted + (refused - admitted) / 2;
            match sized(TIB, object, middle) {
                Ok(_) => admitted = middle,
                Err(_) => refused = middle,
            }
        }
        assert_eq!(admitted, keys, "{object}");
        let past = sized(TIB, object, keys + 1).expect_err("one key more");
        assert_eq!(past.keys, super::ENGINE);
        assert!(past.refusal.starts_with(ENGINE), "{}", past.refusal);
        for more in (2..=4096).chain((13..32).map(|step| 1 << step)) {
            let plans = sized(TIB, object, keys + more).is_ok();
            assert!(!plans, "{object}: {keys} keys and {more} more plan");
        }
    }
    let guarded = |keys: u64| {
        let plan = sized(2 * TIB, 4 * KIB, keys).expect("a volume of 2 TiB plans");
        let layout = plan.layout();
        let payload = 2 * TIB / IO_UNIT as u64 - layout.units;
        let guard = plan.storage.volume().recovery.input_bytes - 2 * 262_144;
        let rounded = u64::from(layout.entries).next_multiple_of(64) + payload.next_multiple_of(64);
        assert_eq!(rounded <= 1 << 29, guard <= EARLIER_GUARD, "{keys}");
        (layout.entries, layout.units, payload, guard)
    };
    assert_eq!(
        guarded(17_043),
        (18_176, 18_176, 536_852_736, EARLIER_GUARD)
    );
    assert_eq!(
        guarded(17_044),
        (18_177, 18_176, 536_852_736, EARLIER_GUARD + 8)
    );
    let unrounded = guarded(17_013);
    assert_eq!(unrounded, (18_144, 18_172, 536_852_740, EARLIER_GUARD + 8));
    assert!(
        u64::from(unrounded.0) + unrounded.2 <= 1 << 29,
        "no rounding"
    );
    for keys in (3..=4096).chain((13..29).map(|step| 1 << step)) {
        let wide = sized(2 * TIB + (1 << 30), 4 * KIB, keys);
        assert_eq!(wide.is_ok(), keys <= 1 << 20, "{keys}");
        if let Err(past) = wide {
            assert_eq!(past.keys, super::ENGINE, "{keys}");
            assert!(past.refusal.starts_with(ENGINE), "{keys}: {}", past.refusal);
        }
    }
    let owners = OWNER_KEYS_AT_ONE_TIB.map(|(_, keys)| 10_000_000_u64.div_ceil(keys));
    assert_eq!(owners, OWNERS_OF_TEN_MILLION_KEYS);
}

#[test]
fn a_volume_of_a_whole_drive_plans_and_the_start_s_allowance_holds_its_guard_three_times() {
    let keyed = |volume_bytes, keys_max, engine_bytes| {
        standing(&Config {
            volume_bytes,
            keys_max,
            object_bytes: KIB,
            engine_bytes,
            ..configured()
        })
    };
    let unit = IO_UNIT as u64;
    assert_eq!(DRIVE, 5_625_000_000_000 / unit * unit);
    let (mut admitted, mut refused) = (3_u64, 1_u64 << 32);
    while refused - admitted > 1 {
        let middle = admitted + (refused - admitted) / 2;
        match keyed(DRIVE, middle, ENGINE_BYTES) {
            Ok(_) => admitted = middle,
            Err(_) => refused = middle,
        }
    }
    assert!((4..1_533_878).contains(&admitted), "{admitted}");
    let past = keyed(DRIVE, admitted + 1, ENGINE_BYTES).expect_err("one key more");
    assert_eq!(past.keys, super::ENGINE);
    let asked = (past.refusal.strip_prefix(ENGINE))
        .and_then(|rest| rest.strip_prefix("used: 0, requested: "))
        .and_then(|rest| rest.split_once(' '))
        .and_then(|(least, _)| least.parse::<u64>().ok());
    let least = asked.expect("the refusal states the charge it asked");
    assert!(keyed(DRIVE, admitted + 1, least).is_ok(), "{least}");
    let under = keyed(DRIVE, admitted + 1, least - 1).expect_err("one byte under the charge");
    assert_eq!(under.keys, super::ENGINE);

    let narrow = keyed(64 << 30, 7_992_984, 2 << 30).expect("64 GiB plan");
    let wide = keyed(DRIVE, 7_992_984, 2 << 30).expect("the drive plans");
    let layout = wide.layout();
    assert_eq!(layout, narrow.layout());
    assert_eq!((layout.entries, layout.units), (8_000_064, 796_896));
    let payload = |volume: u64| volume / unit - layout.units;
    assert_eq!(
        (payload(64 << 30), payload(DRIVE)),
        (15_980_320, 1_372_494_119)
    );
    assert_eq!(
        (8_000_064 / 64, 15_980_320_u64.div_ceil(64)),
        (125_001, 249_693)
    );
    assert_eq!(1_372_494_119_u64.div_ceil(64), 21_445_221);
    let bits = [(125_001 + 249_693) * 8, (125_001 + 21_445_221) * 8];
    assert_eq!(bits, [2_997_552, 172_561_776]);
    let input = |plan: &Plan| plan.storage.volume().recovery.input_bytes;
    assert_eq!(
        [input(&narrow), input(&wide)],
        bits.map(|bits| bits + 2 * 262_144)
    );
    let grown = bits[1] - bits[0];
    let lists = wide.place_bytes() - narrow.place_bytes();
    assert_eq!(
        lists as u64,
        4 * (payload(DRIVE).div_ceil(256) - payload(64 << 30).div_ceil(256)),
        "the lists by place hold four bytes for each 256 payload units"
    );
    let terms = 3 * grown + lists;
    assert!(
        (wide.allowance() - narrow.allowance()).abs_diff(terms + terms / 32) <= 1,
        "{} bytes for {terms} bytes of guard and lists",
        wide.allowance() - narrow.allowance()
    );
    assert_eq!(wide.headroom(), narrow.headroom());

    let short = keyed(DRIVE, 82_000_000, 8 << 30).expect_err("an engine budget of 8 GiB");
    assert_eq!(short.keys, super::ENGINE);
    let full = keyed(DRIVE, 81_992_984, 16 << 30).expect("the drive plans at 82 million entries");
    let entries = 82_000_064_usize;
    assert_eq!(
        (full.layout().entries as usize, full.layout().units),
        (entries, 8_016_408)
    );
    assert_eq!((DRIVE / unit - 8_016_408).div_ceil(64), 21_332_416);
    let guard = (entries / 64 + 21_332_416) * 8;
    assert_eq!(input(&full), guard + 2 * 262_144);
    let lists = full.place_bytes();
    let start = 353 * entries + 3 * guard + lists
        ..=375 * entries + (1 << 29) + 3 * guard + 3 * guard / 32 + lists + lists / 32;
    assert!(start.contains(&full.allowance()), "{}", full.allowance());
    let pass = 188 * entries..=200 * entries + (1 << 20);
    assert!(pass.contains(&full.headroom()), "{}", full.headroom());
    let sum = (16 << 30) + (full.allowance() + full.headroom()) as u64;
    assert_eq!(full.budgets(), sum);
}

#[test]
fn the_plan_admits_a_sizing_at_an_engine_bytes_of_its_charge_and_refuses_it_one_byte_under() {
    let keyed = |keys_max, engine_bytes| {
        standing(&Config {
            volume_bytes: 2 << 30,
            keys_max,
            object_bytes: KIB,
            engine_bytes,
            ..configured()
        })
    };
    let past = keyed(1_835_008, ENGINE_BYTES).expect_err("64 keys past the default's most");
    let named = ["volume_bytes", "keys_max", "object_bytes", "engine_bytes"];
    assert_eq!(past.keys, named);
    let asked = "storage: EngineBudgetExceeded { limit: 268435456, used: 0, requested: 303971696 }; the \
        engine budget is `engine_bytes`; ";
    assert!(past.refusal.starts_with(asked), "{}", past.refusal);
    let lifted =
        "needs more than one owner or a larger `engine_bytes`, which the host's memory bounds";
    assert!(past.refusal.contains(lifted), "{}", past.refusal);
    let most = keyed(1_834_944, ENGINE_BYTES).expect("the default's most keys");
    let lane = if cfg!(target_arch = "x86_64") { 8 } else { 0 };
    assert_eq!(most.budgets(), 2_669_626_502 + lane);
    let plan = keyed(1_835_008, 303_971_696).expect("the sizing plans at its charge");
    assert_eq!(plan.storage.engine_budget().limit(), 303_971_696);
    let start = plan.allowance() as u64;
    assert!(start > 1 << 30, "{start}");
    assert_eq!(plan.budgets(), 303_971_696 + (1 << 30) + start);
    let under = keyed(1_835_008, 303_971_695).expect_err("one byte under the charge");
    assert_eq!(under.keys, named);
    let limit =
        "storage: EngineBudgetExceeded { limit: 303971695, used: 0, requested: 303971696 }; ";
    assert!(under.refusal.starts_with(limit), "{}", under.refusal);
    let widest = keyed(1_024, u64::MAX).expect_err("a sum past 64 bits");
    assert_eq!(
        (widest.keys, widest.refusal.as_str()),
        (&["engine_bytes"][..], "the owner's budgets pass their type")
    );
    let wide = keyed(1_024, u64::MAX - (2 << 30)).expect("the widest sum");
    assert_eq!(wide.budgets(), u64::MAX);
}

#[test]
fn the_capture_s_headroom_stands_at_one_gib_under_the_absent_key_the_start_s_allowance_at_its_charges_and_both_follow_the_entries_past_it()
 {
    let present = [
        (1 << 30, KIB, 1_834_944),
        (8 << 30, KIB, 1_834_172),
        (TIB, 4 * KIB, 1_533_878),
        (TIB, super::OBJECT_LIMIT, 1_533_878),
    ];
    let found = present.map(|(volume, object, keys)| {
        let plan = sized(volume, object, keys).expect("the sizing plans");
        let past = sized(volume, object, keys + 1).expect_err("one key more");
        assert!(past.refusal.starts_with(ENGINE), "{}", past.refusal);
        assert_eq!(plan.headroom(), 1 << 30, "{volume} {object}");
        let start = plan.allowance() as u64;
        assert_eq!(plan.budgets(), (1 << 28) + (1 << 30) + start);
        start
    });
    // The start's allowance passes one GiB at these sizings: it holds a full delta region and the coverage's
    // share beside the entries' terms.
    // The figures are those of aarch64. A lane takes 8 bytes more on x86-64, and the margin is taken over them too.
    let lane = if cfg!(target_arch = "x86_64") { 8 } else { 0 };
    let margin = super::TERMS_MARGIN as u64;
    let charged = |start: u64| {
        let terms = start - start / (margin + 1) + lane;
        terms + terms / margin
    };
    assert_eq!(
        found,
        [1_327_343_622, 1_321_282_570, 1_310_886_103, 1_310_886_103].map(charged)
    );
    let small = sized(1 << 30, KIB, 100_000).expect("the sizing plans");
    let flat = (small.allowance(), small.headroom(), small.budgets());
    assert_eq!(flat, (1 << 30, 1 << 30, 2_415_919_104));
    let keyed = |keys_max, engine_bytes| {
        standing(&Config {
            volume_bytes: 128 << 30,
            keys_max,
            object_bytes: KIB,
            engine_bytes,
            ..configured()
        })
    };
    for (keys, engine) in [(8_000_000_u64, 2_u64 << 30), (20_000_000, 4 << 30)] {
        let short = keyed(keys, 1 << 30).expect_err("an engine budget of 1 GiB");
        assert_eq!(short.keys, super::ENGINE, "{keys}");
        let plan = keyed(keys, engine).expect("the sizing plans");
        let entries = keys as usize + 64;
        let (allowance, headroom) = (plan.allowance(), plan.headroom());
        // The startup allowance's upper bound reserves 1 GiB for fixed charges and roughly 1/16 extra for
        // per-entry charges.
        let start = 353 * entries..=375 * entries + (1 << 30);
        assert!(start.contains(&allowance), "{keys}: {allowance}");
        let pass = 188 * entries..=200 * entries + (1 << 20);
        assert!(pass.contains(&headroom), "{keys}: {headroom}");
        assert_eq!(plan.budgets(), engine + (allowance + headroom) as u64);
        let serving = plan.serving(
            Plane(Box::new(fresh_tests::plane())),
            configured().periods,
            hosted(&plan, &Rc::default()),
        );
        let held = serving.capture.map(|(_, headroom, _)| headroom.limit());
        assert_eq!(held, Some(headroom), "{keys}");
    }
}

fn beside_the_attach(
    plan: &Plan,
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    (device, tick): (SimDisk, crate::storage::TickConfig),
) -> usize {
    let mut side = EngineBudget::new(usize::MAX);
    CapturePolicy::new(plan.capture, 0, &mut side).expect("the side list alone");
    let attached = Attached::attach(
        storage,
        arena,
        device,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        plan.depth(),
        tick,
        &mut EngineBudget::new(plan.allowance()),
    );
    let attached = attached.map_err(|(error, _)| error).expect("a cold attach");
    let dataplane = plan.dataplane();
    let peers = dataplane.peers.len();
    let caps = plan.owner(storage).expect("the plan's caps");
    let clients = u16::try_from(peers).unwrap();
    let endpoint = Owner::<'_, '_, '_, _, _, Mux<'_>>::charges(&caps, &attached, clients);
    let endpoint = endpoint.and_then(|charges| charges.total()).unwrap();
    let responses = arena.config().pool(PoolKind::ReadResponse).count as usize;
    let native = 2 * PacketMempool::ARENA_CHARGE
        + PacketMempool::payload_charge(dataplane.descriptors).unwrap()
        + Addressing::charge(peers).unwrap()
        + peers * size_of::<Station>()
        + Burst::<EnaPort<'_>>::charge(responses, peers, dataplane.batch).unwrap();
    arena.config().charge() + native + endpoint + side.used()
}

fn hdd_facts(capacity: u64) -> AttachFacts {
    let facts = facts_sized(HDD_8061, capacity / 512);
    let (name, pci) = (String::new, mapped(DeviceKind::Hdd).pci);
    DeviceAcceptance::form_over(DeviceKind::Hdd, name(), name(), pci, facts, true).0
}

pub(super) fn cold_start_charge(config: &Config, kind: Option<DeviceKind>) -> usize {
    let entry = kind.map(mapped);
    let plan = Plan::of(config, cpus(), entry.as_ref()).expect("the configuration plans");
    let (plan, bytes) = (&plan, config.volume_bytes);
    let arena = arena_of(plan);
    let device = || {
        let facts = match kind {
            Some(DeviceKind::Hdd) => hdd_facts(bytes),
            _ => facts_for(bytes, 262_144),
        };
        let sim = SimConfig {
            seed: 7,
            capacity: bytes,
            queue_depth: plan.spdk().queue_depth,
            max_transfer: 262_144,
            form: StatusForm::Kernel,
            mode: Mode::Direct,
            script: SCRIPT,
        };
        sim_attached(sim, media(bytes), facts).0
    };
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    let (disk, clock, depth) = (device(), ScriptedClock::trusted(), plan.depth());
    let (authority, tick) = (ServingAuthority::fixture(), plan.tick());
    let cold = Attached::attach_charge(&storage, &arena, &disk, &*clock, &authority, depth, tick);
    cold.unwrap() + beside_the_attach(plan, &storage, &arena, (device(), tick))
}

#[test]
fn a_warm_attach_past_the_default_s_keys_fits_the_plan_s_allowance_beside_the_start_s_other_charges()
 {
    let _memory = holding_mib(740);
    let bytes = 64_u64 << 30;
    let rows = [
        (None, 100_000_u64, 1_u64 << 30, false),
        (None, 1_880_000, 1 << 30, true),
        (None, 2_050_000, 1 << 30, true),
        (Some(DeviceKind::Nvme), 2_050_000, 1 << 30, true),
        (None, 8_000_000, 2 << 30, true),
    ];
    for (kind, keys, engine, past) in rows {
        let config = Config {
            volume_bytes: bytes,
            keys_max: keys,
            object_bytes: KIB,
            engine_bytes: engine,
            ..configured()
        };
        let entry = kind.map(mapped);
        let plan = Plan::of(&config, cpus(), entry.as_ref()).expect("the sizing plans");
        let layout = plan.layout();
        let journal = four_suffixes(delta_blocks(&layout));
        let arena = arena_of(&plan);
        let device = || {
            let (queue_depth, max_transfer, facts) = match kind {
                None => (16, 262_144, facts_for(bytes, 262_144)),
                Some(_) => (192, 131_072, nvme_facts(bytes)),
            };
            let sim = SimConfig {
                seed: 7,
                capacity: bytes,
                queue_depth,
                max_transfer,
                form: StatusForm::Kernel,
                mode: Mode::Direct,
                script: SCRIPT,
            };
            sim_attached(sim, media(bytes), facts).0
        };
        let warm = || {
            let authority = ServingAuthority::fixture();
            let session = authority.session();
            let record = ShardRecord {
                shard: session.shard(),
                generation: session.generation(),
                checkpoint: Some(NamedCheckpoint {
                    units: layout.slot_units,
                    ..NamedCheckpoint::default()
                }),
                ancestry: Ancestry::new(&journal).unwrap(),
                ..fresh_tests::shard_record(0)
            };
            let source = WarmSource::new(&record, layout, session, &fenced(&[])).unwrap();
            carrying(authority, source)
        };
        let (full, cold, beside) = {
            let storage = plan.storage(TestPlatform::heap(4096));
            let storage = storage.expect("the storage initializes");
            let (disk, clock) = (device(), ScriptedClock::trusted());
            let charge = |authority: &ServingAuthority| {
                let depth = plan.depth();
                Attached::attach_charge(&storage, &arena, &disk, &*clock, authority, depth, TICK)
                    .unwrap()
            };
            let (full, cold) = (charge(&warm()), charge(&ServingAuthority::fixture()));
            let beside = beside_the_attach(&plan, &storage, &arena, (device(), TICK));
            (full, cold, beside)
        };
        let allowance = plan.allowance();
        assert!(
            full + beside <= allowance,
            "{kind:?} {keys}: {full} + {beside} of {allowance}"
        );
        assert_eq!(
            BUDGET < full + beside,
            past,
            "{kind:?} {keys}: {full} + {beside}"
        );
        let started = |budget: usize| {
            let storage = plan.storage(TestPlatform::heap(4096));
            let storage = storage.expect("the storage of a start");
            let mut left = EngineBudget::new(budget - beside);
            let (clock, depth) = (ScriptedClock::trusted(), plan.depth());
            let volume = Attached::attach(
                &storage,
                &arena,
                device(),
                clock,
                warm(),
                depth,
                TICK,
                &mut left,
            );
            volume
                .map_err(|(error, _)| error)
                .expect("the start attaches");
            left.used()
        };
        assert_eq!(started(allowance), full, "{kind:?} {keys}: the warm plan");
        if past {
            assert_eq!(
                started(BUDGET),
                cold,
                "{kind:?} {keys}: the cold plan under 1 GiB"
            );
        }
    }
}

#[test]
fn the_start_s_allowance_is_the_warm_terms_over_the_arena_s_own_charge_and_grows_with_it() {
    let keyed = |volume_bytes, keys_max, engine_bytes| {
        planned(&Config {
            volume_bytes,
            keys_max,
            object_bytes: KIB,
            engine_bytes,
            ..configured()
        })
    };
    let grown = 768 << 20;
    let rows = [
        (8_u64 << 30, 4_096, ENGINE_BYTES, false),
        (64 << 30, 8_000_000, 2 << 30, true),
    ];
    for (bytes, keys, engine, past) in rows {
        let plan = keyed(bytes, keys, engine).expect("the sizing plans");
        let layout = plan.layout();
        let volume = plan.storage.volume();
        let payload = bytes as usize / IO_UNIT - layout.units as usize;
        let guard = volume.recovery.input_bytes;
        let mut side = EngineBudget::new(usize::MAX);
        CapturePolicy::new(plan.capture, 0, &mut side).expect("the side list alone");
        let arena = plan.dataplane().arena.validate();
        let backing = arena.expect("the arena validates").charge();
        assert!(backing >= 19 * (2 << 20), "{backing}");
        let terms = |backing| {
            let fixed = (side.used(), backing, plan.place_bytes(), queue_bytes(&plan));
            super::warm_terms(&layout, payload, guard, 262_144, fixed, false).expect("the terms")
        };
        assert_eq!(plan.allowance(), terms(backing).max(BUDGET), "{keys}");
        assert_eq!(BUDGET < terms(backing), past, "{keys}");
        assert_eq!(
            terms(backing + grown) - terms(backing),
            grown + grown / 32,
            "{keys}"
        );
        assert!(BUDGET < terms(backing + grown), "{keys}");
    }
}

#[test]
fn the_start_s_budget_holds_a_coverage_of_the_stated_entries_beside_a_plan_at_the_engine_budget_and_none_of_one_more()
 {
    let largest = [
        (1 << 30, KIB, 1_834_944),
        (TIB, 4 * KIB, 1_533_878),
        (TIB, super::OBJECT_LIMIT, 1_533_878),
    ];
    let empty = crate::storage::volume_fixture::fenced(&[]);
    let copy = |entries| empty.successor_bytes(entries, false);
    let page_len = crate::storage::page_coverage::page_len;
    assert_eq!(page_len(0), 19);
    assert!(page_len(1_364) <= 65_536 && 65_536 < page_len(1_365));
    for (volume, object, keys) in largest {
        let plan = sized(volume, object, keys).expect("the sizing plans");
        assert!(
            sized(volume, object, keys + 1).is_err(),
            "{volume} {object}"
        );
        let layout = plan.layout();
        let (entries, blocks) = (layout.entries as usize, delta_blocks(&layout));
        let limits = LoadLimits {
            payload_start: 0,
            payload_end: (volume / IO_UNIT as u64)
                .checked_sub(layout.units)
                .expect("the layout fits the volume"),
            reserve_units: 1,
            slot_count: entries,
            n_max: entries,
            record_chunk_len: 8192,
            extents: 1,
            tails: false,
        };
        let named = NamedCheckpoint {
            units: layout.slot_units,
            ..NamedCheckpoint::default()
        };
        let full = Suffix {
            session: 1,
            start: 0,
            certified: blocks,
            end: blocks,
        };
        let read =
            SlotReader::estimate(&layout, (named, 0, &[full][..]), (&limits, 1), (262_144, 2));
        let read = read.expect("an estimate inside its type");
        let chain = four_suffixes(blocks);
        let chained =
            SlotReader::estimate(&layout, (named, 0, &chain[..]), (&limits, 1), (262_144, 2));
        let chained = chained.expect("an estimate inside its type");
        let guard = super::recovery(
            cpus(),
            entries,
            limits.payload_end as usize,
            (262_144, 64 << 20),
            1,
        );
        let guard = guard.expect("the plan's own guard").input_bytes;
        let mut side = EngineBudget::new(BUDGET);
        CapturePolicy::new(plan.capture, 0, &mut side).expect("the plan's side list alone");
        let sum = read + entries * WARM_ATTACH_BYTES_AN_ENTRY + 2 * guard + side.used();
        let room = plan.allowance().checked_sub(sum);
        let room = room.expect("the summed terms fit the start's budget");
        assert!(
            copy(START_COVERAGE_ENTRIES) <= room && room < copy(START_COVERAGE_ENTRIES + 1),
            "{volume} {object}: {room} bytes beside {sum}"
        );
        let at_the_limit = plan
            .allowance()
            .checked_sub(sum - 2 * guard + 2 * (1 << 26));
        at_the_limit.expect("the terms fit with both guards at 64 MiB");
        let four = plan.allowance().checked_sub(sum - read + chained);
        four.expect("the terms fit with four suffixes behind one cut over the region");
    }
    assert_eq!(
        copy(START_COVERAGE_ENTRIES + 1) - copy(0),
        2 * (copy(START_COVERAGE_ENTRIES) - copy(0))
    );
}

/// Runs `arm` over each of `arms` on a thread of its own, at the pace of uploads that the case holds. The arms build all
/// they touch, so none waits for another. A panic of an arm ends the case with that panic.
fn on_threads<T: Send, R: Send, const N: usize>(
    arms: [T; N],
    arm: impl Fn(T) -> R + Sync,
) -> [R; N] {
    let asked_twice = ASKED_TWICE.get();
    std::thread::scope(|scope| {
        let arm = &arm;
        let started = arms.map(|over| {
            scope.spawn(move || {
                ASKED_TWICE.set(asked_twice);
                arm(over)
            })
        });
        started.map(|arm| (arm.join()).unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    })
}

/// The memory that the large cases of one test process share. When one test holds all of `SHARED_MIB`, the lane's other three
/// threads can each run a case below 240 MiB, keeping their combined usage with the large test below the process limit of
/// 4,096 MiB.
const SHARED_MIB: u32 = 3_000;

/// Waits until `mib` of [`SHARED_MIB`] stand free and takes them until the returned value drops. A case names its own
/// peak, read alone in a process and rounded up, and binds the value ahead of all it builds. The drop then finds the
/// case's memory freed and has the allocator return it, which would otherwise keep up to a gigabyte for later cases.
pub(crate) fn holding_mib(mib: u32) -> SharedMemory {
    static OUT: (Mutex<u32>, Condvar) = (Mutex::new(0), Condvar::new());
    assert!(mib <= SHARED_MIB, "{mib} MiB never stand free");
    return_freed_memory();
    let out = (OUT.0.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out = (OUT.1.wait_while(out, |out| *out + mib > SHARED_MIB))
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *out += mib;
    SharedMemory { out: &OUT, mib }
}

/// Has the allocator return the pages that it keeps of freed blocks, those of the cases before this one among them. From its
/// first call on, a block of 8 MiB and more goes back as it is freed: the allocator otherwise keeps blocks of up to 32 MiB.
fn return_freed_memory() {
    #[cfg(target_env = "gnu")]
    // SAFETY: the calls take integers and move no block that a thread holds.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 8 << 20);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 16 << 20);
        libc::malloc_trim(0);
    }
}

pub(crate) struct SharedMemory {
    out: &'static (Mutex<u32>, Condvar),
    mib: u32,
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        return_freed_memory();
        *(self.out.0.lock()).unwrap_or_else(std::sync::PoisonError::into_inner) -= self.mib;
        self.out.1.notify_all();
    }
}

#[path = "outside_used_media_tests.rs"]
mod outside_used_media;

#[path = "plan_lay_tests.rs"]
mod lay;

#[path = "plan_age_tests.rs"]
mod age;

#[path = "plan_first_pass_tests.rs"]
mod first_pass;

#[path = "plan_recorded_region_tests.rs"]
mod recorded_region;

#[path = "plan_new_volume_tests.rs"]
mod new_volume;

#[path = "plan_pace_tests.rs"]
mod pace;

#[path = "plan_four_sizes_tests.rs"]
mod four_sizes;

#[path = "plan_spread_tests.rs"]
mod spread;

#[path = "plan_run_tests.rs"]
mod runs;

#[path = "plan_turned_tests.rs"]
mod turned;

#[path = "plan_limit_tests.rs"]
mod limit;

#[path = "plan_refill_tests.rs"]
mod refill;

#[test]
fn an_owner_from_the_plan_whose_pass_outlasts_the_cap_rolls_twice_over_one_pass() {
    let _pace = BlockAChange::held();
    use crate::failover::planned::ExitKind;
    use crate::failover::report::Resume;
    use crate::failover::takeover::tests::designate;
    use crate::host::duties::roll_tests::{reset, resumed_reason, started_kind, starts};

    const RESIDENTS: u64 = 5_200;
    const MARGIN: u64 = 1_024;
    const CHANGES: u64 = 16_387 - MARGIN;
    const SLOW: u64 = 51_000;
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 5_400,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let serving = plan.serving(
        Plane(Box::new(fresh_tests::plane())),
        config.periods,
        hosted(&plan, &Rc::default()),
    );
    let cap_us = serving.roll.map(|(cap, _)| cap.cap_us());
    assert_eq!(cap_us, Some(10_000_000));
    assert_eq!(2 * SLOW * ROUND_US, 10_200_000);
    assert_eq!(plan.suffix.margin, MARGIN);
    assert_eq!(delta_blocks(&plan.layout()) - MARGIN, CHANGES);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    designate(&volume.store, Host::new(9));
    let key = |n: u64| {
        let mut key = [0x4B_u8; 32];
        key[..8].copy_from_slice(&n.to_le_bytes());
        key
    };
    let object = vec![0x5A_u8; 512];
    let (mut published, mut rolls, mut passes) = (0_u64, Vec::new(), Vec::new());
    while published < RESIDENTS {
        reset();
        let most = match rolls.is_empty() {
            true => CHANGES,
            false => CHANGES - MARGIN,
        };
        let slow = published + most >= RESIDENTS;
        let (mut upload, mut open, mut taken) = (None, false, 0_u64);
        let mut resumed = None;
        let script = &mut |round: &mut Round<'_, '_>| {
            round.write_journal_once();
            resumed = resumed.or(resumed_reason());
            if slow && starts() > 0 {
                round.pace.set(SLOW);
            }
            open = open || matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true));
            if !open || taken == most {
                return;
            }
            let named = (key(published % RESIDENTS), published / RESIDENTS);
            let client = &mut round.clients[0];
            match put_for(client, &mut upload, named, (&object, 600_000), round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => (published, taken) = (published + 1, taken + 1),
                Some(other) => panic!("a PUT ended {other:?} behind {published} publications"),
            }
        };
        let role = if rolls.is_empty() {
            Role::Fresh
        } else {
            Role::Restart
        };
        let (exit, _) = tenure_by_margin(&plan, config.volume_bytes, (role, &volume), 1, script);
        assert_eq!(exit, Exit::Rerun(Rerun::Planned), "tenure {}", rolls.len());
        rolls.push((starts(), started_kind(), resumed));
        passes.push(volume.shard().checkpoint);
    }
    let last = Some(ExitKind::Roll { publish: false });
    let twice = (2, last, Some(Resume::Deadline));
    assert_eq!(rolls, [twice], "the rolls");
    let sessions: Vec<_> = passes.iter().flatten().map(|named| named.session).collect();
    assert!(sessions.windows(2).all(|pair| pair[0] < pair[1]) && sessions.len() == 1);
    let passes: Vec<_> = (passes.iter().flatten())
        .map(|named| (named.capture, named.units))
        .collect();
    let units = [(2, 128)];
    assert_eq!(passes, units, "the checkpoints");
}

fn four_suffixes(blocks: u64) -> [Suffix; 4] {
    let quarter = blocks / 4;
    [1_u64, 2, 3, 4].map(|session| {
        let start = (session - 1) * quarter;
        let end = match session {
            4 => blocks,
            _ => start + quarter,
        };
        Suffix {
            session,
            start,
            certified: end,
            end,
        }
    })
}

#[test]
fn a_pass_over_the_plan_s_largest_slot_ends_inside_the_capture_ceiling_at_one_millisecond_a_command()
 {
    let _memory = holding_mib(540);
    const PACE: u64 = 10;
    const UNITS: u32 = 44_758;
    const COMMAND: u32 = 262_144;
    assert_eq!(PACE * ROUND_US, 1_000, "premise: 1 ms a command");
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 30,
        keys_max: 1_834_944,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let layout = plan.layout();
    let (entries, slot_units) = (layout.entries, layout.slot_units);
    assert_eq!((entries, slot_units), (1_835_008, UNITS), "premise");
    assert!(
        planned(&Config {
            keys_max: config.keys_max + 1,
            ..config.clone()
        })
        .is_err()
    );
    let volume = Volume::fresh(&plan, config.volume_bytes);
    WHOLE_SLOT.set(Some((UNITS, SlotRun::default())));
    let (mut writes, mut reads) = (Vec::new(), Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        round.pace.set(PACE);
        let given = WHOLE_SLOT.get().and_then(|(_, run)| run.given);
        if let Some((_, slot, units)) = given {
            let first = layout.prefix_unit(slot, 0).expect("the slot's first unit");
            let start = first * IO_UNIT as u64;
            let slot = start..start + u64::from(units) * IO_UNIT as u64;
            for event in &round.control.capture().events {
                match *event {
                    Captured::Submitted {
                        operation: Operation::Write,
                        device,
                        ..
                    } if slot.contains(&device.start()) => writes.push(device.byte_len()),
                    Captured::Submitted {
                        operation: Operation::Read,
                        device,
                        ..
                    } if slot.contains(&device.start()) => reads.push(device.byte_len()),
                    _ => {}
                }
            }
        }
        round.control.clear_capture();
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    let (_, run) = WHOLE_SLOT.take().expect("the case set the slot's units");
    assert_eq!(exit, Exit::Stopped, "{run:?}");
    let started = run.started_us.expect("the pass started");
    let (proved, verified) = run.proved.expect("the pass reached its proof");
    let ceiling_us = super::CAPTURE_CEILING_NS / 1_000;
    assert!(
        proved - started <= ceiling_us,
        "the pass took {} us of the ceiling's {ceiling_us}: {} writes and {} reads",
        proved - started,
        writes.len(),
        reads.len()
    );
    assert!(verified, "every unit read back equal");
    let commands = UNITS.div_ceil(COMMAND / IO_UNIT as u32) as usize;
    assert_eq!((commands, writes.len(), reads.len()), (700, 700, 700));
    let bytes = |commands: &[u32]| commands.iter().map(|&len| u64::from(len)).sum::<u64>();
    let slot_bytes = u64::from(UNITS) * IO_UNIT as u64;
    assert_eq!((bytes(&writes), bytes(&reads)), (slot_bytes, slot_bytes));
    let longest = (writes.iter().max().copied(), reads.iter().max().copied());
    assert_eq!(longest, (Some(COMMAND), Some(COMMAND)));
}

#[derive(Debug, Clone, Copy, Default)]
struct Rested {
    installed: u64,
    kept: u64,
    longest: u64,
    members: usize,
    evicted: u64,
    placed: u64,
    blocks: u64,
    met: Option<u64>,
    published: u32,
    open: u64,
    ended: (u64, u64),
    served: u32,
}

#[derive(Clone, Copy)]
struct BehindRest {
    idle: u64,
    body: usize,
    puts: u32,
    read_back: bool,
}

fn rested(fill: &[u32]) -> Vec<Rested> {
    let behind = BehindRest {
        idle: 40_000,
        body: 1024,
        puts: 3,
        read_back: false,
    };
    rested_behind(fill, behind)
}

/// The tenures that lay the volume load as a build ahead of the order in parts did, and those that rest load as this
/// build does. Loads by place gather the free units: laid by them, this volume's longest free run was 516 units.
fn rested_behind(fill: &[u32], requests: BehindRest) -> Vec<Rested> {
    const STREAMS: usize = 8;
    const RUN_WAIT: u64 = 400_000;
    let (payload, keys) = (8192_u64, 16384_u32);
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: u64::from(keys),
        volume_bytes,
        ..configured()
    };
    let prefix = planned(&sized(1 << 30))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + payload) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; LARGEST];
    let body = |units: u32| match units {
        1 => 1024,
        units => (units as usize - 1) * IO_UNIT - 64,
    };
    let mut stream = SplitMix64::new(14);
    let mut rests = Vec::new();
    for turn in 0..STREAMS + 3 {
        let idle = turn > STREAMS;
        UNPLACED.set(!idle);
        let before = last_suffix(&volume);
        let (mut rounds, mut open, mut refused) = (0_u64, false, 0_u32);
        let (mut fetch, mut upload, mut cut) = (None, None, None::<Volume>);
        let (mut reading, mut putting, mut rest) = (None::<u32>, None::<u32>, 0_u32);
        let mut filled = if turn == STREAMS { 0 } else { fill.len() };
        let (mut seen, mut start, mut read) = (false, None::<u64>, false);
        let (mut behind, mut published) = (0_u32, 0_u32);
        let (mut got, mut waited) = (0_u32, 0_u64);
        let mut opened = None::<u64>;
        let mut rested = Rested::default();
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if !open && rounds % 50 == 0 {
                let last = last_suffix(&volume);
                open = last.is_some() && last != before;
            }
            if !open && rounds == CEILING_ROUNDS + if idle { 100_000 } else { 1_000 } {
                round.stop.store(true, Ordering::Relaxed);
            }
            let head = |round: &Round<'_, '_>| round.storage.with_suffix(|log| log.head()).ok();
            if idle && cut.is_none() {
                let domain = round.storage.domain_report().expect("a live storage");
                if !seen {
                    rested.installed = round.installed;
                    (rested.kept, rested.longest) = (domain.kept_run, domain.longest_run);
                    rested.members = domain.members;
                    seen = true;
                }
                if start.is_none() {
                    start = head(round).filter(|head| *head > 0);
                }
                if rested.met.is_none() && domain.longest_run >= domain.kept_run {
                    rested.met = Some(rounds);
                }
                if !open {
                    return;
                }
                let at = *opened.get_or_insert(rounds);
                rested.open = at;
                if rounds < at + requests.idle {
                    return;
                }
                if !read {
                    let totals = round.storage.maintain_totals();
                    (rested.evicted, rested.placed) = (totals.evicted, totals.placed);
                    rested.blocks = head(round)
                        .zip(start)
                        .map_or(0, |(head, start)| head - start);
                    read = true;
                }
                if behind < requests.puts {
                    let key = (turning_key(1 << 21 | behind), 0);
                    let client = &mut round.clients[0];
                    let body = &object[..requests.body];
                    if let Some(outcome) = put(client, &mut upload, key, body, round.now).0 {
                        rested.published += u32::from(outcome == UploadOutcome::Published);
                        behind += 1;
                    }
                    return;
                }
                if requests.read_back {
                    let forming = domain.longest_run < domain.kept_run || !journal_at_rest(round);
                    if forming && waited < RUN_WAIT {
                        waited += 1;
                        return;
                    }
                    if got < requests.puts {
                        let key = turning_key(1 << 21 | got);
                        let client = &mut round.clients[0];
                        if let Some((outcome, _)) = get(client, &mut fetch, key, round.now) {
                            rested.served += u32::from(outcome == Fetched::Complete);
                            got += 1;
                        }
                        return;
                    }
                }
                if journal_at_rest(round) {
                    let totals = round.storage.maintain_totals();
                    rested.ended = (totals.evicted, totals.placed);
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            if !open || cut.is_some() {
                return;
            }
            if refused == 2 || published == 1_027 {
                if journal_at_rest(round) {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            if rest > 0 {
                rest -= 1;
                return;
            }
            let client = &mut round.clients[0];
            if filled < fill.len() {
                let units = fill[filled];
                let key = (turning_key(1 << 20 | filled as u32), 0);
                match put(client, &mut upload, key, &object[..body(units)], round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => {
                        (filled, published) = (filled + 1, published + 1)
                    }
                    Some(other) => {
                        panic!("a PUT of {units} units ahead of the stream ended {other:?}")
                    }
                }
                return;
            }
            if let Some(index) = putting {
                let key = (turning_key(index), 0);
                match put(client, &mut upload, key, &object[..1024], round.now).0 {
                    None => return,
                    Some(UploadOutcome::Failed(Status::ObjectPressure)) => {
                        (refused, rest) = (refused + 1, 600);
                        return;
                    }
                    Some(UploadOutcome::Published) => published += 1,
                    Some(UploadOutcome::Failed(Status::StoragePressure)) => {}
                    Some(other) => panic!("a PUT of tenure {turn} ended {other:?}"),
                }
                (refused, putting) = (0, None);
                return;
            }
            let index = *reading.get_or_insert_with(|| drawn_key(&mut stream, keys));
            let hit = match get(client, &mut fetch, turning_key(index), round.now) {
                None => return,
                Some((Fetched::Complete, _)) => true,
                Some((Fetched::Missing, _)) => false,
                Some((other, _)) => panic!("a GET of tenure {turn} ended {other:?}"),
            };
            reading = None;
            putting = (!hit).then_some(index);
        };
        let role = match turn {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        tenure(
            &plan,
            config.volume_bytes,
            (role, &volume),
            (1, true),
            script,
        );
        volume = cut.expect("the tenure ended at its journal's bound or behind its rest");
        if idle {
            rests.push(rested);
        }
    }
    rests
}

fn one_window_a_restart(fill: &[u32]) {
    let rests = rested(fill);
    let [first, second] = rests[..] else {
        panic!("two tenures with no request: {rests:?}");
    };
    assert!(
        first.kept == 63 && first.longest < 63,
        "premise: loads of an earlier build, which order no part by place (`UNPLACED`), left the free units apart, so \
         this load keeps the run of its 63-unit resident over a longest free run that is shorter: {first:?}"
    );
    let window = first.kept - first.longest;
    assert!(
        first.met.is_some() && (1..=window).contains(&first.evicted),
        "a tenure with no request evicts at the most the {window} residents of one window: {first:?}"
    );
    assert!(
        first.placed == first.evicted && first.blocks <= first.evicted,
        "each victim is the window's and the journal holds a block a victim at the most: {first:?}"
    );
    assert_eq!(first.published, 3, "three PUTs behind the rest: {first:?}");
    assert!(
        second.longest >= second.kept && second.evicted == 0 && second.blocks == 0,
        "the next restart finds the run and evicts none: {second:?}"
    );
    assert_eq!(second.published, 3, "{second:?}");
}

#[test]
fn a_restart_with_no_request_evicts_one_window_behind_thirty_four_objects_of_twenty_units() {
    let mut fill = vec![63; 5];
    fill.extend([20; 34]);
    one_window_a_restart(&fill);
}

#[test]
fn a_restart_with_no_request_evicts_one_window_behind_a_hundred_and_thirty_six_objects_of_five_units()
 {
    let mut fill = vec![63; 5];
    fill.extend([5; 136]);
    one_window_a_restart(&fill);
}

#[test]
fn a_restart_with_no_request_evicts_one_window_behind_ten_objects_of_sixty_two_units() {
    let mut fill = vec![63; 5];
    fill.extend([62; 10]);
    one_window_a_restart(&fill);
}

#[test]
fn a_put_at_the_cap_as_the_first_request_behind_a_restart_is_published_and_read_back() {
    let mut fill = vec![63; 5];
    fill.extend([20; 34]);
    let first_request = BehindRest {
        idle: 0,
        body: LARGEST,
        puts: 1,
        read_back: true,
    };
    let rests = rested_behind(&fill, first_request);
    let [first, second] = rests[..] else {
        panic!("two tenures of one PUT: {rests:?}");
    };
    assert!(
        first.kept == 63 && first.longest < 63,
        "premise: loads of an earlier build, which order no part by place (`UNPLACED`), left the free units apart, so \
         this load keeps the run of its 63-unit resident over a longest free run that is shorter: {first:?}"
    );
    let window = first.kept - first.longest;
    assert!(
        first.met.is_some_and(|met| met <= first.open),
        "premise: the run stands at the round that sends the PUT: {first:?}"
    );
    assert!(
        (1..=window).contains(&first.evicted) && first.placed == first.evicted,
        "ahead of the PUT the tenure evicts at the most the {window} residents of one window: {first:?}"
    );
    assert_eq!(
        (first.published, first.served),
        (1, 1),
        "the PUT of 253,888 bytes is published at its first try and read back whole: {first:?}"
    );
    let (evicted, placed) = first.ended;
    assert!(
        placed - first.placed <= 63 && evicted - placed <= 63,
        "behind the PUT the tenure forms the run again from one window, 63 residents at the most, and \
         evicts a resident at the most for each unit the PUT took under the low mark: {first:?}"
    );
    assert!(
        second.longest >= second.kept && second.evicted == 0,
        "the next restart finds the run and evicts none ahead of its PUT: {second:?}"
    );
    assert_eq!(
        (second.published, second.served),
        (1, 1),
        "a PUT of 253,888 bytes over the same key is published and read back whole: {second:?}"
    );
    assert!(
        second.ended.0 <= 63,
        "the replaced object's units return, and the tenure evicts one window at the most: {second:?}"
    );
}

/// The objects of the pool, the residents that each fill took, the refusals, whether each fill is found at the end, and
/// the most units that the pool stood short.
type Fills = (usize, Vec<u64>, u32, Vec<bool>, u64);

/// `seed` selects the key set for the same pool and fill workload.
fn fills_behind_the_pool(bodies: &[usize], seed: u64) -> Fills {
    let (behind, _) = pool_behind_its_fills(bodies, seed, false);
    behind
}

/// [`fills_behind_the_pool`], and where `whole` is set, whether each object of the pool is found behind the fills, in
/// the order in which the pool was written.
fn pool_behind_its_fills(bodies: &[usize], seed: u64, whole: bool) -> (Fills, Vec<bool>) {
    // A clock that stands gives every object of a tenure one reading, which a load takes for one age.
    CLOCK.set(Some(0));
    let seeded = |index: u32| {
        let mut key = turning_key(index);
        key[8..16].copy_from_slice(&seed.to_le_bytes());
        key
    };
    let payload = 8192_u64;
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: payload,
        volume_bytes,
        ..configured()
    };
    let prefix = planned(&sized(1 << 30))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + payload) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; LARGEST];
    let (mut pool, mut taken, mut refusals) = (0, Vec::new(), 0_u32);
    let (mut loaded, mut next) = (false, 0_u32);
    let (mut found, mut fetch) = (Vec::new(), None);
    let mut shortest = 0_u64;
    for turn in 0.. {
        let filling = loaded;
        let before = last_suffix(&volume);
        let (mut rounds, mut open, mut refused) = (0_u64, false, 0_u32);
        let mut published = 0_u32;
        let (mut upload, mut cut) = (None, None::<Volume>);
        let (mut rest, mut settled) = (0_u32, None::<u64>);
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if cut.is_some() {
                return;
            }
            if !open && rounds % 50 == 0 {
                let last = last_suffix(&volume);
                open = last.is_some() && last != before;
            }
            open = open || (filling && round.storage.with_suffix(|log| log.is_open()) == Ok(true));
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !open {
                return;
            }
            if rest > 0 {
                rest -= 1;
                return;
            }
            let domain = round.storage.domain_report().expect("a live storage");
            let client = &mut round.clients[0];
            if !filling {
                if upload.is_none() && domain.free_units <= domain.low_units + 2 {
                    (loaded, pool) = (true, domain.members);
                }
                if loaded || refused == 2 || published == 1_027 {
                    if journal_at_rest(round) {
                        round.control.cut(7);
                        cut = Some(volume.copied());
                        round.stop.store(true, Ordering::Relaxed);
                    }
                    return;
                }
                let key = (seeded(next), 0);
                match put(client, &mut upload, key, &object[..1024], round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => {
                        (next, refused, published) = (next + 1, 0, published + 1);
                    }
                    Some(UploadOutcome::Failed(Status::ObjectPressure)) => {
                        (refused, rest) = (refused + 1, 600);
                    }
                    Some(other) => panic!("a PUT of the pool ended {other:?}"),
                }
                return;
            }
            let evicted = round.storage.maintain_totals().evicted;
            if rounds >= 300_000 {
                taken.push(evicted);
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            if let Some(at) = settled {
                if rounds == at + 3_000 {
                    taken.push(evicted);
                }
                if rounds < at + 3_000 {
                    return;
                }
                let pool = if whole { next as usize } else { 0 };
                if found.len() == bodies.len() + pool {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                    return;
                }
                let key = match found.len().checked_sub(bodies.len()) {
                    None => seeded(1 << 20 | (found.len() as u32 + 1)),
                    Some(written) => seeded(written as u32),
                };
                match get(&mut round.clients[0], &mut fetch, key, round.now) {
                    None => {}
                    Some((Fetched::Complete, _)) => found.push(true),
                    Some((Fetched::Missing, _)) => found.push(false),
                    Some((other, _)) => panic!("a GET behind the fills ended {other:?}"),
                }
                return;
            }
            if upload.is_none() {
                if taken.len() == bodies.len() {
                    settled = Some(rounds);
                    return;
                }
                let counted = (domain.free_units).saturating_sub(domain.escrow_units);
                let short = (domain.low_units).saturating_sub(counted + domain.in_flight_units);
                shortest = shortest.max(short);
                taken.push(evicted);
            }
            let key = (seeded(1 << 20 | taken.len() as u32), 0);
            let body = &object[..bodies[taken.len() - 1]];
            match put(client, &mut upload, key, body, round.now).0 {
                None | Some(UploadOutcome::Published) => {}
                Some(UploadOutcome::Failed(Status::StoragePressure)) => {
                    taken.pop();
                    (refusals, rest) = (refusals + 1, 100);
                }
                Some(other) => panic!("fill {} behind the pool ended {other:?}", taken.len()),
            }
        };
        let role = match turn {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        tenure_by_margin(&plan, config.volume_bytes, (role, &volume), 1, script);
        volume =
            cut.expect("the tenure ended at its journal's bound, at its pool or behind its fills");
        if filling {
            break;
        }
    }
    CLOCK.set(None);
    let each = taken.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let stands = found.split_off(bodies.len());
    ((pool, each, refusals, found, shortest), stands)
}

/// Tenures that start warm one behind the other write a pool of one-unit objects that no GET reads, and the last takes
/// 400 more. Each PUT gives up the oldest object, as it would have with no restart.
#[test]
fn behind_warm_restarts_the_objects_that_leave_for_400_puts_are_the_oldest_of_the_pool() {
    let bodies = [1024; 400];
    let ((pool, _, refusals, found, _), stands) = pool_behind_its_fills(&bodies, 0, true);
    assert!(
        pool >= 7_176 && refusals == 0 && found.iter().all(|found| *found),
        "premise: 400 PUTs behind a restart over a pool of {pool} objects are found: {refusals} refusals"
    );
    let gone: Vec<_> = (0..stands.len()).filter(|&at| !stands[at]).collect();
    assert!(gone.len() >= 300, "premise: {} objects left", gone.len());
    let newest = gone.last().copied();
    assert!(
        newest < Some(gone.len() + pool / 100),
        "{} objects of the {} written left, and the newest of them was the {newest:?}th written. A load that links its \
         members by slot gives up objects of every age",
        gone.len(),
        stands.len()
    );
}

#[test]
fn a_fill_at_the_cap_over_a_pool_of_one_unit_objects_takes_two_runs_of_residents_at_the_most() {
    let (pool, each, refusals, ..) = fills_behind_the_pool(&[LARGEST; 22], 0);
    assert!(
        each.iter().all(|taken| *taken <= 126),
        "each fill takes at the most the 63 residents that bring the free units back to the mark and the 63 \
         of the window that makes its run again: {each:?} of {pool}, {refusals} refusals"
    );
    assert!(
        pool >= 7_176 && each.len() == 22,
        "premise: twenty-two fills at the cap in a warm tenure over a pool of {pool} one-unit objects, whose \
         1,016 free units hold sixteen of them: {each:?}"
    );
}

type Beside = (Vec<Fetched>, [Option<UploadOutcome>; 2]);

fn gets_and_two_puts_of_one_client(
    config: &Config,
    (asked, slots): (usize, u32),
) -> (Option<Beside>, usize, Beside) {
    SLOTS.set(Some(slots));
    let plan = planned(config).expect("the configuration plans");
    let peers = config.clients.len();
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let hit = vec![0x5A_u8; 4_000];
    let fills = [vec![0xA5_u8; 4_000], vec![0xC3_u8; 4_000]];
    let (mut seeded, mut seed) = (None, None);
    let mut fetches: Vec<Option<(RequestId, Vec<u8>)>> = vec![None; asked];
    let mut gets: Vec<Option<(Fetched, Vec<u8>)>> = vec![None; asked];
    let (mut uploads, mut puts): ([Upload; 2], [Option<UploadOutcome>; 2]) = Default::default();
    let (mut held, mut beside) = (0_u64, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let client = &mut round.clients[0];
        if seeded.is_none() {
            seeded = put(client, &mut seed, (object_key(1), 0), &hit, round.now).0;
            return;
        }
        round.pace.set(u64::MAX);
        for (get, fetch) in gets.iter_mut().zip(&mut fetches) {
            if get.is_none() {
                *get = self::get(client, fetch, object_key(1), round.now);
            }
        }
        for (at, fill) in fills.iter().enumerate() {
            if puts[at].is_none() {
                let key = (object_key(2 + at as u8), 0);
                puts[at] = put(client, &mut uploads[at], key, fill, round.now).0;
            }
        }
        held += 1;
        if held == 300 {
            let ended: Vec<_> = (gets.iter().flatten()).map(|(end, _)| *end).collect();
            beside = Some((ended, puts));
        }
        if held >= 300 {
            round.pace.set(1);
        }
        if gets.iter().all(Option::is_some) && puts.iter().all(Option::is_some) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (peers, false), script);
    assert_eq!(exit, Exit::Stopped);
    let complete = gets.iter().flatten();
    let complete = complete.filter(|got| **got == (Fetched::Complete, hit.clone()));
    let ends = gets.iter().flatten().map(|(end, _)| *end).collect();
    (beside, complete.count(), (ends, puts))
}

#[test]
fn a_client_s_gets_fill_its_own_two_places_and_the_four_common_ones_and_its_two_puts_are_admitted_beside_them()
 {
    let (beside, complete, (ends, puts)) = gets_and_two_puts_of_one_client(&six_keys(), (8, 8));
    let pressure = Fetched::Pressure(Status::RequestPressure);
    assert_eq!(
        beside,
        Some((vec![pressure; 2], [None; 2])),
        "while six GETs stand at the device, two more are refused and both PUTs stay in flight"
    );
    assert_eq!(complete, 6, "{ends:?}");
    assert_eq!(puts, [Some(UploadOutcome::Published); 2]);
}

#[test]
fn an_owner_s_one_client_holds_six_gets_at_the_device_and_none_is_refused() {
    let mut alone = six_keys();
    alone.clients.truncate(1);
    alone.put.truncate(1);
    let (beside, complete, (ends, puts)) = gets_and_two_puts_of_one_client(&alone, (6, 6));
    assert_eq!(
        beside,
        Some((Vec::new(), [None; 2])),
        "six GETs stand at the device inside the one client's eight places"
    );
    assert_eq!(complete, 6, "{ends:?}");
    assert_eq!(puts, [Some(UploadOutcome::Published); 2]);
}

#[test]
fn four_gets_of_one_client_wait_behind_two_fills_and_read_their_objects() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let fills = [vec![0xA5_u8; 4_000], vec![0xC3_u8; 4_000]];
    let (mut uploads, mut puts): ([Upload; 2], [Option<UploadOutcome>; 2]) = Default::default();
    let mut fetches: [Option<(RequestId, Vec<u8>)>; 4] = Default::default();
    let mut gets: [Option<(Fetched, Vec<u8>)>; 4] = Default::default();
    let (mut held, mut parked) = (0_u64, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let (reader, filler) = round.clients.split_at_mut(1);
        let (reader, filler) = (&mut reader[0], &mut filler[0]);
        round.pace.set(u64::MAX);
        for (at, fill) in fills.iter().enumerate() {
            if puts[at].is_none() {
                let key = (object_key(1 + at as u8), 0);
                puts[at] = put(filler, &mut uploads[at], key, fill, round.now).0;
            }
        }
        held += 1;
        if held > 100 {
            for (at, (get, fetch)) in gets.iter_mut().zip(&mut fetches).enumerate() {
                if get.is_none() {
                    let key = object_key(1 + (at % 2) as u8);
                    *get = self::get(reader, fetch, key, round.now);
                }
            }
        }
        if held == 400 {
            parked = Some(gets.iter().flatten().count());
        }
        if held >= 400 {
            round.pace.set(1);
        }
        if gets.iter().all(Option::is_some) && puts.iter().all(Option::is_some) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(puts, [Some(UploadOutcome::Published); 2]);
    assert_eq!(
        parked,
        Some(0),
        "each GET waits while its key's fill stands at the device"
    );
    for (at, get) in gets.iter().enumerate() {
        let read = (Fetched::Complete, fills[at % 2].clone());
        assert_eq!(get.as_ref(), Some(&read), "GET {at}");
    }
}

fn numbered(n: u64) -> [u8; 32] {
    let mut key = [0; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key[31] = 0x69;
    key
}

const LARGEST_UNITS: u64 = 63;

#[test]
fn a_claim_passes_behind_the_removals_of_two_unwritten_journal_blocks_and_refuses_behind_one_more()
{
    use crate::storage::{Crc32c, ReserveError, WorkBudget};
    let config = Config {
        volume_bytes: 4 << 30,
        ..configured()
    };
    let plan = planned(&config).expect("the configuration plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    set_clock(&storage, &[Some(1)]);
    let body = config.object_bytes as usize;
    let work = || WorkBudget::new(1 << 16);
    let removals = 2 * super::removals_written_a_block(false) + 1_638 / LARGEST_UNITS;
    assert_eq!(removals, 110 + 26);
    for n in 0..=removals {
        let reserved = storage.reserve(Some(4), Some(body), &mut work());
        let completed = (reserved.expect("a claim on a volume with room")).complete(
            numbered(n),
            u64::MAX,
            &mut work(),
        );
        let Ok(completed) = completed else {
            panic!("object {n} binds");
        };
        let published = completed.publish(4, &mut work());
        assert!(published.is_ok(), "object {n} publishes");
    }
    let own = Suffix {
        session: (1 << 32) | 2,
        start: 0,
        certified: 0,
        end: 64,
    };
    let shard = crate::net::ownership::Shard::new(1).expect("a nonzero shard");
    let layout = plan.layout();
    let opened = storage
        .with_suffix(|log| log.open((Crc32c::detect(), shard), (SUFFIX.limits, &layout), own, 0));
    assert_eq!(
        opened.ok(),
        Some(true),
        "premise: the tenure's suffix log opens"
    );
    for n in 0..removals {
        let ended = storage.invalidate(&numbered(n), 4, &mut work());
        assert!(
            ended.is_ok_and(|ended| ended.removed.is_some()),
            "object {n} is removed"
        );
    }
    let domain = storage.domain_report().expect("a watermarked volume");
    assert_eq!(
        (domain.retired_units, domain.retired_limit),
        (removals * LARGEST_UNITS, 110 * LARGEST_UNITS + 1 + 1_638),
        "premise: no block of the log is written, so each removed object's units stand retired"
    );
    let claimed = storage.reserve(Some(4), Some(body), &mut work());
    assert!(
        claimed.is_ok(),
        "a claim passes behind the objects whose REMOVE records two journal blocks hold and the 26 of the \
         1,638 units beside them: {:?}",
        claimed.err()
    );
    drop(claimed);
    let ended = storage.invalidate(&numbered(removals), 4, &mut work());
    assert!(ended.is_ok_and(|ended| ended.removed.is_some()));
    assert_eq!(
        storage.reserve(Some(4), Some(body), &mut work()).err(),
        Some(ReserveError::RetiredPressure),
        "one removed object more meets the allowance"
    );
}

#[test]
fn the_retired_allowance_takes_the_put_cap_s_value_one_unit_in_128_and_two_blocks_removals_by_the_volume()
 {
    let allowance = |volume_bytes: u64| {
        let config = Config {
            volume_bytes,
            ..configured()
        };
        let plan = planned(&config).expect("the configuration plans");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        let payload = plan.storage.geometry().payload_units();
        (marks.retired_units, marks.low_units, payload)
    };
    let lab = planned(&configured()).expect("the lab configuration plans");
    let by_puts = 2 * u64::from(lab.owner.put.puts) * LARGEST_UNITS + 1;
    let by_blocks = 2 * super::removals_written_a_block(false) * LARGEST_UNITS + 1;
    assert_eq!((by_puts, by_blocks), (505, 6_931));
    let (retired, low, payload) = allowance(1 << 25);
    assert_eq!(
        (retired, low, payload / 128 < by_puts, payload / 32),
        (
            by_puts + 123,
            1 + 4 * LARGEST_UNITS + by_puts + 123,
            true,
            123
        ),
        "32 MiB: the PUT cap's value stands, and one part in 32 of the payload above it"
    );
    let (retired, low, payload) = allowance(1 << 30);
    assert_eq!(
        (retired, low),
        (
            payload / 128 + 1_638,
            1 + 4 * LARGEST_UNITS + payload / 128 + 1_638
        ),
        "1 GiB: one payload unit in 128, and the 1,638 units above it"
    );
    let retired = retired - 1_638;
    assert!(by_puts < retired && retired < by_blocks, "1 GiB: {retired}");
    let prefix = planned(&configured()).expect("the lab plan").layout().units;
    let least = (prefix + 128 * by_blocks) * IO_UNIT as u64;
    let (retired, _, payload) = allowance(least - IO_UNIT as u64);
    assert_eq!(
        (retired, payload),
        (by_blocks - 1 + 1_638, 128 * by_blocks - 1)
    );
    let (retired, low, payload) = allowance(least);
    assert_eq!(
        (retired, low, payload),
        (
            by_blocks + 1_638,
            1 + 4 * LARGEST_UNITS + by_blocks + 1_638,
            887_168
        ),
        "from 887,168 payload units on the removals of two blocks stand"
    );
    assert_eq!(allowance(1 << 40).0, by_blocks + 1_638, "1 TiB");
    let kinds = [
        (DeviceKind::Ebs, 55, 976_563),
        (DeviceKind::Hdd, 256 * 55, 131_836),
        (DeviceKind::Nvme, 159, 1_464_844),
    ];
    for (kind, removals, rate) in kinds {
        let config = Config {
            volume_bytes: 1 << 40,
            ..configured()
        };
        let plan = planned_on(&config, kind).expect("the configuration plans");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        assert_eq!(
            marks.retired_units,
            2 * removals * LARGEST_UNITS + 1 + rate * 172 / 1_000,
            "{kind}: the removals of two journal commands in the form that the kind writes, and those of 172 ms"
        );
    }
}

#[test]
fn the_free_slot_floor_is_the_spare_slots_or_one_slot_in_1_024_up_to_1_024() {
    let floor_of = |keys_max: u64, earlier: bool| {
        let config = Config {
            volume_bytes: 1 << 34,
            keys_max,
            object_bytes: 3_000,
            ..configured()
        };
        let plan = match earlier {
            true => recorded_on(&config, None, &laid(keys_max, 16_384)),
            false => planned(&config),
        };
        let plan = plan.expect("the configuration plans");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        (
            u64::from(plan.layout().entries) - keys_max,
            marks.min_free_slots,
        )
    };
    let floor = |keys_max: u64| floor_of(keys_max, true);
    assert_eq!(floor_of(1_024, false), (132, 132), "68 slots above the 64");
    assert_eq!(
        floor_of(66_496, false),
        (4_224, 4_224),
        "4,160 slots above the 64"
    );
    assert_eq!(floor_of(1_500_000, false), (7_080, 7_080));
    assert_eq!(floor(1_024), (64, 64));
    assert_eq!(floor(1_983), (64, 64), "2,047 slots: 1 and 63");
    assert_eq!(floor(1_984), (64, 66), "2,048 slots: 2 and 64");
    assert_eq!(floor(3_071), (64, 100), "3,135 slots: 3 and 97");
    assert_eq!(floor(3_072), (64, 101), "3,136 slots: 3 and 98");
    assert_eq!(floor(66_495), (64, 162), "66,559 slots");
    assert_eq!(floor(66_496), (64, 163), "66,560 slots");
    assert_eq!(floor(69_567), (64, 165), "69,631 slots: 67 and 98");
    assert_eq!(
        floor(69_568),
        (64, 1_706),
        "69,632 slots: 68, and a slot for each of the 1,638 units where the plan holds small places"
    );
    assert_eq!(
        floor(1_048_511),
        (64, 2_661),
        "1,048,575 slots: 1,023 and 1,638"
    );
    assert_eq!(
        floor(1_048_512),
        (64, 2_662),
        "1,048,576 slots: 1,024 and 1,638"
    );
    assert_eq!(floor(1_500_000), (64, 2_662));
}

#[test]
fn a_full_owner_of_66_560_slots_evicts_until_163_slots_are_free() {
    use crate::storage::{Maintained, WorkBudget};
    let keys = 66_496;
    let config = Config {
        keys_max: keys,
        object_bytes: 3_000,
        ..configured()
    };
    let earlier = laid(keys, 16_384);
    let plan = recorded_on(&config, None, &earlier).expect("the earlier record plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    set_clock(&storage, &[Some(1)]);
    let work = || WorkBudget::new(1 << 16);
    for n in 0..keys {
        let reserved = storage.reserve(Some(4), Some(3_000), &mut work());
        let completed = (reserved.expect("a claim on a volume with room")).complete(
            numbered(n),
            u64::MAX,
            &mut work(),
        );
        let Ok(completed) = completed else {
            panic!("object {n} binds");
        };
        assert!(
            completed.publish(4, &mut work()).is_ok(),
            "object {n} publishes"
        );
    }
    let before = storage.domain_report().expect("a watermarked volume");
    assert_eq!(
        (
            before.members as u64,
            before.free_slots,
            before.min_free_slots
        ),
        (keys, 64, 163),
        "premise: every key's object rests and the spare slots are free"
    );
    let mut evicted = 0;
    for _ in 0..256 {
        match storage.maintain(&mut work()) {
            Ok(Maintained::Open(report)) => evicted += report.evicted,
            other => panic!("an open report: {other:?}"),
        }
    }
    let after = storage.domain_report().expect("a watermarked volume");
    assert_eq!(
        (evicted, after.members as u64, after.free_slots),
        (99, keys - 99, 163),
        "99 victims leave and their slots return"
    );
}

#[test]
fn a_volume_at_its_most_keys_plans_with_its_lists_by_place_outside_the_engine_budget() {
    let (keys, payload_slack) = (1_834_944_u64, 256_u64);
    let config = Config {
        volume_bytes: 4 << 30,
        keys_max: keys,
        object_bytes: 4_096,
        ..configured()
    };
    let plan = planned(&config).expect("4 GiB plans at its most keys");
    let above = planned(&Config {
        keys_max: keys + 1,
        ..config.clone()
    });
    assert!(
        above.is_err_and(|refused| refused.refusal.contains("EngineBudgetExceeded")),
        "one key more passes the engine budget, as before the lists"
    );
    let slots = plan.layout().entries as u64;
    let payload = plan.storage.geometry().payload_units();
    let regions = payload.div_ceil(256);
    let lists = 8 * slots + 4 * regions;
    let bytes = plan.place_bytes() as u64;
    assert!(
        lists < bytes && bytes <= lists + 64,
        "{bytes} bytes for lists of {lists}"
    );
    assert!(
        regions * 256 < payload + payload_slack && (plan.place_bytes() as u64) < BUDGET as u64 / 64,
        "{} bytes of lists for {slots} slots and {payload} units",
        plan.place_bytes()
    );
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes inside its engine budget");
    assert!(storage.init_peak() <= 1 << 28);
}

const AT_ONCE: u64 = 3 * 5;

#[test]
fn five_hundred_small_fills_behind_a_full_pool_leave_the_low_unit_mark_met_while_the_journal_gathers()
 {
    let mut bodies = vec![LARGEST; 17];
    bodies.extend([16_384; 500]);
    let (pool, _, refusals, found, shortest) = fills_behind_the_pool(&bodies, 0);
    assert!(
        pool >= 7_176 && found.len() == 517 && refusals == 0,
        "premise: seventeen fills at the cap and 500 of five units over a pool of {pool} one-unit objects: \
         {} read back, {refusals} refusals",
        found.len()
    );
    assert!(
        shortest <= 5,
        "the free units and those on their way stand {shortest} under the low mark at the begin of a fill, where \
         one fill's five are the most. A Headroom stage that waits with its window for the run's return serves no \
         mark in that time, and 500 fills leave it some 300 short"
    );
}

#[test]
fn ninety_nine_in_a_hundred_fills_of_five_units_taken_from_the_kept_run_are_found_behind_the_run_s_repair()
 {
    let mut bodies = vec![LARGEST; 17];
    bodies.extend([16_384; 100]);
    let (pool, each, refusals, found, _) = fills_behind_the_pool(&bodies, 0);
    assert!(
        pool >= 7_176 && found.len() == 117,
        "premise: seventeen fills at the cap, which take the free run beside the mark, and 100 of five units in a \
         warm tenure over a pool of {pool} one-unit objects: {} read back, {refusals} refusals",
        found.len()
    );
    let gone = found[17..].iter().filter(|found| !**found).count();
    let dearer = each[17..].iter().filter(|cost| **cost > AT_ONCE).count();
    assert_eq!(
        (gone, dearer),
        (0, 0),
        "the fills of five units gone of 100, and those that cost more than three fills' five residents, on the \
         keys of the two older cases. The units of the fills of one journal block return together: a block \
         gathers for 2 ms and is written in 0.4, and a fill takes some 0.8. The warm load's members are old to the window by the load's clock, so each \
         fill's run is made from the five one-unit residents beside the free units and each of the 100 fills \
         is found at the end: {:?}, {refusals} refusals",
        &each[17..]
    );
}

#[test]
fn a_fill_of_five_units_behind_a_warm_load_takes_five_residents_on_each_of_ten_sets_of_keys() {
    let _memory = holding_mib(620);
    let mut bodies = vec![LARGEST; 17];
    bodies.extend([16_384; 100]);
    let bodies = bodies.as_slice();
    let runs: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = (1..=10_u64)
            .map(|seed| {
                scope.spawn(move || {
                    let _pace = AskedTwice::held();
                    fills_behind_the_pool(bodies, seed)
                })
            })
            .collect();
        (runs.into_iter())
            .map(|run| run.join().expect("the tenures of one set of keys end"))
            .collect()
    });
    let mut costs = Vec::new();
    for (seed, (pool, each, refusals, found, _)) in (1..=10_u64).zip(runs) {
        assert!(
            pool >= 7_176 && found.len() == 117,
            "premise, set {seed}: seventeen fills at the cap and 100 of five units in a warm tenure over a pool \
             of {pool} one-unit objects: {} read back, {refusals} refusals",
            found.len()
        );
        let gone = found[17..].iter().filter(|found| !**found).count();
        let dearer = each[17..].iter().filter(|cost| **cost > AT_ONCE).count();
        let (mut ahead, mut spent) = (0_i64, 0_i64);
        for cost in &each[17..] {
            spent += *cost as i64 - 5;
            ahead = ahead.max(spent);
        }
        assert!(
            (gone, ahead <= 63 - 5) == (0, true),
            "set {seed}: {gone} of the 100 fills gone, {spent} residents beyond five a fill at the end and {ahead} \
             at the most on the way, where one kept run of 63 units made ahead is 58. That run bounds \
             the count, also at the last fill, and it costs no new object: each of the 100 fills, the newest of \
             the pool, is found at the end: {:?}",
            &each[17..]
        );
        costs.push(dearer != 0);
    }
    let apart = costs.iter().filter(|dearer| **dearer).count();
    assert!(
        apart <= 1,
        "{costs:?}: the sets of keys on which a fill of five units cost more than three fills' five residents, whose \
         units one journal block returns. A member that the warm load restored is old to the window, so a \
         fill's run is made from the five one-unit residents beside the free units, and those the window finds \
         free already are left to the low-unit mark, which takes them once the run's units have returned at the \
         certified end, behind the next fill's begin. The run moves up five units a fill. On one set it starts \
         under the end of the loaded pool and meets the fills at the cap there, which are new to the window: \
         the next run is made apart, once, and the fills behind it use up the old one. With the load's clock \
         left out of the bound, the half of the loaded pool with the higher steps is new to the window, no span \
         is clear of it and the round yields"
    );
}

#[test]
fn the_start_s_allowance_holds_the_pool_s_lists_by_place_and_a_thirty_second_of_them() {
    let plan = planned(&Config {
        volume_bytes: 128 << 30,
        keys_max: 20_000_000,
        object_bytes: KIB,
        engine_bytes: 4 << 30,
        ..configured()
    })
    .expect("the sizing plans");
    let place = plan.place_bytes();
    assert!(
        place >= 8 * plan.layout().entries as usize,
        "{place} bytes of lists for {} entries",
        plan.layout().entries
    );
    let layout = plan.layout();
    let volume = plan.storage.volume();
    let payload = (128_usize << 30) / IO_UNIT - layout.units as usize;
    let guard = volume.recovery.input_bytes;
    let mut side = EngineBudget::new(usize::MAX);
    CapturePolicy::new(plan.capture, 0, &mut side).expect("the side list alone");
    let arena = plan.dataplane().arena.validate();
    let backing = arena.expect("the arena validates").charge();
    let terms = |place| {
        let fixed = (side.used(), backing, place, queue_bytes(&plan));
        super::warm_terms(&layout, payload, guard, 262_144, fixed, false).expect("the terms")
    };
    assert_eq!(plan.allowance(), terms(place));
    assert!(
        (terms(place) - terms(0)).abs_diff(place + place / 32) <= 1,
        "{} bytes of the allowance for {place} bytes of lists",
        terms(place) - terms(0)
    );
}

#[test]
fn a_seated_plan_places_its_storage_and_its_arena_on_the_seat_s_node_and_recovers_on_the_seat_s_cpus()
 {
    let plan = planned(&configured()).expect("the lab configuration plans");
    let arena = |plan: &Plan| plan.dataplane().arena.nodes.nodes().collect::<Vec<usize>>();
    let homes = |plan: &Plan, pages: i32| {
        let platform = TestPlatform::heap(4096);
        platform.fake_page_nodes(vec![pages]);
        let storage = plan.storage(platform)?;
        let root = storage.root_placement().expect("an undrained storage");
        Ok::<_, String>(root.nodes.nodes().collect::<Vec<usize>>())
    };
    assert_eq!((arena(&plan), homes(&plan, 0)), (vec![0], Ok(vec![0])));
    let recovery = CpuSet::from_cpus(&[5, 9]).expect("two CPUs inside the set's width");
    let seated = plan
        .clone()
        .seated(recovery, (&[], None), Some(1))
        .expect("node 1");
    assert_eq!(
        (arena(&seated), homes(&seated, 1)),
        (vec![1], Ok(vec![1])),
        "a plan that keeps node 0 for its arena, its volume or its storage's control home"
    );
    let misplaced = homes(&seated, 0).expect_err("pages of node 0 under a plan on node 1");
    assert!(misplaced.contains("WrongNode"), "{misplaced}");
    let volume = seated.storage.volume();
    assert_eq!(volume.nodes.nodes().collect::<Vec<usize>>(), [1]);
    assert_eq!(volume.recovery.cpus, recovery);
    let unstated = plan
        .clone()
        .seated(recovery, (&[], None), None)
        .expect("no stated node");
    assert_eq!(
        (arena(&unstated), homes(&unstated, 0)),
        (vec![0], Ok(vec![0]))
    );
    assert_eq!(unstated.storage.volume().recovery.cpus, recovery);
    let home = plan
        .clone()
        .seated(cpus(), (&[], None), Some(0))
        .expect("node 0");
    assert_eq!(
        format!("{home:?}"),
        format!("{plan:?}"),
        "a plan seated on node 0 with its own recovery CPUs is the plan that names no seat, member for member"
    );
    let beyond = plan.seated(recovery, (&[], None), Some(1024));
    assert_eq!(
        beyond.expect_err("a node beyond the mask"),
        "node 1024 lies beyond the node mask"
    );
}

/// Returns `(elapsed_rounds, dropped_count)` for a 253,888-byte hit. Round 0 starts at the first `get` call. `Some(at)` drops every client datagram sent toward the owner in round `at`; `dropped_count` counts datagrams lost toward the owner.
fn large_hit(lossy: Option<u64>) -> (u64, u64) {
    WINDOW.set(Some(16));
    let config = Config {
        volume_bytes: 1 << 26,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (key, object) = (object_key(1), vec![0x5A_u8; 253_888]);
    let (mut upload, mut outcome, mut idle) = (None, None, 0_u32);
    let (mut fetch, mut fetched) = (None, None);
    let (mut sent_at, mut rounds, mut lost) = (None, 0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        if outcome.is_none() {
            let client = &mut round.clients[0];
            (outcome, _) = put(client, &mut upload, (key, 0), &object, round.now);
            return;
        }
        idle += 1;
        if idle <= 3_000 || fetched.is_some() {
            return;
        }
        let at = (round.now - *sent_at.get_or_insert(round.now)) / ROUND_US;
        let faults = Faults {
            loss: if lossy == Some(at) { 100 } else { 0 },
            ..Faults::default()
        };
        round.nets[0].borrow_mut().set_faults(1, faults);
        fetched = get(&mut round.clients[0], &mut fetch, key, round.now);
        if fetched.is_some() {
            (rounds, lost) = (at, round.nets[0].borrow().report(1).lost);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(outcome, Some(UploadOutcome::Published));
    assert_eq!(fetched, Some((Fetched::Complete, object)));
    (rounds, lost)
}

#[test]
fn a_large_hit_that_loses_one_receipt_ack_ends_within_a_millisecond_of_a_hit_that_loses_none() {
    let (clean, lost) = large_hit(None);
    assert_eq!(lost, 0);
    // The loss sweep starts in round 1 so the initial GET reaches the owner.
    let lossy: Vec<(u64, u64)> = (1..clean)
        .filter_map(|at| {
            let (rounds, lost) = large_hit(Some(at));
            (lost > 0).then_some((at, rounds))
        })
        .collect();
    assert!(
        lossy.len() >= 3,
        "premise: a hit of two windows loses a datagram in three rounds or more: {lossy:?}"
    );
    let late: Vec<_> = (lossy.iter())
        .filter(|(_, rounds)| *rounds > clean + 10)
        .collect();
    assert!(
        late.is_empty(),
        "a hit of {clean} rounds: (the round of the lost ACK, the hit's rounds) {lossy:?}"
    );
}

#[test]
fn the_plan_gives_each_put_a_waiting_place_for_the_span_of_a_client_s_resends() {
    for (kind, puts) in [
        (DeviceKind::Ebs, 4),
        (DeviceKind::Hdd, 32),
        (DeviceKind::Nvme, 23),
    ] {
        for clients in [1, 2] {
            let mut config = configured();
            config.clients.truncate(clients);
            let plan = planned_on(&config, kind).expect("the configuration plans");
            let put = plan.owner.put;
            assert_eq!(
                (put.run_waiters, put.puts),
                (puts, puts),
                "{kind}, {clients} clients: each PUT the owner admits may wait for its run; the wrong form \
                 holds fewer places than PUTs and refuses a fill for the count of waiters"
            );
            assert_eq!(
                put.run_wait_us, 60_000,
                "{kind}, {clients} clients: twenty sends of a shipped client's PREPARE, 3 ms apart, which \
                 leaves the owner's answer one retry time inside the client's ladder of 63 ms"
            );
        }
    }
}

#[test]
fn two_clients_with_two_fills_each_at_the_cap_publish_every_fill_over_a_pool_of_one_unit_objects() {
    const FILLS: usize = 16;
    let payload = 8192_u64;
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: payload,
        volume_bytes,
        ..configured()
    };
    let prefix = planned(&sized(1 << 30))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + payload) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; LARGEST];
    let (mut rounds, mut open, mut pooled) = (0_u64, false, 0_u64);
    let (mut upload, mut cut) = (None, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open && rounds % 50 == 0 {
            open = last_suffix(&volume).is_some();
        }
        if !open || cut.is_some() {
            return;
        }
        if pooled > payload {
            if journal_at_rest(round) {
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        // The pool's one-unit objects, then one object at the cap, which the warm load reads as its kept run.
        let body = if pooled < payload { 1024 } else { LARGEST };
        let (key, sized) = (turning_key(pooled as u32), (&object[..body], 3_600_000));
        match put_for(
            &mut round.clients[0],
            &mut upload,
            (key, 0),
            sized,
            round.now,
        )
        .0
        {
            None => {}
            Some(UploadOutcome::Published) => pooled += 1,
            Some(other) => panic!("PUT {pooled} of the pool ended {other:?}"),
        }
    };
    let fresh = (Role::Fresh, &volume);
    tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    volume = cut.expect("the first tenure ended at its journal's rest behind the pool");
    let before = last_suffix(&volume);
    let (mut rounds, mut open) = (0_u64, false);
    let mut lanes: [(Upload, Vec<UploadOutcome>); 4] = Default::default();
    let (mut pool, mut made) = (0, (0, 0));
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open && rounds % 50 == 0 {
            let last = last_suffix(&volume);
            open = last.is_some() && last != before;
            let domain = round.storage.domain_report().expect("a live storage");
            (pool, made.0) = (
                domain.members,
                round.storage.maintain_totals().evicted_units,
            );
        }
        if !open {
            return;
        }
        for (lane, (upload, ended)) in lanes.iter_mut().enumerate() {
            if ended.len() == FILLS {
                continue;
            }
            let key = turning_key(1 << 20 | (lane * FILLS + ended.len()) as u32);
            // Sixteen steps a round keep the client's window of sixteen fragments full.
            for _ in 0..16 {
                let (sized, client) = ((&object[..], 3_600_000), &mut round.clients[lane % 2]);
                if let Some(outcome) = put_for(client, upload, (key, 0), sized, round.now).0 {
                    ended.push(outcome);
                    break;
                }
            }
        }
        if lanes.iter().all(|(_, ended)| ended.len() == FILLS) {
            made.1 = round.storage.maintain_totals().evicted_units;
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let warm = (Role::Restart, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, warm, (2, true), script);
    assert_eq!(exit, Exit::Stopped);
    assert!(
        pool >= 7_116 && made.1 - made.0 >= 63 * (4 * FILLS as u64 - 17),
        "premise: a pool of {pool} one-unit objects, whose free units hold sixteen fills at the cap at the \
         most, so the window makes the run of each fill behind them: {made:?} units evicted"
    );
    for (lane, (_, ended)) in lanes.iter().enumerate() {
        assert_eq!(
            *ended,
            vec![UploadOutcome::Published; FILLS],
            "lane {lane}: each of the four fills that stand at once waits for the run the window makes; the \
             wrong form holds two waiting places for four PUTs and refuses the third fill that finds no run"
        );
    }
}

#[test]
fn a_pass_over_a_full_table_writes_no_page_first_on_the_owner_s_thread() {
    const CASE: &str =
        "host::plan::tests::a_pass_over_a_full_table_writes_no_page_first_on_the_owner_s_thread";
    crate::exact_child::run(CASE, Duration::from_secs(300), full_table_passes);
}

fn full_table_passes() {
    use crate::storage::WorkBudget;
    const KEYS: u64 = 20_000;
    const CHUNK: usize = 65_536;
    let config = Config {
        keys_max: KEYS,
        ..configured()
    };
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let mut laid = 0;
    let script = &mut |round: &mut Round<'_, '_>| {
        let work = || WorkBudget::new(1 << 16);
        while laid < KEYS {
            let reserved = round.storage.reserve(Some(4), Some(4_096), &mut work());
            let completed =
                reserved
                    .expect("a free slot")
                    .complete(numbered(laid), u64::MAX, &mut work());
            let Ok(completed) = completed else {
                panic!("object {laid} binds");
            };
            assert!(completed.publish(4, &mut work()).is_ok());
            laid += 1;
        }
        let writes = PASS_WRITES.get().expect("set below");
        if writes.passes == 3 && !writes.running && writes.steps >= STEPS_BESIDE {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    PASS_WRITES.set(Some(PassWrites::default()));
    PASS_STORE.set(Some(volume.store.clone()));
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    let writes = PASS_WRITES.take().expect("set above");
    PASS_STORE.take();
    assert_eq!(exit, Exit::Stopped);
    let packed = 11 * size_of::<u64>();
    let pages = (KEYS as usize + writes.saved) * packed / 4096;
    assert!(
        writes.saved * packed >= 32 * 4096,
        "premise: the saved removals fill pages of a side list: {writes:?}"
    );
    let step = writes
        .step
        .expect("premise: turns with no pass running step for the storage");
    let faults_hold_sanitizer_shadow = cfg!(kestrike_asan);
    assert!(
        writes.reserved < CHUNK + writes.stepped * step
            && (faults_hold_sanitizer_shadow || writes.faults * 8 < pages as i64),
        "three passes reserve less than one chunk of a copy beyond the {step} bytes of each turn that steps for a certified end, which a turn with no pass reserves as well, and first write fewer than one in eight of the {pages} pages their copy and side lists fill: {writes:?}"
    );
    let stage = (1 + KEYS.div_ceil(UNIT_ENTRIES)) as usize * IO_UNIT;
    let [first, later @ ..] = writes.most;
    let small = |bytes: usize| bytes < stage / 32;
    assert!(
        first.0 >= stage,
        "premise: the first encode allocates its stage of {stage} bytes on this thread: {writes:?}"
    );
    assert!(
        later.iter().all(|most| small(most.0)) && writes.most.iter().all(|most| small(most.1)),
        "no turn of the second and third pass allocates a stage's buffers, and no turn of the three frees them: stage {stage}, {writes:?}"
    );
}

#[test]
fn a_full_owner_of_1_000_000_keys_runs_each_maintenance_call_to_its_last_stage_beside_22_puts() {
    use crate::storage::{Maintained, WorkBudget};
    const ROUNDS: u64 = 20_000;
    const POOL_UNITS: u64 = 65_536;
    for keys in [65_536_u64, 1_000_000] {
        let sized = |volume_bytes| Config {
            keys_max: keys,
            volume_bytes,
            ..configured()
        };
        let prefix = planned_on(&sized(1 << 30), DeviceKind::Nvme)
            .expect("the keys plan")
            .layout()
            .units;
        let config = sized((prefix + POOL_UNITS) * IO_UNIT as u64);
        let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
        let storage = plan.storage(TestPlatform::heap(4096));
        let storage = storage.expect("the storage initializes");
        set_clock(&storage, &[Some(1)]);
        let least = storage.maintain_minimum();
        let work = || WorkBudget::new(1 << 16);
        let mut laid = 0_u64;
        let mut fill = || {
            let Ok(reserved) = storage.reserve(Some(4), Some(16_384), &mut work()) else {
                return false;
            };
            let Ok(completed) = reserved.complete(numbered(laid), u64::MAX, &mut work()) else {
                panic!("{keys} keys: object {laid} binds");
            };
            assert!(completed.publish(4, &mut work()).is_ok(), "{keys} keys");
            laid += 1;
            true
        };
        while fill() {}
        for _ in 0..4_000 {
            let rested = storage.maintain(&mut WorkBudget::new(least));
            assert!(rested.is_ok(), "{keys} keys: {rested:?}");
        }
        let (mut waiting, mut published, mut short) = (0_u64, 0_u64, 0_u64);
        for round in 0..ROUNDS {
            waiting += [3, 3, 3, 2][(round % 4) as usize];
            while waiting > 0 && fill() {
                (waiting, published) = (waiting - 1, published + 1);
            }
            match storage.maintain(&mut WorkBudget::new(least)) {
                Ok(Maintained::Open(report)) => short += u64::from(report.budget_exhausted),
                other => panic!("{keys} keys: an open report: {other:?}"),
            }
        }
        assert_eq!(
            published,
            11 * ROUNDS / 4,
            "{keys} keys: premise: each of the 11 fills that 22 PUTs end in 4 rounds finds its units"
        );
        assert!(
            short * 100 < ROUNDS,
            "{keys} keys: {short} of {ROUNDS} calls at the storage's least of {least} steps stopped at the \
             bound; a call \
             returns the slots its last eviction retired and evicts as many again inside the least \
             allowance at either table length. The wrong form charges the slot service a step for each \
             summary word of the table, 245 at 1,000,064 slots, and ends each call in front of a stage"
        );
    }
}

/// What [`full_owner_turns`] met.
#[derive(Debug)]
struct Turned {
    /// The most turns a fill waited for its room, first come first served; one that has none at the end counts its
    /// turns so far.
    waited: u64,
    evicted: u64,
    /// The calls funded with more than the storage's least.
    over_least: u64,
    /// The fewest free slots a call's domain report read, beside the free-slot mark.
    free_slots: (usize, usize),
}

/// A full owner whose plan admits `keys` keys and keeps `mark` slots free. `fills.0` fills of 4,096 bytes, two
/// units each with their header, arrive in `fills.1` turns, and each turn makes one maintenance call. With `read`,
/// each resident was read once since the hand last passed it.
#[derive(Clone, Copy)]
struct FullOwner {
    kind: DeviceKind,
    keys: u64,
    mark: usize,
    read: bool,
    fills: (u64, u64),
}

impl FullOwner {
    /// 1,000,000 read residents on `nvme` under 4 fills a turn, 87,000 a second at a turn of `READ_TURN_US`. The
    /// mark is one slot in 256 and the removals of 172 ms at 87,700 a second.
    const NVME: Self = Self {
        kind: DeviceKind::Nvme,
        keys: 1_000_000,
        mark: 3_906 + 15_084,
        read: true,
        fills: (4, 1),
    };

    fn plan(&self) -> Plan {
        let sized = |volume_bytes| Config {
            keys_max: self.keys,
            volume_bytes,
            ..configured()
        };
        let prefix = planned_on(&sized(1 << 30), self.kind)
            .expect("the keys plan")
            .layout()
            .units;
        let config = sized((prefix + 2 * self.keys + 400_000) * IO_UNIT as u64);
        planned_on(&config, self.kind).expect("the sizing plans")
    }
}

/// The microseconds of a turn whose call passes some 440 read residents, at the 45 to 55 ns that one was read to
/// cost on a drive, beside the turn's other work.
const READ_TURN_US: u64 = 46;

/// The turns of `READ_TURN_US` that a put waits for its room.
const PUT_WAIT_TURNS: u64 = 60_000 / READ_TURN_US;

/// Runs `owner` through `TURNS` turns with the hand alone, as an owner without enough gets for a horizon runs: what
/// these scenes hold is the room that the hand makes in a run of read residents. `fund` states a call's steps from the storage's least and from whether the
/// volume stands in need as the owner reads it: the last call that read the domain left it in need
/// (`OwnerConfig::need`), which holds until the first such call, or a fill that waits for room.
fn full_owner_turns(
    owner: FullOwner,
    fund: impl Fn(&crate::net::OwnerConfig, usize, bool) -> usize,
) -> Turned {
    use crate::storage::{Maintained, WorkBudget};
    const TURNS: u64 = 12_000;
    let plan = owner.plan();
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    set_clock(&storage, &[Some(1)]);
    let caps = plan.owner(&storage).expect("the plan's owner");
    assert_eq!(
        caps.put.run_wait_us, 60_000,
        "premise: a put waits 60 ms for its room"
    );
    let least = storage.maintain_minimum();
    let work = || WorkBudget::new(1 << 16);
    let laid = Cell::new(0_u64);
    let fill = || {
        let Ok(reserved) = storage.reserve(Some(4), Some(4_096), &mut work()) else {
            return false;
        };
        let Ok(completed) = reserved.complete(numbered(laid.get()), u64::MAX, &mut work()) else {
            panic!("object {} binds", laid.get());
        };
        assert!(completed.publish(4, &mut work()).is_ok());
        laid.set(laid.get() + 1);
        true
    };
    while fill() {}
    for _ in 0..8_000 {
        let rested = storage.maintain(&mut WorkBudget::new(caps.maintain_work));
        assert!(rested.is_ok(), "{rested:?}");
    }
    let mut reader = storage.register().expect("a reader registers");
    let marked = (0..laid.get())
        .filter(|key| owner.read && reader.lookup(&numbered(*key), 4, &mut work()).is_ok())
        .count();
    let residents = plan.storage.volume().slot_count - owner.mark;
    assert_eq!(
        marked,
        if owner.read { residents } else { 0 },
        "premise: every slot above the free-slot mark of the plan holds a resident, and with `read` each was \
         read once since the hand last passed it"
    );
    storage.forget_hits();
    let mut met = Turned {
        waited: 0,
        evicted: 0,
        over_least: 0,
        free_slots: (usize::MAX, owner.mark),
    };
    let mut waiting = std::collections::VecDeque::new();
    let mut under = true;
    for turn in 0..TURNS {
        let (fills, turns) = owner.fills;
        let arrived = (turn + 1) * fills / turns - turn * fills / turns;
        waiting.extend((0..arrived).map(|_| turn));
        while !waiting.is_empty() && fill() {
            waiting.pop_front();
        }
        let oldest = waiting.front().map_or(0, |since| turn + 1 - since);
        met.waited = met.waited.max(oldest);
        let steps = fund(&caps, least, under || !waiting.is_empty());
        met.over_least += u64::from(steps > least);
        match storage.maintain(&mut WorkBudget::new(steps)) {
            Ok(Maintained::Open(report)) => {
                met.evicted += report.evicted as u64;
                if let Some(domain) = report.domain {
                    under = crate::net::OwnerConfig::need(&report).unwrap_or(under);
                    met.free_slots.0 = met.free_slots.0.min(domain.free_slots);
                    assert_eq!(domain.min_free_slots, owner.mark);
                }
            }
            other => panic!("an open report: {other:?}"),
        }
    }
    met
}

#[test]
fn a_full_owner_whose_1_000_000_residents_were_each_read_makes_room_inside_a_put_s_wait() {
    let by_need = full_owner_turns(FullOwner::NVME, |caps, least, pressed| {
        caps.maintain_steps(least, pressed)
    });
    assert!(
        by_need.evicted > 0,
        "premise: the hand comes through the run of read residents: {by_need:?}"
    );
    assert_eq!(
        by_need.waited, 0,
        "a fill waited for room while the hand passed residents that a read had marked: {by_need:?}"
    );
    let least_alone = full_owner_turns(FullOwner::NVME, |_, least, _| least);
    assert!(
        least_alone.waited >= PUT_WAIT_TURNS,
        "premise: the scene tells the wrong form, which funds each call with the storage's least whatever \
         the volume reads: at the least the hand takes one victim a call for four fills, and once the free \
         slots are spent a fill waits longer than the {PUT_WAIT_TURNS} turns a put does: {least_alone:?}"
    );
}

#[test]
fn a_full_owner_whose_1_780_000_residents_were_each_read_refuses_no_fill_at_four_a_turn() {
    let _memory = holding_mib(290);
    let owner = FullOwner {
        keys: 1_780_000,
        mark: 4_096 + 15_084,
        ..FullOwner::NVME
    };
    let by_need = full_owner_turns(owner, |caps, least, pressed| {
        caps.maintain_steps(least, pressed)
    });
    assert_eq!(
        by_need.waited, 0,
        "four fills a turn met a volume whose every resident a read had marked. The hand passes some 440 marks \
         a call, so a form that takes no read resident ahead of the run's end needs 4,000 turns and 16,000 \
         slots for it, where the mark holds 19,180: {by_need:?}"
    );
}

#[test]
fn a_full_owner_whose_hand_finds_a_victim_in_each_call_takes_the_storage_s_least_in_each() {
    let unread = FullOwner {
        read: false,
        fills: (7, 4),
        ..FullOwner::NVME
    };
    let by_need = full_owner_turns(unread, |caps, least, pressed| {
        caps.maintain_steps(least, pressed)
    });
    assert_eq!(
        (by_need.over_least, by_need.waited),
        (1, 0),
        "seven fills in four turns, 87,500 a second at a turn of 20 microseconds, over residents no read had marked: the first call, ahead of any reading of \
         the volume, takes the plan's most, and each later one the storage's least, and no fill waits. The \
         wrong form holds the line at the marks themselves, where the eviction holds a full volume, and \
         funds each call with the most: {by_need:?}"
    );
    assert!(
        by_need.evicted + 8 >= 12_000 * 7 / 4 && 2 * by_need.free_slots.0 >= by_need.free_slots.1,
        "the calls evicted a resident for each fill but the last turns', and the free slots stood at half \
         their mark or over it: {by_need:?}"
    );
}

#[test]
fn a_full_hdd_owner_whose_1_000_000_residents_were_each_read_makes_room_for_34_fills_in_ten_turns_of_100_microseconds()
 {
    use crate::storage::{Maintained, WorkBudget};
    const TURNS: u64 = 20_000;
    let sized = |volume_bytes| Config {
        keys_max: 1_000_000,
        volume_bytes,
        ..configured()
    };
    let prefix = planned_on(&sized(1 << 30), DeviceKind::Hdd)
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + 2_200_000) * IO_UNIT as u64);
    let plan = planned_on(&config, DeviceKind::Hdd).expect("the sizing plans");
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    set_clock(&storage, &[Some(1)]);
    let caps = plan.owner(&storage).expect("the plan's owner");
    assert_eq!(
        (
            caps.maintain_by_marks,
            caps.maintain_steps(storage.maintain_minimum(), false)
        ),
        (false, caps.maintain_work),
        "the row of `hdd` takes its most in every call, also of a volume with room"
    );
    let work = || WorkBudget::new(1 << 16);
    let laid = Cell::new(0_u64);
    let fill = || {
        let Ok(reserved) = storage.reserve(Some(4), Some(1_000), &mut work()) else {
            return false;
        };
        let Ok(completed) = reserved.complete(numbered(laid.get()), u64::MAX, &mut work()) else {
            panic!("object {} binds", laid.get());
        };
        assert!(completed.publish(4, &mut work()).is_ok());
        laid.set(laid.get() + 1);
        true
    };
    while fill() {}
    for _ in 0..4_000 {
        let rested = storage.maintain(&mut WorkBudget::new(caps.maintain_work));
        assert!(rested.is_ok(), "{rested:?}");
    }
    let mut reader = storage.register().expect("a reader registers");
    let read = (0..laid.get())
        .filter(|key| reader.lookup(&numbered(*key), 4, &mut work()).is_ok())
        .count();
    assert!(
        read >= 990_000,
        "premise: {read} residents, each read once since the hand last passed it"
    );
    let (mut waiting, mut most, mut evicted) = (0_u64, 0_u64, 0_u64);
    for turn in 0..TURNS {
        waiting += (turn + 1) * 34 / 10 - turn * 34 / 10;
        while waiting > 0 && fill() {
            waiting -= 1;
        }
        most = most.max(waiting);
        match storage.maintain(&mut WorkBudget::new(caps.maintain_work)) {
            Ok(Maintained::Open(report)) => evicted += report.evicted as u64,
            other => panic!("an open report: {other:?}"),
        }
    }
    let fills = TURNS * 34 / 10;
    assert!(
        most == 0 && (fills - 4..=fills).contains(&evicted),
        "34,000 fills a second, the rate of 200 PUTs in flight with room, at a turn of 100 microseconds and {} \
         steps a turn: {most} fills stood waiting for a slot at the most, and the calls evicted {evicted} \
         residents for the 68,000 fills, less than the four fills of one turn behind them. The wrong form \
         funds a turn's maintenance with the storage's least, at which a call evicts one resident in two \
         turns",
        caps.maintain_work
    );
}

#[test]
fn the_plan_asks_eight_payload_parts_for_nvme_and_one_for_each_other_kind_and_for_no_mapped_device()
{
    let parts = |entry: Option<&NvmeBinding>| {
        let plan = Plan::of(&configured(), cpus(), entry).expect("the configuration plans");
        plan.storage.volume().payload_parts
    };
    for (kind, asked) in [
        (DeviceKind::Nvme, 8),
        (DeviceKind::Ebs, 1),
        (DeviceKind::Hdd, 1),
    ] {
        assert_eq!(parts(Some(&mapped(kind))), asked, "{kind}");
    }
    assert_eq!(parts(None), 1);
}

/// Volumes a few GiB above the least payload of each count, so that the metadata ahead of the payload moves none.
#[test]
fn the_plan_names_the_places_of_an_nvme_volume_s_new_records_and_the_size_that_takes_the_most() {
    let line = |kind, gib: u64| {
        let config = Config {
            volume_bytes: gib << 30,
            ..configured()
        };
        let plan = Plan::of(&config, cpus(), Some(&mapped(kind))).expect("the volume plans");
        plan.write_places()
    };
    let named = "places of the payload that take new records at once";
    let few = |places| format!("{named}: {places}, and 8 from a payload of 48 GiB");
    let nvme = [8, 16, 30, 40].map(|gib| line(DeviceKind::Nvme, gib));
    assert_eq!(nvme, [1, 2, 4, 4].map(|places| Some(few(places))));
    assert_eq!(line(DeviceKind::Nvme, 60), Some(format!("{named}: 8")));
    assert_eq!(line(DeviceKind::Ebs, 16), None);
    assert_eq!(line(DeviceKind::Hdd, 16), None);
}

#[test]
fn the_plan_of_a_local_drive_and_of_a_rotating_disk_reads_shared_tail_pages_and_writes_none() {
    let kinds = [
        (DeviceKind::Nvme, true),
        (DeviceKind::Hdd, true),
        (DeviceKind::Ebs, false),
    ];
    for (kind, reads) in kinds {
        let plan = planned_on(&configured(), kind).expect("the configuration plans");
        let tables = (plan.shares_tails(), plan.storage.volume().shared_tails);
        assert_eq!(
            (tables, plan.writes_tails()),
            ((reads, reads), false),
            "{kind}"
        );
    }
}

/// The places are the counts that `kestrike-inspect plan` printed for a file with no `engine_bytes` ahead of the
/// tables.
#[test]
fn an_absent_engine_budget_grows_by_the_tables_of_shared_pages_and_keeps_each_place() {
    let absent = |kind, gib: u64, keys_max| {
        let config = Config {
            volume_bytes: gib << 30,
            keys_max,
            object_bytes: 4 * KIB,
            engine_absent: true,
            ..configured()
        };
        let stated = Config {
            engine_absent: false,
            ..config.clone()
        };
        let plan = |config: &Config| planned_on(config, kind).expect("the sizing plans");
        (plan(&config), plan(&stated))
    };
    let rows = [
        (64, 480_000, None),
        (64, 978_469, Some(775_474)),
        (128, 1_000_000, Some(737_796)),
        (256, 1_000_000, Some(702_529)),
        (512, 1_000_000, Some(632_053)),
        (1_024, 1_000_000, Some(491_073)),
    ];
    for (gib, keys_max, places) in rows {
        let case = format!("{gib} GiB, {keys_max} keys");
        let (plan, _) = absent(DeviceKind::Nvme, gib, keys_max);
        let (kept, slots) = plan.kept_tails().expect("a drive's plan keeps places");
        assert_eq!(kept, places.unwrap_or(slots), "{case}");
        assert_eq!(
            (plan.shares_tails(), plan.tails_lack()),
            (true, None),
            "{case}"
        );
        let limit = plan.storage.engine_budget().limit();
        let units = plan.storage.geometry().payload_units();
        let tables = 8 * slots as u64 + units.min(64 * slots as u64);
        let grown = limit as u64 - ENGINE_BYTES;
        assert!(
            grown.abs_diff(tables) < 4_096 + 64,
            "{case}: {grown} for {tables}"
        );
        let (disk, _) = absent(DeviceKind::Hdd, gib, keys_max);
        assert_eq!(
            (disk.shares_tails(), disk.tails_lack()),
            (true, None),
            "{case}"
        );
    }
    let (plan, stated) = absent(DeviceKind::Ebs, 256, 1_000_000);
    let figures = |plan: &Plan| {
        let limit = plan.storage.engine_budget().limit();
        (limit, plan.budgets, plan.kept_tails(), plan.layout())
    };
    assert_eq!(figures(&plan), figures(&stated), "an owner on ebs");
}

#[test]
fn one_raise_by_the_stated_lack_gives_a_plan_the_tables_of_shared_pages() {
    let keyed = |kind, engine_bytes| {
        let config = Config {
            volume_bytes: 16 << 30,
            keys_max: 1_000_000,
            object_bytes: 4 * KIB,
            engine_bytes,
            ..configured()
        };
        planned_on(&config, kind)
    };
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let ample = keyed(kind, 1 << 40).expect("an ample budget plans");
        assert_eq!(ample.tails_lack(), None);
        let without = keyed(kind, ample.charged - 1).expect("a plan with no tables");
        let mut fewer = [0, 0];
        for step in 0..120 {
            let engine_bytes = without.charged + (1 << 18) - (step << 14);
            let Ok(plan) = keyed(kind, engine_bytes) else {
                break;
            };
            let lacks = plan.tails_lack().expect("a budget under the charge");
            let raised = keyed(kind, engine_bytes + lacks).expect("a raise plans");
            let case = format!("{kind} {engine_bytes} and {lacks}");
            assert_eq!(raised.tails_lack(), None, "{case}");
            assert_eq!(raised.layout(), ample.layout(), "{case}");
            fewer[usize::from(plan.charged < without.charged)] += 1;
        }
        println!("{kind}: {fewer:?}");
        assert!(
            fewer.iter().all(|&plans| plans > 0),
            "premise: both sides of the edge: {fewer:?}"
        );
    }
}

#[test]
fn an_nvme_plan_keeps_a_place_for_each_slot_its_engine_budget_holds_and_starts_at_its_charge() {
    let keyed = |engine_bytes| {
        let config = Config {
            volume_bytes: 16 << 30,
            keys_max: 1_000_000,
            object_bytes: 4 * KIB,
            engine_bytes,
            ..configured()
        };
        planned_on(&config, DeviceKind::Nvme)
    };
    let slots = 1_000_064 + 7_016;
    let ample = keyed(1 << 30).expect("an ample budget plans");
    assert_eq!(ample.kept_tails(), Some((slots, slots)));
    let total = |storage: &crate::storage::ValidatedConfig| {
        let charges = crate::storage::StorageCharges::of(storage, Some(&ample.index));
        charges.unwrap().total().unwrap()
    };
    let mut bare = ample.configured;
    bare.volume.kept_tails = 0;
    let (without, with) = (total(&bare.validate().unwrap()), total(&ample.storage));
    let places = slots * 17 * 8;
    assert!(
        (with - without).abs_diff(places) < 4_096,
        "{with} {without}"
    );
    let edge = keyed(without as u64).expect("a plan at the charge it had with no place");
    assert_eq!(edge.kept_tails(), Some((0, slots)));
    assert_eq!(edge.configured.volume.kept_tails, 0);
    let reads = |plan: &Plan| (plan.shares_tails(), plan.writes_tails());
    assert_eq!([&ample, &edge].map(reads), [(true, false); 2]);
    let unshared = keyed(without as u64 - 1).expect("one byte under that charge plans");
    assert_eq!(
        (reads(&unshared), unshared.layout()),
        ((false, false), ample.layout()),
        "a budget with no room for the tables of shared pages plans without them"
    );
    let named = [unshared.every_place(), ample.every_place()];
    assert_eq!(
        named, [named[1]; 2],
        "the figure of the plan that shares pages"
    );
    let short = |plan: &Plan| {
        let volume = plan.storage.volume();
        assert_eq!(volume.tails_short, plan.configured.volume.tails_short);
        volume.tails_short
    };
    assert_eq!([&ample, &edge, &unshared].map(short), [None, None, Some(1)]);
    let less = keyed(without as u64 - 4_097).expect("4,097 bytes under that charge plans");
    assert_eq!((less.shares_tails(), short(&less)), (false, Some(4_097)));
    let mut bare = unshared.configured;
    bare.volume.kept_tails = 0;
    let least = total(&bare.validate().unwrap());
    let under = keyed(least as u64 - 1).expect("one byte under that charge plans");
    assert_eq!(
        under.layout(),
        laid(1_000_000, 65_536),
        "a budget under the charge of the slots above the keys plans them among the keys"
    );
    let some = keyed((without + 2 * 4_096 + 1_000 * 17 * 8) as u64).expect("room for 1,000 places");
    assert_eq!(some.kept_tails(), Some((1_000, slots)));
    assert_eq!(some.configured.volume.kept_tails, 1_000);
    let every = (without + 2 * 4_096 + slots * 17 * 8) as u64;
    assert_eq!([&edge, &some, &ample].map(Plan::every_place), [every; 3]);
    let placed = |engine| {
        keyed(engine)
            .expect("a plan at each slot's place")
            .kept_tails()
    };
    assert_eq!(placed(every), Some((slots, slots)));
    assert_eq!(placed(every - 1), Some((slots - 1, slots)));
    assert!(total(&some.storage) <= some.storage.engine_budget().limit());
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];
    let places = kinds.map(|kind| AttachShape::facts(kind).kept_bytes.place_bytes());
    assert_eq!(places, [184, 136, 8]);
    let shared = planned(&configured()).expect("the lab configuration plans");
    let slots = shared.storage.volume().slot_count;
    assert_eq!(shared.kept_tails(), Some((slots, slots)));
    let rotating = planned_on(&configured(), DeviceKind::Hdd).expect("the rotating disk plans");
    assert_eq!(rotating.kept_tails(), None);
    assert_eq!(rotating.storage.volume().kept_tails, 0);
}

#[derive(Debug)]
struct Placed {
    commands: usize,
    /// The commands that begin where the one ahead of them ended.
    follow: usize,
    mean: u64,
    longest_us: u64,
    ended: [u64; 2],
}

fn placed_writes(supply: u32) -> Placed {
    use crate::storage::device::sim::Captured;
    const SIZES: [usize; 4] = [1_000, 4_000, 8_000, 16_000];
    const COMMANDS: usize = 3_000;
    TURNS.set(4);
    let classed = classed_hdd();
    let put_config = classed.2.owner.put;
    let large = (put_config.peer_puts - put_config.peer_small_puts) as usize;
    let places = put_config.peer_puts as usize;
    let bodies = SIZES.map(|len| vec![0xA5_u8; len]);
    let largest = vec![0x5A_u8; LARGEST];
    let mut uploads = vec![vec![None; places]; 2];
    let mut turns_of = vec![vec![(0_u64, 0_u64); places]; 2];
    let mut writes = Vec::<(u64, u32)>::new();
    let mut fifo = std::collections::VecDeque::new();
    let (mut turns, mut busy_us, mut head) = (0_u64, 0_i64, 0_u64);
    let (mut longest_us, mut ended) = (0, [0_u64; 2]);
    let payload = classed.2.layout().units * IO_UNIT as u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        turns += 1;
        if turns > 300 {
            (classed.3).blank_behind(&classed.2.layout(), round.now);
        }
        round.control.set_capture_bound(1 << 16);
        if turns == 300 {
            round.pace.set(u64::MAX);
            round.control.tick(64);
            round.control.clear_capture();
        }
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        for event in capture.events.iter().filter(|_| turns > 300) {
            if let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = event
            {
                fifo.push_back((*token, device.start(), device.byte_len()));
                if *operation == Operation::Write && device.start() >= payload {
                    writes.push((device.start(), device.byte_len()));
                }
            }
        }
        round.control.clear_capture();
        if turns > 300 {
            busy_us = (busy_us + ROUND_US as i64).min(ROUND_US as i64);
            while busy_us > 0
                && let Some((token, start, len)) = fifo.pop_front()
            {
                let seek = if start == head { 0 } else { 700 };
                busy_us -= 100 + 380 * i64::from(len) / 262_144 + seek;
                head = start + u64::from(len);
                // The command that the seek is priced for is the one that ends.
                round.control.post(token);
            }
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for _ in 1..TURNS.get() {
                client.poll(round.now);
            }
            for (place, upload) in uploads[peer].iter_mut().enumerate() {
                let (sent, since) = &mut turns_of[peer][place];
                if upload.is_none() {
                    *since = turns;
                }
                let key =
                    turning_key((peer as u32) << 20 | (*sent as u32 % 256) << 10 | place as u32);
                let object = match place < large {
                    true => &largest,
                    false => &bodies[(place + *sent as usize) % SIZES.len()],
                };
                let outcome = (0..supply)
                    .find_map(|_| put(client, upload, (key, *sent), object, round.now).0);
                match outcome {
                    None => continue,
                    Some(UploadOutcome::Published) => {}
                    Some(other) => {
                        panic!("client {peer}'s upload on place {place} ended {other:?}")
                    }
                }
                *sent += 1;
                if turns > 300 {
                    longest_us = longest_us.max((turns - *since) * ROUND_US);
                    ended[usize::from(place >= large)] += 1;
                }
            }
        }
        if writes.len() >= COMMANDS {
            let standing = (uploads.iter().zip(&turns_of))
                .flat_map(|(uploads, turns_of)| uploads.iter().zip(turns_of))
                .filter(|(upload, _)| upload.is_some());
            for (_, (_, since)) in standing {
                longest_us = longest_us.max((turns - since) * ROUND_US);
            }
            round.pace.set(1);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let report = classed_tenure(&classed, script);
    TURNS.set(1);
    assert_eq!(
        (report.live_peak, report.refused_other),
        (put_config.puts, 0),
        "every place of the plan holds an upload, and no BEGIN is refused for its work: {report:?}"
    );
    let bytes: u64 = writes.iter().map(|&(_, len)| u64::from(len)).sum();
    Placed {
        commands: writes.len(),
        follow: (writes.windows(2))
            .filter(|two| two[0].0 + u64::from(two[0].1) == two[1].0)
            .count(),
        mean: bytes / writes.len() as u64,
        longest_us,
        ended,
    }
}

#[test]
fn an_hdd_owner_writes_every_upload_that_its_plan_holds_at_once_in_the_order_of_their_places() {
    on_threads([1, 4], |supply| {
        let _memory = holding_mib(250);
        let _rate = crate::storage::volume_fixture::RateOf::hold(12_800 << 30);
        let placed = placed_writes(supply);
        assert!(
            placed.follow * 10 >= placed.commands * 6 && placed.mean >= 160 << 10,
            "supply {supply}: six commands in ten begin where the last one ended, at 160 KiB in the mean: {placed:?}"
        );
        assert!(
            placed.longest_us < 215_000 && placed.ended.iter().all(|&ended| ended > 1_000),
            "supply {supply}: no upload of either size waits for a place that lies behind: {placed:?}"
        );
    });
}

#[path = "plan_made_page_tests.rs"]
mod made_page;
