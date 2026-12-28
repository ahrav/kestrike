use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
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
use crate::host::time_namespace::Source;
use crate::net::link::{Faults, LinkEnd, network};
use crate::net::owner_tests::{Mux, OWNER, PRINCIPALS, WIDE_OWNER, collect, configured_client};
use crate::net::{
    Caps, Client, ClientConfig, DatagramError, Datagrams, FetchConfig, Outcome as Fetched,
    Outgoing, Owner, OwnerConfig, PacketLease, PacketPool, PressureRefusals, Received, Releases,
    RequestCensus, ServeConfig, SessionState, ShardRoutes, UploadConfig,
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
    AtomicsRefusal, AttachError, AttachShape, BufferArena, DeriveRefusal, DeviceGeometryError,
    Disk, EngineBudget, HostGrant, MetadataOutcome, OpenReason, Operation, PoolKind, Readiness,
    ShapeMember, ShapeRefusal, Storage, TableError, Volume,
};

const EBS: AttachShape = AttachShape::EBS;

/// The record chunk length of the gate cases' storage.
const CHUNK: u32 = 8192;

fn selected(granted: u32) -> AttachShape {
    AttachShape::select(granted, CHUNK).expect("a grant whose buffer holds the chunk")
}

fn device(registry: &Control, queue_depth: u32, max_transfer: u32) -> (Reserving, SimControl) {
    device_of(
        crate::bind::DeviceKind::Ebs,
        registry,
        queue_depth,
        max_transfer,
    )
}

fn device_of(
    kind: crate::bind::DeviceKind,
    registry: &Control,
    queue_depth: u32,
    max_transfer: u32,
) -> (Reserving, SimControl) {
    device_over(
        kind,
        registry,
        (media(MEDIA), fresh_own()),
        (queue_depth, max_transfer),
    )
}

/// A driver over `store` that issues as `own` on `registry`, whose device grants `queue_depth` commands of at most `max_transfer` bytes.
fn device_over(
    kind: crate::bind::DeviceKind,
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
    let facts = crate::storage::AttachFacts {
        kind,
        ..facts_for(MEDIA, max_transfer)
    };
    let (disk, control) = sim_attached(config, store, facts);
    (reserving_as(disk, registry, own, 1), control)
}

fn arena(read_len: u32, receive_len: u32) -> BufferArena<TestPlatform> {
    arena_of((16, 9), (read_len, receive_len))
}

/// An arena of `read` read-response buffers and `receive` receive-write buffers. An owner's start asks, for each request slot a read backs, two response buffers and one more for each command the shape reads ahead, two under [`AttachShape::EBS`]; the shape's read operations bound those slots as well. An attach holds the receive-write buffers to one more than the storage's fill records.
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
        grant: HostGrant::UNSTATED,
        tick: TICK,
    }
}

fn label_store() -> crate::storage::store::sim::Shared {
    fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record())
}

fn issued(control: &SimControl) -> usize {
    control.accepted(Operation::Read) + control.accepted(Operation::Write)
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
        (gate, &Source::INITIAL),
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

/// The owner `gate` brings up from `tenure` over `attachment` and `endpoint`, each turn read from `now`: `Live`
/// on an open volume.
fn brought_up<'s, 'a, 'm>(
    gate: &HostGate,
    tenure: Tenure<'a, TestPlatform, Reserving>,
    attachment: Attachment<'s, TestPlatform>,
    endpoint: Endpoint<'_, 'm, 'a, Mux<'a>>,
    now: impl FnMut() -> u64,
) -> Owner<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>> {
    let mut budget = EngineBudget::new(1 << 26);
    let link = crate::host::link::Link::default();
    let brought = inline(|| {
        bring_up(
            (gate, &Source::INITIAL),
            tenure,
            attachment,
            endpoint,
            &mut budget,
            None,
            now,
            unread(&link),
        )
    });
    let owner =
        brought.unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
    assert_eq!(
        (owner.readiness(), owner.volume_metadata_outcome()),
        (Readiness::Live, MetadataOutcome::Open)
    );
    owner
}

/// `served` is a tenure that ended `Stopped` with its owner shut down.
fn stopped(served: Served<'_, '_, '_, TestPlatform, Reserving, Mux<'_>>) {
    let exit = match served {
        Served::Ended { exit, .. } => exit,
        Served::Kept { ending, .. } => panic!("the teardown kept the owner behind {ending:?}"),
    };
    assert_eq!(exit, Exit::Stopped);
}

