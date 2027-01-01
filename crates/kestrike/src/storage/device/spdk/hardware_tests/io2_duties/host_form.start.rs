//! The eighteen calls whose form differs between the two trees that the module is built in, in the start commit's form.
//! The lay copies this file over `host_form.rs`, which holds the same functions in the measured tree's form.

use std::io::Write;
use std::ops::Range;
use std::thread::Scope;

use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use super::super::cell::shape::Values;
use super::client::PACKET_LEN;
use super::sizing::{Asked, Host};
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::fencer::Release;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Endpoint, Handover};
use crate::host::{Duties, HostGate, Lane};
use crate::net::owner_tests::OWNER;
use crate::net::ownership::Shard;
use crate::net::{
    BUFFERS_PER_READ, Datagrams, FragmentGeometry, Keys, Kind, MAX_REQUEST_SLOTS, Owner,
    OwnerConfig, PacketPool, RequestId,
};
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::volume_fixture::TICK;
use crate::storage::{
    BufferConfig, CommandTable, CpuSet, Disk, HostShare, IO_UNIT, NodeMask, PhysicalClock,
    PoolKind, PoolSpec, RecordConfig, RecoveryLimits, Storage, TEST_CLOCK, TEST_FEED, TickConfig,
    VolumeConfig, VolumeWatermarks, work_bound,
};

/// Starts the store lane in `scope` over `client`, which [`Lane::start`] takes by value here. A failed start drops
/// the client.
pub(super) fn lane<'scope, 'env, S, L>(
    gate: &HostGate,
    scope: &'scope Scope<'scope, 'env>,
    client: Client<S, L>,
    storage: &'scope Storage<TestPlatform>,
    cpus: CpuSet,
) -> std::io::Result<Lane<'scope, S, L, TestPlatform>>
where
    S: Store + Send + 'scope,
    L: WatermarkLog + Send + 'scope,
{
    Lane::start(gate, scope, client, storage, cpus)
}

/// The host's side of a plan for `shape`: the shape under its own record, the pools of that record beside a packet pool of a
/// window for each PUT and a batch, which this owner copies out of the packets, and an endpoint. This tree has no owner that
/// starts, so nothing here plans from a rate, and `asked` gives its reservation commands alone, for the table's share that
/// is left to writes. The poll is the cell's rig's, and no bound holds the writes that stand open. The owner checks each
/// body on its own thread, so every CPU beside its own is left to the recovery helpers.
///
/// Every figure here is the fixture's choice, since this tree deploys no owner whose functions could be asked: the
/// endpoint, the pools, the helpers' CPUs and the marks of the storage. The marks keep one free slot, allow one object of
/// the storage's two caps retired for each PUT, and stand low at the reserve, that allowance and as much again for the
/// PUTs in flight, the floor that this owner's start asks. No seating runs here, so the table that `asked` states is not
/// read and the plan states none. It is the module's one constructor of a [`Host`] on this tree.
///
/// The arena stands on memory node 0 whatever the CPU of the shape's owner, as the arenas of this tree's cell do, beside the
/// storage's volume and its placement. The measured tree's owner has its arena on the node of its CPU, and that tree's form
/// refuses a pair that states another node than 0, so no run compares two owners whose arenas stand apart. This form reads
/// no node and refuses no pair.
///
/// The endpoint is the fixture's for one client with a place for each request that the shape keeps in flight, a GET or a
/// PUT. Every request slot is backed by a read's record and buffers, which this owner asks of all its slots, and the slots
/// beside the PUTs are the reserve for GETs. The slots stay within the request table's bound, which is the wire's as well.
/// The reply ring holds one entry for each slot, or the fixture's own count where that is more. That is the form's choice: the
/// start of this owner asks for a ring that is not empty and holds it to no count of requests.
///
/// The load of `shape` is one request at the least, which [`Plan::over`](super::sizing::Plan::over) holds ahead of this call:
/// a load of none would leave the packet pool the batch alone, all of it kept from data.
///
/// The endpoint submits 1 MiB in a turn, and the start of this owner refuses it over a volume whose write commands are longer.
/// The length of a command is the lesser of the record's buffer and the transfer that the device grants. A driver of this tree
/// grants 256 KiB at most, whatever the buffer. So nothing here holds the buffer to those bytes: the transfer is the driver's
/// to state. Over a longer one, as the simulated device grants, the bring-up refuses the owner, and its volume stays with the
/// rig in a cut that reads unproven.
///
/// # Errors
///
/// `read_ops` with the counts, where the lesser of the reads that the shape and its pool back and of the request table's
/// bound leaves no slot beside the PUTs, or the refusal of the thread's affinity for a shape with no CPU pair.
pub(super) fn host(shape: &Shape, asked: &Asked<'_>) -> Result<Host, String> {
    fixture::host(shape, asked)
}

