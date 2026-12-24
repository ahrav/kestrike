use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::HostGate;
use crate::entropy::EntropyError;
use crate::failover::evidence::Pair;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests::own;
use crate::host::Exit;
use crate::host::cause::Cause;
use crate::host::fencer::Fencer;
use crate::host::fencer_tests::{Driving, commands, connected, shared_table};
use crate::host::recover::{Role, Sources, Tenure, recover};
use crate::host::recover_tests::{
    Watch, WatchedClock, fresh_own, inputs, own_holds, reached_over, tenure,
};
use crate::host::serve::tests::{
    Wire, content, endpoint, endpoint_on, inline, release, turns, unread,
};
use crate::host::serve::{
    Attachment, Custody, Endpoint, Served, bring_up, serve, start_up, start_up_with_nonce,
};
use crate::net::link::{Faults, LinkEnd, network};
use crate::net::owner_tests::{Mux, OWNER, PRINCIPALS, WIDE_OWNER, collect, entries, packet_arena};
use crate::net::{
    Caps, Client, ClientConfig, ClientMemory, ClientRequest, DatagramError, Datagrams,
    EndpointConfig, FetchConfig, Outcome as Fetched, Outgoing, OwnerConfig, PacketLease,
    PacketPool, PressureRefusals, Received, Releases, RequestCensus, SessionState, ShardRoutes,
    UploadConfig,
};
use crate::storage::device::sim::{
    Media, Mode, SCRIPT, SimConfig, SimControl, StatusForm, media, sim_attached,
};
use crate::storage::gate_fixture::{
    Control, GEOMETRY_UNWINDS, LIMITS_UNWIND_BEHIND, Reserving, Ticking, ZeroClock, reserving_as,
};
use crate::storage::owner_fixture::{floor_marks, largest_charge, residents};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{MEDIA, TICK, facts_for, pools_with};
use crate::storage::warm_sim::{
    object_key, shard_store, storage_changed, storage_with_fills, tenure_a_with,
};
use crate::storage::{
    AttachError, AttachShape, BufferArena, Disk, EngineBudget, MetadataOutcome, OpenReason,
    Operation, PoolKind, Readiness, ServingClock, ShapeMember, ShapeRefusal, Storage, TableError,
    Volume,
};

const EBS: AttachShape = AttachShape::EBS;

fn device(registry: &Control, queue_depth: u32, max_transfer: u32) -> (Reserving, SimControl) {
    device_over(
        registry,
        (media(MEDIA), fresh_own()),
        (queue_depth, max_transfer),
    )
}

/// A driver over `store` that issues as `own` on `registry`, whose device grants `queue_depth` commands of at most `max_transfer` bytes.
fn device_over(
    registry: &Control,
    (store, own): (Media, Pair),
    (queue_depth, max_transfer): (u32, u32),
) -> (Reserving, SimControl) {
    let config = SimConfig {
        seed: 7,
        capacity: MEDIA,
        queue_depth,
        max_transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(config, store, facts_for(MEDIA, max_transfer));
    (reserving_as(disk, registry, own, 1), control)
}

fn arena(read_len: u32, receive_len: u32) -> BufferArena<TestPlatform> {
    arena_receiving(9, (read_len, receive_len))
}

/// [`arena`] with `receive` receive-write buffers, which an attach holds to one more than the storage's fill records.
fn arena_receiving(receive: u32, lens: (u32, u32)) -> BufferArena<TestPlatform> {
    arena_of((16, receive), lens)
}

/// [`arena_receiving`] with `read` read-response buffers, of which an owner's start holds two for each request slot a read backs.
fn arena_of(
    (read, receive): (u32, u32),
    (read_len, receive_len): (u32, u32),
) -> BufferArena<TestPlatform> {
    let platform = TestPlatform::heap(4096);
    pools_with(platform, (read, read_len), (receive, receive_len), 4096, 2)
}

fn storage_of(shape: AttachShape) -> Storage<TestPlatform> {
    storage_changed(|config| shaped(config, shape))
}

fn shaped(config: &mut crate::storage::StorageConfig, shape: AttachShape) {
    let volume = &mut config.volume;
    (volume.read_ops, volume.read_commands) = (shape.read_ops, shape.read_commands);
    (volume.read_ahead, volume.metadata_commands) = (shape.read_ahead, shape.metadata_commands);
    volume.write_join = shape.write_join;
}

/// [`storage_of`] sized for an owner of `puts` PUTs, an even count: a fill record for each over its two index shards, the two lease credits each fill holds, and a low mark at the structural floor of `puts` promises.
fn storage_admitting(shape: AttachShape, puts: u32) -> Storage<TestPlatform> {
    storage_with_fills(puts as usize / 2, |config| {
        shaped(config, shape);
        config.lease_limit = 2 * puts as usize;
        let largest = largest_charge(config);
        config.volume.maintenance = Some(floor_marks(config, puts, largest));
    })
}

fn attachment(storage: &Storage<TestPlatform>, depth: u16) -> Attachment<'_, TestPlatform> {
    Attachment {
        storage,
        clock: ScriptedClock::trusted(),
        depth,
        tick: TICK,
    }
}