fn carried(shape: AttachShape, granted: u32) {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(shape.table_depth), granted);
    let arena = arena(shape.buffer_bytes, shape.buffer_bytes);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    assert_eq!(commands(&registry), ["register", "acquire", "report"]);

    let storage = storage_of(shape);
    let wire = Wire::new();
    let receive = wire.pool();
    let attached = attachment(&storage, shape.table_depth);
    let endpoint = endpoint(&wire, &receive);
    let owner = brought_up(&gate, tenure, attached, endpoint, turns(&control));

    let stop = AtomicBool::new(true);
    stopped(serve(
        &gate,
        owner,
        &stop,
        turns(&control),
        |_, _| None,
        &mut std::io::sink(),
        u64::MAX,
    ));
}

#[test]
fn the_serving_gate_carries_an_ebs_shaped_composition_from_its_fencer_to_its_teardown() {
    carried(EBS, EBS.buffer_bytes);
}

#[test]
fn the_serving_gate_carries_the_composition_a_131_072_grant_selects_from_its_fencer_to_its_teardown()
 {
    carried(selected(131_072), 131_072);
}

/// Starts an owner of `slots` request slots under the serving gate over `shape`, on a device of the shape's table that grants `granted` bytes a command and over an arena of `buffers` response buffers. The start is refused and returns the volume, which the run holds to the shape's bounds. Returns the text of the start's fault.
fn runs_with_the_bounds(shape: AttachShape, granted: u32, (slots, buffers): (u32, u32)) -> String {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(shape.table_depth), granted);
    let arena = arena_of((buffers, 9), (shape.buffer_bytes, shape.buffer_bytes));
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let storage = storage_of(shape);
    let wire = Wire::new();
    let receive = wire.pool();
    // The PUT cap of two leaves all but two of the `slots` for reads to back. Each case passes more of them than its shape's read operations, or its arena's response buffers, back, so the owner's start refuses and returns the volume.
    let refusing = Endpoint {
        config: crate::net::OwnerConfig {
            request_slots: slots,
            ..OWNER
        },
        ..endpoint(&wire, &receive)
    };
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, shape.table_depth),
        refusing,
        &mut EngineBudget::new(1 << 26),
        None,
    );
    let Err(unbrought) = started else {
        panic!(
            "{slots} request slots started over {} read operations",
            shape.read_ops
        );
    };
    let Exit::Fault(fault) = unbrought.exit else {
        panic!("the start ended {:?}", unbrought.exit);
    };
    let Custody::Volume { volume, .. } = &unbrought.custody else {
        panic!("a refused owner start returns the volume");
    };
    assert_eq!(volume.table_report().depth, shape.table_depth);
    assert_eq!(volume.write_share(), 5);
    assert_eq!(volume.segment_len(), shape.buffer_bytes as usize);
    let read = volume.read_shape();
    assert_eq!(
        (read.read_ops, read.read_ahead, read.response_buffer_len),
        (shape.read_ops, shape.read_ahead, shape.buffer_bytes)
    );
    assert_eq!(read.max_transfer, granted);
    assert_eq!(
        read.read_windows * read.chunk_len,
        shape.buffer_bytes,
        "one read command spans a whole buffer"
    );
    drop(release(unbrought.custody, &control));
    fault
}

/// Of 43 request slots the PUT cap of two leaves 41 for reads to back, one more than the 40 read operations. The arena's 82 response buffers back 41 at two a read, so the read operations alone refuse the owner's start. The run reads the returned volume's table depth and read shape from the shape it is given, whose seven members stand here as literals.
#[test]
fn an_attach_under_the_serving_gate_runs_with_the_ebs_bounds() {
    assert_eq!(
        EBS,
        AttachShape {
            read_ops: 40,
            read_commands: 32,
            read_ahead: 0,
            buffer_bytes: 262_144,
            table_depth: 40,
            metadata_commands: 1,
            write_join: 0,
        }
    );
    let fault = runs_with_the_bounds(EBS, 262_144, (43, 82));
    assert_eq!(
        fault,
        "owner start: Capacity { slots: 43, puts: 2, read_ops: 40, buffers: 82 }"
    );
}

/// Of eleven request slots the PUT cap of two leaves nine for reads to back, one more than the eight read operations of the shape a grant of 131,072 bytes selects. The arena's 16 response buffers back five reads at three a read under that shape's read-ahead of one, so the buffers refuse the owner's start as well.
#[test]
fn an_attach_under_the_serving_gate_at_a_131_072_grant_runs_with_the_selected_bounds() {
    let fault = runs_with_the_bounds(selected(131_072), 131_072, (11, 16));
    assert!(
        fault.starts_with("owner start: Capacity { slots: 11, puts: 2, read_ops: 8"),
        "{fault}"
    );
}

