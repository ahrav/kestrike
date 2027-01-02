//! The complete bypass stack on the approved host pair: an owner serves
//! records read from its EBS volume through the SPDK driver over its ENA
//! port, and the client fetches them through its own, each over the one
//! shared registration of its arena.
//!
//! The host-pair tests are ignored by default and require
//! `KESTRIKE_MAPPINGS` to name the mappings file `kestrike-bind` wrote.
//! The owner's volume attach takes its session from the soak store in that
//! state directory, as the soak and the SPDK volume tests do, so the owner's
//! state directory is a persistent 0700 directory of the running user under
//! ancestors only root or that user can write, outside `/run` and
//! `/var/run`, such as `/var/lib/kestrike/owner-1`. Each owner process binds its volume and ENI into its
//! own state directory, and each client process its ENI. Right before an owner's bind,
//! `scripts/bind-holders.sh` exits 0 for its volume's controller: no process holds the volume's
//! namespace open, which the bind's own check can miss
//! (`docs/runbooks/failover/RB-bind-volume.md`). Each process runs
//! as root, pinned to its own core with `taskset`, with hugepages reserved.
//! At a client, `KESTRIKE_PEER` names the owner's ENI address and
//! `KESTRIKE_CLIENT` the client's index among the owner's peers (0 by
//! default); at an owner, `KESTRIKE_PEER` lists its clients' ENI
//! addresses, comma-separated, in index order. Start the owner, which serves
//! for `KESTRIKE_SERVE_SECONDS` (600 by default), then the client:
//!
//! ```text
//! sudo KESTRIKE_MAPPINGS=/var/lib/kestrike/owner-1/mappings KESTRIKE_PEER=<client ENI IPv4> \
//!     taskset -c 2 target/debug/deps/kestrike-<hash> --ignored net::host_pair_tests::the_owner_serves_the_volume --nocapture
//! sudo KESTRIKE_MAPPINGS=/run/kestrike/mappings KESTRIKE_PEER=<owner ENI IPv4> \
//!     taskset -c 2 target/debug/deps/kestrike-<hash> --ignored net::host_pair_tests::the_client_fetches_the_volume --nocapture
//! ```
//!
//! At an owner, `KESTRIKE_OWNER_KEYS` sets the room of its storage: the
//! limit of its index's visible keys, with one object slot more in the
//! volume, which maintenance keeps free. `N` is the most visible keys the
//! storage can hold, an upper bound: a storage of room `N` holds up to `N`
//! objects that are each published once, the owner's four records among
//! them, where the volume's 64 MiB of payload and its watermarks hold their
//! bytes, and in a room above 28 a bucket chain of its index that is full
//! through its one overflow bucket, at 14 keys a bucket, can refuse a new
//! key below `N`; the start refuses a word that is no count or is below
//! four. At `N`
//! objects every further fill is refused, a put of a held key among them,
//! and maintenance evicts nothing to admit one, so a run that puts a held
//! key again counts that put as one more object. Without the word the
//! storage is the fixture's, of eight keys and eight object slots: seven
//! objects stay through maintenance, and an eighth takes the last slot until
//! maintenance evicts one. A word of 8 is therefore not the default.
//!
//! For the PUT run, the owner lists both client addresses in
//! `KESTRIKE_PEER` and grants each PUT. On the client host two processes
//! run, each with its own ENI bound into its own state directory, its own
//! `KESTRIKE_MAPPINGS` and its own core:
//! `net::host_pair_tests::the_client_puts_an_object_onto_the_volume` with
//! `KESTRIKE_CLIENT=0`, and, once it logged the PUT `Published`,
//! `net::host_pair_tests::an_independent_client_reads_the_put_back` with
//! `KESTRIKE_CLIENT=1`, within the owner's serve time. The owner writes
//! the PUT to its volume; the reader compares it against bytes it generates
//! itself.
//!
//! For the two-owner runs, each owner binds into its own state directory,
//! behind the same exit 0 of `scripts/bind-holders.sh` for its volume's
//! controller, with `kestrike-bind --state-dir <own> --other-state-dir <other>
//! --volume <id> --eni <id> --peer <client 0> --peer <client 1>`, and each
//! client its ENI with `--peer` for both owners. Start the two owners from
//! their own cores, each listing both client addresses, record
//! `HugePages_Free` from `/proc/meminfo` with both running, then two client processes
//! on the client host, each on its own ENI and core, running
//! `net::host_pair_tests::the_client_fetches_from_two_owners` with
//! `KESTRIKE_CLIENT` 0 and 1 and `KESTRIKE_PEERS` naming the two
//! owners in opposite orders, so both owners serve GETs at once. Each
//! client runs for `KESTRIKE_CLIENT_SECONDS` (900 by default), longer
//! than the owners serve. `KESTRIKE_STOPPED` names, by its index in the
//! client's `KESTRIKE_PEERS`, the owner that stops first, so the two
//! clients give opposite indices. In the first
//! run that owner has a shorter `KESTRIKE_SERVE_SECONDS` and stops
//! cleanly; in the second it is killed with `SIGKILL` while the clients
//! cycle. While the clients still cycle, `kestrike-bind --release
//! --state-dir` of the stopped owner's directory restores its devices,
//! `readlink /sys/bus/pci/devices/<bdf>/driver` shows the other owner's
//! controller and ENI still on `vfio-pci`, and the other owner keeps
//! serving exact bytes. The owner overwrites its volume's records. Once a
//! host's processes exited, `kestrike-bind --release --state-dir <dir>`
//! for each of its state directories returns its devices to their kernel
//! drivers.

mod end_to_end;
mod exercise;
mod hit_gate;
mod lent;
mod raw_wire;

use std::cell::RefCell;
use std::net::Ipv4Addr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) use self::lent::lent;
pub(crate) use self::raw_wire::{TAPE_LINES_BYTES, TAPE_ROW_BYTES, tape_bytes};
use super::Datagrams;
use super::adapters::{ID, fills_written, with_extent};
use super::auth::KeyEntry;
use super::client::{Client, ClientConfig, ClientMemory, GetRefused, SessionState};
use super::ena_hardware_tests::{
    BATCH, CLIENT_PORT, IgnoredTerm, OWNER_PORT, PATIENCE, POOLS, SPDK, Unexpected, count_apart,
    mappings, now_us, peer, recovery_watch, reservations, served, served_alone,
};
use super::fetch::{FragmentLease, Outcome, Releases};
use super::frame::Status;
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, LinkEnd, Net, TxRelease, network};
use super::observe::Cuts;
use super::owner::{Bundle, Keys, Owner, Shutdown};
use super::owner_tests::{
    MEASURED_OWNER, PRINCIPALS, TestOwner, client_config, entries, key, payload, pool, start,
};
use super::packet::PacketPool;
use super::requests::{RequestId, RequestTable};
use super::serving::Serving;
use super::upload::{PrepareRefused, SourceSlot, SupplyRefused, UploadOutcome};
use crate::bind::{Host, Mappings, OwnerLock};
use crate::native::{
    ArenaRegistration, Burst, CallerStage, Dataplane, DeviceStopped, EnaPort, PacketMempool, Port,
    Station, Unregistered, Wire, stations,
};
use crate::oracle::MAX_KEYS;
use crate::oracle::{
    ActionKind, CommandEvidence, KeyId, Label, Obligation, Outcome as OracleOutcome,
    Owner as OracleOwner, Recorder, Verdict, Written,
};
use crate::sim::round::{Act, Actor, round};
use crate::storage::device::scripted_reserving;
use crate::storage::device::{Native, Spdk};
use crate::storage::owner_fixture::{
    HARDWARE_METADATA_UNITS, SimControl, TestPlatform, arena_on, device_shaped,
    hardware_storage_holding, hardware_storage_on, heap_storage_on, heap_storage_with_metadata_on,
    publish, reserve,
};
use crate::storage::{
    BufferArena, BufferConfig, Disk, EngineBudget, FillReserveError, HugepageSize, Maintained,
    NodeMask, PoolKind, QuiesceStatus, SpdkDisk, Storage, TickConfig, Volume, WorkBudget,
    WritableFill,
};

/// The body and metadata lengths of the served records, keyed `key(n)` for
/// position `n` from 1: the three body sizes of the suite, the largest of
/// them within one extent, and one record of exactly 8,192 bytes on the
/// device. The final record occupies 8,192 bytes including its 116-byte
/// header: 108 fixed bytes and a two-entry chunk table.
const RECORDS: [(usize, usize); 4] = [(8_192, 48), (15_743, 48), (241_011, 48), (8_192 - 116, 0)];
const ROUNDS: usize = 3;
const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};
const SESSION: u64 = 0x4b36;
/// Payload bytes of the storage's volume; the fixture adds its metadata prefix, [`HARDWARE_METADATA_UNITS`] units for the hardware storage.
const RAW: usize = 64 << 20;
const BODY_CAP: usize = 512 << 10;
/// The engine budget of the volume attach in the owner's start.
const ATTACH_BUDGET: usize = 1 << 24;
/// The client's silence after its first round, during which the owner drains while no datagram is delivered to it and its payload pool takes descriptors back, by the device's reclamation or by the transport's own release of one the device did not take.
const QUIET: Duration = Duration::from_secs(2);
/// How long the client keeps fetching for the owner's close to meet GETs in flight.
const TAIL: Duration = Duration::from_secs(900);

/// Record `n`'s bytes, the oracle's content for its key and label in the corpus history.
fn record(n: usize) -> Vec<u8> {
    let (body, metadata) = RECORDS[n];
    Recorder::content(key_id(n), label(n), metadata as u32, body as u64)
}

#[test]
fn the_last_record_fills_exactly_8192_bytes() {
    let (body, metadata) = RECORDS[3];
    let layout = crate::storage::RecordConfig { chunk_len: 8192 }
        .validate()
        .unwrap()
        .layout(metadata as u32, body as u32);
    assert_eq!(layout.record_len(), 8192);
}

#[test]
fn the_host_pair_owner_keeps_a_write_command_per_peer() {
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    };
    let arena = BufferArena::initialize(
        &config.validate().unwrap(),
        TestPlatform::heap(4096),
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let storage = hardware_storage_on(RAW, BODY_CAP, PUT_METADATA);
    let disk = scripted_reserving(
        "scripted:host-pair-write-share",
        SPDK.queue_depth,
        reservations(),
    );
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture_limits(
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        ),
        u16::try_from(SPDK.queue_depth).unwrap(),
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .unwrap();
    assert!(
        volume.write_share() as usize >= PRINCIPALS.len(),
        "write share {} covers {} peers, the Owner::start put check",
        volume.write_share(),
        PRINCIPALS.len()
    );
}