pub(super) use fixture::Seal;

/// The body of [`host`]. The module alone makes a [`Seal`], so nothing outside it, a case of this file among them, makes a
/// [`Host`].
mod fixture {
    use super::super::sizing::{Answers, Places, RESERVE_UNITS, beside, charges};
    use super::*;

    /// The proof that a [`Host`] comes from [`host`]: its member is private to this module.
    pub(in super::super) struct Seal(());

    pub(super) fn host(shape: &Shape, asked: &Asked<'_>) -> Result<Host, String> {
        let (recorded, values, puts) = (shape.pools()?, shape.values(), shape.concurrency);
        let buffers = recorded.pool(PoolKind::ReadResponse).count;
        let backed =
            (values.read_ops).min(buffers / (BUFFERS_PER_READ + u32::from(values.read_ahead)));
        let slots = backed.min(MAX_REQUEST_SLOTS);
        if slots <= puts {
            return Err(format!(
                "read_ops: {backed} read-backed request slots under a table of {MAX_REQUEST_SLOTS} leave none for a GET beside {puts} PUTs"
            ));
        }
        let mut owner = OWNER;
        (owner.request_slots, owner.peer_requests) = (slots, slots);
        (owner.get_reserve, owner.peer_get_reserve) = (slots - puts, slots - puts);
        (owner.caps.slots, owner.serve.slots) = (slots, slots);
        owner.serve.replies = owner.serve.replies.max(slots);
        (owner.put.puts, owner.put.peer_puts) = (puts, puts);
        owner.put.run_waiters = puts;
        let packets = PoolSpec {
            kind: PoolKind::PacketReceive,
            count: puts * owner.put.window + owner.batch,
            buffer_len: PACKET_LEN,
        };
        let pools = PoolKind::ALL.map(|kind| recorded.pool(kind)).into_iter();
        let pools = pools.filter(|pool| pool.count > 0).chain([packets]);
        let config = BufferConfig {
            hugepage: recorded.hugepage(),
            nodes: NodeMask::from_nodes(&[0]).ok_or("arena: node 0")?,
            pools: &pools.collect::<Vec<_>>(),
        };
        let arena = config.validate();
        let held = (values.read_commands)
            .saturating_add(values.metadata_commands)
            .saturating_add(asked.limits.commands());
        // The fixture's marks: an allowance of one object of the storage's two caps for each PUT, and a low mark of the
        // reserve, that allowance and as much again for the PUTs in flight, which is the floor that this owner's start asks.
        let retired_units = u64::from(puts) * charges(shape)?.capped;
        let marks = VolumeWatermarks {
            low_units: RESERVE_UNITS + 2 * retired_units,
            min_free_slots: 1,
            retired_units,
        };
        let answers = Answers {
            owner,
            places: Places {
                large: puts,
                small: 0,
                client_large: puts,
                client_small: 0,
            },
            flights: puts,
            marks,
            reserve: owner.batch,
            requests: puts,
            helpers: beside(shape)?,
            recovery_io: None,
            checks: Vec::new(),
            rates: None,
            write_join: None,
            poll: TICK,
            write_share: u32::from(values.table_depth).saturating_sub(held),
            open_writes: None,
            table: None,
            entry: None,
            shape: shape.clone(),
            arena: arena.map_err(|error| format!("arena config: {error:?}"))?,
        };
        Ok(Host::sealed(&Seal(()), answers))
    }
}

/// The storage's test volume with `cpus` for its recovery helpers. The start commit's `test_volume_with` reads the
/// calling thread's affinity and takes no set of its caller's, so this holds that function's values. This volume has no
/// write rule of `values`.
pub(super) fn volume_on(
    cpus: CpuSet,
    payload: usize,
    units: u64,
    slots: usize,
    values: &Values,
) -> VolumeConfig {
    let _ = values;
    VolumeConfig {
        raw_bytes: payload + units as usize * IO_UNIT,
        metadata_units: units,
        slot_count: slots,
        alloc_search_words: work_bound((payload / IO_UNIT) as u64, slots, 1),
        read_ops: 2,
        read_commands: 2,
        read_ahead: 0,
        metadata_commands: 1,
        metadata_retries: 2,
        clock: TEST_CLOCK,
        feed: TEST_FEED,
        block_roots: 0,
        reserve_units: 1,
        record: RecordConfig { chunk_len: 8192 },
        nodes: NodeMask::from_nodes(&[0]).expect("node zero fits"),
        maintenance: None,
        recovery: RecoveryLimits {
            cpus,
            helpers: 2,
            jobs: 4,
            input_bytes: 4 * 4096,
            output_bytes: 4 * 4096 * 24,
            adopt: 4,
            io: HostShare {
                bytes: 1 << 40,
                interval: 1,
                owners: 1,
            },
        },
    }
}