/// Over an arena of 16 response buffers, which back eight GETs at two a read, an owner starts with a table of 40 request slots whose PUT cap is 32: a PUT's record holds no read operation record, so the eight slots the cap leaves are the ones a read backs, within the shape's 40 read operations. The three start checks that read the fixture hold with both sides stated: 32 PUTs of window 4 against the pool's 128 data packets, 32 PUTs against a fill capacity of 32, and the floor of 32 promises against the low mark.
#[test]
fn a_table_of_forty_slots_starts_under_the_serving_gate_with_thirty_two_puts_beside_eight_read_backed_slots()
 {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(EBS.table_depth), EBS.buffer_bytes);
    let arena = arena_of((16, 33), (EBS.buffer_bytes, EBS.buffer_bytes));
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

    let wide = Endpoint {
        config: WIDE_OWNER,
        ..endpoint(&wire, &receive)
    };
    let attached = attachment(&storage, EBS.table_depth);
    let owner = brought_up(&gate, tenure, attached, wide, turns(&control));

    let stop = AtomicBool::new(true);
    stopped(serve(
        &gate,
        owner,
        &stop,
        turns(&control),
        |_, _| None,
        &mut std::io::sink(),
        u64::MAX,
    ));
}

/// The first principal's client over `end` with `slots` request slots, each holding a window of four fragments in `pool`.
fn client_of<'m>(
    slots: u32,
    (pool, releases): (&'m PacketPool<'m>, &'m Releases),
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
    let capacity = 8.try_into().expect("a positive capacity");
    let routes = ShardRoutes::new(capacity, &mut EngineBudget::new(1 << 20));
    let routes = std::sync::Arc::new(routes.expect("the routes fit the budget"));
    let nonce = |nonce: &mut [u8; 16]| {
        nonce[0] = 2;
        Ok(())
    };
    configured_client(
        0,
        config,
        pool,
        releases,
        end,
        Box::default(),
        nonce,
        routes,
    )
}

/// Under the serving gate one client holds 32 GETs of 32 keys live at once. The owner restarts over a warm volume of 32 resident objects with the shape's storage, a device that grants the shape's table and an arena of two response buffers for each of the shape's read operations, under a request table of 40 slots that one peer may fill, a PUT cap of two and a reply ring of 12 entries, the least an owner's start admits for a peer that may hold 40 read-backed GETs. While the device executes no command, it holds a command of 32 distinct read operations and the owner's census reads 32 active requests with no GET refused for pressure; once the device runs, each GET completes with its object's bytes. Each object holds 44 bytes, four of metadata and a body of 40, so the completions are of small reads: the case exercises no transfer of an extent's length.
#[test]
fn thirty_two_gets_of_one_client_stand_live_at_the_device_under_the_serving_gate_and_each_completes_with_its_bytes()
 {
    let gate = HostGate::serving();
    let warm = tenure_a_with(32, |n| content(n, n));
    let store = shard_store(warm.named, false);
    let registry = own_holds();
    let grant = (u32::from(EBS.table_depth), EBS.buffer_bytes);
    let (disk, control) = device_over(
        crate::bind::DeviceKind::Ebs,
        &registry,
        (warm.media, own()),
        grant,
    );
    let arena = arena_of((2 * EBS.read_ops, 9), (EBS.buffer_bytes, EBS.buffer_bytes));
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();
    let local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
    let restart = (Role::Restart, &store, local, own());
    let tenure = recovered_as(&gate, restart, (disk, &arena, &clock), Box::new(ZeroClock));

    let storage = storage_of(EBS);
    let (wire, client_wire) = (Wire::new(), Wire::holding(136));
    let (receive, client_pool) = (wire.pool(), client_wire.pool());
    let releases = Releases::new(32, &mut EngineBudget::new(1 << 20)).expect("a release board");
    let (client_end, owner_end, net) = network(64, 8384, 21, [Faults::default(); 2]);
    let client = RefCell::new(client_of(32, (&client_pool, &releases), client_end));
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
            serve: ServeConfig {
                replies: 12,
                ..WIDE_OWNER.serve
            },
            ..WIDE_OWNER
        },
        ..endpoint_on(&wire, &receive, owner_end)
    };
    let attached = attachment(&storage, EBS.table_depth);
    let owner = brought_up(&gate, tenure, attached, forty, &round);
    assert_eq!(residents(&storage), 32);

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
                // The read operations with a command at the device: a held command the volume bound to no read counts for none.
                let bound = owner.volume_bound().0;
                let reads: BTreeSet<u32> = (control.held().iter())
                    .filter_map(|held| bound.iter().find(|(token, _)| *token == held.token))
                    .filter_map(|(_, bound)| match bound {
                        Bound::Read { slot, .. } => Some(*slot),
                        _ => None,
                    })
                    .collect();
                let refused = owner.serve_report().refused_pressure;
                standing = Some((reads.len(), owner.census(), refused));
                // The device runs again once every GET's read stands at it, or 1,000 rounds behind the GETs where one never does.
                frozen.set(reads.len() < 32 && now < asked + 100_000);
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
        "the read operations at the device, the owner's census and its pressure refusals while the device stood still"
    );
    let client = client.into_inner();
    for (n, get, bytes) in gets {
        assert_eq!(
            (client.outcome(get), bytes),
            (Some(Fetched::Complete), content(n, n)),
            "object {n}"
        );
    }
    stopped(served);
}