/// No room that the fixture's build accepts overruns the budget of the
/// start's volume attach, so the build's refusal is the upper bound of the
/// word `KESTRIKE_OWNER_KEYS`. The case finds the largest room the build
/// accepts, by a bisection of at most 24 steps between the owner's four
/// records and a room the build refuses, and requires that the build refuses
/// the room one above it. It then attaches a volume over a storage of that
/// largest room on a scripted disk, with the start's queue depth,
/// reservations, tick and attach budget.
#[test]
fn the_largest_room_the_build_accepts_attaches_within_the_start_s_budget() {
    let builds = |room: usize| std::panic::catch_unwind(|| drop(owner_storage(Some(room)))).is_ok();
    let (mut accepted, mut refused) = (RECORDS.len(), 1usize << 24);
    assert!(builds(accepted) && !builds(refused), "the bisection's ends");
    while refused - accepted > 1 {
        let room = accepted + (refused - accepted) / 2;
        if builds(room) {
            accepted = room;
        } else {
            refused = room;
        }
    }
    assert!(
        !builds(accepted + 1),
        "the build refuses the room above {accepted}"
    );
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    };
    let arena = BufferArena::initialize(
        &config.validate().unwrap(),
        TestPlatform::heap(4096),
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let storage = owner_storage(Some(accepted));
    let disk = scripted_reserving(
        "scripted:host-pair-largest-room",
        SPDK.queue_depth,
        reservations(),
    );
    let refusal = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture_limits(
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        ),
        u16::try_from(SPDK.queue_depth).unwrap(),
        TICK,
        &mut EngineBudget::new(ATTACH_BUDGET),
    )
    .map_err(|(error, _)| error)
    .err();
    assert!(
        refusal.is_none(),
        "no room that the build accepts overruns the attach's budget, so the build's refusal is the word's upper bound: a volume over a storage of room {accepted}, the largest, attaches, and not {refusal:?}"
    );
}

/// The room the word `KESTRIKE_OWNER_KEYS` asks, as the module's text
/// defines it; `None` where the word is absent.
///
/// # Panics
///
/// Where the word is set and is no count, or is a count below the owner's
/// records.
fn room(word: Option<&std::ffi::OsStr>) -> Option<usize> {
    let text = word?.to_str().expect("KESTRIKE_OWNER_KEYS is text");
    let keys: usize = text.parse().expect("KESTRIKE_OWNER_KEYS is a count");
    assert!(
        keys >= RECORDS.len(),
        "KESTRIKE_OWNER_KEYS of {keys} holds the owner's {} records",
        RECORDS.len()
    );
    Some(keys)
}

/// The storage of the owner's start: the fixture's where `room` is `None`,
/// and of that room otherwise.
fn owner_storage(room: Option<usize>) -> Storage<TestPlatform> {
    match room {
        Some(keys) => hardware_storage_holding(RAW, BODY_CAP, PUT_METADATA, keys),
        None => hardware_storage_on(RAW, BODY_CAP, PUT_METADATA),
    }
}

/// The reader of the owner's room takes an absent word for the fixture's
/// storage and a count of four or more for that room. It refuses every other
/// word: text that is no count, a count below the owner's four records, and
/// a word that is no text, which a reader through `std::env::var` takes for
/// an absent one. A room whose slot count passes `usize`, a room whose tables
/// pass the storage's engine budget and a room of zero fail where the
/// storage is built.
#[test]
fn the_owner_s_room_is_absent_or_a_count_that_holds_its_records() {
    use std::os::unix::ffi::OsStrExt;
    let word = |bytes: &'static [u8]| room(Some(std::ffi::OsStr::from_bytes(bytes)));
    assert_eq!(room(None), None);
    assert_eq!(word(b"4"), Some(4));
    assert_eq!(word(b"12"), Some(12));
    let refused: [&[u8]; 7] = [
        b"",
        b"x",
        b"-1",
        b"0",
        b"3",
        b"99999999999999999999",
        b"\xff",
    ];
    for bytes in refused {
        let read = std::panic::catch_unwind(|| word(bytes));
        assert!(read.is_err(), "the word {bytes:?} is refused");
    }
    for keys in [0, 1 << 24, usize::MAX] {
        let built = std::panic::catch_unwind(|| drop(owner_storage(Some(keys))));
        assert!(built.is_err(), "a room of {keys} is refused at the build");
    }
}

/// The owner's storage of room twelve holds twelve objects at once, through
/// a maintenance call, and no thirteenth. The twelve are four of the owner's
/// record lengths and eight more: bodies of 8,192, 15,743, 200,000 and
/// 241,011 bytes, three of 30,000 bytes, and one of the put's body and
/// metadata lengths. Each is published once through a simulated device under
/// a key of its position, with generated bytes, and a fill-service pass
/// behind each publication frees its fill record. One maintenance call then
/// runs its headroom stage to its end, reads no stage short and evicts
/// nothing. Every key is still found, the slot ledger counts twelve
/// residents and one free slot, and a thirteenth key's reservation is
/// refused by the index.
///
/// Empty, a storage's free slots are its slot count, and its index's visible
/// limit is its room's key count. The case reads both of the storage that
/// `owner_storage` builds from the room that `room` returns for a word. No
/// word gives the fixture's eight slots and eight keys. The word `8` gives
/// nine slots and eight keys, so it is not the storage of no word. The word
/// `256` gives 257 slots and 256 keys: a room above the twelve keys the case
/// fills is read as its count and built with that count as the key limit.
#[test]
fn the_owner_s_storage_with_its_room_set_holds_the_twelfth_key() {
    let slots =
        |storage: &Storage<TestPlatform>| storage.pool_report().unwrap().ledger.unwrap().slots;
    // The word as the environment holds it, the room it asks, and the empty storage's free slots and visible keys.
    for (word, asked, free, visible) in [
        (None, None, 8, 8),
        (Some("8"), Some(8), 9, 8),
        (Some("256"), Some(256), 257, 256),
    ] {
        let read = room(word.map(std::ffi::OsStr::new));
        assert_eq!(read, asked, "the room of the word {word:?}");
        let storage = owner_storage(read);
        assert_eq!(slots(&storage).free, free, "the free slots of {word:?}");
        let limit = storage.index_geometry().unwrap().shards()[0].visible;
        assert_eq!(limit, visible, "the visible keys of {word:?}");
    }
    let storage = owner_storage(Some(12));
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let capacity = RAW + HARDWARE_METADATA_UNITS as usize * crate::storage::IO_UNIT;
    let mut device = device_shaped(&storage, &buffers, 8, 128 << 10, capacity as u64);
    let fill = [8_192, 15_743, 200_000, 241_011].map(|body| (body, 48));
    let held = [
        &RECORDS[..],
        &fill[..],
        &[(30_000, 48); 3],
        &[(PUT_BODY, PUT_METADATA)],
    ]
    .concat();
    for (n, &(body, metadata)) in held.iter().enumerate() {
        let bytes = payload(metadata + body, n as u64);
        publish(&storage, &mut device, &key(n as u8 + 1), metadata, &bytes);
        storage
            .service_fills(
                crate::index::ShardIndex(0),
                2,
                &mut WorkBudget::new(1 << 12),
            )
            .unwrap();
    }
    let maintained = storage.maintain(&mut WorkBudget::new(1 << 20));
    assert!(
        matches!(maintained, Ok(Maintained::Open(report)) if report.headroom.done),
        "the maintenance call ran its headroom stage to its end"
    );
    let totals = storage.maintain_totals();
    assert_eq!(
        (totals.evicted, totals.short_stages),
        (0, 0),
        "maintenance found its free slot and evicted nothing"
    );
    let mut reader = storage.register().unwrap();
    for name in 1..=held.len() as u8 {
        let found = reader.lookup(&key(name), 4, &mut WorkBudget::new(1 << 16));
        assert!(found.is_ok(), "key {name} is held");
    }
    let ledger = slots(&storage);
    assert_eq!((ledger.resident, ledger.free), (12, 1));
    let thirteenth = reserve(&storage, &key(13), 48, 30_000).err();
    assert!(
        matches!(thirteenth, Some(FillReserveError::IndexFull)),
        "the index refuses a thirteenth key"
    );
}

/// The owner attaches its volume's controller and its ENA port to one
/// registration, verifies it, passes the storage canary and starts the port;
/// it publishes every record through the volume, writes the PUT a granted
/// client sends to the volume, and serves them until its
/// time passes, requiring, when it serves one client, that some request
/// drained while no datagram was delivered to the owner and a descriptor
/// went back to the payload pool, by the device's reclamation or by the
/// transport's own release of one the device did not take. It then closes
/// once a request is
/// live, meeting requests whose reads or device references are in flight,
/// quiesces the controller to its stop, proves the
/// controller's and the port's stops before undoing the registration,
/// detaches the controller, finishes the environment and releases the arena.
/// A SIGTERM ends the serving early: the test then proves the close, the
/// drain and the teardown, and skips the serving checks; it prints a line
/// that starts `close requested by SIGTERM`, which the hardware lane reads
/// as a cut-short run that earns no credit.
#[test]
#[ignore = "needs the host pair's devices, the owner's volume once scripts/bind-holders.sh showed no process holds it, bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn the_owner_serves_the_volume() {
    let _term = IgnoredTerm::outside_serving();
    // The word is read and its storage built ahead of the mappings, the tenure's attempt and every device: a word that is no count, a count below the owner's records and a room the fixture cannot build fail here. The volume's attach, behind the devices, has a budget of its own.
    let room = room(std::env::var_os("KESTRIKE_OWNER_KEYS").as_deref());
    let storage = owner_storage(room);
    if let Some(keys) = room {
        eprintln!("owner room: {keys} keys");
    }
    let (mappings, lock) = mappings();
    let authority = crate::soak::tenure_authority(lock);
    let seconds: u64 =
        std::env::var("KESTRIKE_SERVE_SECONDS").map_or(600, |text| text.parse().unwrap());
    // SAFETY: reads this thread's CPU.
    let core = unsafe { libc::sched_getcpu() };
    eprintln!(
        "owner on core {core}, state directory {:?}",
        std::env::var("KESTRIKE_MAPPINGS")
    );
    let clients = peers();
    assert!(
        (1..=PRINCIPALS.len()).contains(&clients.len()),
        "one or two clients"
    );
    let addressed: Vec<_> = clients.iter().map(|&ip| (ip, CLIENT_PORT)).collect();
    let mut controller = Controller { lock, disk: None };
    let supervisor = Arc::new(Unexpected);
    served(
        &mappings,
        lock,
        (OWNER_PORT, &addressed),
        supervisor,
        &mut controller,
        |dataplane, controller| {
            serve_the_volume(
                dataplane,
                controller,
                authority,
                (seconds, &storage),
                clients.len(),
            )
        },
    );
}