/// The hand-over of a bring-up's final status, in one try. This [`Handover`] holds no sink, so `sink` is unused.
pub(super) fn handover<'w>(
    (holder, shard, run): (Holder, Shard, Run),
    (status, sink): (&'w StatusCell, &'w mut dyn Write),
    recovery: RecoveryStatus,
) -> Handover<'w> {
    let _ = sink;
    Handover {
        holder,
        shard,
        run,
        status,
        recovery,
        tries: 1,
    }
}

/// The shape of the first argument of [`recover`](crate::host::recover()) and of [`bring_up`](crate::host::bring_up())
/// for the gate type `G` that its user names: a borrow of the gate alone.
pub(super) type Gated<'g, G> = &'g G;

/// The gate alone, which is all that these calls take. The measured tree's form hands beside it the constant reading of
/// the initial time namespace, so the tenure holds its process to no time namespace on either tree: a caller that runs
/// on a host and needs the product's check makes it itself, as that tree's gated owner's command does.
pub(super) fn gated(gate: &HostGate) -> Gated<'_, HostGate> {
    gate
}

/// What the fencer's release leaves of the rig's driver: the driver, the command table that still holds it, or neither. The
/// match names every variant of the start commit's [`Release`], one of which holds no driver.
pub(super) fn released<D: Disk>(release: Release<'_, D>) -> Option<Result<D, CommandTable<'_, D>>> {
    match release {
        Release::Driver(disk) => Some(Ok(disk)),
        Release::Outstanding(table) => Some(Err(table)),
        Release::Unconnected => None,
    }
}

/// Asks nothing of the duties: they start a pass at each time ceiling of the policy, over an unchanged tenure too.
pub(super) fn owe<S: Store, L: WatermarkLog>(duties: &mut Duties<'_, S, L, TestPlatform>) {
    let _ = duties;
}

/// The storage side of the attach. This [`Attachment`] holds no grant of the host.
pub(super) fn attachment(
    storage: &Storage<TestPlatform>,
    clock: Box<dyn PhysicalClock>,
    depth: u16,
    tick: TickConfig,
) -> Attachment<'_, TestPlatform> {
    Attachment {
        storage,
        clock,
        depth,
        tick,
    }
}

/// Sets no bound on payload writes: the start commit's serving start sets none behind its attach, and its volume has none.
pub(super) fn bound_writes<'a, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, TestPlatform, D, T>,
    open_writes: Option<u32>,
) {
    let _ = (owner, open_writes);
}

/// Reads nothing: this owner gives no reading of its volume's room for payload writes.
pub(super) fn write_room<'a, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, TestPlatform, D, T>,
) -> Option<usize> {
    let _ = owner;
    None
}

/// Reads nothing: this owner has no other thread than its own for the checks of bodies.
pub(super) fn check_threads<'a, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, TestPlatform, D, T>,
) -> Option<usize> {
    let _ = owner;
    None
}

/// Ends nothing: this owner has no thread of its own for the checks of bodies.
pub(super) fn end_checks<'a, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, TestPlatform, D, T>,
) -> Result<(), String> {
    let _ = owner;
    Ok(())
}

/// Reads nothing: this tree's log holds no open block back for a pace, and its bounds have no such member.
pub(super) fn rest(bounds: &SuffixBounds) -> Option<u64> {
    let _ = bounds;
    None
}

/// The network side of the owner. This [`Endpoint`] names no CPU for the checks of a body: the owner makes them on its own
/// thread, and the plan's `checks` are none.
pub(super) fn endpoint<'k, 'm, 'a, T>(
    (config, keys): (OwnerConfig, Keys<'k>),
    checks: &[usize],
    transport: T,
    receive: &'m PacketPool<'a>,
) -> Endpoint<'k, 'm, 'a, T> {
    let _ = checks;
    Endpoint {
        config,
        keys,
        transport,
        receive,
    }
}