fn acquired<'a>(
    gate: &HostGate,
    disk: Reserving,
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a Driving,
) -> Tenure<'a, TestPlatform, Reserving> {
    acquired_on(gate, disk, arena, clock, Box::new(ZeroClock))
}

/// [`acquired`] whose tenure's authority holds `serving` as its serving clock.
fn acquired_on<'a>(
    gate: &HostGate,
    disk: Reserving,
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a Driving,
    serving: Box<dyn ServingClock>,
) -> Tenure<'a, TestPlatform, Reserving> {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let log = fresh_tests::Log::default();
    let fresh = (Role::Fresh, &store, fresh_tests::records(&log), fresh_own());
    recovered_as(gate, fresh, (disk, arena, clock), serving)
}

/// The tenure `role` recovers under `gate` over `store` for the host that issues as `pair` and finds `local` as its local record.
fn recovered_as<'a>(
    gate: &HostGate,
    (role, store, mut local, pair): (Role, &Shared, fresh_tests::Records, Pair),
    (disk, arena, clock): (
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn ServingClock,
    ),
    serving: Box<dyn ServingClock>,
) -> Tenure<'a, TestPlatform, Reserving> {
    let limits = disk.reservation_limits().expect("a reserving driver");
    let fencer = Fencer::new(gate, connected(disk, pair), limits, arena, clock);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    tenure(recover(
        gate,
        (role, reached_over(store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(store),
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving,
        (&mut attempts, 0),
    ))
}

#[test]
fn the_serving_gate_carries_an_ebs_shaped_composition_from_its_fencer_to_its_teardown() {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
    let arena = arena(EBS.buffer_bytes, EBS.buffer_bytes);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    assert_eq!(commands(&registry), ["register", "acquire", "report"]);

    let storage = storage_of(EBS);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let owner = inline(|| {
        bring_up(
            &gate,
            tenure,
            attachment(&storage, EBS.table_depth),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            turns(&control),
            unread(&crate::host::link::Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
    assert_eq!(
        (owner.readiness(), owner.volume_metadata_outcome()),
        (Readiness::Live, MetadataOutcome::Open)
    );

    let stop = AtomicBool::new(true);
    let served = serve(
        &gate,
        owner,
        &stop,
        turns(&control),
        |_, _| None,
        &mut std::io::sink(),
        u64::MAX,
    );
    let Served::Ended { exit, .. } = served else {
        panic!("the teardown kept the owner");
    };
    assert_eq!(exit, Exit::Stopped);
}

#[test]
fn an_attach_under_the_serving_gate_runs_with_the_ebs_bounds() {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, 40, 262_144);
    let arena = arena_of((80, 9), (262_144, 262_144));
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let storage = storage_of(EBS);
    let wire = Wire::new();
    let receive = wire.pool();
    // Of 43 request slots the PUT cap of two leaves 41 for reads to back, one more than the 40 read operations, which the arena's 80 response buffers back at two a read, so the owner's start refuses and returns the volume.
    let refusing = Endpoint {
        config: crate::net::OwnerConfig {
            request_slots: 43,
            ..OWNER
        },
        ..endpoint(&wire, &receive)
    };
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, 40),
        refusing,
        &mut EngineBudget::new(1 << 26),
        None,
    );
    let Err(unbrought) = started else {
        panic!("41 slots past the PUT cap started over 40 read operations");
    };
    let Exit::Fault(text) = &unbrought.exit else {
        panic!("the start ended {:?}", unbrought.exit);
    };
    assert!(
        text.starts_with("owner start: Capacity { slots: 43, puts: 2, read_ops: 40, buffers: 80"),
        "{text}"
    );
    let Custody::Volume { volume, .. } = &unbrought.custody else {
        panic!("a refused owner start returns the volume");
    };
    assert_eq!(volume.table_report().depth, 40);
    assert_eq!(volume.write_share(), 5);
    assert_eq!(volume.segment_len(), 262_144);
    let read = volume.read_shape();
    assert_eq!(
        (read.read_ops, read.read_ahead, read.response_buffer_len),
        (40, 0, 262_144)
    );
    assert_eq!(read.max_transfer, 262_144);
    assert_eq!(
        read.read_windows * read.chunk_len,
        262_144,
        "one read command spans a whole buffer"
    );
    drop(release(unbrought.custody, &control));
}

/// Over an arena of 16 response buffers, which back eight GETs at two a read, an owner starts with a table of 40 request slots whose PUT cap is 32: a PUT's record holds no read operation record, so the eight slots the cap leaves are the ones a read backs, within the shape's 40 read operations. The three start checks that read the fixture hold with both sides stated: 32 PUTs of window 4 against the pool's 128 data packets, 32 PUTs against a fill capacity of 32, and the floor of 32 promises against the low mark.
#[test]
fn a_table_of_forty_slots_starts_under_the_serving_gate_with_thirty_two_puts_beside_eight_read_backed_slots()
 {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
    let arena = arena_receiving(33, (EBS.buffer_bytes, EBS.buffer_bytes));
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);

    let storage = storage_admitting(EBS, WIDE_OWNER.put.puts);
    let wire = Wire::holding(136);
    let receive = wire.pool();
    let put = WIDE_OWNER.put;
    assert_eq!((put.puts * put.window, receive.data_cap()), (128, 128));
    assert_eq!((put.puts, storage.fill_capacity()), (32, 32));
    let terms = storage.floor_terms().expect("a live storage");
    let low_units = terms.marks.expect("a watermarked volume").low_units;
    assert_eq!((terms.floor(put.puts), low_units), (Ok(34), 34));

    let mut budget = EngineBudget::new(1 << 26);
    let wide = Endpoint {
        config: WIDE_OWNER,
        ..endpoint(&wire, &receive)
    };
    let owner = inline(|| {
        bring_up(
            &gate,
            tenure,
            attachment(&storage, EBS.table_depth),
            wide,
            &mut budget,
            None,
            turns(&control),
            unread(&crate::host::link::Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
    assert_eq!(
        (owner.readiness(), owner.volume_metadata_outcome()),
        (Readiness::Live, MetadataOutcome::Open)
    );

    let stop = AtomicBool::new(true);
    let served = serve(
        &gate,
        owner,
        &stop,
        turns(&control),
        |_, _| None,
        &mut std::io::sink(),
        u64::MAX,
    );
    let Served::Ended { exit, .. } = served else {
        panic!("the teardown kept the owner");
    };
    assert_eq!(exit, Exit::Stopped);
}

/// The first principal's client over `end` with `slots` request slots, each holding a window of four fragments in `pool`, the receive view of `packets`.
fn client_of<'m>(
    slots: u32,
    (packets, pool, releases): (&BufferArena<TestPlatform>, &'m PacketPool<'m>, &'m Releases),
    end: LinkEnd<'m>,
) -> Client<'m, LinkEnd<'m>> {
    let config = ClientConfig {
        endpoint: OWNER.endpoint,
        principal: PRINCIPALS[0],
        caps: Caps {
            slots,
            ..OWNER.caps
        },
        fetch: FetchConfig {
            retry_us: FetchConfig::DEFAULT_RETRY_US,
            attempts: 30,
            window: 4,
            boxes: 4 * slots,
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 5_000,
        bootstrap_attempts: 4,
        batch: 8,
    };
    let table = EndpointConfig {
        peers: 1,
        request_slots: slots,
        peer_requests: slots,
        receive_reserve: 8,
        batch: 8,
    };
    let table = table.validate::<ClientRequest>(packets.config());
    let mut budget = EngineBudget::new(1 << 24);
    let routes = ShardRoutes::new(8.try_into().expect("a positive capacity"), &mut budget);
    let memory = ClientMemory {
        receive: pool,
        releases,
        requests: (table.expect("a valid table").request_table(&mut budget)).expect("a table"),
        sources: Box::default(),
        routes: std::sync::Arc::new(routes.expect("the routes fit the budget")),
    };
    Client::initialize(config, memory, end, &entries()[..1], 1, &mut budget).expect("a client")
}

/// Under the serving gate one client holds 32 GETs of 32 keys live at once. The owner restarts over a warm volume of 32 resident objects with the shape's storage, a device that grants the shape's table and an arena of two response buffers for each of the shape's read operations, under a request table of 40 slots that one peer may fill and a PUT cap of two. While the device executes no command, the 32 reads stand at it and the owner's census reads 32 active requests with no GET refused for pressure; once the device runs, each GET completes with its object's bytes.
#[test]
fn thirty_two_gets_of_one_client_stand_live_at_the_device_under_the_serving_gate_and_each_completes_with_its_bytes()
 {
    let gate = HostGate::serving();
    let warm = tenure_a_with(32, |n| content(n, n));
    let store = shard_store(warm.named, false);
    let registry = own_holds();
    let grant = (u32::from(EBS.table_depth), EBS.buffer_bytes);
    let (disk, control) = device_over(&registry, (warm.media, own()), grant);
    let arena = arena_of((2 * EBS.read_ops, 9), (EBS.buffer_bytes, EBS.buffer_bytes));
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();
    let local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
    let restart = (Role::Restart, &store, local, own());
    let tenure = recovered_as(&gate, restart, (disk, &arena, &clock), Box::new(ZeroClock));

    let storage = storage_of(EBS);
    let (wire, client_packets) = (Wire::new(), packet_arena(136, 16384));
    let receive = wire.pool();
    let client_pool = PacketPool::new(&client_packets, PoolKind::PacketReceive, 8);
    let client_pool = client_pool.expect("a receive view");
    let releases = Releases::new(32, &mut EngineBudget::new(1 << 20)).expect("a release board");
    let (client_end, owner_end, net) = network(64, 8384, 21, [Faults::default(); 2]);
    let memory = (&client_packets, &client_pool, &releases);
    let client = RefCell::new(client_of(32, memory, client_end));
    // One round of the world outside the owner, 100 microseconds long: the link, the client and, unless `frozen`, the device.
    let (turn, frozen) = (Cell::new(0_u64), Cell::new(false));
    let round = || {
        let at = turn.replace(turn.get() + 1);
        assert!(at < 20_000, "the tenure never ended");
        net.borrow_mut().advance(at);
        client.borrow_mut().poll(at * 100);
        if !frozen.get() {
            control.tick(64);
        }
        at * 100
    };
    let forty = Endpoint {
        config: OwnerConfig {
            put: OWNER.put,
            ..WIDE_OWNER
        },
        ..endpoint_on(&wire, &receive, owner_end)
    };
    let mut budget = EngineBudget::new(1 << 26);
    let link = crate::host::link::Link::default();
    let owner = inline(|| {
        bring_up(
            &gate,
            tenure,
            attachment(&storage, EBS.table_depth),
            forty,
            &mut budget,
            None,
            &round,
            unread(&link),
        )
    })
    .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
    assert_eq!(
        (owner.readiness(), residents(&storage)),
        (Readiness::Live, 32)
    );

    client.borrow_mut().session(turn.get() * 100);
    let stop = AtomicBool::new(false);
    let mut gets = Vec::new();
    let (mut asked, mut standing) = (0, None);
    let served = serve(
        &gate,
        owner,
        &stop,
        &round,
        |owner, now| {
            let mut client = client.borrow_mut();
            if gets.is_empty() {
                if client.state() == SessionState::Active {
                    asked = now;
                    frozen.set(true);
                    gets.extend((1..=32).map(|n| {
                        let get = client.get(object_key(n), 1 << 16, 1 << 20, now, 30_000_000);
                        (n, get.expect("an admitted GET"), Vec::new())
                    }));
                }
            } else if frozen.get() {
                let held = control.held();
                let reads = held.iter().filter(|held| held.operation == Operation::Read);
                let reads = reads.count();
                let refused = owner.serve_report().refused_pressure;
                standing = Some((reads, owner.census(), refused));
                // The device runs again once every GET's read stands at it, or 1,000 rounds behind the GETs where one never does.
                frozen.set(reads < 32 && now < asked + 100_000);
            } else {
                for (_, get, bytes) in &mut gets {
                    collect(&mut client, *get, bytes);
                }
                if gets
                    .iter()
                    .all(|(_, get, _)| client.outcome(*get).is_some())
                {
                    stop.store(true, Ordering::Release);
                }
            }
            None
        },
        &mut std::io::sink(),
        u64::MAX,
    );
    let census = RequestCensus {
        active: 32,
        ..RequestCensus::default()
    };
    assert_eq!(
        standing,
        Some((32, census, PressureRefusals::default())),
        "the reads at the device, the owner's census and its pressure refusals while the device stood still"
    );
    let client = client.into_inner();
    for (n, get, bytes) in gets {
        assert_eq!(
            (client.outcome(get), bytes),
            (Some(Fetched::Complete), content(n, n)),
            "object {n}"
        );
    }
    let Served::Ended { exit, .. } = served else {
        panic!("the teardown kept the owner");
    };
    assert_eq!(exit, Exit::Stopped);
}

fn refused_before_the_attach((queue_depth, max_transfer): (u32, u32), refusal: ShapeRefusal) {
    let gate = HostGate::serving();
    let arena = arena(EBS.buffer_bytes, EBS.buffer_bytes);
    let storage = storage_of(EBS);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);

    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, queue_depth, max_transfer);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let issued = |control: &SimControl| {
        control.accepted(Operation::Read) + control.accepted(Operation::Write)
    };
    let (sequence, medium) = (commands(&registry), issued(&control));
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, EBS.table_depth),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let Err(unbrought) = started else {
        panic!("the bring-up started over a device that cannot grant the shape");
    };
    assert_eq!(
        unbrought.exit,
        Exit::Fault(format!("attach shape: {refusal:?}"))
    );
    assert!(
        matches!(unbrought.custody, Custody::Driver { .. }),
        "the driver comes back"
    );
    assert_eq!(
        (commands(&registry), issued(&control)),
        (sequence, medium),
        "no device command after the sequence's"
    );
    assert_eq!(budget.used(), 0);
    assert!(!storage.is_issued());
    drop(release(unbrought.custody, &control));

    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, 40, 262_144);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, EBS.table_depth),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let owner = started.unwrap_or_else(|unbrought| {
        panic!(
            "the refused storage ended {:?} over a granting device",
            unbrought.exit
        )
    });
    drop(release(Custody::Owner(Box::new(owner)), &control));
}

#[test]
fn a_device_whose_queue_grants_fewer_commands_than_the_table_is_refused_before_the_attach() {
    let refusal = ShapeRefusal::Table(TableError::DepthExceedsDevice {
        depth: 40,
        queue_depth: 39,
    });
    refused_before_the_attach((39, 262_144), refusal);
}

#[test]
fn a_device_whose_largest_transfer_is_below_one_buffer_is_refused_before_the_attach() {
    let refusal = ShapeRefusal::Transfer {
        granted: 131_072,
        buffer: 262_144,
    };
    refused_before_the_attach((40, 131_072), refusal);
}

#[test]
fn the_serving_gate_refuses_each_input_that_departs_from_the_shape() {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 40, 262_144);
    let (storage, arena, depth) = (storage_of(EBS), arena(262_144, 262_144), 40);
    assert_eq!(gate.admit(&storage, &arena, &disk, depth), Ok(()));

    let departs = |member, held, shape| {
        Err(ShapeRefusal::Departs {
            member,
            held,
            shape,
        })
    };
    let more_ops = storage_of(AttachShape {
        read_ops: 41,
        ..EBS
    });
    let fewer_commands = storage_of(AttachShape {
        read_commands: 31,
        ..EBS
    });
    let ahead = storage_of(AttachShape {
        read_ahead: 1,
        ..EBS
    });
    let two_metadata = storage_of(AttachShape {
        metadata_commands: 2,
        ..EBS
    });
    let joined = storage_of(AttachShape {
        write_join: 262_144,
        ..EBS
    });
    for (storage, member, held, shape) in [
        (&more_ops, ShapeMember::ReadOps, 41, 40),
        (&fewer_commands, ShapeMember::ReadCommands, 31, 32),
        (&ahead, ShapeMember::ReadAhead, 1, 0),
        (&two_metadata, ShapeMember::MetadataCommands, 2, 1),
        (&joined, ShapeMember::WriteJoin, 262_144, 0),
    ] {
        assert_eq!(
            gate.admit(storage, &arena, &disk, depth),
            departs(member, held, shape)
        );
    }
    assert_eq!(
        gate.admit(&storage, &self::arena(131_072, 262_144), &disk, depth),
        departs(ShapeMember::ReadBuffer, 131_072, 262_144)
    );
    assert_eq!(
        gate.admit(&storage, &self::arena(262_144, 131_072), &disk, depth),
        departs(ShapeMember::ReceiveBuffer, 131_072, 262_144)
    );
    for depth in [39, 41] {
        assert_eq!(
            gate.admit(&storage, &arena, &disk, depth),
            departs(ShapeMember::TableDepth, u32::from(depth), 40)
        );
    }
    assert_eq!(
        gate.admit(&more_ops, &arena, &disk, 39),
        departs(ShapeMember::ReadOps, 41, 40)
    );
}