/// The owner's stage: the volume's controller beside the port on the one
/// registration, attached with no authority record. The body lends the
/// driver to its volume ([`lent()`]), and the driver is the stage's again
/// wherever the body leaves: once the owner shut down, and where a check of
/// the body unwinds.
struct Controller<'l> {
    lock: &'l OwnerLock,
    disk: Option<SpdkDisk<'l, Spdk>>,
}

/// Polls `disk`'s quiesce until the controller is disabled, and gives up
/// once a quiesce that is still pending has outlasted the patience: the
/// patience bounds the polling, not one quiesce call. A quiesce that found
/// nothing outstanding leaves the controller enabled; its stop proof needs
/// the disable.
fn disable<D: Disk>(disk: &mut D) -> Result<(), String> {
    let stopping = Instant::now();
    loop {
        match disk.quiesce() {
            QuiesceStatus::Stopped => return Ok(()),
            QuiesceStatus::Failed(error) => {
                return Err(format!("the controller's disable failed: {error:?}"));
            }
            QuiesceStatus::Pending if stopping.elapsed() < PATIENCE => {}
            QuiesceStatus::Pending => return Err("the controller stayed enabled".to_owned()),
        }
    }
}

/// The stop of a stage that bears a controller, over `disk`, the driver in
/// the stage's hands: its disable, within the patience, and then its stop
/// proof. The owner's stage gives this stop, to a release and to a runner
/// that asks behind an unwind alike.
///
/// # Errors
///
/// Where the stage holds no driver, where the disable fails or outlasts
/// the patience, and where the disabled driver gives no proof, which an
/// earlier stop took.
pub(crate) fn stage_stop<N: Native>(
    disk: Option<&mut SpdkDisk<'_, N>>,
) -> Result<Option<DeviceStopped>, String> {
    let disk = disk.ok_or("no controller is in its stage's hands")?;
    disable(disk)?;
    let proof = disk
        .stop_proof()
        .ok_or("the controller's stop is unproven")?;
    Ok(Some(proof))
}

impl CallerStage<TestPlatform> for Controller<'_> {
    type Error = String;

    /// The stage brings the volume's controller, so its start runs over an owner's inventory.
    fn brings_device(&self) -> bool {
        true
    }

    /// A refused attach whose rollback ended its lease leaves the
    /// registration as it found it. One whose rollback detach the device
    /// refused leaves the controller's lease counted with no driver to stop
    /// it: the release counts that lease ahead of the teardown watchdog and
    /// holds at the undo's stage with the arena mapped, the undo itself not
    /// attempted.
    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), String> {
        // The pair the case's authority carries.
        let own = crate::storage::gate_fixture::own();
        let host = Host::system();
        let limits = reservations();
        let disk =
            SpdkDisk::attach_without_authority(&host, self.lock, registration, SPDK, own, limits)
                .map_err(|error| format!("{error:?}"))?;
        self.disk = Some(disk);
        Ok(())
    }

    /// The storage canary over the verified registration.
    fn check(
        &mut self,
        registration: &ArenaRegistration<'_>,
        arena: &BufferArena<TestPlatform>,
    ) -> Result<(), String> {
        let disk = self.disk.as_mut().ok_or("no controller is attached")?;
        let canary = arena
            .acquire(PoolKind::ReadResponse)
            .map_err(|error| format!("{error:?}"))?;
        disk.enable_reservations(registration)
            .map_err(|error| format!("{error:?}"))?;
        let canary = disk.canary(registration, canary, Duration::from_secs(5));
        drop(canary.map_err(|error| format!("{error:?}"))?);
        eprintln!("volume geometry {:?}", Disk::geometry(disk));
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, String> {
        stage_stop(self.disk.as_mut())
    }

    /// A refused detach hands the driver back, and the stage keeps it:
    /// still stopped, still attached and holding its device lock.
    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), String> {
        let disk = self.disk.take().ok_or("no controller is attached")?;
        disk.detach(undone).map_err(|disk| {
            self.disk = Some(disk);
            "the controller stayed attached after the undo".to_owned()
        })
    }
}

/// The body of [`the_owner_serves_the_volume`] over the started `dataplane`,
/// with the driver `controller` attached: over `storage` it serves `clients`
/// clients for `seconds`, closes, drains, shuts down and disables the
/// controller, gives the driver back to `controller` and returns the port.
/// The volume holds the driver as a lent one, so an exit ahead of the
/// owner's shutdown, an unwind among them, gives the driver back as well,
/// enabled as that exit left it.
fn serve_the_volume<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    controller: &mut Controller<'_>,
    authority: crate::storage::ServingAuthority,
    (seconds, storage): (u64, &Storage<TestPlatform>),
    clients: usize,
) -> EnaPort<'e> {
    let Dataplane {
        transport: mut burst,
        view,
        arena,
        pools,
        ..
    } = dataplane;
    count_apart(&mut burst);
    let disk = lent(&mut controller.disk).expect("the stage attached it");
    let allowances = burst.port().allowances();
    let mut volume = Volume::attach(
        storage,
        arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        u16::try_from(SPDK.queue_depth).unwrap(),
        TICK,
        &mut EngineBudget::new(ATTACH_BUDGET),
    )
    .map_err(|(error, _)| error)
    .unwrap();
    crate::storage::owner_fixture::open_polled(&mut volume, 1 << 20);
    eprintln!("read shape {:?}", volume.read_shape());
    let cache = storage.issue_cache().unwrap();
    let cache_registration = cache.register().unwrap();
    let mut owner = Owner::start(
        MEASURED_OWNER,
        Bundle {
            cache,
            registration: cache_registration,
            volume,
        },
        Keys {
            principals: &PRINCIPALS[..clients],
            entries: &entries()[..clients],
            epoch: 1,
            put: &PRINCIPALS[..clients],
        },
        burst,
        view,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let start = Instant::now();
    for (n, &(body, metadata)) in RECORDS.iter().enumerate() {
        let bytes = record(n);
        let mut fill = reserve(storage, &key(n as u8 + 1), metadata, body).expect("a fill");
        fill_record(&mut owner, &mut fill, n, &bytes, |owner| {
            owner.poll(now_us(start));
            assert!(start.elapsed() < PATIENCE, "record {n}'s writes finished");
        });
        drop(
            owner
                .publish_fill(fill, u64::MAX, 4, &mut WorkBudget::new(1 << 16))
                .unwrap(),
        );
        eprintln!("record {n}: metadata {metadata} body {body}");
    }
    let mut serving = Serving::start(Duration::from_secs(seconds));
    let mut quiet = QuietDrains::default();
    let mut returns = pools[1].report().returned;
    while serving.keep() {
        let before = owner.report().received;
        owner.poll(now_us(start));
        let census = owner.census();
        let returned = pools[1].report().returned;
        if let Some(run_us) = quiet.observe(
            now_us(start),
            owner.report().received != before,
            census.active + census.draining > 0,
            returned != returns,
        ) {
            eprintln!("drained {run_us} us after the last frame arrived");
        }
        returns = returned;
    }
    // A SIGTERM closes the owner at once, against whatever work is in flight. The loop's end puts back the
    // action the serving guard found, which is ignore under the case's `IgnoredTerm`, so a signal during the
    // drain or the teardown ends nothing.
    let signalled = serving.signalled();
    drop(serving);
    // A single client's silence after its first round leaves the owner frameless; two clients keep frames arriving.
    if clients == 1 && !signalled {
        assert!(
            quiet.drains > 0,
            "requests drain with no further incoming frame"
        );
    }
    let closing = Instant::now();
    while owner.census().active == 0 && !signalled {
        assert!(
            closing.elapsed() < PATIENCE,
            "a GET arrived to close against"
        );
        owner.poll(now_us(start));
    }
    let first = owner.close(now_us(start));
    let met = owner.blockers();
    eprintln!("close met {first:?} with {met:?}");
    if !signalled {
        let met = met.expect("the close met work in flight");
        assert!(
            met.census.active + met.census.draining > 0,
            "the close met requests whose reads or device references were in flight"
        );
    }
    while owner.blockers().is_some() {
        assert!(closing.elapsed() < PATIENCE, "the owner drained");
        owner.poll(now_us(start));
    }
    let (served, report) = (owner.serve_report(), owner.report());
    eprintln!(
        "owner {report:?} serve {served:?} volume {:?}",
        owner.volume_report()
    );
    assert!(
        signalled || served.completed >= (ROUNDS * RECORDS.len()) as u64,
        "every GET completed"
    );
    assert_eq!((report.failed, report.defects), (0, 0));
    let Shutdown {
        cache,
        registration: cache_registration,
        mut disk,
        transport: burst,
        ..
    } = owner.shutdown().map_err(|_| "shut down").unwrap();
    drop((cache, cache_registration));
    // The disable stands ahead of the port's DMA stop, which follows this body. The stage's own disable then
    // finds the controller stopped; it is for a start that fails behind the attach, where no body runs, and for
    // a body that unwinds ahead of this line, where the runner asks the stage's stop.
    disable(&mut disk).unwrap_or_else(|error| panic!("{error}"));
    let sent = burst.report();
    eprintln!("burst {sent:?}");
    let port = burst.into_port();
    eprintln!(
        "allowances before {allowances:?} after {:?}",
        port.allowances()
    );
    drop(disk);
    port
}