/// The bytes of fragment `index` of a fill of `len` bytes, none behind the last one. This wire has one cut, which the
/// product's [`FragmentGeometry`] gives, so the client is not asked.
pub(super) fn fragment<'m, T: Datagrams<'m>>(
    client: &crate::net::Client<'m, T>,
    fill: RequestId,
    index: u32,
    len: usize,
) -> Option<Range<usize>> {
    let _ = (client, fill);
    let total = len as u64;
    let held = u64::from(index) < FragmentGeometry::fragments(total);
    let range = held.then(|| FragmentGeometry::fragment(index, total))?;
    Some(range.start as usize..range.end as usize)
}

/// The kind of the frame that ends a get which hits: this owner sends it behind the object's last DATA frame.
pub(super) fn hit_end() -> Kind {
    Kind::Complete
}

/// The cell's outcome of a get that ended complete with other bytes than the named object's, or otherwise behind such a
/// byte: an error, since this cell has no outcome of its own for it.
pub(super) fn mismatched() -> Outcome {
    Outcome::Error
}

/// Does nothing: a tenure of this storage uses each journal block and each checkpoint slot once, so it has no second use
/// to end.
pub(super) fn stray(storage: &Storage<TestPlatform>) {
    let _ = storage;
}

mod endpoint_tests {
    use std::sync::atomic::AtomicBool;

    use super::super::super::cell::owner::CellRig;
    use super::super::super::cell::shape::Dry;
    use super::super::super::cell::sim::Sim;
    use super::super::super::gated::owner::BOUNDS;
    use super::super::front_tests::stated;
    use super::super::sizing::{Places, Plan, RECORD, Stated};
    use super::super::sizing_tests::{asked, small};
    use super::super::tenure::tenure;
    use super::super::tenure_tests::{doubled, limits};
    use crate::bind::authority_tests::{owner_records, owner_setup};
    use crate::net::{MAX_REQUEST_SLOTS, OwnerConfig};
    use crate::storage::owner_fixture::TestPlatform;
    use crate::storage::volume_fixture::TICK;
    use crate::storage::{CpuSet, Disk};

    /// The endpoint of a shape under `RECORD` with `members` in the place of its own.
    fn endpoint(members: &[(&str, u32)]) -> Result<OwnerConfig, String> {
        let mut record: serde_json::Value = serde_json::from_str(RECORD).unwrap();
        for &(name, value) in members {
            record[name] = value.into();
        }
        let shape = small(24, &[(48, 241_011)], &record.to_string())?;
        super::host(&shape, &asked()).map(|host| host.owner)
    }

    /// The endpoint's slots by the reads that back them, over the pool of `read_ops` and four more response buffers:
    ///
    /// - The 16 reads of `RECORD` take 20 buffers, two a read, and back ten slots: eight PUTs or eight GETs at once, over a
    ///   reply ring of ten entries, one for each slot, where the wire fixture's ring holds eight.
    /// - 12 reads take 16 buffers and back 8, and the 8 PUTs leave a GET none of those.
    /// - One read-ahead buffer makes 36 buffers of three a read, which back 12 slots, 4 of them for GETs.
    /// - 140,000 reads back more slots than the request table and the wire take. The endpoint holds the table's 65,536 in
    ///   each of its slot counts and 65,528 of them for GETs.
    #[test]
    fn the_fixture_s_endpoint_backs_each_slot_by_a_read_and_stays_in_the_request_table() {
        let config = endpoint(&[]).unwrap();
        assert_eq!((config.put.puts, config.put.peer_puts), (8, 8));
        assert_eq!(config.put.run_waiters, 8);
        assert_eq!((config.request_slots, config.peer_requests), (10, 10));
        assert_eq!((config.get_reserve, config.peer_get_reserve), (2, 2));
        assert_eq!((config.caps.slots, config.serve.slots), (10, 10));
        assert_eq!(config.serve.replies, 10, "one reply for each slot");

        let why = endpoint(&[("read_ops", 12)]).expect_err("no slot for a GET");
        assert!(why.starts_with("read_ops: 8 "), "{why}");
        let config = endpoint(&[("read_ahead", 1)]).unwrap();
        assert_eq!((config.request_slots, config.get_reserve), (12, 4));

        let config = endpoint(&[("read_ops", 140_000)]).unwrap();
        assert_eq!(MAX_REQUEST_SLOTS, 65_536);
        let slots = [
            config.request_slots,
            config.peer_requests,
            config.caps.slots,
            config.serve.slots,
        ];
        assert_eq!(slots, [65_536; 4]);
        let reserves = (config.get_reserve, config.peer_get_reserve);
        assert_eq!(reserves, (65_528, 65_528));
    }