/// A start-up of `storage` over `arena` at `depth` under the serving gate, over a device of `queue_depth` commands
/// and `max_transfer` bytes, ends with `refusal` ahead of the volume's attach: the driver comes back, the device
/// took no command past the fencer's sequence, and the budget and the storage stand as they were. The refusal
/// took nothing of the storage: it then starts under `admitting` over a device whose queue and largest transfer
/// are the composition's own depth and read buffer. A start-up the serving gate admits panics with
/// `unexpected_success`, the caller's words for it.
fn refused_before_the_attach(
    (storage, arena, depth): (&Storage<TestPlatform>, &BufferArena<TestPlatform>, u16),
    (queue_depth, max_transfer): (u32, u32),
    refusal: ShapeRefusal,
    admitting: &HostGate,
    unexpected_success: &str,
) {
    let gate = HostGate::serving();
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);

    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, queue_depth, max_transfer);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, arena, &clock);
    let (sequence, medium) = (commands(&registry), issued(&control));
    let labels = label_store();
    let (mut held, asked) = (client(&labels), labels.0.borrow().asked());
    let started = start_up(
        &gate,
        tenure,
        attachment(storage, depth),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut crate::host::renewal::Renewal::new(&mut held)),
    );
    let Err(unbrought) = started else {
        panic!("{unexpected_success}");
    };
    assert_eq!(labels.0.borrow().asked(), asked, "no label request");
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
    let buffer = arena.config().pool(PoolKind::ReadResponse).buffer_len;
    let (disk, control) = device(&registry, u32::from(depth), buffer);
    let clock = Driving::new(&control, []);
    let tenure = acquired(admitting, disk, arena, &clock);
    let started = start_up(
        admitting,
        tenure,
        attachment(storage, depth),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let owner = started.unwrap_or_else(|unbrought| {
        panic!(
            "the refused storage ended {:?} under the admitting gate",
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
    let composed = (&storage_of(EBS), &arena(262_144, 262_144), EBS.table_depth);
    refused_before_the_attach(
        composed,
        (39, 262_144),
        refusal,
        &HostGate::serving(),
        "the start-up passed the shape's admission",
    );
}

#[test]
fn a_device_whose_queue_grants_fewer_commands_than_the_selected_table_is_refused_before_the_attach()
{
    let refusal = ShapeRefusal::Table(TableError::DepthExceedsDevice {
        depth: 24,
        queue_depth: 20,
    });
    let shape = selected(131_072);
    let composed = (
        &storage_of(shape),
        &arena(131_072, 131_072),
        shape.table_depth,
    );
    refused_before_the_attach(
        composed,
        (20, 131_072),
        refusal,
        &HostGate::serving(),
        "the start-up passed the shape's admission",
    );
}

#[test]
fn a_grant_whose_buffer_is_below_the_record_chunk_is_refused_before_the_attach() {
    let refusal = ShapeRefusal::HeaderFit {
        granted: 4096,
        chunk: CHUNK,
    };
    let composed = (&storage_of(EBS), &arena(262_144, 262_144), EBS.table_depth);
    refused_before_the_attach(
        composed,
        (40, 4096),
        refusal,
        &HostGate::serving(),
        "the start-up passed the shape's admission",
    );
}

#[test]
fn a_largest_transfer_below_one_unit_is_refused_as_the_geometry_s_ahead_of_the_header_fit() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, u32::from(EBS.table_depth), 4095);
    let (storage, arena) = (storage_of(EBS), arena(262_144, 262_144));
    assert_eq!(
        HostGate::serving()
            .admit(&storage, &arena, &disk, 16, &HostGrant::UNSTATED)
            .map(drop),
        Err(ShapeRefusal::Table(TableError::Geometry(
            DeviceGeometryError::ZeroMaxTransfer { max_transfer: 4095 }
        )))
    );
}

#[test]
fn a_grant_selects_the_ebs_shape_at_262_144_and_above_and_a_power_of_two_buffer_below_it() {
    for granted in [262_144, 266_240, 1 << 20] {
        assert_eq!(AttachShape::select(granted, CHUNK), Ok(EBS), "{granted}");
    }
    let at = |granted| AttachShape::select(granted, CHUNK).map(|shape| shape.buffer_bytes);
    for (granted, buffer) in [
        (258_048, 131_072),
        (196_608, 131_072),
        (131_072, 131_072),
        (126_976, 65_536),
        (65_536, 65_536),
        (8192, 8192),
    ] {
        assert_eq!(at(granted), Ok(buffer), "{granted}");
    }
    assert_eq!(
        AttachShape::select(196_608, CHUNK),
        AttachShape::select(131_072, CHUNK)
    );
    assert_eq!(
        selected(131_072),
        AttachShape {
            read_ops: 8,
            read_commands: 16,
            read_ahead: 1,
            buffer_bytes: 131_072,
            table_depth: 24,
            metadata_commands: 1,
            write_join: 0,
        }
    );
    for granted in [0, 4096] {
        assert_eq!(
            AttachShape::select(granted, CHUNK),
            Err(ShapeRefusal::HeaderFit {
                granted,
                chunk: CHUNK
            })
        );
    }
}

#[test]
fn the_serving_gate_admits_the_composition_a_196_608_grant_selects() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 24, 196_608);
    let shape = selected(131_072);
    let (storage, arena) = (storage_of(shape), arena(131_072, 131_072));
    assert_eq!(
        HostGate::serving()
            .admit(
                &storage,
                &arena,
                &disk,
                shape.table_depth,
                &HostGrant::UNSTATED
            )
            .map(drop),
        Ok(())
    );
}