/// Streams record `n`'s `bytes` into `fill` through `owner` until the fill
/// reads ready, every unit of the record written. A pass hands the owner's
/// receive the bytes not yet taken, which is an empty slice once every byte
/// is taken, and then runs `turn`, which polls the owner, behind whatever its
/// device needs to end commands, and bounds the fill.
///
/// A submit the volume refuses for want of a write slot leaves its segment
/// staged, and the receive that takes the record's last byte returns `Ok` all
/// the same. Only a later receive submits a staged segment: `fill_progress`
/// observes, and `poll` applies the terminals of submitted commands. So the
/// receive runs in every pass, with no input once every byte is taken.
///
/// # Panics
///
/// When a write of the record failed, and where `turn` panics.
fn fill_record<'s, 'a, 'm, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'s, 'a, 'm, TestPlatform, D, T>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    n: usize,
    bytes: &[u8],
    mut turn: impl FnMut(&mut Owner<'s, 'a, 'm, TestPlatform, D, T>),
) {
    let mut taken = 0;
    while !owner.fill_progress(fill).is_ready() {
        assert!(
            !owner.fill_progress(fill).failed,
            "every write of record {n} succeeds"
        );
        if let Ok(count) = owner.receive_fill(
            fill,
            &bytes[taken..],
            &mut WorkBudget::with_io(0, usize::MAX, usize::MAX),
        ) {
            taken += count;
        }
        turn(owner);
    }
}

/// The burst logic over `port` from this host's `station` toward `stations`.
fn over<'a, 'e>(
    port: EnaPort<'e>,
    (station, stations): (Station, &'a [Station]),
    pools: [&'a PacketMempool<'_>; 3],
    registration: &'a ArenaRegistration<'_>,
) -> Burst<'a, EnaPort<'e>> {
    let wire = Wire::new(station, stations, &mut EngineBudget::unlimited()).unwrap();
    Burst::over(
        port,
        wire,
        pools,
        registration,
        recovery_watch(),
        BATCH,
        &mut EngineBudget::unlimited(),
    )
    .unwrap()
}

/// The comma-separated addresses `KESTRIKE_PEER` names.
fn peers() -> Vec<Ipv4Addr> {
    std::env::var("KESTRIKE_PEER")
        .expect("set KESTRIKE_PEER; see the module docs")
        .split(',')
        .map(|ip| ip.trim().parse().unwrap())
        .collect()
}

/// This client's index among the owner's peers, from `KESTRIKE_CLIENT` (0 by default). A value that is
/// set and is no whole number, one that is no text among them, is refused by the word's name.
fn client_index() -> usize {
    let index = exercise::counted(&exercise::word, "KESTRIKE_CLIENT", 0);
    let index = index.unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    usize::try_from(index).expect("an index of this host's width")
}

trait Pump<'m, D: Datagrams<'m>> {
    /// Microseconds since the run started.
    fn now_us(&self) -> u64;
    fn turn(&mut self, client: &mut Client<'m, D>);
    /// Suspends client polling for `quiet_us` microseconds.
    fn idle(&mut self, quiet_us: u64);
    /// Records that record `n`'s GET delivered `bytes` whole.
    fn served(&mut self, _n: usize, _bytes: &[u8]) {}
    /// Ends a history window where no GET is in flight.
    fn cut(&mut self) {}
}

struct Wall {
    start: Instant,
    corpus: Corpus,
}

impl Wall {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            corpus: Corpus::new(),
        }
    }

    fn now_us(&self) -> u64 {
        now_us(self.start)
    }
}

impl<'m, D: Datagrams<'m>> Pump<'m, D> for Wall {
    fn now_us(&self) -> u64 {
        Wall::now_us(self)
    }

    fn turn(&mut self, client: &mut Client<'m, D>) {
        client.poll(Wall::now_us(self));
    }

    fn idle(&mut self, quiet_us: u64) {
        std::thread::sleep(Duration::from_micros(quiet_us));
    }

    fn served(&mut self, n: usize, bytes: &[u8]) {
        self.corpus.served(n, bytes);
    }

    fn cut(&mut self) {
        self.corpus.cut();
    }
}

const PATIENCE_US: u64 = PATIENCE.as_micros() as u64;
const QUIET_US: u64 = QUIET.as_micros() as u64;
const WAIT_US: u64 = 30_000_000;
const SLOTS: u32 = 2;

/// A client at `index` of the module's fixture, with an active session; or the transport back where no
/// session opened inside [`PATIENCE`].
///
/// # Panics
///
/// Where the client's initialization is refused, with the cause: that is a fault of the case's fixture
/// and no session that did not open, so no caller reads it as one.
fn client<'m, D: Datagrams<'m>>(
    index: usize,
    view: &'m PacketPool<'m>,
    releases: &'m Releases,
    sources: Box<[SourceSlot<'m>]>,
    transport: D,
    pump: &mut impl Pump<'m, D>,
) -> Result<Client<'m, D>, Box<D>> {
    let fixture = (client_config(index), entries()[index], 1);
    match client_as(fixture, view, releases, sources, transport, pump) {
        Ok(client) => Ok(client),
        Err((transport, None)) => Err(transport),
        Err((_, Some(cause))) => panic!("the client's initialization was refused: {cause:?}"),
    }
}

/// A client of `who`, its configuration, its one key and that key's epoch, with an active session; or the
/// transport back, with the cause where the client's initialization is refused and with none where no
/// session opened inside [`PATIENCE`]. `client_as` writes nothing: a caller that holds a port behind the
/// transport stops it in both, and says the cause behind that stop.
fn client_as<'m, D: Datagrams<'m>>(
    who: (ClientConfig, KeyEntry<'_>, u32),
    view: &'m PacketPool<'m>,
    releases: &'m Releases,
    sources: Box<[SourceSlot<'m>]>,
    transport: D,
    pump: &mut impl Pump<'m, D>,
) -> Result<Client<'m, D>, (Box<D>, Option<super::client::ClientError>)> {
    let (config, key, epoch) = who;
    let memory = ClientMemory {
        receive: view,
        releases,
        requests: RequestTable::new(SLOTS, 1, SLOTS),
        sources,
        routes: super::client_tests::routes(),
    };
    let mut budget = EngineBudget::new(1 << 24);
    let mut client = match Client::initialize(config, memory, transport, &[key], epoch, &mut budget)
    {
        Ok(client) => client,
        Err(refusal) => return Err((Box::new(refusal.transport), Some(refusal.error))),
    };
    let opening = pump.now_us();
    client.session(opening);
    while client.state() != SessionState::Active {
        if pump.now_us() - opening > PATIENCE_US {
            return Err((Box::new(client.close(pump.now_us()).1), None));
        }
        pump.turn(&mut client);
    }
    Ok(client)
}

fn get<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    n: usize,
    now: u64,
    wait_us: u64,
) -> Result<RequestId, GetRefused> {
    client.get(key(n as u8 + 1), 64, BODY_CAP as u32, now, wait_us)
}

struct Fetched<'m> {
    outcome: Outcome,
    bytes: Vec<u8>,
    first: Option<FragmentLease<'m>>,
}

fn fetch<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    id: RequestId,
    pump: &mut impl Pump<'m, D>,
) -> Fetched<'m> {
    let begun = pump.now_us();
    let (mut bytes, mut first) = (Vec::new(), None);
    loop {
        assert!(pump.now_us() - begun < PATIENCE_US, "the GET ended");
        pump.turn(client);
        while let Some(fragment) = client.take(id) {
            assert_eq!(fragment.offset(), bytes.len() as u64, "in order");
            bytes.extend_from_slice(fragment.bytes());
            first.get_or_insert(fragment);
        }
        if let Some(outcome) = client.outcome(id) {
            // The retire has a patience of its own, read here: a GET that ended late in the loop's
            // patience still leaves its CANCEL a whole one.
            let retiring = pump.now_us();
            while !client.retire(id) {
                assert!(
                    pump.now_us() - retiring < PATIENCE_US,
                    "the client's CANCEL left"
                );
                pump.turn(client);
            }
            return Fetched {
                outcome,
                bytes,
                first,
            };
        }
    }
}

fn rounds<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    wait_us: u64,
) {
    let mut held: Vec<FragmentLease<'m>> = Vec::new();
    for round in 0..ROUNDS {
        for n in 0..RECORDS.len() {
            let id = get(client, n, pump.now_us(), wait_us).unwrap();
            let fetched = fetch(client, id, pump);
            if fetched.outcome == Outcome::Complete {
                pump.served(n, &fetched.bytes);
            }
            assert_eq!(
                fetched.outcome,
                Outcome::Complete,
                "round {round} record {n}"
            );
            assert_eq!(
                fetched.bytes,
                record(n),
                "round {round} record {n} is exact"
            );
            eprintln!("round {round} record {n}: {} bytes", fetched.bytes.len());
            if round == 0 {
                held.push(fetched.first.expect("a fragment"));
            }
        }
        if round == 0 {
            abandon(client, pump, wait_us);
        }
        pump.cut();
    }
    for (n, lease) in held.iter().enumerate() {
        assert_eq!(
            lease.bytes(),
            &record(n)[..lease.bytes().len()],
            "a held first-round lease is unchanged"
        );
    }
}

fn abandon<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    wait_us: u64,
) {
    let id = get(client, 2, pump.now_us(), wait_us).unwrap();
    pump.turn(client);
    pump.idle(QUIET_US);
    client.cancel(id);
    let cancelled = fetch(client, id, pump).outcome;
    assert!(
        matches!(
            cancelled,
            Outcome::Failed(Status::Cancelled) | Outcome::Incomplete(Status::Cancelled)
        ),
        "{cancelled:?}"
    );
}

fn pressure<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    wait_us: u64,
) {
    let ids: Vec<_> = (0..SLOTS)
        .map(|_| get(client, 0, pump.now_us(), wait_us).unwrap())
        .collect();
    assert_eq!(
        get(client, 0, pump.now_us(), wait_us).err(),
        Some(GetRefused::RequestPressure)
    );
    for id in ids {
        assert_eq!(fetch(client, id, pump).outcome, Outcome::Complete);
    }
    let again = get(client, 0, pump.now_us(), wait_us).unwrap();
    assert_eq!(fetch(client, again, pump).outcome, Outcome::Complete);
    let mut hoard = Vec::new();
    let refused = (0..64).find_map(|_| match get(client, 2, pump.now_us(), wait_us) {
        Ok(id) => {
            let fetched = fetch(client, id, pump);
            assert_eq!(
                fetched.outcome,
                Outcome::Complete,
                "a GET either completes or is refused at the bound"
            );
            hoard.extend(fetched.first);
            None
        }
        Err(refusal) => Some(refusal),
    });
    eprintln!(
        "receive pressure {refused:?} with {} leases held",
        hoard.len()
    );
    assert_eq!(refused, Some(GetRefused::ReceivePressure));
    eprintln!("observe: pressure at the request and receive limits with the session active");
    drop(hoard);
    let id = get(client, 2, pump.now_us(), wait_us).unwrap();
    let healed = fetch(client, id, pump);
    assert_eq!(healed.outcome, Outcome::Complete, "recovered");
    assert_eq!(healed.bytes, record(2), "the healed GET is exact");
    eprintln!("observe: healed with an exact GET after the holders released");
}