/// The control of the shape's 40 read operations. A composition that holds the members the shape held before them, eight read operations and eight read commands under a table of 16 over a device of that grant, is refused by the serving gate's exact match at the first member that departs, its read operations: the start ends with the driver returned and no volume attached.
#[test]
fn a_composition_of_eight_read_operations_is_refused_under_the_serving_gate_at_its_first_departing_member()
 {
    let eight = AttachShape {
        read_ops: 8,
        read_commands: 8,
        table_depth: 16,
        ..EBS
    };
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(eight.table_depth), eight.buffer_bytes);
    let arena = arena(eight.buffer_bytes, eight.buffer_bytes);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let storage = storage_of(eight);
    let wire = Wire::new();
    let receive = wire.pool();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, eight.table_depth),
        endpoint(&wire, &receive),
        &mut EngineBudget::new(1 << 26),
        None,
    );
    let Err(unbrought) = started else {
        panic!("a composition of eight read operations started under the serving gate");
    };
    let departs = ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held: 8,
        shape: 40,
    };
    assert_eq!(
        unbrought.exit,
        Exit::Fault(format!("attach shape: {departs:?}"))
    );
    assert!(
        matches!(unbrought.custody, Custody::Driver { .. }),
        "the driver comes back"
    );
    assert!(!storage.is_issued(), "no volume attached");
    drop(release(unbrought.custody, &control));
}