#[test]
fn a_device_whose_atomic_unit_exceeds_its_command_is_refused_at_the_volume_attach_with_the_driver_back()
 {
    let _unit = crate::storage::volume_fixture::Unit::hold(16_384);
    let gate = HostGate::serving();
    let shape = selected(8192);
    let (arena, storage) = (arena(8192, 8192), storage_of(shape));
    let wire = Wire::new();
    let receive = wire.pool();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(shape.table_depth), 8192);
    let clock = Driving::new(&control, []);
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let log = fresh_tests::Log::default();
    let limits = disk.reservation_limits().expect("a reserving driver");
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let looked = recover(
        (&gate, &Source::INITIAL),
        (Role::Fresh, reached_over(&store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&store),
            local: &mut fresh_tests::records(&log),
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        Fencer::new(&gate, connected(disk, fresh_own()), limits, &arena, &clock),
        Box::new(ZeroClock),
        (&mut attempts, 0),
    );
    let crate::host::recover::Recovery::Ended(ended) = looked else {
        panic!("a first acquisition activated over a device its attach refuses");
    };
    let area = crate::failover::fresh::Check::Activation(crate::storage::activation::Fault::Held(
        crate::storage::Unwritten::Area,
    ));
    assert_eq!(
        (&ended.exit, &ended.cause),
        (
            &Exit::Rerun(crate::host::Rerun::Unactivated),
            &Some(crate::host::cause::Cause::Fresh(area))
        )
    );
    assert_eq!(issued(&control), 0, "the look sends no medium command");
    let crate::host::fencer::Release::Driver(disk) = ended.device else {
        panic!("the look's end returns the driver");
    };
    let tenure = tenure(recover(
        (&gate, &Source::INITIAL),
        (Role::Restart, reached_over(&store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&store),
            local: &mut fresh_tests::holding(&log, fresh_tests::local_record()),
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        Fencer::new(&gate, connected(disk, fresh_own()), limits, &arena, &clock),
        Box::new(ZeroClock),
        (&mut attempts, 0),
    ));
    let medium = issued(&control);
    let labels = label_store();
    let (mut held, asked) = (client(&labels), labels.0.borrow().asked());
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, shape.table_depth),
        endpoint(&wire, &receive),
        &mut EngineBudget::new(1 << 26),
        Some(&mut crate::host::renewal::Renewal::new(&mut held)),
    );
    let Err(unbrought) = started else {
        panic!("a unit of 16,384 bytes attached over commands of 8,192");
    };
    assert_eq!(issued(&control), medium, "no medium command");
    assert_eq!(labels.0.borrow().asked(), asked, "no label request");
    assert_eq!(
        unbrought.exit,
        Exit::Fault(format!(
            "volume attach: {:?}",
            AttachError::Profile(DeriveRefusal::Atomics(AtomicsRefusal::UnitExceedsCommand {
                unit_bytes: 16_384,
                command: 8192,
            }))
        ))
    );
    assert!(
        matches!(unbrought.custody, Custody::Driver { .. }),
        "the driver comes back"
    );
    assert!(!storage.is_issued());
    drop(release(unbrought.custody, &control));
}