fn ends<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    wait_us: u64,
) {
    let id = get(client, 2, pump.now_us(), wait_us).unwrap();
    client.cancel(id);
    let cancelled = fetch(client, id, pump).outcome;
    assert!(
        matches!(
            cancelled,
            Outcome::Failed(Status::Cancelled) | Outcome::Incomplete(Status::Cancelled)
        ),
        "{cancelled:?}"
    );
    let timed = get(client, 2, pump.now_us(), 1).unwrap();
    let ended = fetch(client, timed, pump).outcome;
    assert!(
        matches!(
            ended,
            Outcome::Failed(Status::TimedOut) | Outcome::Incomplete(Status::TimedOut)
        ),
        "{ended:?}"
    );
}

/// Fetches record `n`, getting it again while the owner answers `RequestPressure`: the CANCEL of a cancelled or timed-out GET frees its wire slot, and the GET's record keeps its table slot and its peer's share until its read drains, so a later GET can meet pressure until then.
fn fetch_admitted<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    n: usize,
    pump: &mut impl Pump<'m, D>,
) -> Fetched<'m> {
    let begun = pump.now_us();
    loop {
        let id = get(client, n, pump.now_us(), WAIT_US).unwrap();
        let fetched = fetch(client, id, pump);
        if fetched.outcome != Outcome::Pressure(Status::RequestPressure) {
            return fetched;
        }
        assert!(
            pump.now_us() - begun < PATIENCE_US,
            "the owner kept the wire slot busy"
        );
    }
}

fn ended_by_stop(outcome: Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Failed(Status::OwnerUnavailable | Status::TimedOut)
            | Outcome::Incomplete(Status::OwnerUnavailable | Status::TimedOut)
    )
}

#[test]
#[ignore = "needs the host pair's devices, the owner's volume once scripts/bind-holders.sh showed no process holds it, bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn the_client_fetches_the_volume() {
    let (mappings, lock) = mappings();
    // SAFETY: `sched_getcpu` is safe to call from any thread.
    eprintln!("client on core {}", unsafe { libc::sched_getcpu() });
    let owner = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &owner), fetch_the_volume);
}

fn fetch_the_volume<'e>(dataplane: Dataplane<'_, 'e, TestPlatform>) -> EnaPort<'e> {
    let Dataplane {
        transport: burst,
        view,
        ..
    } = dataplane;
    let allowances = burst.port().allowances();
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let mut pump = Wall::new();
    let mut client = client(
        client_index(),
        view,
        &releases,
        Box::default(),
        burst,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the session opened");
    rounds(&mut client, &mut pump, WAIT_US);
    assert!(pump.corpus.satisfies(&[Obligation::Bytes]));
    eprintln!(
        "observe: history {} windows judged by the oracle",
        pump.corpus.windows
    );
    pressure(&mut client, &mut pump, WAIT_US);
    ends(&mut client, &mut pump, WAIT_US);

    let Fetched { outcome, first, .. } = fetch_admitted(&mut client, 0, &mut pump);
    assert_eq!(outcome, Outcome::Complete);
    let kept = first.expect("a fragment");
    let n = 2;
    until_closed(&mut client, &mut pump, key(n as u8 + 1), 64, &record(n));
    let (report, burst) = client.close(pump.now_us());
    eprintln!("close {report:?}");
    let sent = burst.report();
    eprintln!("burst {sent:?}");
    let mut port = burst.into_port();
    eprintln!(
        "allowances before {allowances:?} after {:?}",
        port.allowances()
    );
    port.stop().expect("the port's DMA stop is proven");
    assert_eq!(
        kept.bytes(),
        &record(0)[..kept.bytes().len()],
        "a lease held across close and the port's stop stays readable"
    );
    drop(kept);
    port
}

/// GETs `key` under `metadata_cap` until the owner's close ends one. Every
/// completed GET returns `expected` exactly, and a GET the owner answers
/// `RequestPressure` is retried within the same tail deadline.
fn until_closed<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    key: [u8; 32],
    metadata_cap: u32,
    expected: &[u8],
) {
    let tail = Instant::now();
    loop {
        assert!(tail.elapsed() < TAIL, "the owner closed");
        let Ok(id) = client.get(key, metadata_cap, BODY_CAP as u32, pump.now_us(), WAIT_US) else {
            pump.turn(client);
            continue;
        };
        let fetched = fetch(client, id, pump);
        if ended_by_stop(fetched.outcome) {
            eprintln!("the owner's close ended a GET: {:?}", fetched.outcome);
            return;
        }
        if fetched.outcome == Outcome::Pressure(Status::RequestPressure) {
            continue;
        }
        assert_eq!(
            fetched.outcome,
            Outcome::Complete,
            "a GET before the owner's close completes"
        );
        assert_eq!(fetched.bytes, expected);
    }
}

/// The PUT's key, metadata and body lengths: the metadata spans two
/// fragments, and the record takes more than one write command.
const PUT_KEY: u8 = 9;
const PUT_METADATA: usize = 9_000;
const PUT_BODY: usize = 30_000;
const PUT_TTL_MS: u32 = 21_600_000;
/// Source slots the PUT client takes from its registered read-response pool, one per fragment of the owner's window.
const SOURCES: u32 = 4;

/// The PUT's bytes, metadata first, generated the same way in every process.
fn put_object() -> Vec<u8> {
    payload(PUT_METADATA + PUT_BODY, 0x5055)
}

/// Uploads [`put_object`] under `key(PUT_KEY)`: prepares its shape once the
/// owner granted authority, supplies each fragment once a source slot is
/// free, and returns the request once its outcome is known.
fn put_once<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    wait_us: u64,
) -> RequestId {
    let object = put_object();
    let id = client
        .put(
            key(PUT_KEY),
            crate::storage::CacheVersion(0),
            pump.now_us(),
            wait_us,
        )
        .expect("a PUT slot");
    let begun = pump.now_us();
    loop {
        match client.prepare(id, PUT_METADATA as u32, PUT_BODY as u32, PUT_TTL_MS) {
            Err(PrepareRefused::Phase) if client.put_outcome(id).is_none() => {
                assert!(
                    pump.now_us() - begun < PATIENCE_US,
                    "the owner granted authority"
                );
                pump.turn(client);
            }
            prepared => {
                assert_eq!(prepared, Ok(()), "{:?}", client.put_outcome(id));
                break;
            }
        }
    }
    let count = object.len().div_ceil(FRAGMENT_LEN as usize) as u32;
    let mut next = 0;
    while client.put_outcome(id).is_none() {
        assert!(pump.now_us() - begun < PATIENCE_US, "the PUT ended");
        while next < count {
            let start = next as usize * FRAGMENT_LEN as usize;
            let piece = &object[start..object.len().min(start + FRAGMENT_LEN as usize)];
            match client.supply(id, next, piece) {
                Ok(_) => next += 1,
                Err(SupplyRefused::Slots | SupplyRefused::NotReady) => break,
                Err(refused) => panic!("fragment {next}: {refused:?}"),
            }
        }
        pump.turn(client);
    }
    assert_eq!(
        next,
        count,
        "every fragment was supplied before {:?}",
        client.put_outcome(id)
    );
    eprintln!(
        "put key {PUT_KEY}: metadata {PUT_METADATA} body {PUT_BODY} fragments {count}, {:?}",
        client.put_outcome(id)
    );
    id
}

/// Retires PUT `id`, which waits until the device returned every source slot it held, and returns the turns that took.
fn retire_put<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    id: RequestId,
    pump: &mut impl Pump<'m, D>,
) -> u64 {
    retire_put_with(client, id, pump, Client::retire)
}

/// [`retire_put`] with the client's retire passed in, so a negative control can run a broken one.
fn retire_put_with<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    id: RequestId,
    pump: &mut impl Pump<'m, D>,
    retire: fn(&mut Client<'m, D>, RequestId) -> bool,
) -> u64 {
    let (begun, mut turns) = (pump.now_us(), 0);
    while !retire(client, id) {
        assert!(
            pump.now_us() - begun < PATIENCE_US,
            "the device returned the sources"
        );
        pump.turn(client);
        turns += 1;
    }
    turns
}

/// A GET of `key(PUT_KEY)` with metadata capped at `cap`, retried until a request slot frees.
fn get_put<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    cap: usize,
    wait_us: u64,
) -> Fetched<'m> {
    let begun = pump.now_us();
    loop {
        assert!(pump.now_us() - begun < PATIENCE_US, "a GET slot freed");
        match client.get(
            key(PUT_KEY),
            cap as u32,
            BODY_CAP as u32,
            pump.now_us(),
            wait_us,
        ) {
            Ok(id) => return fetch(client, id, pump),
            Err(_) => pump.turn(client),
        }
    }
}

/// Reads `key(PUT_KEY)` back: a GET capped at the PUT's metadata length
/// returns its exact bytes under a manifest naming its metadata and body
/// lengths, and a GET capped one byte below it ends `TooLarge`.
fn read_put_back<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    wait_us: u64,
) {
    let fetched = get_put(client, pump, PUT_METADATA, wait_us);
    assert_eq!(fetched.outcome, Outcome::Complete);
    let manifest = fetched.first.as_ref().expect("a fragment").manifest();
    assert_eq!(
        (manifest.metadata_len as usize, manifest.body_len as usize),
        (PUT_METADATA, PUT_BODY)
    );
    assert!(fetched.bytes == put_object(), "the read back is byte-exact");
    eprintln!(
        "read back key {PUT_KEY}: {manifest:?}, {} bytes exact",
        fetched.bytes.len()
    );
    drop(fetched);
    let capped = get_put(client, pump, PUT_METADATA - 1, wait_us);
    assert_eq!(capped.outcome, Outcome::Failed(Status::TooLarge));
    assert!(capped.bytes.is_empty(), "a TooLarge GET delivers no bytes");
}