#[test]
fn a_qualified_gate_admits_a_fixture_composition_that_the_serving_gate_refuses() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 8, 16_384);
    let (storage, arena) = (crate::storage::warm_sim::storage(1), arena(16_384, 16_384));
    assert_eq!(
        HostGate::qualified().admit(&storage, &arena, &disk, 8),
        Ok(())
    );
    assert_eq!(
        HostGate::serving().admit(&storage, &arena, &disk, 8),
        Err(ShapeRefusal::Departs {
            member: ShapeMember::ReadOps,
            held: 4,
            shape: 40,
        })
    );
}

/// The serving gate's shape check reads the driver's geometry, and that read is the driver's code. Where it
/// unwinds, the start-up catches the unwind, drops what the tenure held beside its driver once inside an unwind
/// boundary, and resumes the same payload: the caller of `bring_up` receives the geometry's own payload and no
/// refusal of the shape. The tenure's authority holds the serving clock, so with a clock whose drop unwinds and
/// with one that drops in quiet the clock drops once, while its thread is not panicking. Where the authority
/// stands in the start-up's frame as the unwind passes it, the clock drops while its thread is panicking, which
/// a clock whose drop always unwinds turns into a second panic. The recovery's ready step reads the geometry
/// too, so the case sets the driver's plant behind the recovery: the shape's admission is the first read that
/// meets it. The unwind leaves the storage as the start-up found it: behind the cleared fault a fresh tenure
/// starts on the same storage, so neither its facade nor its attach slot was taken.
#[test]
fn a_geometry_that_unwinds_in_the_shape_s_admission_reaches_the_caller_behind_the_authority_s_drop()
{
    for unwinds in [true, false] {
        let gate = HostGate::serving();
        let registry = shared_table(Vec::new());
        let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
        let arena = arena(EBS.buffer_bytes, EBS.buffer_bytes);
        let clock = Driving::new(&control, []);
        let watch = Watch::default();
        let serving = Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds,
        });
        let tenure = acquired_on(&gate, disk, &arena, &clock, serving);
        assert_eq!(
            *watch.borrow(),
            [],
            "{unwinds}: the authority holds the clock"
        );

        let storage = storage_of(EBS);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        GEOMETRY_UNWINDS.set(true);
        let brought = catch_unwind(AssertUnwindSafe(|| {
            inline(|| {
                bring_up(
                    &gate,
                    tenure,
                    attachment(&storage, EBS.table_depth),
                    endpoint(&wire, &receive),
                    &mut budget,
                    None,
                    turns(&control),
                    unread(&crate::host::link::Link::default()),
                )
            })
        }));
        GEOMETRY_UNWINDS.set(false);
        let Err(payload) = brought else {
            panic!("{unwinds}: the bring-up returned");
        };
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the driver's geometry unwound"),
            "{unwinds}: the geometry's unwind leaves with its own payload"
        );
        assert_eq!(
            *watch.borrow(),
            [("clock", false)],
            "{unwinds}: the authority dropped once, outside the unwind"
        );
        assert!(!storage.is_issued(), "{unwinds}: no volume attached");

        let registry = shared_table(Vec::new());
        let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
        let clock = Driving::new(&control, []);
        let tenure = acquired(&gate, disk, &arena, &clock);
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage, EBS.table_depth),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let owner = started.unwrap_or_else(|unbrought| {
            panic!(
                "{unwinds}: a fresh tenure on the same storage ended {:?}",
                unbrought.exit
            )
        });
        drop(release(Custody::Owner(Box::new(owner)), &control));
    }
}