    /// Buffers of 2 MiB are planned, and the length of a write command decides over them. Over the driver that the dry attach
    /// stands in for, with the grants of this tree's own driver, a command has 256 KiB, a quarter of what the endpoint submits
    /// in a turn. The simulated device grants a whole buffer, twice that. Its owner is refused in the bring-up, behind the
    /// store and the driver. The tenure ends with no turn watched and the volume with the rig, in a cut that reads unproven.
    #[test]
    fn buffers_longer_than_a_turn_s_bytes_are_refused_over_a_device_that_writes_them_whole_alone() {
        let record = RECORD.replace("16384", "2097152");
        let shape = small(24, &[(48, 241_011)], &record).unwrap();
        let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
        assert_eq!(plan.endpoint().put.command_bytes, 1 << 20);
        let disk = Dry::new(shape.bytes, &plan.shape().values(), limits()).unwrap();
        assert_eq!(disk.geometry().max_transfer, 262_144);

        let setup = owner_setup();
        let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
        let mut rig = Sim::shaped(&arena, plan.shape());
        let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
        let mut watched = false;
        let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {
            watched = true;
        });
        let cut = ended.expect_err("an owner whose write passes a turn's bytes");
        assert!(cut.what.contains("owner start: Puts"), "{cut:?}");
        let left = (watched, cut.unproven, rig.stops, rig.contained);
        assert_eq!(left, (false, true, 0, 1));
    }

    /// The largest metadata of this shape, 100 bytes, and its largest body, 253,888, come from two classes. An object of both
    /// spans two extents: 63 units for the full one, 62 of payload and one of header, and one for the last 36 bytes. Eight
    /// PUTs hold 512, so the watermark and the owner's floor stand at 1 + 512 + 512. Counted by its first extent alone, the
    /// watermark would be 1,009, under that floor. The class of 148 bytes takes one unit, so the pool holds 512 slots for
    /// retired objects beside the 24 keys, the 8 PUTs and the spare. The storage of this tree's tenure takes such a class. The
    /// measured tree's form refuses it, since no storage of a deployed owner admits it.
    #[test]
    fn a_plan_s_watermarks_count_an_object_of_both_caps_whole() {
        let shape = small(24, &[(0, 253_888), (100, 48)], RECORD).unwrap();
        let plan = Plan::new(&shape, &[12, 12], 24, 8).unwrap();
        let storage = plan.storage().unwrap();
        assert_eq!(storage.pool().records().len(), 24 + 8 + 512 + 1);
        let terms = storage.floor_terms().unwrap();
        assert_eq!(terms.marks.unwrap().low_units, 1025);
        assert_eq!(terms.floor(8), Ok(1025));
    }

    /// What a plan states on this tree: the fixture's values, no rate, no join and no bound on open writes. The pool holds a
    /// window of 4 for each of the 8 PUTs and a batch of 8, and a turn copies 8 fragments of 8,192 bytes. The poll and the
    /// depth are those of the cell's rig over the plan's shape. Beside 4 read commands, 1 metadata command and 2 reservation
    /// commands the table of 16 leaves 9 to writes.
    #[test]
    fn a_plan_states_the_fixture_s_values_with_no_rate_and_no_join() {
        let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
        let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
        let places = Places {
            large: 8,
            small: 0,
            client_large: 8,
            client_small: 0,
        };
        let expected = Stated {
            rates: None,
            load: 8,
            places,
            windows: (4, 4),
            pool: (40, 8),
            write_join: None,
            batch: 8,
            copy_bytes: 65_536,
            check_threads: 0,
            check_cpus: CpuSet::empty(),
            poll: TICK,
            write_share: 9,
            open_writes: None,
            depth: 16,
            table: None,
        };
        assert_eq!(stated(&plan), expected);
        let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
        let planner = Sim::shaped(&arena, plan.shape()).planner();
        assert_eq!((planner.tick, planner.table_depth), (TICK, 16));
    }

    /// The bounds that a tenure hands over on this tree state no rest. A form that answered 0 would show a pace of no length
    /// where the log has none.
    #[test]
    fn the_bounds_of_this_tree_s_journal_state_no_rest() {
        assert_eq!(super::rest(&BOUNDS), None);
    }
}