/// The client at `KESTRIKE_CLIENT` uploads [`put_object`] from source
/// slots of its registered arena: nine thousand bytes of metadata across two
/// fragments and a thirty-thousand-byte body, five fragments in all that
/// the owner writes to its EBS volume. Once the PUT is `Published`, its retire
/// waits until the port returned every source slot, the client closes, the
/// port's stop is proven, and only then does the registration undo and the
/// arena release. Run it with the owner serving, before
/// `an_independent_client_reads_the_put_back`.
#[test]
#[ignore = "needs the host pair's devices, the owner's volume once scripts/bind-holders.sh showed no process holds it, bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn the_client_puts_an_object_onto_the_volume() {
    let (mappings, lock) = mappings();
    // SAFETY: `sched_getcpu` is safe to call from any thread.
    eprintln!("PUT client {} on core {}", client_index(), unsafe {
        libc::sched_getcpu()
    });
    let owner = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &owner), put_an_object);
}

fn put_an_object<'e>(dataplane: Dataplane<'_, 'e, TestPlatform>) -> EnaPort<'e> {
    let Dataplane {
        transport: burst,
        view,
        arena,
        ..
    } = dataplane;
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let sources = super::memory::sources(arena, SOURCES, &mut budget).unwrap();
    let mut pump = Wall::new();
    let mut client = client(client_index(), view, &releases, sources, burst, &mut pump)
        .map_err(|_| "no session")
        .expect("the session opened");
    let id = put_once(&mut client, &mut pump, WAIT_US);
    assert_eq!(client.put_outcome(id), Some(UploadOutcome::Published));
    let held = arena.report(PoolKind::ReadResponse);
    let turns = retire_put(&mut client, id, &mut pump);
    eprintln!("sources at publication {held:?}; retired after {turns} turns");
    assert_eq!(
        arena.report(PoolKind::ReadResponse).nic_held,
        0,
        "no source reference remains after the retire"
    );
    let (report, burst) = client.close(pump.now_us());
    eprintln!("close {report:?} burst {:?}", burst.report());
    let mut port = burst.into_port();
    port.stop().expect("the port's DMA stop is proven");
    let after = arena.report(PoolKind::ReadResponse);
    assert_eq!(
        after.nic_held, 0,
        "no source reference remains after the stop"
    );
    port
}

/// A second client, at a different `KESTRIKE_CLIENT` than the PUT
/// client, runs the GET rounds the owner counts, then reads the PUT back by
/// its key: exact bytes, metadata and body lengths from the manifest, and
/// `TooLarge` one metadata byte below; it then GETs the PUT until the
/// owner's close ends one.
#[test]
#[ignore = "needs the host pair's devices, the owner's volume once scripts/bind-holders.sh showed no process holds it, bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn an_independent_client_reads_the_put_back() {
    let (mappings, lock) = mappings();
    // SAFETY: `sched_getcpu` is safe to call from any thread.
    eprintln!("reading client {} on core {}", client_index(), unsafe {
        libc::sched_getcpu()
    });
    let owner = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &owner), read_the_put_back);
}

fn read_the_put_back<'e>(dataplane: Dataplane<'_, 'e, TestPlatform>) -> EnaPort<'e> {
    let Dataplane {
        transport: burst,
        view,
        ..
    } = dataplane;
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
    let mut pump = Wall::new();
    let mut client = client(
        client_index(),
        view,
        &releases,
        Box::default(),
        burst,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the session opened");
    rounds(&mut client, &mut pump, WAIT_US);
    read_put_back(&mut client, &mut pump, WAIT_US);
    until_closed(
        &mut client,
        &mut pump,
        key(PUT_KEY),
        PUT_METADATA as u32,
        &put_object(),
    );
    let (report, burst) = client.close(pump.now_us());
    eprintln!("close {report:?}");
    burst.into_port()
}

#[test]
#[ignore = "needs two owners and the client's ENI bound by kestrike-bind, KESTRIKE_MAPPINGS, KESTRIKE_PEERS and KESTRIKE_STOPPED"]
fn the_client_fetches_from_two_owners() {
    let (mappings, lock) = mappings();
    let owners: Vec<Ipv4Addr> = std::env::var("KESTRIKE_PEERS")
        .expect("set KESTRIKE_PEERS; see the module docs")
        .split(',')
        .map(|ip| ip.trim().parse().unwrap())
        .collect();
    assert_eq!(owners.len(), 2, "two owners");
    let expected: usize = std::env::var("KESTRIKE_STOPPED")
        .expect("set KESTRIKE_STOPPED to the index of the owner that stops")
        .parse()
        .unwrap();
    let seconds: u64 =
        std::env::var("KESTRIKE_CLIENT_SECONDS").map_or(900, |text| text.parse().unwrap());
    let both: Vec<_> = owners.iter().map(|&owner| (owner, OWNER_PORT)).collect();
    served_alone(&mappings, lock, (CLIENT_PORT, &both), |dataplane| {
        fetch_from_two_owners(dataplane, &mappings, &owners, expected, seconds)
    });
}

/// The body of [`the_client_fetches_from_two_owners`] over the started
/// `dataplane`: each cycle takes the port into a burst of its own toward one
/// owner alone, so a session's one peer is that owner; it returns the port.
fn fetch_from_two_owners<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    mappings: &Mappings,
    owners: &[Ipv4Addr],
    expected: usize,
    seconds: u64,
) -> EnaPort<'e> {
    let Dataplane {
        transport,
        view,
        pools,
        registration,
        ..
    } = dataplane;
    let routes: Vec<_> = owners
        .iter()
        .map(|&owner| stations(mappings, CLIENT_PORT, &[(owner, OWNER_PORT)]).unwrap())
        .collect();
    let index = client_index();
    let mut pump = Wall::new();
    let mut port = Some(transport.into_port());
    let (mut served, mut survived, mut gone) = ([0u32; 2], [0u32; 2], [false; 2]);
    let mut first = None;
    let mut cycle = 0;
    while pump.start.elapsed() < Duration::from_secs(seconds) && gone.contains(&false) {
        for (at, (local, owner)) in routes.iter().enumerate() {
            if gone[at] {
                continue;
            }
            let releases = Releases::new(4, &mut EngineBudget::new(1 << 16)).unwrap();
            let burst = over(port.take().unwrap(), (*local, owner), pools, registration);
            let mut session = match client(index, view, &releases, Box::default(), burst, &mut pump)
            {
                Ok(session) => session,
                Err(mut burst) => {
                    burst.reclaim();
                    port = Some(burst.into_port());
                    stopped(&mut gone, &served, at, cycle, "its session did not open");
                    first.get_or_insert(at);
                    continue;
                }
            };
            let mut whole = true;
            for n in 0..RECORDS.len() {
                let id = match get(&mut session, n, pump.now_us(), WAIT_US) {
                    Ok(id) => id,
                    Err(GetRefused::NoSession) => {
                        whole = false;
                        break;
                    }
                    Err(refused) => panic!("cycle {cycle} owner {at} record {n}: {refused:?}"),
                };
                let fetched = fetch(&mut session, id, &mut pump);
                if ended_by_stop(fetched.outcome) {
                    whole = false;
                    break;
                }
                assert_eq!(
                    fetched.outcome,
                    Outcome::Complete,
                    "cycle {cycle} owner {at} record {n}"
                );
                assert_eq!(
                    fetched.bytes,
                    record(n),
                    "cycle {cycle} owner {at} record {n} is exact"
                );
            }
            let (_, mut burst) = session.close(pump.now_us());
            // The next cycle reuses the port.
            burst.reclaim();
            port = Some(burst.into_port());
            if whole {
                served[at] += 1;
                if gone[1 - at] && survived[at] == 0 {
                    eprintln!(
                        "observe: healthy owner {at} served exact bytes after owner {} stopped",
                        1 - at
                    );
                }
                survived[at] += u32::from(gone[1 - at]);
            } else {
                stopped(&mut gone, &served, at, cycle, "a GET ended short");
                first.get_or_insert(at);
            }
        }
        cycle += 1;
    }
    eprintln!("served {served:?}, after the other stopped {survived:?}, stopped {gone:?}");
    assert_eq!(first, Some(expected), "the named owner stopped first");
    assert!(
        survived[1 - expected] > 0,
        "the other owner served exact bytes after the first stopped"
    );
    port.expect("the port came back from the last cycle")
}

fn stopped(gone: &mut [bool; 2], served: &[u32; 2], at: usize, cycle: usize, why: &str) {
    assert!(
        served.iter().all(|&n| n > 0),
        "both owners served before owner {at} stopped in cycle {cycle}: {why}"
    );
    eprintln!("cycle {cycle}: owner {at} stopped; {why}");
    eprintln!("observe: failure owner {at} in cycle {cycle}");
    gone[at] = true;
}

/// Counts the owner's quiet drains: runs of polls that begin at a poll that
/// received a frame and left requests live or, where no run stands, at a
/// frameless poll that finds requests live, receive no frame after, read a
/// return at one of their frameless polls, and end at the first poll
/// that leaves no request live. A frame is a datagram the transport
/// delivered to the owner at that poll, and a return is the flag the caller
/// hands [`QuietDrains::observe`]. On the pair it is a rise of the payload
/// pool's count of returns: a descriptor went back to the pool, by the
/// device's reclamation or by the transport's own release of one the device
/// did not take, a segment of a chain or the descriptor of a build that
/// failed. In memory it is a fall of the references the link holds.
#[derive(Default)]
struct QuietDrains {
    /// When the current run began, and whether a return was read at one of its frameless polls.
    run: Option<(u64, bool)>,
    drains: u32,
}

impl QuietDrains {
    fn observe(&mut self, now_us: u64, received: bool, live: bool, returned: bool) -> Option<u64> {
        if received {
            self.run = live.then_some((now_us, false));
            return None;
        }
        if live {
            let (_, any) = self.run.get_or_insert((now_us, false));
            *any |= returned;
            return None;
        }
        let (since, any) = self.run.take()?;
        (any || returned).then(|| {
            self.drains += 1;
            now_us - since
        })
    }
}