/// The volume's attach reads the driver's reservation limits six times in its checks, ahead of its claim of the
/// storage, and four times in its command table's build, behind the claim; the shape's admission reads none.
/// A read that unwinds is no refusal: the caller of the start-up receives the read's own payload, and the
/// authority's serving clock drops once, while its thread is not panicking, under a clock whose drop unwinds and
/// under one that drops in quiet. Ahead of the claim the authority stayed with the start-up, which dropped it
/// inside its unwind boundary, and the storage stands as the start-up found it: a fresh tenure starts on it.
/// Behind the claim the attach had taken the authority and dropped it inside a boundary of its own, and the
/// storage is attached for good: a fresh tenure's attach refuses `AlreadyAttached`. Where the authority stands
/// in the attach's frame as the unwind passes it, ahead of the claim or inside the table's build, the clock
/// drops while its thread is panicking, which a clock whose drop always unwinds turns into a second panic. The
/// recovery reads the limits too, so the case sets the driver's plant behind the recovery.
#[test]
fn reservation_limits_that_unwind_inside_the_attach_reach_the_caller_behind_the_authority_s_drop() {
    // The reads of the limits the attach answers ahead of the one that unwinds, and whether that one stands
    // behind the claim: none to five of the checks' six, then none to three of the build's four.
    let reads = (0..10).map(|passes| (passes, passes >= 6));
    for ((passes, claimed), unwinds) in reads.flat_map(|read| [(read, true), (read, false)]) {
        let gate = HostGate::serving();
        let registry = shared_table(Vec::new());
        let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
        let arena = arena(EBS.buffer_bytes, EBS.buffer_bytes);
        let clock = Driving::new(&control, []);
        let watch = Watch::default();
        let serving = Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds,
        });
        let tenure = acquired_on(&gate, disk, &arena, &clock, serving);

        let storage = storage_of(EBS);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        LIMITS_UNWIND_BEHIND.set(Some(passes));
        let started = catch_unwind(AssertUnwindSafe(|| {
            start_up(
                &gate,
                tenure,
                attachment(&storage, EBS.table_depth),
                endpoint(&wire, &receive),
                &mut budget,
                None,
            )
            .is_ok()
        }));
        let left = LIMITS_UNWIND_BEHIND.replace(None);
        let at = format!("{passes} {unwinds}");
        assert_eq!(
            left,
            Some(0),
            "{at}: a read behind the answered ones unwound"
        );
        let payload = started.expect_err("the start-up returned");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the driver's reservation limits unwound"),
            "{at}: the read's unwind leaves with its own payload"
        );
        assert_eq!(
            *watch.borrow(),
            [("clock", false)],
            "{at}: the authority dropped once, outside the unwind"
        );
        assert_eq!(budget.used(), 0, "{at}: the budget stands");
        assert!(!storage.is_issued(), "{at}: no facade was issued");

        // The claim's witness: a fresh tenure over a device and an arena of its own, on the same storage.
        let registry = shared_table(Vec::new());
        let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
        let arena = self::arena(EBS.buffer_bytes, EBS.buffer_bytes);
        let clock = Driving::new(&control, []);
        let tenure = acquired(&gate, disk, &arena, &clock);
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage, EBS.table_depth),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let custody = match (started, claimed) {
            (Ok(owner), false) => Custody::Owner(Box::new(owner)),
            (Err(unbrought), true) => {
                let refused = Cause::Open(OpenReason::Attach(AttachError::AlreadyAttached));
                assert_eq!(unbrought.cause, Some(refused), "{at}");
                unbrought.custody
            }
            (started, _) => panic!(
                "{at}: a fresh tenure on the same storage ended {:?}",
                started.err().map(|unbrought| unbrought.exit)
            ),
        };
        drop(release(custody, &control));
    }
}