fn refuses_each_input_that_departs(shape: AttachShape, granted: u32) {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, u32::from(shape.table_depth), granted);
    let buffer = shape.buffer_bytes;
    let (storage, arena, depth) = (storage_of(shape), arena(buffer, buffer), shape.table_depth);
    assert_eq!(
        gate.admit(&storage, &arena, &disk, depth, &HostGrant::UNSTATED)
            .map(drop),
        Ok(())
    );

    let departs = |member, held, shape| {
        Err(ShapeRefusal::Departs {
            member,
            held,
            shape,
        })
    };
    let more_ops = storage_of(AttachShape {
        read_ops: shape.read_ops + 1,
        ..shape
    });
    let fewer_commands = storage_of(AttachShape {
        read_commands: shape.read_commands - 1,
        ..shape
    });
    let ahead = storage_of(AttachShape {
        read_ahead: shape.read_ahead ^ 1,
        ..shape
    });
    let two_metadata = storage_of(AttachShape {
        metadata_commands: 2,
        ..shape
    });
    let joined = storage_of(AttachShape {
        write_join: 262_144,
        ..shape
    });
    for (storage, member, held, held_by_shape) in [
        (
            &more_ops,
            ShapeMember::ReadOps,
            shape.read_ops + 1,
            shape.read_ops,
        ),
        (
            &fewer_commands,
            ShapeMember::ReadCommands,
            shape.read_commands - 1,
            shape.read_commands,
        ),
        (
            &ahead,
            ShapeMember::ReadAhead,
            u32::from(shape.read_ahead ^ 1),
            u32::from(shape.read_ahead),
        ),
        (&two_metadata, ShapeMember::MetadataCommands, 2, 1),
        (&joined, ShapeMember::WriteJoin, 262_144, shape.write_join),
    ] {
        assert_eq!(
            gate.admit(storage, &arena, &disk, depth, &HostGrant::UNSTATED)
                .map(drop),
            departs(member, held, held_by_shape),
            "{member:?}"
        );
    }
    let half = buffer / 2;
    assert_eq!(
        gate.admit(
            &storage,
            &self::arena(half, buffer),
            &disk,
            depth,
            &HostGrant::UNSTATED
        )
        .map(drop),
        departs(ShapeMember::ReadBuffer, half, buffer)
    );
    assert_eq!(
        gate.admit(
            &storage,
            &self::arena(buffer, half),
            &disk,
            depth,
            &HostGrant::UNSTATED
        )
        .map(drop),
        departs(ShapeMember::ReceiveBuffer, half, buffer)
    );
    for depth in [depth - 1, depth + 1] {
        assert_eq!(
            gate.admit(&storage, &arena, &disk, depth, &HostGrant::UNSTATED)
                .map(drop),
            departs(
                ShapeMember::TableDepth,
                u32::from(depth),
                u32::from(shape.table_depth)
            )
        );
    }
    assert_eq!(
        gate.admit(&more_ops, &arena, &disk, depth - 1, &HostGrant::UNSTATED)
            .map(drop),
        departs(ShapeMember::ReadOps, shape.read_ops + 1, shape.read_ops)
    );
}

#[test]
fn the_serving_gate_refuses_each_input_that_departs_from_the_shape() {
    refuses_each_input_that_departs(EBS, 262_144);
}

#[test]
fn the_serving_gate_refuses_each_input_that_departs_from_the_shape_a_131_072_grant_selects() {
    refuses_each_input_that_departs(selected(131_072), 131_072);
}

#[test]
fn an_ebs_composition_over_a_131_072_grant_departs_at_its_first_member() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, u32::from(EBS.table_depth), 131_072);
    let (storage, arena) = (storage_of(EBS), arena(262_144, 262_144));
    assert_eq!(
        HostGate::serving()
            .admit(&storage, &arena, &disk, 16, &HostGrant::UNSTATED)
            .map(drop),
        Err(ShapeRefusal::Departs {
            member: ShapeMember::ReadOps,
            held: 40,
            shape: 8,
        })
    );
}

/// The control of the shape's 40 read operations. A composition of eight read operations and eight read commands under a table of 16, over a device of that grant, is refused by the serving gate's exact match at the first member that departs, its read operations: the start ends with the driver returned, no device command behind the fencer's sequence and nothing charged. It claims no attach of the storage: the fixture gate, which admits every shape, then starts the same storage.
#[test]
fn a_composition_of_eight_read_operations_is_refused_under_the_serving_gate_at_its_first_departing_member()
 {
    let eight = AttachShape {
        read_ops: 8,
        read_commands: 8,
        table_depth: 16,
        ..EBS
    };
    let storage = storage_of(eight);
    let arena = arena(eight.buffer_bytes, eight.buffer_bytes);
    let refusal = ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held: 8,
        shape: 40,
    };
    refused_before_the_attach(
        (&storage, &arena, eight.table_depth),
        (u32::from(eight.table_depth), eight.buffer_bytes),
        refusal,
        &HostGate::qualified(),
        "a composition of eight read operations started under the serving gate",
    );
}