const TURN_US: u64 = 100;
const SIM_WAIT_US: u64 = 2_000_000;
const SIM_PAYLOAD: usize =
    (4 << 20) - crate::storage::TEST_METADATA_UNITS as usize * crate::storage::IO_UNIT;
const CLIENT_SIDE: usize = 0;

struct Simulated<'o, 's, 'a, 'r, 'n> {
    owner: &'o mut TestOwner<'s, 'a, 'r>,
    control: &'o SimControl,
    net: Rc<RefCell<Net<'n>>>,
    held: usize,
    turn: u64,
    quiet: QuietDrains,
    corpus: Corpus,
}

/// The oracle histories of the corpus's GETs: record `n` published once
/// under key `n % 2` and label `n + 1` in history `n / 2`, since one history admits
/// two keys, and each complete GET a hit and its delivery, every history judged
/// window by window through the continuation's cuts.
struct Corpus {
    histories: Vec<(Recorder, Cuts)>,
    windows: u32,
}

fn label(n: usize) -> Label {
    Label(n as u64 + 1)
}

fn key_id(n: usize) -> KeyId {
    KeyId((n % MAX_KEYS) as u8)
}

impl Corpus {
    /// The corpus for records whose writes lie outside the device observation boundary.
    fn new() -> Self {
        Self::published(|_| None)
    }

    /// The corpus for records the simulated owner's device wrote; `fills[n]` contains record `n`'s write commands and
    /// their delivered terminals, and `storage`'s slot table names its extent.
    ///
    /// # Panics
    ///
    /// When `fills` holds other than one entry per record, and as [`with_extent`] does.
    fn written(storage: &Storage<TestPlatform>, fills: Vec<Vec<CommandEvidence>>) -> Self {
        assert_eq!(fills.len(), RECORDS.len(), "one fill per record");
        let mut fills = fills.into_iter();
        Self::published(|n| {
            let commands = fills.next()?;
            Some(with_extent(storage, &key(n as u8 + 1), commands))
        })
    }

    fn published(mut written: impl FnMut(usize) -> Option<Written>) -> Self {
        let mut histories: Vec<_> = (0..RECORDS.len().div_ceil(MAX_KEYS))
            .map(|_| (Recorder::new(1), Cuts::new(OracleOwner(0))))
            .collect();
        for (n, &(_, metadata)) in RECORDS.iter().enumerate() {
            let (key, rec) = Self::of(&mut histories, n);
            rec.published_written(key, label(n), metadata as u32, &record(n), ID, written(n));
        }
        Self {
            histories,
            windows: 0,
        }
    }

    fn of(histories: &mut [(Recorder, Cuts)], n: usize) -> (KeyId, &mut Recorder) {
        (key_id(n), &mut histories[n / MAX_KEYS].0)
    }

    fn served(&mut self, n: usize, bytes: &[u8]) {
        let (body, metadata) = RECORDS[n];
        let (key, rec) = Self::of(&mut self.histories, n);
        let read = rec.lookup(key, OracleOutcome::Hit, Some(label(n)));
        rec.delivered(
            read,
            (key, label(n)),
            (metadata as u32, body as u64),
            ID,
            OracleOutcome::Complete,
            bytes.to_vec(),
        );
    }

    fn cut(&mut self) {
        for (rec, cuts) in &mut self.histories {
            let verdict = cuts.cut(rec.rows(), &[]).expect("the rows only grow");
            assert!(
                matches!(verdict, Verdict::Pass(_)),
                "window {}: {verdict:?}",
                self.windows
            );
        }
        self.windows += 1;
    }

    fn satisfies(&self, obligations: &[Obligation]) -> bool {
        self.histories
            .iter()
            .all(|(_, cuts)| cuts.finish().satisfies(obligations))
    }
}

impl Simulated<'_, '_, '_, '_, '_> {
    /// One turn as one controller round: the link advances, `side` runs as
    /// `actor`, the device ticks and the owner polls, its action observing the
    /// device returns and receives of that poll for the quiet-drain check.
    /// The legacy schedule keeps that order; a generated one runs the link
    /// advance first and then the order it picks.
    fn owner_turn(&mut self, actor: Actor, mut side: impl FnMut()) {
        let turn = self.turn;
        let now = turn * TURN_US;
        let net = &self.net;
        let control = self.control;
        let (owner, held, quiet) = (&mut *self.owner, &mut self.held, &mut self.quiet);
        round(&mut [
            Act::new(Actor::Link(0), &mut || net.borrow_mut().advance(turn)),
            Act::new(actor, &mut side),
            Act::new(Actor::Disk(0), &mut || control.tick(64)),
            Act::new(Actor::Owner(0), &mut || {
                let returned = net.borrow().nic_held() < *held;
                let before = owner.report().received;
                owner.poll(now);
                *held = net.borrow().nic_held();
                let census = owner.census();
                quiet.observe(
                    now,
                    owner.report().received != before,
                    census.active + census.draining > 0,
                    returned,
                );
            }),
        ]);
        self.turn += 1;
    }
}

impl<'m> Pump<'m, LinkEnd<'m>> for Simulated<'_, '_, '_, '_, '_> {
    fn now_us(&self) -> u64 {
        self.turn * TURN_US
    }

    fn turn(&mut self, client: &mut Client<'m, LinkEnd<'m>>) {
        let now = self.turn * TURN_US;
        self.owner_turn(Actor::Client(0), || {
            let _ = client.poll(now);
        });
    }

    fn served(&mut self, n: usize, bytes: &[u8]) {
        self.corpus.served(n, bytes);
    }

    fn cut(&mut self) {
        self.corpus.cut();
    }

    fn idle(&mut self, quiet_us: u64) {
        for _ in 0..quiet_us / TURN_US {
            let net = Rc::clone(&self.net);
            self.owner_turn(Actor::Harness(0), || net.borrow_mut().clear(CLIENT_SIDE));
        }
    }
}

/// A pump whose clock leaps: each turn that leaves the inner pump's clock at or past `from_us` adds
/// one second to this pump's reading. The inner pump polls the client at its own clock, so the
/// client's deadlines stand where they were, while a helper that reads its patience from this clock
/// runs out of it inside some sixty turns.
struct Leaping<'p, P> {
    inner: &'p mut P,
    from_us: u64,
    /// What the leaps have added to the inner clock.
    added_us: u64,
}

impl<'m, D: Datagrams<'m>, P: Pump<'m, D>> Pump<'m, D> for Leaping<'_, P> {
    fn now_us(&self) -> u64 {
        self.inner.now_us() + self.added_us
    }

    /// # Panics
    ///
    /// Once the leaps have added twice the module's patience: a helper that still turns then holds
    /// its loop to no patience.
    fn turn(&mut self, client: &mut Client<'m, D>) {
        assert!(
            self.added_us < 2 * PATIENCE_US,
            "the helper still turns behind its patience"
        );
        self.inner.turn(client);
        if self.inner.now_us() >= self.from_us {
            self.added_us += 1_000_000;
        }
    }

    fn idle(&mut self, quiet_us: u64) {
        self.inner.idle(quiet_us);
    }

    fn served(&mut self, n: usize, bytes: &[u8]) {
        self.inner.served(n, bytes);
    }

    fn cut(&mut self) {
        self.inner.cut();
    }
}

/// The fill of [`the_owner_serves_the_volume`] over the simulated owner, with
/// its disk ending one write command a turn: [`fill_record`] streams the
/// corpus's large record through a volume with fewer write slots than the
/// record has write commands. The slots stay full while bytes remain, so the
/// receive that takes the record's last byte returns with two of the record's
/// writes unsubmitted for want of a slot. The fill reads ready all the same,
/// every unit submitted and no write failed, inside its bound on turns: the
/// receives with no input submit those writes, one for each slot a turn
/// frees. A loop that receives only while bytes remain leaves the fill short
/// of them, with no write failed, and ends at the bound.
#[test]
fn the_record_fill_submits_a_write_refused_at_its_last_byte() {
    /// Units of 4,096 bytes the record occupies on the device.
    const UNITS: u32 = 59;
    /// Write slots the volume leaves the fill, and write commands the record takes: 7 < 15.
    const WRITE_SLOTS: u64 = 7;
    const WRITE_COMMANDS: u64 = 15;
    const { assert!(WRITE_SLOTS < WRITE_COMMANDS) };
    /// Receive-write buffers of the arena, at least the header's, one for each write slot and one for a write that waits, so the write slots are what stops the stream.
    const BUFFERS: u32 = 16;
    const { assert!(WRITE_SLOTS + 2 <= BUFFERS as u64) };
    /// Turns the fill gets. The record needs 15 completions, and the disk gives one a turn.
    const TURNS: u64 = 30;
    // The corpus's large record: 241,011 bytes of body with 48 of metadata.
    let n = 2;
    let (body, metadata) = RECORDS[n];
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let buffers = arena_on(TestPlatform::heap(4096), 16, BUFFERS);
    let receive = pool();
    let (_client_end, owner_end, _net) = network(64, 8400, SESSION, [Faults::default(); 2]);
    let (mut owner, control) = start(&storage, &buffers, &receive, &[], vec![owner_end]);
    assert_eq!(
        owner.volume_write_room() as u64,
        WRITE_SLOTS,
        "the write slots the volume leaves the fill"
    );
    let written = owner.volume_report().writes_submitted;
    let bytes = record(n);
    let mut fill = reserve(&storage, &key(n as u8 + 1), metadata, body).expect("a fill");
    let mut turn = 0;
    fill_record(&mut owner, &mut fill, n, &bytes, |owner| {
        assert!(
            turn < TURNS,
            "record {n}'s fill is ready within {TURNS} turns: {} of its {WRITE_COMMANDS} write commands are submitted",
            owner.volume_report().writes_submitted - written
        );
        round(&mut [
            Act::new(Actor::Disk(0), &mut || control.tick(1)),
            Act::new(Actor::Owner(0), &mut || owner.poll(turn * TURN_US)),
        ]);
        turn += 1;
    });
    let (progress, report) = (owner.fill_progress(&fill), owner.volume_report());
    assert_eq!(
        (progress.submitted_units, progress.len_units),
        (UNITS, UNITS),
        "every unit of the record is submitted"
    );
    assert!(progress.is_ready(), "the fill reads ready");
    assert_eq!(
        (report.writes_submitted - written, report.writes_failed),
        (WRITE_COMMANDS, 0),
        "the record's write commands, none of them failed"
    );
}