/// The by-value attach, whose caller keeps no slot of its own, drops an authority that no volume took inside an
/// unwind boundary, and what that drop stood beside leaves whole. Under a serving clock whose drop unwinds, the
/// first read of the driver's reservation limits unwinds in the checks, ahead of the claim: the caller receives
/// the read's own payload. On a closed storage the attach refuses `Closed` and hands back the driver it was
/// given, which holds the case's registry beside the case. On both ends the budget stands and the clock drops
/// once, while its thread is not panicking. Where the authority stands in the attach's own frame, the clock
/// drops as the read's unwind passes it, which a clock whose drop always unwinds turns into a second panic, and
/// behind the refusal its unwind leaves the attach in the refusal's place. The recovery reads the limits too,
/// so the case sets the driver's plant behind it.
#[test]
fn the_attach_by_value_contains_the_drop_of_an_authority_that_no_volume_took() {
    let ends = [false, true].map(|closed| {
        let gate = HostGate::serving();
        let registry = shared_table(Vec::new());
        let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
        let arena = arena(EBS.buffer_bytes, EBS.buffer_bytes);
        let clock = Driving::new(&control, []);
        let watch = Watch::default();
        let serving = Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds: true,
        });
        let Tenure {
            authority, disk, ..
        } = acquired_on(&gate, disk, &arena, &clock, serving);

        let storage = storage_of(EBS);
        if closed {
            storage.close();
        }
        let mut budget = EngineBudget::new(1 << 26);
        LIMITS_UNWIND_BEHIND.set((!closed).then_some(0));
        let refused = catch_unwind(AssertUnwindSafe(|| {
            Volume::attach(
                &storage,
                &arena,
                disk,
                ScriptedClock::trusted(),
                authority,
                EBS.table_depth,
                TICK,
                &mut budget,
            )
            .err()
        }));
        LIMITS_UNWIND_BEHIND.set(None);
        // The payload of an unwind that left the attach, or the error of its refusal and `None` for a volume.
        let end = match &refused {
            Ok(refused) => Ok(refused.as_ref().map(|(error, _)| *error)),
            Err(payload) => Err(payload.downcast_ref::<&str>().copied()),
        };
        // The registry's holders while the attach's result stands: the case, and the driver where it came back.
        let holders = Rc::strong_count(&registry);
        (end, holders, budget.used(), watch.take())
    });
    assert_eq!(
        ends,
        [
            (
                Err(Some("the driver's reservation limits unwound")),
                1,
                0,
                vec![("clock", false)]
            ),
            (Ok(Some(AttachError::Closed)), 2, 0, vec![("clock", false)]),
        ],
        "the end of each attach, the registry's holders, the budget's use and the watched drops"
    );
}