#[test]
fn a_qualified_gate_admits_a_fixture_composition_that_the_serving_gate_refuses() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 8, 16_384);
    let (storage, arena) = (crate::storage::warm_sim::storage(1), arena(16_384, 16_384));
    assert_eq!(
        HostGate::qualified()
            .admit(&storage, &arena, &disk, 8, &HostGrant::UNSTATED)
            .map(drop),
        Ok(())
    );
    assert_eq!(
        HostGate::serving()
            .admit(&storage, &arena, &disk, 8, &HostGrant::UNSTATED)
            .map(drop),
        Err(ShapeRefusal::Departs {
            member: ShapeMember::ReadOps,
            held: 4,
            shape: 8,
        })
    );
}

/// With the EBS shape fixed, `HostGate::serving()` returns `ShapeRefusal::Kind(kind)` for `DeviceKind::Nvme` and
/// `DeviceKind::Hdd`.
#[test]
fn the_serving_gate_refuses_a_driver_of_kind_nvme_or_hdd_by_its_kind_before_the_attach() {
    use crate::bind::DeviceKind;
    let (queue, grant) = (u32::from(EBS.table_depth), EBS.buffer_bytes);
    let (storage, arena) = (storage_of(EBS), arena(grant, grant));
    let depth = EBS.table_depth;
    let registry = shared_table(Vec::new());
    let (ebs, _control) = device_of(DeviceKind::Ebs, &registry, queue, grant);
    assert_eq!(
        HostGate::serving()
            .admit(&storage, &arena, &ebs, depth, &HostGrant::UNSTATED)
            .map(drop),
        Ok(()),
        "premise: the composition holds the ebs shape"
    );
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let registry = shared_table(Vec::new());
        let (disk, _control) = device_of(kind, &registry, queue, grant);
        let refusal = ShapeRefusal::Kind(kind);
        assert_eq!(
            HostGate::serving()
                .admit(&storage, &arena, &disk, depth, &HostGrant::UNSTATED)
                .map(drop),
            Err(refusal),
            "{kind}: a gate that admits by the attach shape alone passes this driver"
        );
        assert!(
            matches!(
                HostGate::serving()
                    .admit(&storage, &arena, &ebs, depth - 1, &HostGrant::UNSTATED)
                    .map(drop),
                Err(ShapeRefusal::Departs { .. })
            ),
            "premise: one slot below the shape's depth the shape refuses the ebs driver"
        );
        assert_eq!(
            HostGate::serving()
                .admit(&storage, &arena, &disk, depth - 1, &HostGrant::UNSTATED)
                .map(drop),
            Err(refusal),
            "{kind}: a gate that checks the shape ahead of the kind reads the shape's refusal here"
        );
        assert_eq!(
            HostGate::qualified()
                .admit(&storage, &arena, &disk, depth, &HostGrant::UNSTATED)
                .map(drop),
            Ok(()),
            "{kind}: the fixture gate"
        );

        let gate = HostGate::serving();
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let registry = shared_table(Vec::new());
        let (disk, control) = device_of(kind, &registry, queue, grant);
        let clock = Driving::new(&control, []);
        let tenure = acquired(&gate, disk, &arena, &clock);
        let issued = |control: &SimControl| {
            control.accepted(Operation::Read) + control.accepted(Operation::Write)
        };
        let (sequence, medium) = (commands(&registry), issued(&control));
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage, depth),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let Err(unbrought) = started else {
            panic!("{kind}: the start-up passed the serving gate and reached the volume's attach");
        };
        let named = match kind {
            DeviceKind::Nvme => "attach shape: Kind(nvme)",
            _ => "attach shape: Kind(hdd)",
        };
        assert_eq!(unbrought.exit, Exit::Fault(named.to_owned()), "{kind}");
        assert!(
            matches!(unbrought.custody, Custody::Driver { .. }),
            "{kind}: the driver comes back"
        );
        assert_eq!(
            (commands(&registry), issued(&control)),
            (sequence, medium),
            "{kind}: no device command after the sequence's"
        );
        assert_eq!(budget.used(), 0, "{kind}");
        assert!(!storage.is_issued(), "{kind}");
        drop(release(unbrought.custody, &control));
    }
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
                    (&gate, &Source::INITIAL),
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