#[test]
fn the_client_scenario_passes_over_the_simulated_owner() {
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let (receive, client_pool) = (pool(), pool());
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let records: Vec<_> = (0..RECORDS.len()).map(record).collect();
    let published: Vec<_> = records
        .iter()
        .enumerate()
        .map(|(n, bytes)| (key(n as u8 + 1), RECORDS[n].1, bytes.as_slice()))
        .collect();
    let (client_end, owner_end, net) = network(64, 8400, SESSION, [Faults::default(); 2]);
    let (mut owner, control) = start(&storage, &buffers, &receive, &published, vec![owner_end]);
    let corpus = Corpus::written(&storage, fills_written(&owner, &control));
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net,
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus,
    };
    assert!(
        pump.corpus
            .histories
            .iter()
            .flat_map(|(rec, _)| rec.rows())
            .filter(|row| row.kind == ActionKind::WriteCompleted)
            .all(|row| row.commands.as_ref().is_some_and(|c| !c.is_empty())),
        "every preload's write completion carries the device's write evidence"
    );
    let mut client = client(
        0,
        &client_pool,
        &releases,
        Box::default(),
        client_end,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the session opened");
    rounds(&mut client, &mut pump, SIM_WAIT_US);
    assert!(pump.corpus.satisfies(&[Obligation::Bytes]));
    assert_eq!(pump.corpus.windows, ROUNDS as u32, "one window per round");
    pressure(&mut client, &mut pump, SIM_WAIT_US);
    ends(&mut client, &mut pump, SIM_WAIT_US);
    assert!(
        pump.quiet.drains > 0,
        "the owner drained a request on device returns while no frame arrived"
    );
    let _ = pump.owner.close(pump.turn * TURN_US);
    let id = get(&mut client, 2, pump.turn * TURN_US, SIM_WAIT_US).unwrap();
    let closed = fetch(&mut client, id, &mut pump).outcome;
    assert!(ended_by_stop(closed), "{closed:?}");
}

/// One fill more than the corpus has records stops the corpus ahead of the pairing of fills and records.
#[test]
#[should_panic(expected = "one fill per record")]
fn a_fill_past_the_corpus_s_records_stops_the_corpus() {
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let receive = pool();
    let records: Vec<_> = (0..RECORDS.len()).map(record).collect();
    let published: Vec<_> = (records.iter().enumerate())
        .map(|(n, bytes)| (key(n as u8 + 1), RECORDS[n].1, bytes.as_slice()))
        .collect();
    let (_client_end, owner_end, _net) = network(64, 8400, SESSION, [Faults::default(); 2]);
    let (owner, control) = start(&storage, &buffers, &receive, &published, vec![owner_end]);
    let mut fills = fills_written(&owner, &control);
    fills.push(fills[0].clone());
    Corpus::written(&storage, fills);
}

/// A GET whose CANCEL never leaves fails [`fetch`] inside the module's patience. The GET is handed
/// to the owner and then cancelled, so its outcome stands and it owes a CANCEL; only then does the
/// link refuse each send of the client, so no turn sends the CANCEL and the GET's retire stays
/// false. The pump's clock leaps from its first turn on, so the helper's patience runs out inside
/// some sixty turns.
#[test]
#[should_panic(expected = "the client's CANCEL left")]
fn a_get_whose_cancel_never_leaves_fails_fetch_inside_the_patience() {
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let (receive, client_pool) = (pool(), pool());
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let n = 2;
    let bytes = record(n);
    let published = [(key(n as u8 + 1), RECORDS[n].1, bytes.as_slice())];
    let (client_end, owner_end, net) = network(64, 8400, SESSION, [Faults::default(); 2]);
    let (mut owner, control) = start(&storage, &buffers, &receive, &published, vec![owner_end]);
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net,
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut client = client(
        0,
        &client_pool,
        &releases,
        Box::default(),
        client_end,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the session opened");
    let id = get(&mut client, n, pump.now_us(), SIM_WAIT_US).unwrap();
    pump.turn(&mut client);
    client.cancel(id);
    let cancelled = client.outcome(id);
    assert!(
        matches!(
            cancelled,
            Some(Outcome::Failed(Status::Cancelled) | Outcome::Incomplete(Status::Cancelled))
        ),
        "{cancelled:?}"
    );
    let blocked = Faults {
        would_block: 100,
        ..Faults::default()
    };
    pump.net.borrow_mut().set_faults(1, blocked);
    let mut leaping = Leaping {
        inner: &mut pump,
        from_us: 0,
        added_us: 0,
    };
    fetch(&mut client, id, &mut leaping);
}

/// The PUT and read-back schedule over the simulated owner: the client on
/// the link holding PUT permission uploads from heap source slots and its
/// retire waits for the link's late device returns, then a client on the other
/// link reads the PUT back exactly, with its lengths, and one metadata byte
/// short ends `TooLarge`.
#[test]
fn the_put_scenario_passes_over_the_simulated_owner() {
    put_scenario_over_the_simulated_owner(|client, id| client.retire(id));
}

/// Record `put-then-independent-get-native-schedule` excludes a PUT retire
/// that frees its request before the link returned the source slots it holds.
/// [`Client::retire_once_known`] is that retire, and the record test's own
/// check refuses it: the retire ends in the first turn, while the link still
/// holds device references.
#[test]
#[should_panic(expected = "the retire waited for late device returns")]
fn negative_control_a_retire_that_skips_the_late_device_returns_fails_the_put_scenario() {
    put_scenario_over_the_simulated_owner(|client, id| client.retire_once_known(id));
}

/// The body of [`the_put_scenario_passes_over_the_simulated_owner`], with the
/// writing client's PUT retire passed in.
fn put_scenario_over_the_simulated_owner(
    retire: for<'m> fn(&mut Client<'m, LinkEnd<'m>>, RequestId) -> bool,
) {
    let storage = heap_storage_with_metadata_on(SIM_PAYLOAD, BODY_CAP, PUT_METADATA);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let sourced = arena_on(TestPlatform::heap(4096), SOURCES, 1);
    let (receive, reader_pool, writer_pool) = (pool(), pool(), pool());
    let mut budget = EngineBudget::new(1 << 20);
    let releases = [
        Releases::new(4, &mut budget).unwrap(),
        Releases::new(4, &mut budget).unwrap(),
    ];
    let faults = [Faults::default(); 2];
    let (reader_end, reader_owner, reader_net) = network(64, 8400, SESSION, faults);
    let (writer_end, writer_owner, writer_net) = network(64, 8400, SESSION + 1, faults);
    // The second link's peer holds PUT permission.
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[],
        vec![reader_owner, writer_owner],
    );
    let sources = super::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    // Device references return late, so the PUT's retire has to wait for them.
    writer_net
        .borrow_mut()
        .set_tx_release(TxRelease::Delayed(40));
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: writer_net,
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut writer = client(
        1,
        &writer_pool,
        &releases[1],
        sources,
        writer_end,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the PUT client's session opened");
    let id = put_once(&mut writer, &mut pump, SIM_WAIT_US);
    assert_eq!(writer.put_outcome(id), Some(UploadOutcome::Published));
    assert!(
        retire_put_with(&mut writer, id, &mut pump, retire) > 0,
        "the retire waited for late device returns"
    );
    assert_eq!(pump.net.borrow().nic_held(), 0);
    drop(writer.close(pump.now_us()));
    let mut pump = Simulated {
        net: reader_net,
        ..pump
    };
    let mut reader = client(
        0,
        &reader_pool,
        &releases[0],
        Box::default(),
        reader_end,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the reading client's session opened");
    read_put_back(&mut reader, &mut pump, SIM_WAIT_US);
    drop(reader.close(pump.now_us()));
    let returned = sourced.report(PoolKind::ReadResponse);
    assert_eq!(
        (returned.free, returned.nic_held),
        (SOURCES, 0),
        "every source slot returned"
    );
}

#[test]
fn a_quiet_drain_needs_a_device_return_without_a_frame() {
    let mut quiet = QuietDrains::default();
    assert_eq!(quiet.observe(0, true, true, false), None);
    assert_eq!(
        quiet.observe(1, false, false, false),
        None,
        "nothing returned after the last frame"
    );
    assert_eq!(quiet.observe(2, true, true, false), None);
    assert_eq!(quiet.observe(3, false, true, true), None);
    assert_eq!(quiet.observe(4, false, true, false), None);
    assert_eq!(quiet.observe(5, false, false, false), Some(3));
    assert_eq!(quiet.observe(6, true, true, true), None);
    assert_eq!(
        quiet.observe(7, false, false, false),
        None,
        "the return at 6 came with a frame"
    );
    assert_eq!(quiet.drains, 1);
}

#[test]
fn only_a_stopped_owners_outcomes_count_as_its_stop() {
    for outcome in [
        Outcome::Failed(Status::OwnerUnavailable),
        Outcome::Incomplete(Status::OwnerUnavailable),
        Outcome::Failed(Status::TimedOut),
        Outcome::Incomplete(Status::TimedOut),
    ] {
        assert!(ended_by_stop(outcome), "{outcome:?}");
    }
    for outcome in [
        Outcome::Complete,
        Outcome::Missing,
        Outcome::Pressure(Status::RequestPressure),
        Outcome::Failed(Status::IntegrityError),
        Outcome::Incomplete(Status::IntegrityError),
        Outcome::Incomplete(Status::DeviceError),
        Outcome::Failed(Status::Cancelled),
        Outcome::Failed(Status::SessionMismatch),
    ] {
        assert!(!ended_by_stop(outcome), "{outcome:?}");
    }
}

/// The corpus's history refuses a GET that delivered bytes other than its record.
#[test]
fn a_corpus_delivery_other_than_its_record_fails_the_window() {
    let mut corpus = Corpus::new();
    let mut bytes = record(1);
    bytes[0] ^= 1;
    corpus.served(1, &bytes);
    let (rec, cuts) = &mut corpus.histories[0];
    let verdict = cuts.cut(rec.rows(), &[]).unwrap();
    assert_eq!(
        verdict.violated(),
        Some((
            Obligation::Bytes,
            "a complete read returned bytes other than the label's content"
        ))
    );
}

crate::sim::round::generated_corpus!(generated_orders_keep_every_listed_outcome:
    the_put_scenario_passes_over_the_simulated_owner,
);