/// A transport whose ring read unwinds.
struct RingUnwinds<'a>(Mux<'a>);

impl<'a> Datagrams<'a> for RingUnwinds<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.0.receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        std::panic::resume_unwind(Box::new("the transport's ring read unwound"))
    }

    fn reclaim(&mut self) {
        self.0.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.0.send(batch)
    }
}

/// The owner's start calls the caller's code twice with its bundle in the frame, whose volume took the tenure's
/// authority: the transport's ring read and, behind it, the nonce fill. Where either unwinds, the start catches
/// the unwind, drops the bundle inside an unwind boundary and resumes the same payload: the caller of the
/// start-up receives the call's own payload, and the authority's serving clock drops once, while its thread is
/// not panicking, under a clock whose drop unwinds and under one that drops in quiet. Where the bundle stands
/// in the start's frame as the unwind passes it, the clock drops while its thread is panicking, which a clock
/// whose drop always unwinds turns into a second panic.
#[test]
fn an_unwind_inside_the_owner_s_start_reaches_the_caller_behind_the_bundle_s_drop() {
    let fill = "the nonce fill unwound";
    for (ring, unwinds) in [(true, true), (true, false), (false, true), (false, false)] {
        let gate = HostGate::serving();
        let registry = shared_table(Vec::new());
        let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
        let arena = arena(EBS.buffer_bytes, EBS.buffer_bytes);
        let clock = Driving::new(&control, []);
        let watch = Watch::default();
        let serving = Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds,
        });
        let tenure = acquired_on(&gate, disk, &arena, &clock, serving);

        let storage = storage_of(EBS);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let attachment = attachment(&storage, EBS.table_depth);
        let Endpoint {
            config,
            keys,
            transport,
            receive,
        } = endpoint(&wire, &receive);
        let started = catch_unwind(AssertUnwindSafe(|| match ring {
            true => {
                let transport = RingUnwinds(transport);
                let endpoint = Endpoint {
                    config,
                    keys,
                    transport,
                    receive,
                };
                start_up(&gate, tenure, attachment, endpoint, &mut budget, None).is_ok()
            }
            false => {
                let endpoint = Endpoint {
                    config,
                    keys,
                    transport,
                    receive,
                };
                let nonce = |_: &mut [u8; 16]| -> Result<(), EntropyError> {
                    std::panic::resume_unwind(Box::new(fill))
                };
                start_up_with_nonce(
                    &gate,
                    tenure,
                    attachment,
                    endpoint,
                    (&mut budget, None),
                    nonce,
                )
                .is_ok()
            }
        }));
        let at = format!("{ring} {unwinds}");
        let payload = started.expect_err("the start-up returned");
        let unwound = match ring {
            true => "the transport's ring read unwound",
            false => fill,
        };
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&unwound),
            "{at}: the call's unwind leaves with its own payload"
        );
        assert_eq!(
            *watch.borrow(),
            [("clock", false)],
            "{at}: the authority dropped once, outside the unwind"
        );
        assert!(
            storage.is_issued(),
            "{at}: the unwind stood behind the attach"
        );
    }
}