/// The shape check reads the driver's reservation limits once, for the reservation commands and the Report
/// deadline the shape is derived from. Volume attach then reads them twice during pre-claim checks and four
/// times during post-claim command-table construction.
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
    // `passes` counts successful reservation-limit reads before the next read unwinds. `claimed` distinguishes a
    // command-table build unwind from a pre-claim check unwind.
    let reads = (0..7).map(|passes| (passes, passes >= 3));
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
        let medium = issued(&control);
        let labels = label_store();
        let (mut held, asked) = (client(&labels), labels.0.borrow().asked());
        LIMITS_UNWIND_BEHIND.set(Some(passes));
        let started = catch_unwind(AssertUnwindSafe(|| {
            start_up(
                &gate,
                tenure,
                attachment(&storage, EBS.table_depth),
                endpoint(&wire, &receive),
                &mut budget,
                Some(&mut crate::host::renewal::Renewal::new(&mut held)),
            )
            .is_ok()
        }));
        let left = LIMITS_UNWIND_BEHIND.replace(None);
        let at = format!("{passes} {unwinds}");
        assert_eq!(issued(&control), medium, "{at}: no medium command");
        assert_eq!(labels.0.borrow().asked(), asked, "{at}: no label request");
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

    fn rx_drawn(&self) -> u64 {
        self.0.rx_drawn()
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

#[path = "gate_served_tests.rs"]
mod served;

/// Under a stated rate the serving gate holds a start to the shape its kind's queue of 192 gives and returns
/// the shape the start attaches with. The volume ends 16,000 operations a second, 800 in half the Report
/// deadline of 100 ms, so the queue binds: 128 reads in a table of 192. A driver that keeps 192 commands
/// returns that shape. One that keeps 64 returns 46 reads in a table of 64, and one that keeps 48 returns 34 in
/// 48, each worked by hand in the rule's own cases, with the buffers of the asked shape. A start composed for
/// the lower counts, and one that kept the `ebs` shape, are refused by their first member: the storage holds
/// what the start asked. A driver of 15 commands is refused under the 16 of the `ebs` table. A volume of 100
/// operations a second ends 5 commands in that time and is refused by the bound. With no rate stated the same
/// drivers hold the `ebs` shape at each queue.
#[test]
fn the_serving_gate_holds_a_start_to_the_shape_it_asked_and_returns_the_counts_its_driver_keeps() {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let limits = crate::storage::ReservationLimits::new(8, 2, 100_000, 100_000);
    let limits = limits.expect("limits of a Report deadline of 100 ms");
    let driver = |queue| device(&registry, queue, 262_144).0.with_limits(limits);
    let io2 = HostGrant {
        read_bytes: 64 << 20,
        write_bytes: 24 << 20,
        operations: Some(16_000),
        bytes: None,
        clients: 2,
        extents: 1,
        open_writes: None,
    };
    let shape = |reads, table_depth| AttachShape {
        read_ops: reads,
        read_commands: reads,
        table_depth,
        ..EBS
    };
    let (asked, arena) = (shape(128, 192), arena(262_144, 262_144));
    let kept = |queue, held: AttachShape| {
        let admitted = gate.admit(
            &storage_of(held),
            &arena,
            &driver(queue),
            held.table_depth,
            &io2,
        );
        admitted.map(|shaped| shaped.map(|shaped| (shaped.shape, shaped.read_buffers, shaped.puts)))
    };
    assert_eq!(kept(192, asked), Ok(Some((asked, 256, 32))));
    assert_eq!(kept(64, asked), Ok(Some((shape(46, 64), 256, 15))));
    assert_eq!(kept(48, asked), Ok(Some((shape(34, 48), 256, 11))));
    let departs = |held, shape| ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held,
        shape,
    };
    for queue in [64, 192] {
        assert_eq!(
            kept(queue, shape(46, 64)),
            Err(departs(46, 128)),
            "a queue of {queue}"
        );
        assert_eq!(kept(queue, EBS), Err(departs(8, 128)), "a queue of {queue}");
    }
    assert_eq!(
        kept(15, asked),
        Err(ShapeRefusal::BelowToday {
            member: ShapeMember::TableDepth,
            derived: 15,
            today: 16,
        })
    );
    let slow = HostGrant {
        operations: Some(100),
        ..io2
    };
    assert_eq!(
        gate.admit(&storage_of(EBS), &arena, &driver(192), 16, &slow)
            .map(drop),
        Err(ShapeRefusal::ReportBound {
            bound: 5,
            today: 16
        })
    );
    for queue in [64, 192] {
        let unstated = HostGrant::UNSTATED;
        let admitted = gate.admit(&storage_of(EBS), &arena, &driver(queue), 16, &unstated);
        assert_eq!(
            admitted.map(|shaped| shaped.map(|shaped| shaped.shape)),
            Ok(Some(EBS))
        );
        let raised = gate.admit(&storage_of(asked), &arena, &driver(queue), 192, &unstated);
        assert_eq!(raised.map(drop), Err(departs(128, 8)), "a queue of {queue}");
    }
}
