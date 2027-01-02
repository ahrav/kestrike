//! The request driver over the simulated link against the simulated owner.
//!
//! Every case turns one [`Driver`] over a [`LinkEnd`], which the driver reaches as its transport parameter alone, beside an owner started from a fixed boot nonce, in rounds of 100 microseconds of simulated time. The scenario holds the first obligation: a put, a get of the exact bytes, a miss and an acknowledged invalidate, with equal delivery logs for equal seeds. The endings table holds the second: each operation under each way a request can end writes one terminal by the first turn at or after its deadline. The unsettled-put rows hold the third. The late-return case runs the scenario's put and get over a link that returns a source buffer only behind its fragment's receipt, beside a control whose link returns each at delivery.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use crate::sim::round::{Act, Actor, afresh, round};
use crate::storage::owner_fixture::{
    Device, Shape, SimControl, TestPlatform, arena, publish, sequence_storage_for_puts,
    sequence_storage_retiring, set_clock,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{CacheVersion, EngineBudget, Storage};

use super::client::route::ShardRoutes;
use super::client::{Client, ClientConfig, ClientError, SessionState};
use super::datagram::{Datagrams, PeerId};
use super::driver::{
    Counters, Driver, DriverConfig, DriverError, DriverMemory, KeyFunction, Limits, Object,
    OperationId, Outcome, PeerMemory, PeerRow, Refusal, Request, SessionPolicy, Slot, Standing,
    Submit, Taken, Terminal,
};
use super::fetch::{FetchCoreError, Releases};
use super::frame::{Kind, Status};
use super::geometry::FRAGMENT_LEN;
use super::link::{Delivery, Landed, LinkEnd, Net, TxRelease, network};
use super::memory::{EndpointConfig, sources};
use super::owner_tenure_tests::{drop_session_of, install_retired_view_of, install_view_of};
use super::owner_tests::{
    FOUR_SLOTS, OWNER, PRINCIPALS, TestOwner, WIDE_OWNER, client_config, entries, key, payload,
    pool, sourced_client,
};
use super::ownership::{ActivatedEpoch, Tenure};
use super::packet::{PacketPool, test_arena};
use super::put_tests::Scoped;
use super::requests::RequestId;
use super::rules::{Chain, Effect, MANIFEST, Message, Rule, Selector};
use crate::failover::route::HighWater;

mod crowd;
mod ended;
mod exact_bytes;
#[cfg(test)]
test_module! { mod full_volume; }
mod hardware_transport;
#[cfg(test)]
test_module! { mod invalidates; }
mod linked_owners;
#[cfg(test)]
test_module! { mod occupied; }
#[cfg(test)]
test_module! { mod offers; }
mod owners;
mod purges;
mod put_ahead_boots;
mod questions;
mod refused_sends;
mod session_limits;
mod sessions;
mod slow_owner;
mod upload_share;
#[cfg(test)]
test_module! { mod waits; }

pub(crate) use linked_owners::{LinkedOwners, OwnersSide, linked_owners};

/// The client's shape under the fixtures' session caps: the owner as its one peer, four request slots and a receive reserve of one batch.
const SHAPE: EndpointConfig = EndpointConfig {
    peers: 1,
    request_slots: 4,
    peer_requests: 4,
    receive_reserve: 8,
    batch: 8,
};

/// The caps of every scene: 64 bytes of metadata and 26 fragments of body, which hold the scenario's 200,000-byte object.
const LIMITS: Limits = Limits {
    metadata_cap: 64,
    body_cap: 26 * FRAGMENT_LEN,
};

/// Operations a scene's table holds: two more than the engine's request slots, so a full engine leaves operations waiting in their entries.
const ENTRIES: u32 = 6;

/// Microseconds of simulated time one round takes.
const ROUND_US: u64 = 100;

/// The opening time of the fixtures' client: five bootstrap frames, 5 ms apart.
const OPEN_US: u64 = 25_000;

/// The session policy of every scene that names no other: the backoff's ceiling at four opening times, and the silence floor at the retry interval of the fixtures' fetch and upload.
const POLICY: SessionPolicy = SessionPolicy {
    backoff_ceiling_us: 4 * OPEN_US,
    silence_floor_us: 3_000,
};

/// The one slot of the one endpoint, declared under the shard every owner of the fixtures announces.
static ONE_SLOT: std::sync::LazyLock<[Slot<'static>; 1]> = std::sync::LazyLock::new(|| {
    [Slot {
        shard: crate::storage::store_tests::shard(),
        endpoints: &[0],
    }]
});

fn slot_zero(_: &[u8; 32], _: u32) -> u32 {
    0
}

/// A deliberate defect a negative control plants in the driver, one at a time on the test's thread. The driver reads it through [`planted`] in test builds alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// The copy-out skips a get's last fragment.
    LastFragmentDropped,
    /// No operation ends at its deadline.
    NoDeadline,
    /// An INVALIDATED the client received carries the request field of the oldest pending invalidate, whatever request it named.
    OldestAcknowledged,
    /// A cancelled put ends `NotStarted` whether or not a send call was offered a frame of it.
    CancelledPutNotStarted,
    /// The session policy's table lacks its row for a withheld route: an `Unrouted` refusal changes nothing.
    WithheldRowRemoved,
    /// The silence floor reads as zero.
    ZeroFloor,
    /// No request that ends in silence is reported to the session policy.
    SilenceOff,
    /// Only a get that ends in silence is reported to the session policy.
    SilenceOfGetsAlone,
    /// A get counts as sent where the client's lifetime counts show no GET decided unsent, in place of the request's own bit.
    LifetimeCounts,
    /// An activating READY leaves the count of failed openings as it was.
    ExponentKept,
    /// A get the caller's cancel ended is weighed as one the engine's wait ended.
    CancelAsWait,
    /// The hub keeps the leases no client took behind its turn.
    LeasesKept,
    /// The router tries the next slot's endpoints behind a slot's own.
    NextSlot,
    /// The key function reads the key from its last byte.
    KeyReadBackwards,
    /// The build holds each client's fetch boxes to the data capacity alone, with no sum over the clients.
    BoxesUnsummed,
    /// A get or a put its endpoint's session ended unsettled is offered to the slot's next endpoint.
    OfferedAgain,
    /// A peer that leaves up leaves the records of its slot's other peers as they were.
    NoReset,
    /// A deferral test reads every entry of the table to its mark, in place of the chain the index gives it.
    TableRead,
    /// The showing at a standby recovery's beginning skips an endpoint that holds its slot's fault.
    FaultedMateUnshown,
    /// An activating READY inside a standby recovery is not classified.
    ActivationUnshown,
    /// A leaving up under no fault qualifies whatever route its generation held.
    EveryLeavingQualifies,
    /// The latch of a generation that held its slot's route is kept across the endpoint's later activating READYs.
    LatchKept,
    /// A standby recovery does not end at an endpoint that reads up and holds the route.
    RecoveryKept,
    /// An endpoint with no active session reads as holding its slot's route.
    SessionlessHolds,
    /// A poll that can have written a member of its endpoint's row sets no word.
    PollUnmarked,
    /// The driver suppresses WHO HOLDS transmissions.
    NoQuestion,
    HolderHeard,
    /// The manifest a get's fragment lease gives the driver names allocation zero, as an authenticated DATA frame can carry it.
    ZeroAllocation,
    /// A withheld session keeps its sent invalidates pending.
    PurgeKeptAtTheRoute,
    /// Any HOLDER reply ends the endpoint's sent invalidates, even when the poll retains their session.
    PurgeEndedAtAnyHolder,
    /// A withheld session ends its sent invalidates `Acknowledged`.
    RouteEndAcknowledged,
    RouteEndSilent,
    RouteEndInTheStep,
    /// The driver resends an INVALIDATE while the original is pending and unheard.
    PurgeSentAgain,
    QuestionEachPurge,
    HolderInTheRing,
    LentKept,
    /// A pass offers each waiting INVALIDATE, also behind one that its endpoint's transport refused in that turn.
    EveryInvalidateOffered,
    /// The poll touched the request slot and left it unread.
    TouchedUnread,
    RestedUndrained,
    /// The rekey asks and commits each client ahead of the next one's check.
    ClientByClient,
}

thread_local! {
    static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

/// Whether `plant` stands on this thread.
pub(super) fn planted(plant: Plant) -> bool {
    PLANT.get() == Some(plant)
}

/// A planted defect, taken out again when the guard drops.
struct Planted;

impl Drop for Planted {
    fn drop(&mut self) {
        PLANT.set(None);
    }
}

/// Plants `plant` in the driver on this thread until the returned guard drops.
#[must_use = "the plant stands while the guard lives"]
fn plant(plant: Plant) -> Planted {
    PLANT.set(Some(plant));
    Planted
}

/// THE ROWS' WORD, held behind a turn of `driver`: takes the word and reads the rows, and where the word read false holds the rows equal to `kept`, the rows behind the turn before; it then keeps this turn's rows there and returns the word. Each scene's round calls it behind its driver's turn, so a case that drives a path in a turn whose word reads false rejects a driver that writes a member of a row on that path and sets no word.
fn rows_kept<'m, D: Datagrams<'m>>(driver: &mut Driver<'m, D>, kept: &mut Vec<PeerRow>) -> bool {
    let changed = driver.peers_changed();
    let rows: Vec<PeerRow> = driver.peers().collect();
    assert!(
        changed || rows == *kept,
        "a row changed under a word that read false: {kept:?} became {rows:?}"
    );
    *kept = rows;
    changed
}

/// A second client of the owner on a link of its own, the owner's peer 1 under a session of its own. A case begins an upload through it and leaves the upload unfinished, which holds a fill of the upload's key open at the owner while the driver asks for that key.
struct Uploader<'m> {
    client: Client<'m, LinkEnd<'m>>,
    net: Rc<RefCell<Net<'m>>>,
}

/// One driver beside one owner over one link.
struct Scene<'s, 'm> {
    driver: Driver<'m, LinkEnd<'m>>,
    /// The uploader of a scene whose sizes name one, which each round turns behind the owner; no later owner of the scene serves it.
    uploader: Option<Uploader<'m>>,
    /// The owner; `None` between a kill and the launch behind it, while no process stands at the owner's address.
    owner: Option<TestOwner<'s, 'm, 'm>>,
    /// The owner's storage, whose clock a case moves past an object's time to live.
    storage: &'s Storage<TestPlatform>,
    control: SimControl,
    net: Rc<RefCell<Net<'m>>>,
    routes: Arc<ShardRoutes>,
    /// The driver's receive view, whose leases a drained driver holds none of.
    receive: &'m PacketPool<'m>,
    /// The first owner's fenced coverage; an owner launched later holds none until [`fence`](Self::fence) gives it one.
    coverage: Option<StoreClient<Shared, MemLog>>,
    /// What each later owner starts over, the last first: a storage of its own and its device.
    spares: Vec<(&'s Storage<TestPlatform>, Device<'s, 'm>)>,
    later: super::OwnerConfig,
    /// The owner's address, which every owner of the scene joins, and the pool it receives into.
    address: LinkEnd<'m>,
    owner_receive: &'m PacketPool<'m>,
    /// Owners launched so far, which gives each its boot nonce.
    launched: u8,
    /// The driver's two byte limits, whose sum sizes each submit's buffer.
    limits: Limits,
    /// The next round's number; the round runs at `turn * ROUND_US`.
    turn: u64,
    /// The owner takes no turn.
    silent: bool,
    /// The driver takes no turn, so what the owner sends stands on the link.
    held: bool,
    /// The link loses every datagram: what the driver sent before the owner receives, and what the owner sent before the driver's next turn.
    lost: bool,
    /// Datagrams the link delivers toward the driver ahead of each of its turns, each as it stands: traffic a case keeps arriving in every round.
    strays: Vec<Vec<u8>>,
    /// Each distinct request field of a PUT BEGIN that stood in the link's queue toward the owner behind a turn of the driver. A BEGIN that a link rule or a link fault dropped at its send was taken by the link and never queued, and is not held here.
    begins: BTreeSet<u64>,
    /// Each PUT BEGIN and each PUT CANCEL frame that stood in the link's queue toward the owner behind a turn of the driver, and none that a link rule or a link fault dropped at its send: its kind, its request field, and its session epoch and send sequence. A session gives each frame it stages a sequence of its own, a resend included, so a resend counts beside the frame it repeats, and a frame that waits on the link at a silent owner's address counts once.
    put_frames: BTreeSet<(u8, u64, u64, u64)>,
    /// `invalidates` records `(request, epoch, sequence)` for INVALIDATE frames queued toward the owner after a driver turn.
    invalidates: BTreeSet<(u64, u64, u64)>,
    /// The time of each round whose driver turn left in the link's queue toward the owner a HELLO whose bootstrap sequence stands above that of the last one listed, and that last sequence, by which a HELLO that waits at a silent owner's address counts once. Two HELLOs are not listed: one that a link rule or a link fault dropped at its send, which the link took and never queued, and one sent again under a sequence already listed. The list is no count of sends, which a tap on the link's chain alone sees.
    hellos: Vec<u64>,
    last_hello: u64,
    /// Heap allocations on this thread inside the driver's calls; the link keeps its own out of the count.
    allocated: usize,
    /// The most source slots a device reference held behind a turn of the driver, read while the datagrams that turn sent stand on the link, ahead of the owner's receive.
    in_flight: usize,
    /// The driver's rows behind its last turn, which [`rows_kept`] holds the next turn's rows against.
    rows: Vec<PeerRow>,
}

/// A boot nonce of sixteen `byte`s, so both ends send the same frames in every run.
fn fixed(byte: u8) -> impl Fn(&mut [u8; 16]) -> Result<(), super::auth::EntropyError> {
    move |nonce| {
        *nonce = [byte; 16];
        Ok(())
    }
}

/// A scene over a link of seed `seed` whose driver routes by `key_function` and whose owner's volume holds `published`, each a key, its metadata length and its bytes, before the owner starts. The storage hashes its keys under a pair from the seed, and the scene restarts the thread's fixture sessions and round ordinals, so every scene of a seed starts from one state and places its objects alike. The owner grants the driver's principal PUT and holds a fenced coverage, so it acknowledges an INVALIDATE. `body` runs before the first turn.
fn scene_with(
    seed: u64,
    key_function: KeyFunction,
    published: &[([u8; 32], usize, &[u8])],
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_sized(seed, key_function, published, SIZES, body);
}

/// What a scene is built with beside the fixtures' own values: the client's batch, which is the receive pool's reserve too, the client's request slots, which are its one peer's share of its request table and admit no more requests at once than the owner's session slot cap, and which a scene that names none takes from that cap, the entries of the driver's table, the client's bootstrap resends for each opening or accepted CHALLENGE, whether an [`Uploader`] stands beside the driver, the driver's two byte limits, the driver's session policy, the most body bytes the owner's store takes, and the owner's configuration, whose widths the scene's two ends are built for.
#[derive(Debug, Clone, Copy)]
struct Sizes {
    batch: u32,
    request_slots: Option<u32>,
    entries: u32,
    bootstrap_attempts: u32,
    uploader: bool,
    limits: Limits,
    policy: SessionPolicy,
    store_body: usize,
    owner: super::OwnerConfig,
    /// A scene can override the default storage dimensions: 512 units and the greater of 8 and `puts as usize + 4` slots.
    shape: Option<Shape>,
    /// The retired allowance equals `retired.0` times the largest object's charge plus `retired.1` units.
    retired: (u64, u64),
    /// The client's fetch and upload retry intervals, in that order and in microseconds, where a scene names its own. The lesser of the two is the interval the driver reads from the client.
    retries: Option<(u64, u64)>,
    /// The client's fetch boxes, each a data buffer of the driver's receive pool.
    boxes: u32,
    /// The client uses `4.max(asked.put.peer_puts)` source slots when `sources` is `None`.
    sources: Option<u32>,
}

/// The sizes of every scene that names none: a batch of eight, no request slots of the scene's own, so the client takes the owner's session slot cap, four under [`FOUR_SLOTS`], [`ENTRIES`] entries, the four bootstrap resends [`OPEN_US`] counts on, no uploader, [`LIMITS`] for the driver and for the store's body, [`POLICY`] for the driver's session policy, an owner under [`FOUR_SLOTS`], the fixtures' one PUT a peer, and the fixtures' retry intervals, 3,000 microseconds for the fetch and for the upload.
const SIZES: Sizes = Sizes {
    batch: SHAPE.batch,
    request_slots: None,
    entries: ENTRIES,
    bootstrap_attempts: 4,
    uploader: false,
    limits: LIMITS,
    policy: POLICY,
    store_body: LIMITS.body_cap as usize,
    owner: FOUR_SLOTS,
    shape: None,
    retired: (2, 1),
    retries: None,
    boxes: 16,
    sources: None,
};

/// [`scene_with`] for a scene of `sizes`: the driver's receive pool reserves one batch beside the 24 buffers every scene keeps for data, or the fetch boxes of `sizes` where they are more, each direction of the link carries 64 datagrams or two batches, whichever is more, and the owner runs under `sizes.owner` as it stands. Its widths size both ends: the storage keeps a fill record and an object slot for each PUT of the owner's cap, a read operation record for each request slot past that cap and two read-response buffers for each of those records, the owner's receive pool holds each PUT's window, and the driver's client takes the owner's session caps, its slot cap as its request slots where `sizes` names none, and a source slot for each PUT its principal runs at once. Under [`FOUR_SLOTS`] the storage keeps six read operation records, one for each request slot past the owner's PUT cap of two, and each other width is the fixtures' own value.
fn scene_sized(
    seed: u64,
    key_function: KeyFunction,
    published: &[([u8; 32], usize, &[u8])],
    sizes: Sizes,
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_of(seed, key_function, published, sizes, 0, body);
}

/// [`scene_with`] beside the storages of `spares` later owners, each empty and built behind the first, so each later owner serves a later tenure of the shard.
fn scene_built(
    seed: u64,
    key_function: KeyFunction,
    published: &[([u8; 32], usize, &[u8])],
    spares: usize,
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_of(seed, key_function, published, SIZES, spares, body);
}

/// The scene of `sizes` with `spares` later owners, which [`scene_sized`] and [`scene_built`] each name one half of.
fn scene_of(
    seed: u64,
    key_function: KeyFunction,
    published: &[([u8; 32], usize, &[u8])],
    sizes: Sizes,
    spares: usize,
    body: impl FnOnce(Scene<'_, '_>),
) {
    let _sessions = crate::storage::restart_sessions();
    let mut asked = sizes.owner;
    asked.serve.replies = asked.serve.replies.max(asked.caps.slots);
    let puts = asked.put.puts;
    let shape = sizes.shape.unwrap_or(Shape {
        units: 512,
        slots: 8.max(puts as usize + 4),
    });
    let build = || {
        let reads = 4.max(asked.request_slots - puts);
        let limits = (reads, puts, puts as usize);
        let mut storage = sequence_storage_retiring(sizes.store_body, shape, limits, sizes.retired);
        storage.install_hasher(crate::index::KeyHasher::with_key_pair(
            seed,
            seed.rotate_left(32),
        ));
        let buffers = crate::storage::volume_fixture::arena_with(
            (super::BUFFERS_PER_READ * reads).max(16),
            (2 * storage.fill_capacity() as u32).max(4),
        );
        (storage, buffers)
    };
    let (storage, buffers) = build();
    let later: Vec<_> = (0..spares).map(|_| build()).collect();
    // The owner's packet arena and the uploader's, which stand ahead of every pool, link end and owner that borrows them and are unmapped at the scene's end.
    let owner_packets = test_arena(8 + 24.max(puts * asked.put.window), 16_384);
    let upload_packets = (sizes.uploader).then(|| test_arena(32, 16_384));
    // Declared behind every arena a device of the scene stands over, so each device's pending commands are dropped ahead of its arena.
    let controls = super::put_tests::Controls::default();
    let owner_receive =
        PacketPool::new(&owner_packets, crate::storage::PoolKind::PacketReceive, 8).unwrap();
    // The uploader's receive pool, its source arena and its release set, which stand ahead of every link end of the scene.
    let upload_memory = upload_packets.as_ref().map(|packets| {
        let releases = Releases::new(client_config(1).caps.slots, &mut EngineBudget::new(1 << 20));
        let receive = PacketPool::new(packets, crate::storage::PoolKind::PacketReceive, 8);
        (receive.unwrap(), arena(2), releases.unwrap())
    });
    let request_slots = sizes.request_slots.unwrap_or(asked.caps.slots);
    let shape = EndpointConfig {
        request_slots,
        peer_requests: request_slots,
        receive_reserve: sizes.batch,
        batch: sizes.batch,
        ..SHAPE
    };
    let sourced = (sizes.sources).unwrap_or(4.max(asked.put.peer_puts));
    let (packets, sourcing) = (
        test_arena(sizes.batch + sizes.boxes.max(24), 16384),
        arena(sourced),
    );
    let mut budget = EngineBudget::new(1 << 24);
    let endpoint = shape.validate(packets.config(), 0).unwrap();
    let receive = PacketPool::new(
        &packets,
        crate::storage::PoolKind::PacketReceive,
        shape.receive_reserve,
    )
    .unwrap();
    let releases = Releases::new(shape.request_slots, &mut budget).unwrap();
    let routes = super::client_tests::routes();
    let capacity = 64.max(2 * sizes.batch as usize);
    let (end, owner_end, net) = network(capacity, 8400, seed, [super::link::Faults::default(); 2]);
    let address = owner_end.rejoin();
    // The uploader joins a link of its own, which the owner serves as its second peer.
    let (uploader, owner_ends) = match &upload_memory {
        Some((receive, sourcing, releases)) => {
            let (end, owner_side, net) =
                network(64, 8400, seed.rotate_left(17), Default::default());
            let slots = sources(sourcing, 2, &mut EngineBudget::new(1 << 20)).unwrap();
            let client = sourced_client(1, receive, releases, end, slots, fixed(0xC1));
            (Some(Uploader { client, net }), vec![owner_end, owner_side])
        }
        None => (None, vec![owner_end]),
    };
    let mut device = controls.scope(&buffers).device(&storage);
    for (key, metadata, bytes) in published {
        publish(&storage, &mut device, key, *metadata, bytes);
    }
    let (mut owner, control) = super::put_tests::start_on(
        device,
        &storage,
        &owner_receive,
        owner_ends,
        (asked, &PRINCIPALS[..1 + usize::from(sizes.uploader)]),
        crate::entropy::fixed_draws([0xA0; 16]),
    )
    .map_err(|(refused, _)| refused)
    .expect("the owner starts");
    let coverage = fenced(&mut owner);
    let memory = DriverMemory {
        receive: &receive,
        endpoint,
        peers: vec![PeerMemory {
            releases: &releases,
            sources: sources(&sourcing, sourced, &mut budget).unwrap(),
        }],
        routes: routes.clone(),
    };
    let mut client = ClientConfig {
        caps: asked.caps,
        batch: sizes.batch,
        bootstrap_attempts: sizes.bootstrap_attempts,
        fetch: super::fetch::FetchConfig {
            boxes: sizes.boxes,
            ..client_config(0).fetch
        },
        ..client_config(0)
    };
    if let Some((fetch, upload)) = sizes.retries {
        (client.fetch.retry_us, client.upload.retry_us) = (fetch, upload);
    }
    let config = DriverConfig {
        clients: &[client],
        entries: sizes.entries,
        limits: sizes.limits,
        slots: &ONE_SLOT[..],
        key_function,
        policy: sizes.policy,
    };
    let keys = &entries()[..1];
    let driver = Driver::new(config, memory, end, keys, 1, &mut budget, fixed(0xC0))
        .expect("the driver builds");
    // Each device takes its storage's tenure as it is built, so the spares are built in launch order.
    let mut spares: Vec<_> = (later.iter())
        .map(|(storage, buffers)| (storage, controls.scope(buffers).device(storage)))
        .collect();
    spares.reverse();
    let scene = Scene {
        driver,
        uploader,
        owner: Some(owner),
        storage: &storage,
        control,
        net,
        routes,
        receive: &receive,
        coverage: Some(coverage),
        spares,
        later: FOUR_SLOTS,
        address,
        owner_receive: &owner_receive,
        launched: 1,
        limits: sizes.limits,
        turn: 0,
        silent: false,
        held: false,
        lost: false,
        strays: Vec::new(),
        begins: BTreeSet::new(),
        put_frames: BTreeSet::new(),
        invalidates: BTreeSet::new(),
        hellos: Vec::new(),
        last_hello: 0,
        allocated: 0,
        in_flight: 0,
        rows: Vec::new(),
    };
    afresh(|| body(scene));
}

/// Installs in `owner` a fenced coverage of its tenure, over a store seeded under that tenure, so the owner acknowledges an INVALIDATE. Returns the coverage's store client, which each round's cover call takes.
fn fenced(owner: &mut TestOwner<'_, '_, '_>) -> StoreClient<Shared, MemLog> {
    let store = crate::storage::store_tests::seeded_under(owner.tenure());
    let (fencing, coverage) = super::put_tests::fenced_coverage(&store, owner.tenure());
    assert!(
        owner.install_coverage(fencing).is_ok(),
        "the coverage installs"
    );
    coverage
}

/// [`scene_with`] with every key routed to the one slot and an empty volume.
fn scene(seed: u64, body: impl FnOnce(Scene<'_, '_>)) {
    scene_with(seed, slot_zero, &[], body);
}

/// What a caller that builds its own driver gets over one link beside one owner: the driver's end, a receive view and a release board over an arena of the caller's pools, and the owner's side, which the caller turns.
pub(crate) struct Linked<'s, 'm> {
    /// The driver's end of the link.
    pub(crate) end: LinkEnd<'m>,
    /// The arena of the caller's pools, whose `ReadResponse` buffers serve a put's source slots.
    pub(crate) arena: &'m crate::storage::BufferArena<TestPlatform>,
    pub(crate) view: &'m PacketPool<'m>,
    pub(crate) releases: &'m Releases,
    pub(crate) owner: OwnerSide<'s, 'm>,
}

/// The client a [`linked`] owner admits, with a batch of `batch`, its principal's key and that key's epoch.
pub(crate) fn linked_client(batch: u32) -> (ClientConfig, [u8; 32], u32) {
    let client = ClientConfig {
        batch,
        ..client_config(0)
    };
    let key = entries()[0].key.try_into().expect("a key of 32 bytes");
    (client, key, 1)
}

/// The owner's side of a [`Linked`] scene, turned by the scene's caller.
pub(crate) struct OwnerSide<'s, 'm> {
    /// The owner; `None` only inside [`relaunch`](Self::relaunch), between the owner that ended and the one that starts.
    owner: Option<TestOwner<'s, 'm, 'm>>,
    control: SimControl,
    net: Rc<RefCell<Net<'m>>>,
    coverage: StoreClient<Shared, MemLog>,
    turn: u64,
    /// What each later owner starts over, the last first: a storage of its own and the arena of its volume, as the builder's controls scope it.
    spares: Vec<(&'s Storage<TestPlatform>, Scoped<'m>)>,
    /// The owner's address, which every later owner joins, and the pool each receives into.
    address: LinkEnd<'m>,
    receive: &'m PacketPool<'m>,
    /// Owners started so far, which gives each its boot nonce.
    launched: u8,
}

impl OwnerSide<'_, '_> {
    /// One turn of the owner's side at `now_us`: the link's advance, the device's tick, and the owner's poll with its coverage of the INVALIDATEs it holds. What the driver sent before the call reaches the owner in it, and what the owner sends is on the link for the driver's next receive behind the next call's advance.
    pub(crate) fn turn(&mut self, now_us: u64) {
        self.net.borrow_mut().advance(self.turn);
        self.control.tick(64);
        let owner = self.owner.as_mut().expect("an owner stands");
        owner.poll(now_us);
        let covered = owner.cover_pending(&mut self.coverage, &mut Vec::new(), now_us);
        assert!(covered.is_ok(), "the owner keeps its fencing");
        self.turn += 1;
    }

    /// Ends the owner as a process that stops, which closes, drains in turns of its own side and shuts down, and starts another at its address under a session of shard `number` at shard generation `generation`, over a spare storage and from a boot nonce of its own. The driver takes no turn meanwhile.
    pub(crate) fn relaunch(&mut self, (number, generation): (u32, u64), now_us: u64) {
        let _ = (self.owner.as_mut())
            .expect("an owner stands")
            .close(now_us);
        for _ in 0..1_000 {
            if (self.owner.as_ref()).is_some_and(|owner| owner.blockers().is_none()) {
                break;
            }
            self.turn(now_us);
        }
        let ended = self.owner.take().expect("an owner stands");
        assert!(ended.shutdown().is_ok(), "the closed owner drained");
        let home = self.spares.pop().expect("a spare storage");
        let nonce = 0xA0 + self.launched;
        self.launched += 1;
        let tenured = ((number, generation, 0), crate::storage::gate_fixture::own());
        let (owner, control, coverage) =
            owners::launched(home, tenured, self.receive, &self.address, nonce);
        (self.owner, self.control, self.coverage) = (Some(owner), control, coverage);
    }

    /// Rekeys the owner in place to `key` at `key_epoch` for the fixtures' first principal, by the owner's own rekey, and returns whether it did: false while the owner still holds a request, where its caller asks again behind a later turn.
    pub(crate) fn rekey(&mut self, key: &[u8; 32], key_epoch: u32, now_us: u64) -> bool {
        let entries = [super::auth::KeyEntry {
            principal: PRINCIPALS[0],
            key,
        }];
        let owner = self.owner.as_mut().expect("an owner stands");
        let moved = owner.rekey_with_nonce(&entries, key_epoch, now_us, fixed(0xAF));
        let busy = matches!(
            moved,
            Err(super::OwnerRekeyError::Rekey(
                super::session::RekeyError::Busy { .. }
            ))
        );
        assert!(moved.is_ok() || busy, "the owner's own rekey: {moved:?}");
        moved.is_ok()
    }

    /// Queues toward the driver a HOLDER of shard `number` that the owner's key seals and no session carries, as [`sealed_holder`] makes it. The driver's client takes it in its next poll, whether or not the owner takes a turn.
    pub(crate) fn holder(&mut self, number: u32) {
        self.net.borrow_mut().inject(0, &sealed_holder(number));
    }
}

/// A HOLDER of shard `number` as one datagram toward the client of the fixtures' first principal, sealed under that principal's key: an active volume's serving report of a tenure of generation 1, from that tenure's host. An ownership frame is taken on its tag alone, so the header carries the nonces and the epoch of no session.
pub(crate) fn sealed_holder(number: u32) -> Vec<u8> {
    let shard = super::ownership::Shard::new(number).expect("a nonzero shard number");
    sealed_holder_of(shard, super::client::route::tests::tenure(1, 1, 1))
}

pub(crate) fn sealed_holder_of(shard: super::ownership::Shard, tenure: Tenure) -> Vec<u8> {
    use super::client_route_full_table_tests::serving_reply;
    use super::datagram::HEADER_LEN;
    use super::frame::{Direction, Header, encode, seal};
    let reply = serving_reply(shard, tenure);
    let mut body = vec![0; reply.encoded_len()];
    reply.encode(Kind::Holder, &mut body).expect("a body");
    let header = Header {
        datagram_len: body.len() as u32,
        principal: PRINCIPALS[0],
        key_epoch: 1,
        owner_nonce: [0xA9; 16],
        client_nonce: [0xC9; 16],
        epoch: 2,
        ..super::serve::header(Kind::Holder, 0, [0; 32])
    };
    let mut encoded = [0; HEADER_LEN];
    let crc = crate::storage::Crc32c::detect();
    encode(crc, &header, [&body, &[]], &mut encoded).expect("a header");
    let mut budget = EngineBudget::new(1 << 20);
    let ring = super::auth::KeyRing::load(&PRINCIPALS[..1], &entries()[..1], 1, &mut budget)
        .expect("the owner's key");
    let mut digest = [0; 16];
    let sealed = (OWNER.endpoint, Direction::OwnerToClient);
    let input = ring
        .mac_input(PeerId(0), &encoded, [&body, &[]], sealed, &mut digest)
        .expect("the tag's input");
    let tag = ring.tag(PeerId(0), &input).expect("a tag");
    seal(&mut encoded, tag);
    [&encoded[..], &body].concat()
}

/// An INVALIDATED as one datagram toward the client of the fixtures' first principal, sealed under that principal's key by the fixtures' sealer: it names `request`, `key` and the versions `low..=high`, and bears the owner's boot nonce, the client's boot nonce and the epoch of `session` at the send sequence `sequence`. A client's session table admits it where those three are its active session's and that session has not seen the sequence.
pub(crate) fn sealed_invalidated(
    (owner_nonce, client_nonce, epoch): ([u8; 16], [u8; 16], u64),
    sequence: u64,
    (request, key, low, high): (u64, [u8; 32], u64, u64),
) -> Vec<u8> {
    use super::frame::{Direction, Header};
    let header = Header {
        principal: PRINCIPALS[0],
        key_epoch: 1,
        owner_nonce,
        client_nonce,
        sequence,
        epoch,
        allocation: low,
        offset: high,
        ..super::serve::header(Kind::Invalidated, request, key)
    };
    let mut budget = EngineBudget::new(1 << 20);
    let ring = super::auth::KeyRing::load(&PRINCIPALS[..1], &entries()[..1], 1, &mut budget)
        .expect("the owner's key");
    let to_client = Direction::OwnerToClient;
    super::auth_tests::sealed(&ring, PeerId(0), &header, &[], to_client)
}

/// Each scene owner under [`FOUR_SLOTS`] gets its own storage and volume arena. The storage accepts bodies up to `body_cap` bytes and reserves one read record per request slot beyond the owner's PUT cap. The arena reserves [`BUFFERS_PER_READ`](super::BUFFERS_PER_READ) read-response buffers per read record, with a minimum of 16 buffers in total.
fn home(
    seed: u64,
    body_cap: usize,
) -> (
    Storage<TestPlatform>,
    crate::storage::BufferArena<TestPlatform>,
) {
    let shape = Shape {
        units: 512,
        slots: 8,
    };
    let puts = FOUR_SLOTS.put.puts;
    let reads = FOUR_SLOTS.request_slots - puts;
    let mut storage = sequence_storage_for_puts(body_cap, shape, (reads, puts, puts as usize));
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(
        seed,
        seed.rotate_left(32),
    ));
    let buffers = crate::storage::volume_fixture::arena_with(
        (super::BUFFERS_PER_READ * reads).max(16),
        (2 * storage.fill_capacity() as u32).max(4),
    );
    (storage, buffers)
}

/// A heap arena of `pools`, charged to `budget`.
pub(crate) fn heap_arena(
    pools: &[crate::storage::PoolSpec],
    budget: &mut EngineBudget,
) -> crate::storage::BufferArena<TestPlatform> {
    let config = crate::storage::BufferConfig {
        hugepage: crate::storage::HugepageSize::TwoMiB,
        nodes: crate::storage::NodeMask::from_nodes(&[0]).expect("node 0"),
        pools,
    };
    crate::storage::BufferArena::initialize(
        &config.validate().expect("the caller's pools are valid"),
        TestPlatform::heap(4096),
        budget,
    )
    .unwrap_or_else(|failure| panic!("the heap arena maps: {:?}", failure.error))
}

/// A link of seed `seed` beside an owner as [`scene_sized`] starts one, with an empty volume, for a driver that `body` builds: the driver's side is an arena of `pools`, its receive view with `reserve` control buffers and a release board of the fixtures' request slots. Each direction of the link carries 64 datagrams or two of the client's `batch`, whichever is more; the owner grants the client's principal PUT and holds a fenced coverage. The owner's store holds bodies up to the scenes' cap, or up to `store_body` where that is more.
pub(crate) fn linked(
    seed: u64,
    pools: &[crate::storage::PoolSpec],
    (reserve, batch): (u32, u32),
    store_body: u32,
    body: impl FnOnce(Linked<'_, '_>),
) {
    linked_under(FOUR_SLOTS, seed, pools, (reserve, batch), store_body, body);
}

pub(crate) fn linked_under(
    under: super::OwnerConfig,
    seed: u64,
    pools: &[crate::storage::PoolSpec],
    (reserve, batch): (u32, u32),
    store_body: u32,
    body: impl FnOnce(Linked<'_, '_>),
) {
    let _sessions = crate::storage::restart_sessions();
    let (storage, buffers) = home(seed, LIMITS.body_cap.max(store_body) as usize);
    // The storages of the owners a case starts behind the first, each with the arena of its volume, and behind those arenas the controls of the devices over them, so each device's pending commands are dropped ahead of its arena.
    let spares = [seed + 1, seed + 2].map(|seed| home(seed, LIMITS.body_cap as usize));
    let controls = super::put_tests::Controls::default();
    let owner_receive = pool();
    let mut budget = EngineBudget::new(1 << 24);
    let arena = heap_arena(pools, &mut budget);
    let receive = PacketPool::new(&arena, crate::storage::PoolKind::PacketReceive, reserve)
        .expect("the arena's receive view");
    let releases = Releases::new(SHAPE.request_slots, &mut budget).unwrap();
    let capacity = 64.max(2 * batch as usize);
    let (end, owner_end, net) = network(capacity, 8400, seed, [super::link::Faults::default(); 2]);
    let address = owner_end.rejoin();
    let device = Device::new(&storage, &buffers);
    let (mut owner, control) = super::put_tests::start_on(
        device,
        &storage,
        &owner_receive,
        vec![owner_end],
        (under, &PRINCIPALS[..1]),
        crate::entropy::fixed_draws([0xA0; 16]),
    )
    .map_err(|(refused, _)| refused)
    .expect("the owner starts");
    let store = crate::storage::store_tests::seeded_under(owner.tenure());
    let (fencing, coverage) = super::put_tests::fenced_coverage(&store, owner.tenure());
    assert!(
        owner.install_coverage(fencing).is_ok(),
        "the coverage installs"
    );
    body(Linked {
        end,
        arena: &arena,
        view: &receive,
        releases: &releases,
        owner: OwnerSide {
            owner: Some(owner),
            control,
            net,
            coverage,
            turn: 0,
            spares: (spares.iter())
                .map(|(storage, buffers)| (storage, controls.scope(buffers)))
                .collect(),
            address,
            receive: &owner_receive,
            launched: 1,
        },
    });
}

impl<'m> Scene<'_, 'm> {
    /// The time of the next round.
    fn now(&self) -> u64 {
        self.turn * ROUND_US
    }

    /// Moves the next round to the first one at or after `time_us`, and never back.
    fn turn_at(&mut self, time_us: u64) {
        self.turn = self.turn.max(time_us.div_ceil(ROUND_US));
    }

    /// One round as one controller round: the link's advance, which queues the scene's stray datagrams toward the driver, the driver's turn, and, unless the owner is silent or killed, the device's tick and the owner's poll with its coverage of the INVALIDATEs it holds; behind them, where an uploader stands, its link's advance and its client's poll. What the driver sends toward a killed owner vanishes. Returns the driver's next deadline.
    fn round(&mut self) -> Option<u64> {
        let (turn, now) = (self.turn, self.now());
        let Self {
            driver,
            uploader,
            owner,
            control,
            net,
            coverage,
            silent,
            held,
            lost,
            strays,
            begins,
            put_frames,
            invalidates,
            hellos,
            last_hello,
            allocated,
            in_flight,
            rows,
            ..
        } = self;
        let mut next = None;
        let dark = owner.is_none();
        let mut advance = || {
            let mut net = net.borrow_mut();
            net.advance(turn);
            for stray in strays.iter() {
                net.inject(0, stray);
            }
        };
        let mut drive = || {
            if *held {
                return;
            }
            if *lost {
                net.borrow_mut().clear(0);
            }
            let before = crate::instrument::allocations();
            next = driver.turn(now);
            *allocated += crate::instrument::allocations() - before;
            rows_kept(driver, rows);
            let lent = driver.client().sources().iter();
            *in_flight = (*in_flight).max(lent.filter(|slot| slot.device_held()).count());
            // Every datagram the link queued toward the owner is in flight here at least once, since the owner receives after the driver's turn. One that a link rule or a link fault dropped at its send was taken, never queued, and is recorded nowhere below.
            net.borrow_mut().retain(1, |bytes| {
                let header = Message::decode(0, 1, 0, bytes).header;
                let kind = header.map(|header| header.kind);
                let begin = header.filter(|_| kind == Some(Kind::PutBegin));
                begins.extend(begin.map(|header| header.request));
                let put = header.filter(|h| matches!(h.kind, Kind::PutBegin | Kind::PutCancel));
                put_frames.extend(put.map(|h| (h.kind as u8, h.request, h.epoch, h.sequence)));
                let invalidate = header.filter(|h| h.kind == Kind::Invalidate);
                invalidates.extend(invalidate.map(|h| (h.request, h.epoch, h.sequence)));
                let hello = header.filter(|header| header.kind == Kind::Hello);
                if let Some(sent) = hello.filter(|hello| hello.sequence > *last_hello) {
                    *last_hello = sent.sequence;
                    hellos.push(now);
                }
                !*lost && !dark
            });
        };
        let mut tick = || {
            if !*silent && !dark {
                control.tick(64);
            }
        };
        let mut poll = || {
            let Some(owner) = owner.as_mut().filter(|_| !*silent) else {
                return;
            };
            owner.poll(now);
            if let Some(coverage) = coverage {
                let covered = owner.cover_pending(coverage, &mut Vec::new(), now);
                assert!(covered.is_ok(), "the owner keeps its fencing");
            }
        };
        let (join, mut upload) = match uploader {
            Some(Uploader { client, net }) => (Some(&*net), Some(client)),
            None => (None, None),
        };
        let uploading = join.is_some();
        let mut join = || {
            if let Some(net) = join {
                net.borrow_mut().advance(turn);
            }
        };
        let mut upload = || {
            if let Some(client) = upload.as_mut() {
                let _ = client.poll(now);
            }
        };
        let mut acts = [
            Act::new(Actor::Link(0), &mut advance),
            Act::new(Actor::Client(0), &mut drive),
            Act::new(Actor::Disk(0), &mut tick),
            Act::new(Actor::Owner(0), &mut poll),
            Act::new(Actor::Link(1), &mut join),
            Act::new(Actor::Client(1), &mut upload),
        ];
        // A scene with no uploader runs its first four actions alone.
        round(&mut acts[..if uploading { 6 } else { 4 }]);
        self.turn += 1;
        next
    }

    /// Rounds until the driver's session generation is `generation`.
    fn open(&mut self, generation: u64) {
        for _ in 0..5_000 {
            if self.driver.session_generation(0) == generation {
                return;
            }
            self.round();
        }
        panic!("session generation {generation} is reached");
    }

    /// Submits `request` for `key` at the next round's time with a deadline `wait_us` later, its buffer holding `bytes` followed by zeros up to both caps. Its intended time stands two microseconds before the call and its attempt one, where the time allows, so a terminal that mixed its instants up reads wrong.
    fn submit(
        &mut self,
        key: [u8; 32],
        request: Request,
        bytes: &[u8],
        wait_us: u64,
    ) -> OperationId {
        let mut buffer = vec![0; (self.limits.metadata_cap + self.limits.body_cap) as usize];
        buffer[..bytes.len()].copy_from_slice(bytes);
        let now = self.now();
        let submit = Submit {
            key,
            request,
            intended_us: now.saturating_sub(2),
            attempted_us: now.saturating_sub(1),
            deadline_us: now + wait_us,
            buffer: buffer.into(),
        };
        self.counted(|driver| driver.submit(submit, now))
            .expect("the table takes the submit")
    }

    /// Rounds until operation `id` has its terminal, at most `rounds`, and takes it.
    fn end(&mut self, id: OperationId, rounds: u64) -> Terminal {
        for _ in 0..rounds {
            self.round();
            if let Taken::Done(terminal) = self.take(id) {
                return terminal;
            }
        }
        panic!("the operation ends within {rounds} rounds");
    }

    fn take(&mut self, id: OperationId) -> Taken {
        self.counted(|driver| driver.take(id))
    }

    /// How many frames of `kind`, PUT BEGIN or PUT CANCEL, the scene listed under the request field `request`: those of its field `put_frames`, which holds none that was dropped at its send.
    fn put_frames_of(&self, kind: Kind, request: u64) -> usize {
        let named = |frame: &&(u8, u64, u64, u64)| (frame.0, frame.1) == (kind as u8, request);
        self.put_frames.iter().filter(named).count()
    }

    /// [`end`](Self::end), with the status of each frame of `kind` that the link delivered to the driver no later than the turn that wrote the terminal, as the wire carried it. The frames that stand on the link toward the driver ahead of a round are the ones that round's turn receives, which the link's own count of the datagrams it delivered there holds each round to: a reply that still stands in flight behind the terminal's turn is not among them, so a terminal written ahead of its reply shows no status here. The count holds only where every datagram queued toward the driver is delivered in the round behind its send, so a scene with stray datagrams, a held driver, a link the scene clears (`lost`) or a delay toward the driver fails it.
    fn end_seeing(&mut self, id: OperationId, rounds: u64, kind: Kind) -> (Terminal, Vec<u16>) {
        let mut delivered = Vec::new();
        for _ in 0..rounds {
            let mut standing = Vec::new();
            sent_by_the_owner(self, &mut standing);
            let before = self.net.borrow().report(0).delivered;
            self.round();
            let taken = self.net.borrow().report(0).delivered - before;
            assert_eq!(
                taken,
                standing.len() as u64,
                "the round's turn received the datagrams that stood toward the driver, and no other"
            );
            let of_kind = standing.into_iter().filter(|frame| frame.kind == kind);
            delivered.extend(of_kind.map(|frame| frame.status));
            if let Taken::Done(terminal) = self.take(id) {
                return (terminal, delivered);
            }
        }
        panic!("the operation ends within {rounds} rounds");
    }

    fn cancel(&mut self, id: OperationId) -> bool {
        self.counted(|driver| driver.cancel(id))
    }

    /// A successful drain requires an empty operation table within 2,000 rounds, zero active or draining requests, zero filed gets, and the return of all receive reservations and leases. Counted driver calls must total zero allocations across the scene.
    fn drain(&mut self) {
        for _ in 0..2_000 {
            if self.driver.counters().entries_in_use == 0 {
                break;
            }
            self.round();
        }
        let (census, _) = self.driver.client().admission_state();
        assert_eq!(
            (
                self.driver.counters().entries_in_use,
                census.active + census.draining,
                self.driver.gets_filed(),
                self.driver.client().reserved(),
                self.receive.report().data + self.receive.report().control,
            ),
            (0, 0, 0, 0, 0),
            "after the drain the table is empty and every lease returned"
        );
        assert_eq!(self.allocated, 0, "no driver call allocated");
    }

    /// Counts the allocations of `call` on the driver toward the scene's total.
    fn counted<R>(&mut self, call: impl FnOnce(&mut Driver<'m, LinkEnd<'m>>) -> R) -> R {
        let before = crate::instrument::allocations();
        let result = call(&mut self.driver);
        self.allocated += crate::instrument::allocations() - before;
        result
    }

    /// Ends the owner as a process that stops: it closes, which ends its sessions and its sends, drains in rounds the driver takes its turns in, and shuts down. No owner stands at the address until [`launch`](Self::launch), and what the driver sends there vanishes.
    fn kill(&mut self) {
        let now = self.now();
        self.coverage = None;
        let _ = (self.owner.as_mut()).expect("an owner stands").close(now);
        for _ in 0..1_000 {
            if (self.owner.as_ref()).is_some_and(|owner| owner.blockers().is_none()) {
                break;
            }
            self.round();
        }
        let owner = self.owner.take().expect("an owner stands");
        assert!(owner.shutdown().is_ok(), "the closed owner drained");
    }

    /// Starts the next owner at the address, over a spare storage and from a boot nonce of its own: it holds no session, no object and no coverage, and serves a later tenure of the shard.
    fn launch(&mut self) {
        self.launch_under(self.later);
    }

    fn launch_under(&mut self, config: super::OwnerConfig) {
        let (storage, device) = self.spares.pop().expect("a spare storage");
        let nonce = crate::entropy::fixed_draws([0xA0 + self.launched; 16]);
        self.launched += 1;
        let (owner, control) = super::put_tests::start_on(
            device,
            storage,
            self.owner_receive,
            vec![self.address.rejoin()],
            (config, &PRINCIPALS[..1]),
            nonce,
        )
        .map_err(|(refused, _)| refused)
        .expect("the owner starts");
        (self.owner, self.control) = (Some(owner), control);
    }

    /// Gives the standing owner a fenced coverage of its tenure ([`fenced`]), which an owner launched later holds only from this call.
    fn fence(&mut self) {
        let owner = self.owner.as_mut().expect("an owner stands");
        self.coverage = Some(fenced(owner));
    }

    /// The standing owner observes its own shard and volume records under its serving tenure at `self.now()` ([`install_view_of`]).
    fn observe(&mut self) {
        let now = self.now();
        install_view_of(self.owner.as_mut().expect("an owner stands"), now);
    }

    /// `cut` models host power loss by dropping the standing owner with any active sessions and pending requests.
    fn cut(&mut self) {
        self.coverage = None;
        drop(self.owner.take().expect("an owner stands"));
    }

    fn drop_session(&mut self) {
        let now = self.now();
        drop_session_of(self.owner.as_mut().expect("an owner stands"), now);
    }

    fn retire(&mut self) {
        let now = self.now();
        install_retired_view_of(self.owner.as_mut().expect("an owner stands"), now);
    }

    /// Drops every datagram toward the driver but the handshake's CHALLENGE and READY, so a request stays in flight while a session can still open.
    fn cut_replies(&mut self) {
        self.cut_replies_but(None);
    }

    /// A matching `kept` rule can override the drop or delivery decision from [`Scene::cut_replies`].
    fn cut_replies_but(&mut self, kept: Option<Rule>) {
        let mut rules = vec![
            Rule::new(Selector::Toward(0), Effect::Drop),
            Rule::new(Selector::Kind(Kind::Challenge), Effect::Deliver),
            Rule::new(Selector::Kind(Kind::Ready), Effect::Deliver),
        ];
        rules.extend(kept);
        let chain = Chain::new(rules, &[], &MANIFEST).expect("a chain within the manifest");
        self.net.borrow_mut().set_rules(chain);
    }

    /// Raises the shard's high-water above the session's tenure, as another session of the shard's next owner would, so the route stops admitting the driver's session.
    fn withdraw_route(&mut self) {
        let shard = (self.owner.as_ref())
            .expect("an owner stands")
            .tenure()
            .shard();
        let Some(HighWater::Bound(tenure)) = self.routes.route(shard) else {
            panic!("the session's route is bound");
        };
        let above = Tenure {
            epoch: ActivatedEpoch::new(tenure.epoch.get() + 2).expect("an even epoch"),
            ..tenure
        };
        assert!(
            self.routes.admit(shard, above, || None),
            "a response at a higher tenure raises the route"
        );
    }
}

/// One step of the shared scenario: a key, what to ask for it, and the answer it must get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) key: [u8; 32],
    pub(crate) request: Request,
    /// What a put sends and what a `Complete` get must return, metadata then body; empty for any other step.
    pub(crate) object: Vec<u8>,
    /// The leading bytes of `object` that are metadata.
    pub(crate) metadata_len: u32,
    pub(crate) outcome: Outcome,
}

/// Bytes of the scenario's object, 24 whole fragments and a part of a 25th.
pub(crate) const SCENARIO_OBJECT_LEN: usize = 200_000;

/// The shared scenario of `seed`, the inputs every composition of the client runs, each with its expected result. The seed gives two keys and an object of [`SCENARIO_OBJECT_LEN`] bytes whose first 40 are metadata. The steps: a put of the object under the first key, `Published`; a get of that key, `Complete` with the exact bytes; a get of the second key, which nothing published, `Missing`; and an invalidate of the first key whose interval is the put's version, `Acknowledged`.
pub(crate) fn scenario(seed: u64) -> [Step; 4] {
    let mut draws = SplitMix64::new(seed);
    let mut key = || {
        let mut key = [0; 32];
        for word in key.chunks_mut(8) {
            word.copy_from_slice(&draws.next_u64().to_le_bytes());
        }
        key
    };
    let (stored, absent) = (key(), key());
    let object: Vec<u8> = (0..SCENARIO_OBJECT_LEN)
        .map(|_| draws.next_u64() as u8)
        .collect();
    let (version, metadata_len) = (7, 40);
    let put = Request::Put {
        version: CacheVersion(version),
        metadata_len,
        body_len: SCENARIO_OBJECT_LEN as u32 - metadata_len,
        ttl_ms: 60_000,
    };
    let invalidate = Request::Invalidate {
        low: version,
        high: version,
    };
    let step = |key, request, object: &[u8], outcome| Step {
        key,
        request,
        object: object.to_vec(),
        metadata_len: metadata_len.min(object.len() as u32),
        outcome,
    };
    [
        step(stored, put, &object, Outcome::Published),
        step(stored, Request::Get, &object, Outcome::Complete),
        step(absent, Request::Get, &[], Outcome::Missing),
        step(stored, invalidate, &[], Outcome::Acknowledged),
    ]
}

/// Requires `terminal` to be the answer `step` expects, decided by the one endpoint's reply, with the instants of its submit at `submitted_us` and all four in order. A complete get names the object's lengths and an allocation, and returns its exact bytes.
fn judge(step: &Step, terminal: &Terminal, submitted_us: u64) {
    assert_eq!(
        (terminal.outcome, terminal.status, terminal.endpoint),
        (step.outcome, None, Some(0)),
        "the step of key {}",
        step.key[0]
    );
    if step.outcome == Outcome::Complete {
        let got = terminal.object.expect("a complete get names its object");
        assert_eq!(
            (got.metadata_len, got.body_len as usize),
            (
                step.metadata_len,
                step.object.len() - step.metadata_len as usize
            ),
            "the get names the object's lengths"
        );
        assert!(
            terminal.bytes() == step.object.as_slice(),
            "a get returned other bytes than the object's"
        );
        assert!(got.allocation.is_some(), "a lease gave the allocation");
    }
    assert_eq!(
        (terminal.intended_us, terminal.attempted_us),
        (submitted_us - 2, submitted_us - 1),
        "the terminal carries its submit's own instants"
    );
    let instants = (
        terminal.attempted_us,
        terminal.admitted_us,
        terminal.decided_us,
    );
    assert!(
        matches!(instants, (attempted, Some(admitted), decided) if attempted <= admitted && admitted <= decided),
        "the instants stand in order: {instants:?}"
    );
}

/// What one run of the scenario left: the link's delivery log with its overflow flag, and the rounds each step took from its submit to its terminal.
struct Run {
    deliveries: Vec<Delivery>,
    overflow: bool,
    rounds: Vec<u64>,
}

/// Runs the scenario of `seed` through a driver over a link of that seed: each step is submitted once the step before it ended, and its terminal is the answer the step expects. The driver then drains, and one BEGIN request field left for the put.
fn run(seed: u64) -> Run {
    let mut run = None;
    scene(seed, |mut scene| {
        scene.open(1);
        let mut rounds = Vec::new();
        for step in scenario(seed) {
            let began = scene.turn;
            let put = matches!(step.request, Request::Put { .. });
            let sent = if put { step.object.as_slice() } else { &[] };
            let id = scene.submit(step.key, step.request, sent, 5_000_000);
            let terminal = scene.end(id, 50_000);
            rounds.push(scene.turn - began);
            judge(&step, &terminal, began * ROUND_US);
        }
        scene.drain();
        assert_eq!(scene.begins.len(), 1, "one BEGIN left for the put");
        let net = scene.net.borrow();
        let (deliveries, overflow) = net.deliveries();
        run = Some(Run {
            deliveries: deliveries.to_vec(),
            overflow,
            rounds,
        });
    });
    run.expect("the scene ran")
}

/// The scenario's seed, and a second seed whose log must differ.
const SEEDS: [u64; 2] = [0x5EED_0D21, 0x5EED_0D22];

/// The driver serves the scenario's put, exact get, miss and acknowledged invalidate over the simulated link, and two runs of one seed leave equal delivery logs, neither past the log's bound. A run of another seed carries other bytes in a datagram of the same place, so the comparison reads the frames. The case prints the rounds each step took.
#[test]
fn the_scenario_runs_over_the_link_and_equal_seeds_give_equal_delivery_logs() {
    let [first, again, other] = [SEEDS[0], SEEDS[0], SEEDS[1]].map(run);
    assert!(!first.overflow && !again.overflow, "the logs are whole");
    assert!(
        first.deliveries == again.deliveries && first.rounds == again.rounds,
        "equal seeds give equal delivery logs"
    );
    let differs = |(one, two): (&Delivery, &Delivery)| {
        (one.toward, one.ordinal, one.landed) == (two.toward, two.ordinal, two.landed)
            && one.digest != two.digest
    };
    assert!(
        first.deliveries.iter().zip(&other.deliveries).any(differs),
        "another seed gives other frames"
    );
    println!(
        "scenario seed {:#x}: driver turns of {ROUND_US} us of simulated time from each step's submit to its terminal, for the put of {SCENARIO_OBJECT_LEN} bytes, its get, the miss and the invalidate: {:?}; {} datagrams delivered",
        SEEDS[0],
        first.rounds,
        first.deliveries.len(),
    );
}

/// The control of the scenario: with the copy-out dropping a get's last fragment, the exact get fails the byte comparison.
#[test]
#[should_panic(expected = "a get returned other bytes than the object's")]
fn negative_control_a_copy_out_that_drops_the_last_fragment_fails_the_byte_comparison() {
    let _planted = plant(Plant::LastFragmentDropped);
    run(SEEDS[0]);
}

/// Rounds the late-return script's link withholds the source buffers of fragments the receipt has passed, and rounds it withholds the last of them past the put's terminal: longer than the fixtures' upload retry interval, so the first wait spans a resend by the engine.
const HOLD: u64 = 40;

/// What the link and the source slots show of a put behind one round, read outside the driver.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Custody {
    /// The highest receipt base of a PUT ACK the link delivered to the driver: the fragments the owner's receipt has passed, as the driver's transport handed it over.
    receipt: u32,
    /// Each source slot: the fragment whose bytes it holds, if it holds a piece, and whether a device reference holds its buffer.
    slots: Vec<(Option<u32>, bool)>,
    /// One past the highest fragment a slot was seen to hold: the fragments the driver has supplied, which it supplies in order.
    supplied: u32,
    /// The fragment of each PUT DATA the link carried toward the owner, in the order they left.
    left: Vec<u32>,
    /// Device references the link holds, of datagrams in flight and of delivered ones it has not returned.
    held: usize,
    /// Those of delivered datagrams that the link withholds until a return is selected.
    withheld: usize,
}

/// A put's custody read round by round, each reading held to what no return time may break.
struct Watch<'o> {
    /// The put's bytes, whose fragments name what a slot holds.
    object: &'o [u8],
    last: Custody,
    /// The returns the script has selected so far, where the link withholds each reference until the script selects it; `None` where the link returns each at delivery.
    selected: Option<usize>,
}

impl Watch<'_> {
    /// Selects the oldest copy the link withholds for return, which the reclaim of the driver's next poll releases, and counts it.
    fn select(&mut self, scene: &Scene<'_, '_>) {
        scene.net.borrow_mut().return_tx(0);
        self.selected = self.selected.map(|selected| selected + 1);
    }

    /// Reads the custody behind a round of the put, from the link's tap and delivery log and from the engine's source slots, and requires five things of it. A slot a device reference holds keeps the piece and the fragment it held at the reading before. The fragments supplied number at most the source slots and the references the link has returned. No fragment past that count has left. The link has returned as many references as the script selected, where the script selects them. And each return is its own fragment's: the script selects the oldest copy out and a link that returns at delivery returns in the order of sending, so the slots a device reference holds are those of the newest fragments that left, one for each reference the link holds, and a return that freed another fragment's slot leaves another set.
    fn read(&mut self, scene: &Scene<'_, '_>) -> Custody {
        let net = scene.net.borrow();
        let (carried, (deliveries, overflow)) = (net.rules().captures(), net.deliveries());
        let whole = !overflow && net.rules().overflow().is_none();
        assert!(whole, "the link's tap and its delivery log are whole");
        let delivered = |ordinal| {
            let reached = (0, ordinal, Landed::Delivered);
            let landed = |entry: &Delivery| (entry.toward, entry.ordinal, entry.landed) == reached;
            deliveries.iter().any(landed)
        };
        let acknowledged = carried.iter().filter(|sent| {
            sent.toward == 0 && sent.kind == Some(Kind::PutAck) && delivered(sent.ordinal)
        });
        let receipt = acknowledged
            .filter_map(|sent| sent.index)
            .max()
            .unwrap_or(0);
        let data = carried
            .iter()
            .filter(|sent| sent.toward == 1 && sent.kind == Some(Kind::PutData));
        let left: Vec<u32> = data.filter_map(|sent| sent.index).collect();
        let fragment = |bytes: &[u8]| {
            let mut fragments = self.object.chunks(FRAGMENT_LEN as usize);
            let at = fragments.position(|whole| whole == bytes);
            at.expect("a slot that holds a piece holds one fragment of the put") as u32
        };
        let sources = scene.driver.client().sources().iter();
        let slots: Vec<_> = sources
            .map(|slot| {
                let holds = slot.piece().map(|_| fragment(slot.bytes()));
                (holds, slot.device_held())
            })
            .collect();
        for (at, now) in slots.iter().enumerate() {
            let before = self.last.slots.get(at).copied().unwrap_or_default();
            assert!(
                !now.1 || now.0.is_some() && now.0 == before.0,
                "slot {at} changed under a device reference: {before:?}, then {now:?}"
            );
        }
        let highest = slots.iter().filter_map(|slot| slot.0).max();
        let supplied = highest.map_or(0, |last| last + 1).max(self.last.supplied);
        // Each PUT DATA took one device reference as it left, and the owner sends no retained bytes while a put runs.
        let held = net.nic_held();
        let returned = (left.len().checked_sub(held)).expect("each reference is a PUT DATA's");
        let room = slots.len() + returned;
        assert!(
            supplied as usize <= room,
            "{supplied} fragments were supplied into {} slots with {returned} references returned",
            slots.len()
        );
        assert!(
            left.iter().all(|&at| (at as usize) < room),
            "a fragment left ahead of the return that frees its slot: {left:?} with {returned} references returned"
        );
        if let Some(selected) = self.selected {
            assert_eq!(
                returned, selected,
                "the link returned another count of references than the script selected"
            );
        }
        let pinned = slots.iter().filter(|slot| slot.1).filter_map(|slot| slot.0);
        let (pinned, out): (BTreeSet<u32>, BTreeSet<u32>) =
            (pinned.collect(), left[returned..].iter().copied().collect());
        assert_eq!(
            pinned, out,
            "a device reference holds another slot than that of a fragment still out: {slots:?} with {left:?} sent and {returned} returned"
        );
        self.last = Custody {
            receipt,
            slots,
            supplied,
            left,
            held,
            withheld: net.withheld(),
        };
        self.last.clone()
    }
}

/// What a run of [`put_and_get_under`] showed where a late return and a prompt one differ.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    /// Behind the first turn that took a receipt past a fragment: the copies the link withheld, the source slots a device reference held, and the fragments supplied.
    at_receipt: (usize, usize, u32),
    /// Rounds from that turn until a slot took a fragment past the first slots' worth.
    waited: u64,
    /// With the put's terminal taken: the entries in use, and the source slots a device reference held.
    at_terminal: (u32, usize),
    /// The most source slots a device reference held behind a turn of the driver during the put, read while the PUT DATA that turn sent stood on the link: a link that returns a reference at send holds none there.
    in_flight: usize,
}

/// The scenario's put, then its get, over a link that returns the source reference of each delivered PUT DATA as `release` says, with a [`Watch`] reading the custody behind every round of the put. Where the link withholds, the script selects each return: none for [`HOLD`] rounds behind the first receipt, then the oldest copy, and from there the oldest copy in each round whose receipt has passed that copy's fragment, while the put has a fragment left to supply. The copies still out stay out for [`HOLD`] rounds past the put's terminal, until the script selects each of them for return and the reclaim of the next turn's poll releases them. Where the link withholds nothing, the same steps select nothing. The put ends `Published`, each fragment left once and in order, the get, which runs with returns at delivery, gives the exact bytes of the seed's object, and the driver drains.
fn put_and_get_under(release: TxRelease) -> Shown {
    let late = release == TxRelease::Withheld;
    let [put, get, _, _] = scenario(SEEDS[0]);
    let mut shown = None;
    scene(SEEDS[0], |mut scene| {
        scene.open(1);
        // A tap ahead of an empty chain records every datagram the link carries and changes none.
        let tap = Chain::new(Vec::new(), &[0], &MANIFEST).expect("a tap within the manifest");
        scene.net.borrow_mut().set_rules(tap);
        scene.net.borrow_mut().set_tx_release(release);
        let slots = scene.driver.client().sources().len();
        let count = put.object.len().div_ceil(FRAGMENT_LEN as usize) as u32;
        let device_held = |custody: &Custody| custody.slots.iter().filter(|slot| slot.1).count();
        let prepares = |scene: &Scene<'_, '_>| {
            let net = scene.net.borrow();
            let sent = net.rules().captures().iter();
            sent.filter(|sent| sent.kind == Some(Kind::PutPrepare))
                .count()
        };
        let mut watch = Watch {
            object: &put.object,
            last: Custody::default(),
            selected: late.then_some(0),
        };
        let began = scene.turn;
        let id = scene.submit(put.key, put.request, &put.object, 5_000_000);
        let mut custody = watch.read(&scene);
        while custody.receipt == 0 {
            assert!(scene.turn - began < 100, "a receipt passes a fragment");
            scene.round();
            custody = watch.read(&scene);
        }
        let passed = custody.clone();
        if late {
            // The premise, ahead of every claim below: the receipt the link delivered, which the engine took, has passed each fragment that left, the link still withholds the copy of each, and a device reference holds the slot of each.
            let (engine, client) = (RequestId::from_wire(0), scene.driver.client());
            assert_eq!(
                (client.put_wire(engine), scene.begins.len()),
                (scene.begins.first().copied(), 1),
                "the scene's first engine request carries the put's BEGIN"
            );
            let base = client.put_receipt(engine).map(|(_, base, _)| base);
            let behind: Vec<u32> = (0..passed.receipt).collect();
            assert_eq!(
                (base, &passed.left, passed.withheld),
                (Some(passed.receipt), &behind, behind.len()),
                "the premise: the receipt passed each fragment that left, and the link withholds each copy"
            );
            let read = |at: &u32| passed.slots.contains(&(Some(*at), true));
            assert!(
                behind.iter().all(read),
                "the premise: a device reference holds the slot of each: {passed:?}"
            );
        }
        let at_receipt = (passed.withheld, device_held(&passed), passed.supplied);
        let (resent, mut waited) = (prepares(&scene), 0);
        while custody.supplied as usize == slots {
            assert!(waited <= HOLD, "the returned slot took no fragment");
            if waited == HOLD {
                assert!(prepares(&scene) > resent, "the wait spans a resend");
                watch.select(&scene);
            }
            scene.round();
            let next = watch.read(&scene);
            assert!(
                waited == HOLD || next == custody,
                "ahead of the return the custody moved: {custody:?}, then {next:?}"
            );
            custody = next;
            waited += 1;
        }
        if late {
            let both = custody.slots.iter().zip(&passed.slots);
            let moved: Vec<_> = both.filter(|(now, before)| now != before).collect();
            assert_eq!(
                (moved, &custody.left),
                (
                    vec![(&(Some(slots as u32), false), &(Some(0), true))],
                    &passed.left
                ),
                "the one return freed the slot of its fragment alone, which took the next fragment"
            );
        }
        // Each copy returns behind the receipt of its fragment: the fragments leave once and in order, so the oldest copy out is the next fragment's.
        let terminal = loop {
            assert!(scene.turn - began < 2_000, "the put ends");
            let out = scene.net.borrow().withheld();
            let returned = watch.selected.unwrap_or(0) as u32;
            if out > 0 && custody.supplied < count && returned < custody.receipt {
                watch.select(&scene);
            }
            scene.round();
            custody = watch.read(&scene);
            if let Taken::Done(terminal) = scene.take(id) {
                break terminal;
            }
        };
        judge(&put, &terminal, began * ROUND_US);
        let in_flight = scene.in_flight;
        let at_terminal = (
            scene.driver.counters().entries_in_use,
            device_held(&custody),
        );
        for _ in 0..HOLD {
            scene.round();
            let (next, held) = (watch.read(&scene), scene.driver.counters().entries_in_use);
            assert_eq!(
                (next, held),
                (custody.clone(), at_terminal.0),
                "behind the terminal the custody moved, or the put's entry"
            );
        }
        // Each copy still out returns as a device returns it: selected here, and released by the reclaim of the next turn's poll.
        let out = scene.net.borrow().withheld();
        for _ in 0..out {
            watch.select(&scene);
        }
        scene.net.borrow_mut().set_tx_release(TxRelease::AtDelivery);
        scene.round();
        let freed = watch.read(&scene);
        assert_eq!(
            (
                scene.driver.counters().entries_in_use,
                freed.slots,
                freed.held
            ),
            (0, vec![(None, false); slots], 0),
            "the turn whose poll reclaims the returned copies frees every slot and retires the put"
        );
        let each: Vec<u32> = (0..count).collect();
        assert_eq!(freed.left, each, "each fragment left once, in order");
        let began = scene.turn;
        let id = scene.submit(get.key, get.request, &[], 5_000_000);
        let terminal = scene.end(id, 50_000);
        judge(&get, &terminal, began * ROUND_US);
        scene.drain();
        let (altered, out) = (
            scene.net.borrow().report(1).altered,
            scene.net.borrow().nic_held(),
        );
        assert_eq!(
            (scene.begins.len(), altered, out),
            (1, 0, 0),
            "one BEGIN left, the device read what was sent, and the link holds no reference"
        );
        shown = Some(Shown {
            at_receipt,
            waited,
            at_terminal,
            in_flight,
        });
    });
    shown.expect("the scene ran")
}

/// A put whose device returns a source buffer behind its fragment's receipt reuses no slot early, then goes on, and retires at the release. The link withholds the reference of every delivered PUT DATA. The premise comes first, read from the link and the slots: the receipt has passed all four fragments that left while the link withholds each copy and a device reference holds each slot. For [`HOLD`] rounds, across a resend by the engine, each slot keeps its fragment's bytes, no fragment leaves and none is supplied ([`Watch::read`] holds every round to that). The first return frees one slot, which takes the fifth fragment in that turn. The put publishes with its last four copies still out: its entry stays in use and the four slots keep their bytes until the script returns the four copies, and the turn whose poll reclaims them retires the put. Every reading holds each return to its own fragment: the slots under a device reference are those of the fragments still out, so a return that freed the slot of another fragment fails the reading behind it. The get returns the exact bytes. What this drives is one script of late returns over the simulated link; the return times of a device are not measured here, and no replay of them is shown.
#[test]
fn a_put_reuses_no_source_slot_ahead_of_its_late_return_and_retires_at_the_release() {
    let late = Shown {
        at_receipt: (4, 4, 4),
        waited: HOLD + 1,
        at_terminal: (1, 4),
        in_flight: 4,
    };
    assert_eq!(put_and_get_under(TxRelease::Withheld), late);
}

/// The control of the late-return case: the same steps over a link that returns each reference at delivery wait for no return. The turn that takes the first receipt finds no copy withheld and no slot under a device reference, and supplies the next four fragments at once; the put's entry is free as soon as its terminal is taken. A reference returns at delivery and not before: while the PUT DATA of a turn stand on the link, a device reference holds the slot of each, four at the most. A link that returned each reference at send would hold none there and give every other reading of this run alike.
#[test]
fn a_put_whose_sources_return_at_delivery_waits_for_no_return() {
    let prompt = Shown {
        at_receipt: (0, 0, 8),
        waited: 0,
        at_terminal: (0, 0),
        in_flight: 4,
    };
    assert_eq!(put_and_get_under(TxRelease::AtDelivery), prompt);
}

/// The operation a row of the endings table asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Get,
    Put,
    Invalidate,
}

/// How a row of the endings table makes its request end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// The owner takes no turn from the submit on.
    SilentOwner,
    /// The link drops every datagram from the submit on.
    LinkLoss,
    /// With the request in flight and its replies cut, a second session opens and its READY replaces the first.
    ReplacedSession,
    /// With the request in flight and the owner's reply on the link, the shard's route rises above the session's tenure and refuses that reply.
    WithdrawnRoute,
    /// With the request in flight and its replies cut, the caller cancels it.
    Cancel,
    /// Nothing interferes: the request ends in its own result, and its entry retires.
    Retire,
}

const ASKED: [Asked; 3] = [Asked::Get, Asked::Put, Asked::Invalidate];

const ENDINGS: [Ending; 6] = [
    Ending::SilentOwner,
    Ending::LinkLoss,
    Ending::ReplacedSession,
    Ending::WithdrawnRoute,
    Ending::Cancel,
    Ending::Retire,
];

/// What one row of the endings table left: its one terminal, where the session policy's record stood behind the terminal's round, the driver's counters at the end, and the distinct BEGIN request fields the link carried.
struct Row {
    terminal: Terminal,
    standing: Standing,
    counters: Counters,
    begins: usize,
    /// The time of the round that took the submit: the request's deadline less its wait.
    submitted_us: u64,
    /// For the withdrawn put, how often the link delivered the owner's reply to it toward the driver in the terminal's round; `None` in every other row.
    reply_delivered: Option<u64>,
}

/// How often the link delivered `datagram` toward the driver behind the first `logged` entries of its delivery log, which must be whole. A datagram counts by its bytes.
fn deliveries_of(scene: &Scene<'_, '_>, datagram: &[u8], logged: usize) -> u64 {
    use sha2::{Digest, Sha256};
    let net = scene.net.borrow();
    let (log, overflow) = net.deliveries();
    assert!(!overflow, "premise: the link's delivery log is whole");
    let digest: [u8; 32] = Sha256::digest(datagram).into();
    let hit = |entry: &&Delivery| {
        (entry.toward, entry.landed, entry.digest) == (0, Landed::Delivered, digest)
    };
    log[logged..].iter().filter(hit).count() as u64
}

/// Runs one row. The owner's volume holds key 1; a get and an invalidate ask for it, and a put publishes key 2. The request is submitted under an active session with a deadline 40 ms out; a cancel's deadline stands past the engine's resends of a put's cancel. The row requires exactly one terminal, written in a turn no later than the first at or after the deadline and stamped with that turn's time, `Expired` in that first turn alone; no terminal and no cancel afterwards; a drained driver; and a handle that stays gone while the entry holds a later operation.
fn row(asked: Asked, ending: Ending) -> Row {
    let (stored, sent) = (payload(30_000, 3), payload(20_000, 4));
    let mut row = None;
    scene_with(0xE2D, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
        scene.open(1);
        let upload = client_config(0).upload;
        let wait_us = match ending {
            Ending::Cancel => 2 * upload.retry_us * u64::from(upload.attempts),
            _ => 40_000,
        };
        let deadline_us = scene.now() + wait_us;
        let put = Request::Put {
            version: CacheVersion(1),
            metadata_len: 0,
            body_len: sent.len() as u32,
            ttl_ms: 60_000,
        };
        let invalidate = Request::Invalidate { low: 0, high: 9 };
        let id = match asked {
            Asked::Get => scene.submit(key(1), Request::Get, &[], wait_us),
            Asked::Put => scene.submit(key(2), put, &sent, wait_us),
            Asked::Invalidate => scene.submit(key(1), invalidate, &[], wait_us),
        };
        match ending {
            Ending::SilentOwner => scene.silent = true,
            Ending::LinkLoss => scene.lost = true,
            Ending::ReplacedSession | Ending::Cancel => scene.cut_replies(),
            Ending::WithdrawnRoute | Ending::Retire => {}
        }
        // The first round's offer admits the request and sends an INVALIDATE; the second's poll hands a get's or a put's first frame to a send call. The withdrawn route finds the owner's first reply on the link.
        let flight = match (ending, asked) {
            (Ending::Retire, _) => 0,
            (Ending::WithdrawnRoute, Asked::Invalidate) => 1,
            _ => 2,
        };
        for _ in 0..flight {
            scene.round();
            assert_eq!(scene.take(id), Taken::Pending, "{asked:?} under {ending:?}");
        }
        let now = scene.now();
        // The withdrawn put's reply, read where it stands ahead of the withdrawal: the one datagram toward the driver.
        let reply = ((ending, asked) == (Ending::WithdrawnRoute, Asked::Put)).then(|| {
            let net = scene.net.borrow();
            let reply = net
                .peek(0)
                .expect("premise: the owner's reply stands on the link");
            let kind = Message::decode(0, 0, 0, &reply)
                .header
                .map(|header| header.kind);
            assert_eq!(
                (net.pending(0), kind),
                (1, Some(Kind::PutAuthority)),
                "premise: the one datagram toward the driver is the put's AUTHORITY"
            );
            reply
        });
        match ending {
            Ending::ReplacedSession => scene.counted(|driver| driver.lose_session(now)),
            Ending::WithdrawnRoute => scene.withdraw_route(),
            Ending::Cancel => assert!(scene.cancel(id), "a pending operation takes its cancel"),
            Ending::SilentOwner | Ending::LinkLoss | Ending::Retire => {}
        }
        let (terminal, logged) = loop {
            let (now, logged) = (scene.now(), scene.net.borrow().deliveries().0.len());
            scene.round();
            if let Taken::Done(terminal) = scene.take(id) {
                let expired = terminal.outcome == Outcome::Expired;
                assert_eq!(terminal.decided_us, now, "the deciding turn's time");
                assert_eq!(expired, now == deadline_us, "the deadline alone expires");
                break (terminal, logged);
            }
            assert!(
                now < deadline_us,
                "a request passed its deadline with no terminal: {asked:?} under {ending:?}"
            );
        };
        let standing = scene.driver.record().standing;
        let reply_delivered = reply.map(|reply| deliveries_of(&scene, &reply, logged));
        for _ in 0..40 {
            scene.round();
            assert_eq!((scene.take(id), scene.cancel(id)), (Taken::Gone, false));
        }
        scene.drain();
        // The freed entry takes the next operation, which the earlier handle must not reach, pending or ended.
        let next = scene.submit(key(1), invalidate, &[], 1_000);
        for _ in 0..20 {
            assert_eq!((scene.take(id), scene.cancel(id)), (Taken::Gone, false));
            scene.round();
        }
        let kept = matches!(scene.take(next), Taken::Done(_));
        assert!(kept, "the later operation keeps its terminal");
        scene.drain();
        row = Some(Row {
            terminal,
            standing,
            counters: scene.driver.counters(),
            begins: scene.begins.len(),
            submitted_us: deadline_us - wait_us,
            reply_delivered,
        });
    });
    row.expect("the scene ran")
}

/// The outcome and status a row's one terminal carries.
fn expected(asked: Asked, ending: Ending) -> (Outcome, Option<Status>) {
    match (ending, asked) {
        (Ending::SilentOwner | Ending::LinkLoss, _) => (Outcome::Expired, None),
        (Ending::ReplacedSession | Ending::WithdrawnRoute, Asked::Get) => {
            (Outcome::Failed, Some(Status::SessionMismatch))
        }
        (Ending::ReplacedSession | Ending::WithdrawnRoute | Ending::Cancel, Asked::Put) => {
            (Outcome::Unknown, None)
        }
        (Ending::ReplacedSession | Ending::WithdrawnRoute, Asked::Invalidate) => {
            (Outcome::Failed, None)
        }
        (Ending::Cancel, Asked::Get | Asked::Invalidate) => (Outcome::Cancelled, None),
        (Ending::Retire, Asked::Get) => (Outcome::Complete, None),
        (Ending::Retire, Asked::Put) => (Outcome::Published, None),
        (Ending::Retire, Asked::Invalidate) => (Outcome::Acknowledged, None),
    }
}

/// The endings table: a get, a put and an invalidate, each under a silent owner, link loss, a replaced session, a withdrawn route, a cancel and a retire, write exactly one terminal by the first turn at or after the deadline, and the drained driver holds no entry, no engine request and no lease ([`row`]). Each terminal is the row's own: only a retired request names the endpoint, only a complete get names an object, the engine admitted every row, one BEGIN left for a put and none for another operation, and no result was dropped. Four rows also show what a request's ending tells the session policy. A get the withdrawn route ended is a request ended by its session under the standing generation, and the policy opens in that turn. An invalidate the withdrawn route ended `Failed` shows the same lost session, and the policy opens in that turn. A get the replacing READY ended was admitted under the generation before, and opens nothing. A put the withdrawn route ended `Unknown` shows silence: the one datagram its last poll received is the owner's reply, which the route refused and the client dropped, so the client accepted no datagram since the put's admission, and the deadline stands one floor past that admission.
#[test]
fn every_operation_under_every_ending_writes_one_terminal_by_its_deadline() {
    for ending in ENDINGS {
        for asked in ASKED {
            let row = row(asked, ending);
            let terminal = &row.terminal;
            let shown = match (ending, asked) {
                (Ending::WithdrawnRoute, Asked::Get | Asked::Invalidate) => {
                    Some(Standing::Opening {
                        began_us: terminal.decided_us,
                    })
                }
                // A get the caller cancelled shows the policy no silence; behind a replacing READY the record reads up under the next generation.
                (Ending::ReplacedSession | Ending::Cancel, Asked::Get) => {
                    Some(Standing::Up { silence_us: None })
                }
                // The one datagram the put's last poll received is the owner's reply, which the withdrawn route refused and the client dropped: the client accepted no datagram since the put's admission, so the `Unknown` put shows silence.
                (Ending::WithdrawnRoute, Asked::Put) => Some(Standing::Up {
                    silence_us: terminal
                        .admitted_us
                        .map(|admitted_us| admitted_us + POLICY.silence_floor_us),
                }),
                _ => None,
            };
            if let Some(shown) = shown {
                assert_eq!(row.standing, shown, "{asked:?} under {ending:?}");
            }
            if (ending, asked) == (Ending::WithdrawnRoute, Asked::Put) {
                // The expected deadline above is written from the terminal's own admission, so that time is held by itself.
                assert_eq!(
                    terminal.admitted_us,
                    Some(row.submitted_us),
                    "the withdrawn put was admitted in the round that took its submit"
                );
                // The silence above rests on the owner's reply having reached the client's poll, where the route refused it: a reply the link never delivered leaves the same record.
                assert_eq!(
                    row.reply_delivered,
                    Some(1),
                    "the link delivered the withdrawn put's reply to the driver in the deciding round"
                );
            }
            let admitted = terminal.admitted_us.is_some_and(|admitted| {
                terminal.attempted_us <= admitted && admitted <= terminal.decided_us
            });
            assert_eq!(
                (terminal.outcome, terminal.status, admitted),
                (expected(asked, ending).0, expected(asked, ending).1, true),
                "{asked:?} under {ending:?}"
            );
            assert_eq!(
                (terminal.endpoint, terminal.object.is_some()),
                (
                    (ending == Ending::Retire).then_some(0),
                    terminal.outcome == Outcome::Complete
                ),
                "{asked:?} under {ending:?}"
            );
            assert_eq!(
                (row.begins, row.counters.late_results),
                (usize::from(asked == Asked::Put), 0),
                "{asked:?} under {ending:?}"
            );
        }
    }
}

/// The control of the endings table: with the driver's deadline step taken out, a request the deadline alone ends never ends, and its row fails at the first turn at or after the deadline.
#[test]
#[should_panic(expected = "a request passed its deadline with no terminal")]
fn negative_control_a_request_without_its_deadline_never_ends() {
    let _planted = plant(Plant::NoDeadline);
    row(Asked::Invalidate, Ending::SilentOwner);
}

/// The wait the driver gives the engine ends at the operation's deadline. A silent owner's get is therefore ended by the engine's own wait, in the poll of the turn of its deadline, ahead of the cancel the driver's step sends: the engine counts it timed out and not cancelled. A get the caller cancels ahead of its deadline is ended by that cancel and counts as cancelled alone.
#[test]
fn a_silent_owners_get_ends_by_the_engines_wait_and_a_cancelled_get_by_the_cancel() {
    let by = |ending| {
        let outcomes = row(Asked::Get, ending).counters.fetch.outcomes;
        (outcomes.timed_out, outcomes.cancelled, outcomes.total())
    };
    assert_eq!(by(Ending::SilentOwner), (1, 0, 1), "the engine's wait");
    assert_eq!(by(Ending::Cancel), (0, 1, 1), "the caller's cancel");
}

/// One unsettled-put row: a put a send call was offered a frame of, with no reply of the owner to settle it, ends `Expired` or `Unknown`, and one BEGIN request field left for it over its whole life and the drain behind it.
fn unsettled_put(ending: Ending) {
    let row = row(Asked::Put, ending);
    assert!(
        matches!(row.terminal.outcome, Outcome::Expired | Outcome::Unknown),
        "an unsettled sent put ended {:?} under {ending:?}",
        row.terminal.outcome
    );
    assert_eq!(row.begins, 1, "no second BEGIN leaves under {ending:?}");
}

/// The unsettled-put rows: ended by expiry under a silent owner and under link loss, by a replaced session, by a withdrawn route and by a cancel, a sent put ends as possibly published and begins once.
#[test]
fn an_unsettled_sent_put_ends_as_possibly_published_and_begins_once() {
    ENDINGS[..5].iter().copied().for_each(unsettled_put);
}

/// The control of the unsettled-put rows: with a cancelled put ended `NotStarted` whatever the engine sent, the cancelled row fails.
#[test]
#[should_panic(expected = "an unsettled sent put ended NotStarted under Cancel")]
fn negative_control_an_unsettled_cancelled_put_ended_not_started() {
    let _planted = plant(Plant::CancelledPutNotStarted);
    unsettled_put(Ending::Cancel);
}

/// A put whose outcome is known keeps it. One the caller cancels before the engine admitted it ends `NotStarted`, never admitted, and a second cancel finds the first; one the engine admitted and ended before a send call was offered its BEGIN ends in the engine's `NotStarted`; no BEGIN leaves for either. One the caller cancels while the owner answers ends in the owner's settlement of the cancel, `Failed` with the owner's status and its endpoint. A published put, left untaken past its deadline, refuses a cancel and still reads `Published`.
#[test]
fn a_settled_put_keeps_its_outcome() {
    let sent = payload(20_000, 4);
    let put = Request::Put {
        version: CacheVersion(1),
        metadata_len: 0,
        body_len: sent.len() as u32,
        ttl_ms: 60_000,
    };
    scene(0x5E7, |mut scene| {
        scene.open(1);
        let unsent = scene.submit(key(2), put, &sent, 40_000);
        assert_eq!((scene.cancel(unsent), scene.cancel(unsent)), (true, false));
        let terminal = scene.end(unsent, 1);
        assert_eq!(
            (terminal.outcome, terminal.admitted_us, terminal.endpoint),
            (Outcome::NotStarted, None, None)
        );
        // The engine admits the second put in its first round, and the route is withdrawn before the poll that would send its BEGIN: the engine ends it `NotStarted`.
        let unrouted = scene.submit(key(2), put, &sent, 40_000);
        scene.round();
        scene.withdraw_route();
        let terminal = scene.end(unrouted, 1);
        assert_eq!(
            (
                terminal.outcome,
                terminal.admitted_us.is_some(),
                terminal.endpoint
            ),
            (Outcome::NotStarted, true, None)
        );
        scene.round();
        assert!(
            scene.begins.is_empty(),
            "no BEGIN left for either unsent put"
        );
        scene.drain();
    });
    scene(0x5E7, |mut scene| {
        scene.open(1);
        let cancelled = scene.submit(key(2), put, &sent, 40_000);
        scene.round();
        scene.round();
        assert!(scene.cancel(cancelled));
        let terminal = scene.end(cancelled, 400);
        assert_eq!(
            (terminal.outcome, terminal.status, terminal.endpoint),
            (Outcome::Failed, Some(Status::Cancelled), Some(0)),
            "the owner settled the cancel"
        );
        let published = scene.submit(key(3), put, &sent, 40_000);
        for _ in 0..500 {
            scene.round();
        }
        assert!(!scene.cancel(published));
        let Taken::Done(terminal) = scene.take(published) else {
            panic!("the published put holds its terminal");
        };
        assert_eq!(terminal.outcome, Outcome::Published, "past its deadline");
        scene.drain();
        assert_eq!(scene.begins.len(), 2, "one BEGIN for each sent put");
    });
}

/// Two invalidates of one key and interval, one behind the other. The caller cancels the first behind the turn that sent its INVALIDATE, which the link carries, and submits the second with that cancel; the second's own INVALIDATE leaves in the turn that ends the first, and the link loses it. The owner's INVALIDATED names the first one's request and reaches the driver while the second is pending: it acknowledges neither and is counted late, and the second ends `Expired`.
fn an_invalidated_of_an_ended_invalidate_acknowledges_no_later_one() {
    scene(0x1A7, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::Invalidate), Effect::Drop).window(1, 1);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let cancelled = scene.submit(key(1), asked, &[], 20_000);
        scene.round();
        assert!(scene.cancel(cancelled), "a sent invalidate takes a cancel");
        let later = scene.submit(key(1), asked, &[], 20_000);
        let ended = [cancelled, later].map(|id| scene.end(id, 300));
        assert_ne!(
            ended[1].outcome,
            Outcome::Acknowledged,
            "an INVALIDATED acknowledged another invalidate than the one it names"
        );
        assert_eq!(
            ended.each_ref().map(|terminal| terminal.outcome),
            [Outcome::Cancelled, Outcome::Expired]
        );
        assert_eq!(
            ended[1].admitted_us,
            Some(ended[0].decided_us),
            "the later INVALIDATE leaves in the turn that ends the invalidate before it"
        );
        let late = scene.driver.counters().late_results;
        assert_eq!(late, 1, "the INVALIDATED of the cancelled invalidate");
        scene.drain();
    });
}

/// An invalidate ends `Acknowledged` only on the INVALIDATED that names the request its own engine call returned: the INVALIDATED of an earlier invalidate of its key and interval acknowledges nothing.
#[test]
fn an_invalidate_is_acknowledged_only_by_the_invalidated_that_names_its_request() {
    an_invalidated_of_an_ended_invalidate_acknowledges_no_later_one();
}

/// The control: with every INVALIDATED carrying the request field of the oldest pending invalidate, the INVALIDATED of the cancelled invalidate acknowledges the later one, whose own INVALIDATE the link lost.
#[test]
#[should_panic(expected = "an INVALIDATED acknowledged another invalidate than the one it names")]
fn negative_control_any_invalidated_acknowledging_the_oldest_invalidate() {
    let _planted = plant(Plant::OldestAcknowledged);
    an_invalidated_of_an_ended_invalidate_acknowledges_no_later_one();
}

/// Three invalidates of one key and interval, submitted together on a link that loses nothing, each end `Acknowledged`. The owner holds one asker for a key and an interval and answers the INVALIDATE of the highest sequence alone, so the driver sends them one behind the other: the first leaves at once, each later one waits unoffered and leaves in the turn that acknowledges the one before it, and each gets its own INVALIDATED. The turn that sends the first returns the invalidates' deadline: the two that wait ask for no turn of their own.
#[test]
fn invalidates_of_one_key_and_interval_are_each_acknowledged_in_turn() {
    scene(0x1A9, |mut scene| {
        scene.open(1);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let deadline_us = scene.now() + 20_000;
        let ids = [0, 1, 2].map(|_| scene.submit(key(1), asked, &[], 20_000));
        assert_eq!(
            scene.round(),
            Some(deadline_us),
            "an invalidate that waits behind a pending one of its key and interval asked for a turn at once"
        );
        let ended = ids.map(|id| scene.end(id, 300));
        assert_eq!(
            ended
                .each_ref()
                .map(|terminal| (terminal.outcome, terminal.endpoint)),
            [(Outcome::Acknowledged, Some(0)); 3],
            "an invalidate stayed unacknowledged behind one of its key and interval"
        );
        for pair in ended.windows(2) {
            assert_eq!(
                pair[1].admitted_us,
                Some(pair[0].decided_us),
                "an INVALIDATE leaves in the turn that ends the invalidate before it"
            );
        }
        let late = scene.driver.counters().late_results;
        assert_eq!(late, 0, "each INVALIDATED named a pending invalidate");
        scene.drain();
    });
}

/// An invalidate that waits behind a sent one of its key and interval, in the turn whose poll takes the READY that replaces the sent one's session. The link holds every INVALIDATED back 50 turns, so the first invalidate is unacknowledged when the READY comes. That turn ends the first `Failed` and then offers the second, which leaves under the new session in that same turn and ends `Acknowledged` by its own INVALIDATED. The engine refuses the first one's INVALIDATED, of the session the READY replaced, so nothing is counted late.
#[test]
fn an_invalidate_that_waits_is_offered_under_the_session_whose_ready_fails_the_one_before_it() {
    scene(0x1AA, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Delay(50));
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let [replaced, waiting] = [0, 1].map(|_| scene.submit(key(1), asked, &[], 40_000));
        scene.round();
        let now = scene.now();
        scene.driver.lose_session(now);
        let failed = scene.end(replaced, 100);
        assert_eq!(
            (
                failed.outcome,
                failed.endpoint,
                scene.driver.session_generation(0)
            ),
            (Outcome::Failed, None, 2),
            "the READY's turn ends the sent invalidate"
        );
        assert_eq!(scene.take(waiting), Taken::Pending);
        let acknowledged = scene.end(waiting, 100);
        assert_eq!(
            (
                acknowledged.outcome,
                acknowledged.endpoint,
                acknowledged.admitted_us
            ),
            (Outcome::Acknowledged, Some(0), Some(failed.decided_us)),
            "the invalidate that waited leaves in the READY's turn, under the new session"
        );
        let late = scene.driver.counters().late_results;
        assert_eq!(
            late, 0,
            "the engine refused the replaced session's INVALIDATED"
        );
        scene.drain();
    });
}

/// An INVALIDATED that names a pending invalidate's request field with another key or interval acknowledges nothing: it is dropped and counted, and the invalidate ends by its deadline. The link loses the first invalidate's frame, of key 1 and the versions `pending`; the owner answers the second, of `other`; and the plant gives that INVALIDATED the first one's request field. Returns the records the scene's one deferral test read, the second invalidate's behind the first: one where `other` files in the first one's chain of the driver's index, and none where it files elsewhere.
fn an_invalidated_of_another_acknowledges_nothing(
    pending: (u64, u64),
    other: ([u8; 32], u64, u64),
) -> u64 {
    let _planted = plant(Plant::OldestAcknowledged);
    let mut read = 0;
    scene(0x1A8, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::Invalidate), Effect::Drop).window(0, 1);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let deadline_us = scene.now() + 20_000;
        let (low, high) = pending;
        let lost = scene.submit(key(1), Request::Invalidate { low, high }, &[], 20_000);
        let (name, low, high) = other;
        let answered = scene.submit(name, Request::Invalidate { low, high }, &[], 20_000);
        let ended = [lost, answered].map(|id| {
            let terminal = scene.end(id, 300);
            (terminal.outcome, terminal.decided_us)
        });
        assert_eq!(
            ended,
            [(Outcome::Expired, deadline_us); 2],
            "an INVALIDATED of {other:?} ended an invalidate ahead of its deadline"
        );
        let late = scene.driver.counters().late_results;
        assert_eq!(late, 1, "the INVALIDATED that named no invalidate");
        read = scene.driver.deferral_reads();
        scene.drain();
    });
    read
}

/// An acknowledgment names its invalidate's key and its whole interval beside the request field. Beside a pending invalidate of key 1 and versions 0 to 15, an INVALIDATED of a lower high bound, 7, of a higher one, 28, of another low bound, 14, and of another key, 2, each acknowledges nothing, and each invalidate stays pending to its deadline. Each of the four files in the pending invalidate's chain of the driver's index, which has eight buckets in these scenes' table of six entries, so the match reads the pending invalidate's record and compares its key and both bounds; the scene's one deferral test holds that premise, by the one record it reads. A match that takes an INVALIDATED of a lower high bound for the invalidate's own acknowledges the first of the four.
#[test]
fn an_invalidated_of_another_key_or_interval_acknowledges_nothing() {
    for other in [
        (key(1), 0, 7),
        (key(1), 0, 28),
        (key(1), 14, 15),
        (key(2), 0, 15),
    ] {
        let read = an_invalidated_of_another_acknowledges_nothing((0, 15), other);
        assert_eq!(
            read, 1,
            "the premise: {other:?} files in the chain of key 1 under versions 0 to 15"
        );
    }
}

/// One poll's batch holds an invalidate's INVALIDATED and the READY that replaces its session: the link delivers the INVALIDATED two turns late, into the round whose poll takes that READY, and puts the READY ahead of it where `ready_first`. Returns the invalidate's outcome, its endpoint and the late results, read behind the turn that counted the new generation, which ends the invalidate and leaves no datagram toward the driver in flight.
fn an_invalidated_beside_the_replacing_ready(ready_first: bool) -> (Outcome, Option<u32>, u64) {
    let mut read = None;
    scene(0x2A7, |mut scene| {
        scene.open(1);
        let mut rules = vec![Rule::new(
            Selector::Kind(Kind::Invalidated),
            Effect::Delay(2),
        )];
        if ready_first {
            rules.push(Rule::new(Selector::Kind(Kind::Ready), Effect::Reorder));
        }
        let chain = Chain::new(rules, &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let id = scene.submit(key(1), Request::Invalidate { low: 0, high: 9 }, &[], 20_000);
        scene.round();
        let now = scene.now();
        scene.counted(|driver| driver.lose_session(now));
        let before = scene.driver.session_generation(0);
        let refused = |scene: &Scene<'_, '_>| {
            let report = scene.driver.client().session_report();
            report.stale + report.mismatched
        };
        let unrefused = refused(&scene);
        for _ in 0..10 {
            if scene.driver.session_generation(0) != before {
                break;
            }
            let earlier = scene.take(id);
            assert_eq!(
                earlier,
                Taken::Pending,
                "the INVALIDATED is still on the link"
            );
            scene.round();
        }
        assert_eq!(scene.driver.session_generation(0), before + 1);
        assert_eq!(
            (scene.net.borrow().pending(0), refused(&scene) - unrefused),
            (0, u64::from(ready_first)),
            "the poll of the new generation took the INVALIDATED too, and the engine refused it behind the READY alone"
        );
        let Taken::Done(terminal) = scene.take(id) else {
            panic!("the turn of the new generation ends the invalidate");
        };
        assert_eq!(terminal.decided_us, scene.now() - ROUND_US);
        let late = scene.driver.counters().late_results;
        read = Some((terminal.outcome, terminal.endpoint, late));
        scene.drain();
    });
    read.expect("the scene ran")
}

/// An INVALIDATED the engine accepted ahead of the READY that replaced its session, in one poll, still acknowledges its invalidate: the engine admits it under the session that stands at its frame. The invalidate ends `Acknowledged` in the turn that counts the new generation, and no result is dropped.
#[test]
fn an_invalidated_ahead_of_the_replacing_ready_in_one_poll_still_acknowledges() {
    assert_eq!(
        an_invalidated_beside_the_replacing_ready(false),
        (Outcome::Acknowledged, Some(0), 0),
        "an INVALIDATED accepted under its session was read as failed, or counted late"
    );
}

/// The same batch with the READY first: the engine drops the INVALIDATED of the session that READY replaced, so the invalidate ends `Failed` in the turn that counts the new generation, by no endpoint, and nothing is counted late.
#[test]
fn an_invalidated_behind_the_replacing_ready_in_one_poll_ends_its_invalidate_failed() {
    assert_eq!(
        an_invalidated_beside_the_replacing_ready(true),
        (Outcome::Failed, None, 0),
        "the READY came first, so the engine admitted no INVALIDATED of the session it replaced"
    );
}

/// An INVALIDATED that the engine admits under the session that replaced its invalidate's own, in the poll that takes that session's READY. The link loses each INVALIDATED the owner sends, so the invalidate stays pending; the policy is shown a lost session and opens one, with the owner that stands or, where `restarted`, with one started in its place. Behind the new session's READY, in the round whose poll takes it, stands an INVALIDATED that names the pending invalidate's request field, key and interval, sealed by the fixtures' sealer under the nonces and the epoch that READY bears. Returns the epoch of the invalidate's session and of the new one, read from the INVALIDATE and from the READY on the link, then the invalidate's outcome, its endpoint and the late results.
fn an_invalidated_under_the_session_behind_the_invalidate_s_own(
    restarted: bool,
) -> ((u64, u64), Outcome, Option<u32>, u64) {
    let mut read = None;
    scene_built(
        0x5CC,
        slot_zero,
        &[],
        usize::from(restarted),
        |mut scene| {
            scene.open(1);
            let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Drop);
            let chain =
                Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
            scene.net.borrow_mut().set_rules(chain);
            // What stands on the link toward `side` as a frame of `kind`: its header.
            let standing = |scene: &Scene<'_, '_>, side, kind| {
                let mut found = None;
                scene.net.borrow_mut().retain(side, |bytes| {
                    let header = Message::decode(0, side, 0, bytes).header;
                    found = header.filter(|header| header.kind == kind).or(found);
                    true
                });
                found
            };
            // The owner takes no turn while the INVALIDATE leaves, so its header is read on the link.
            scene.silent = true;
            let asked = (key(1), 0, 9);
            let request = Request::Invalidate { low: 0, high: 9 };
            let id = scene.submit(asked.0, request, &[], 400_000);
            scene.round();
            let sent = standing(&scene, 1, Kind::Invalidate).expect("premise: the INVALIDATE left");
            scene.silent = false;
            if restarted {
                scene.kill();
                scene.launch();
            }
            let now = scene.now();
            scene.counted(|driver| driver.lose_session(now));
            let before = scene.driver.session_generation(0);
            let ready = (0..2_000).find_map(|_| {
                scene.round();
                standing(&scene, 0, Kind::Ready)
            });
            let ready = ready.expect("premise: the owner answers the opening with a READY");
            assert_eq!(
                (scene.take(id), scene.driver.session_generation(0)),
                (Taken::Pending, before),
                "premise: the invalidate is pending, and the READY is not yet read"
            );
            assert_eq!(
                ready.owner_nonce != sent.owner_nonce,
                restarted,
                "premise: the READY is another owner boot's exactly where the owner was started anew"
            );
            let session = (ready.owner_nonce, ready.client_nonce, ready.epoch);
            let named = (sent.request, asked.0, asked.1, asked.2);
            (scene.net.borrow_mut()).inject(0, &sealed_invalidated(session, 1, named));
            let refused = scene.driver.client().session_report();
            scene.round();
            let report = scene.driver.client().session_report();
            assert_eq!(
                (
                    scene.driver.session_generation(0),
                    scene.net.borrow().pending(0),
                    (report.stale, report.mismatched, report.duplicate),
                ),
                (
                    before + 1,
                    0,
                    (refused.stale, refused.mismatched, refused.duplicate)
                ),
                "premise: one poll took the READY and, under the session it activated, the INVALIDATED"
            );
            let Taken::Done(terminal) = scene.take(id) else {
                panic!("the turn of the new generation ends the invalidate");
            };
            let late = scene.driver.counters().late_results;
            let epochs = (sent.epoch, ready.epoch);
            read = Some((epochs, terminal.outcome, terminal.endpoint, late));
            scene.drain();
        },
    );
    read.expect("the scene ran")
}

/// The counters tell a frame that came too late from one that never came. Of three frames of the active session, one far ahead of every other, the same once more and one of the numbers the first left behind, each adds to `received` and the last alone to `stale`.
#[test]
fn a_frame_that_came_too_late_counts_as_received_and_as_stale() {
    scene(0x57A1, |mut scene| {
        scene.open(1);
        for _ in 0..20 {
            scene.round();
        }
        let client = scene.driver.client();
        let owner_nonce = client
            .observe()
            .active
            .expect("an active session")
            .owner_nonce;
        let session = (
            owner_nonce,
            client.boot_nonce(),
            client.session_epoch().unwrap(),
        );
        let before = scene.driver.counters();
        for sequence in [1 << 20, 1 << 20, 1 << 10] {
            let frame = sealed_invalidated(session, sequence, (1, key(1), 0, 9));
            scene.net.borrow_mut().inject(0, &frame);
        }
        scene.round();
        let after = scene.driver.counters();
        assert_eq!(after.received - before.received, 3);
        assert_eq!(after.stale - before.stale, 1);
        scene.drain();
    });
}

/// An acknowledgment completes an invalidate only under the session that admitted it. The INVALIDATED names the pending invalidate's request field, key and interval, and the engine admits it under the session that replaced the invalidate's own, of the next epoch of the same owner boot: the invalidate ends `Failed`, by no endpoint, in the turn that takes the replacing READY, and the INVALIDATED is dropped and counted late. A match on request field, key and interval alone ends the invalidate `Acknowledged`.
#[test]
fn an_invalidated_admitted_under_a_successor_session_completes_no_invalidate_of_the_session_before()
{
    assert_eq!(
        an_invalidated_under_the_session_behind_the_invalidate_s_own(false),
        ((1, 2), Outcome::Failed, None, 1),
        "an INVALIDATED of another session than the invalidate's completed it, or was not counted late"
    );
}

/// The stated limit of that match: an epoch names a session inside one owner boot. The owner is ended and another started in its place, whose first session bears the epoch the first owner's first session bore, under another owner boot nonce, which the engine's admission holds the frame to. The INVALIDATED sealed under that session names the pending invalidate's request field, key and interval and bears an equal epoch, so it completes the invalidate: `Acknowledged`, by the endpoint, with nothing counted late. The tie across owner boots rests on an owner that answers only the INVALIDATEs it took, on that admission and on the client's request fields, which never repeat.
#[test]
fn an_invalidated_under_a_restarted_owner_s_session_of_an_equal_epoch_completes_the_invalidate() {
    assert_eq!(
        an_invalidated_under_the_session_behind_the_invalidate_s_own(true),
        ((1, 1), Outcome::Acknowledged, Some(0), 0),
        "the limit an epoch states: it names a session inside one owner boot"
    );
}

/// A CHALLENGE that echoes the last CONFIRM, read behind the replacing READY in one poll, hides no activation from the driver. An invalidate is sent under the first session, whose INVALIDATED the link drops, and the policy opens again. Once the second session's READY stands on the link, unread, the link queues behind it a CHALLENGE that no conforming owner sends: the owner's boot under the next epoch with the echo of the CONFIRM that READY answers, which is the client's last bootstrap frame, sealed as `net::auth_tests` seals a bootstrap frame. The next poll takes the READY, and the session table refuses the CHALLENGE as stale. So the client stays active, the driver counts the activation the table counts, and that turn ends the invalidate `Failed` once: a cancel behind it is refused, and a turn later the terminal reads as that turn wrote it.
#[test]
fn a_challenge_behind_the_replacing_ready_in_one_poll_hides_no_activation() {
    use super::auth_tests::bootstrap_datagram;
    use super::frame::Direction;
    scene(0x2A8, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Drop);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let id = scene.submit(key(1), Request::Invalidate { low: 0, high: 9 }, &[], 20_000);
        scene.round();
        let now = scene.now();
        scene.counted(|driver| driver.lose_session(now));
        let mut standing = Vec::new();
        for _ in 0..10 {
            scene.round();
            standing.clear();
            sent_by_the_owner(&scene, &mut standing);
            if standing.iter().any(|header| header.kind == Kind::Ready) {
                break;
            }
        }
        let [ready] = &standing[..] else {
            panic!("premise: one datagram stands toward the driver: {standing:?}");
        };
        let counts = |scene: &Scene<'_, '_>| {
            let client = scene.driver.client();
            let report = client.session_report();
            let generation = scene.driver.session_generation(0);
            (generation, report.activations, client.state(), report.stale)
        };
        let before = counts(&scene);
        let sessions = scene.driver.client_mut().sessions_mut();
        let drawn = sessions.view(PeerId(0)).bootstrap_sent;
        assert_eq!(
            (
                ready.kind,
                ready.sequence,
                (before.0, before.1, before.2),
                scene.take(id)
            ),
            (
                Kind::Ready,
                drawn,
                (1, 1, SessionState::Opening),
                Taken::Pending
            ),
            "premise: the replacing READY stands on the link, unread, with the echo of the client's last bootstrap frame, and the invalidate is pending under the first session"
        );
        let echoing = super::session::Bootstrap {
            tenure: None,
            peer: PeerId(0),
            kind: Kind::Challenge,
            owner_nonce: ready.owner_nonce,
            client_nonce: ready.client_nonce,
            epoch: ready.epoch + 1,
            caps: OWNER.caps,
            sequence: ready.sequence,
        };
        let mut budget = EngineBudget::new(1 << 20);
        let ring = super::auth::KeyRing::load(&PRINCIPALS[..1], &entries()[..1], 1, &mut budget)
            .expect("the owner's key");
        let challenge = bootstrap_datagram(&ring, PeerId(0), &echoing, Direction::OwnerToClient);
        scene.net.borrow_mut().inject(0, &challenge);
        let turn_us = scene.now();
        scene.round();
        assert_eq!(
            (counts(&scene), scene.net.borrow().pending(0)),
            ((2, 2, SessionState::Active, before.3 + 1), 0),
            "the poll took the READY and the session table refused the CHALLENGE behind it as stale: the client stays active, and the driver counts the activation the table counts"
        );
        assert!(
            !scene.cancel(id),
            "the turn that took the READY ended the invalidate, so a cancel behind it is refused"
        );
        scene.round();
        let Taken::Done(terminal) = scene.take(id) else {
            panic!("the turn that took the activating READY ends the invalidate sent before it");
        };
        assert_eq!(
            (terminal.outcome, terminal.endpoint, terminal.decided_us),
            (Outcome::Failed, None, turn_us),
            "the invalidate ends `Failed` in the turn that took the READY, and neither the cancel nor the next turn wrote it again"
        );
        assert_eq!(
            (scene.take(id), scene.driver.counters().late_results),
            (Taken::Gone, 0),
            "the invalidate had the one terminal, and no result was dropped behind it"
        );
        scene.drain();
    });
}

/// A result behind a terminal is dropped and counted. A put and an invalidate are each submitted with a deadline at the time of the round whose poll brings the owner's result: that round's step ends the operation `Expired` first, with no endpoint, and counts the result. A get's reply in the poll of its deadline's turn is dropped inside the engine, so a get is cancelled just ahead of the round that brings its last fragment, ends `Cancelled`, and the engine's result is the dropped one. The round is taken from a first, undisturbed scene of the same seed.
#[test]
fn a_result_behind_a_terminal_is_dropped_and_counted() {
    let stored = payload(100, 6);
    let put = Request::Put {
        version: CacheVersion(1),
        metadata_len: 0,
        body_len: stored.len() as u32,
        ttl_ms: 60_000,
    };
    let invalidate = Request::Invalidate { low: 0, high: 9 };
    for (name, request) in [(1, Request::Get), (2, put), (1, invalidate)] {
        let get = request == Request::Get;
        let mut rounds = 0;
        for disturbed in [false, true] {
            scene_with(0x1A7E, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
                scene.open(1);
                let began = scene.turn;
                let at_result = (rounds.max(1) - 1) * ROUND_US;
                let wait_us = if disturbed && !get { at_result } else { 40_000 };
                let sent = if get { &[][..] } else { stored.as_slice() };
                let id = scene.submit(key(name), request, sent, wait_us);
                if !disturbed {
                    assert!(scene.end(id, 100).endpoint.is_some(), "the owner's result");
                    rounds = scene.turn - began;
                    return;
                }
                for _ in 1..rounds {
                    scene.round();
                }
                if get {
                    assert!(scene.cancel(id), "a pending get takes its cancel");
                }
                let terminal = scene.end(id, 1);
                let outcome = if get {
                    Outcome::Cancelled
                } else {
                    Outcome::Expired
                };
                assert_eq!((terminal.outcome, terminal.endpoint), (outcome, None));
                let late = scene.driver.counters().late_results;
                assert_eq!(late, 1, "the dropped result of {request:?}");
                scene.drain();
            });
        }
    }
}

/// A get the engine ends behind fragments it handed out ends `Failed` with the engine's status, names no object and gives no byte: the buffer it returns holds zeros where the driver had copied fragments over the caller's marks. The session is replaced while a thirteen-fragment get is under way.
#[test]
fn a_get_that_fails_behind_copied_fragments_gives_no_byte() {
    let stored = payload(100_000, 8);
    scene_with(0x1AC, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
        scene.open(1);
        // The buffer comes in marked, so zeros in it afterwards are the driver's.
        let fragment = FRAGMENT_LEN as usize;
        let id = scene.submit(key(1), Request::Get, &vec![0xEE; 2 * fragment], 40_000);
        for _ in 0..4 {
            scene.round();
        }
        scene.cut_replies();
        let now = scene.now();
        scene.driver.lose_session(now);
        let terminal = scene.end(id, 300);
        assert_eq!(
            (
                terminal.outcome,
                terminal.status,
                terminal.object,
                terminal.bytes()
            ),
            (
                Outcome::Failed,
                Some(Status::SessionMismatch),
                None,
                &[][..]
            )
        );
        let buffer = terminal.into_buffer();
        assert!(
            buffer[..stored.len()].iter().all(|&byte| byte == 0),
            "the fragments copied over the marks before the session ended are cleared"
        );
        scene.drain();
    });
}

/// A refused submit changes nothing: each invalid submit returns whole, with its own key, its own buffer and that buffer's bytes, under `Invalid`, with the counters as they were and no allocation, and so does a submit to a full table under `Busy`. `Invalid` comes first: each of the invalid submits is refused as invalid by a full table too, so no part of the validity test stands behind the table's. The table takes a submit again once its entries' terminals were taken and their requests retired.
#[test]
fn a_refused_submit_changes_nothing_and_a_full_table_refuses_without_allocating() {
    scene(0xF011, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let now = scene.now();
        let room = (LIMITS.metadata_cap + LIMITS.body_cap) as usize;
        let put = |metadata_len, body_len, ttl_ms| Request::Put {
            version: CacheVersion(1),
            metadata_len,
            body_len,
            ttl_ms,
        };
        // A deadline at the passed time and before it; a get's buffer below both caps; `low` above `high`; a length above its cap; a zero time to live; a put's buffer below its lengths.
        let invalid = [
            (Request::Get, now, room),
            (Request::Get, now - 1, room),
            (Request::Get, now + 1, room - 1),
            (Request::Invalidate { low: 2, high: 1 }, now + 1, 0),
            (put(LIMITS.metadata_cap + 1, 1, 1), now + 1, room),
            (put(0, LIMITS.body_cap + 1, 1), now + 1, room + 1),
            (put(1, 1, 0), now + 1, room),
            (put(1, 8, 1), now + 1, 8),
        ];
        let refused = |scene: &mut Scene<'_, '_>, request, deadline_us, len: usize| {
            let submit = Submit {
                key: key(3),
                request,
                intended_us: now - 2,
                attempted_us: now - 1,
                deadline_us,
                buffer: vec![0xAB; len].into(),
            };
            let (bytes, before) = (submit.buffer.as_ptr(), scene.driver.counters());
            let allocations = crate::instrument::allocations();
            let refused = scene.driver.submit(submit, now).expect_err("a refusal");
            assert_eq!(crate::instrument::allocations(), allocations);
            let returned = &refused.submit;
            assert_eq!(
                (
                    returned.key,
                    returned.request,
                    (returned.intended_us, returned.attempted_us),
                    returned.deadline_us,
                    returned.buffer.as_ptr()
                ),
                (key(3), request, (now - 2, now - 1), deadline_us, bytes),
                "the submit returns whole"
            );
            assert!(
                returned.buffer.len() == len && returned.buffer.iter().all(|&byte| byte == 0xAB),
                "the buffer returns with the bytes it came with"
            );
            assert_eq!(scene.driver.counters(), before, "nothing changed");
            refused.cause
        };
        for (request, deadline_us, len) in invalid {
            let cause = refused(&mut scene, request, deadline_us, len);
            assert_eq!(
                cause,
                Refusal::Invalid,
                "{request:?} by {deadline_us} in {len}"
            );
        }
        let at_caps = put(LIMITS.metadata_cap, LIMITS.body_cap, 1);
        let mut ids: Vec<_> = (0..ENTRIES - 1)
            .map(|_| scene.submit(key(1), Request::Invalidate { low: 1, high: 1 }, &[], 1))
            .collect();
        ids.push(scene.submit(key(1), at_caps, &[], 1));
        let cause = refused(&mut scene, Request::Get, now + 1, room);
        assert_eq!(cause, Refusal::Busy, "a full table");
        for (request, deadline_us, len) in invalid {
            let cause = refused(&mut scene, request, deadline_us, len);
            assert_eq!(
                cause,
                Refusal::Invalid,
                "{request:?} by {deadline_us} in {len}, to a full table"
            );
        }
        // The second round's time stands past the deadlines, one microsecond out, so it ends all six.
        scene.round();
        scene.round();
        for id in ids {
            let Taken::Done(terminal) = scene.take(id) else {
                panic!("the deadline ended every entry");
            };
            // The terminal carries the time of its turn, which here is no operation's deadline.
            let stamped = (terminal.outcome, terminal.decided_us);
            assert_eq!(stamped, (Outcome::Expired, now + ROUND_US));
        }
        scene.drain();
        let again = scene.submit(key(1), Request::Get, &[], 5_000);
        assert_eq!(scene.end(again, 60).outcome, Outcome::Expired);
        scene.drain();
    });
}

/// Of six GETs for one stored key, the fifth and sixth wait in their entries for one of four engine slots. The first four GETs return the stored bytes and free their slots, but withheld device references keep their draining records charged to the peer's four-record share. On each of the first two retirement turns, the engine admits one waiting GET. The owner refuses both because the share is full; each ends with `Pressure` and status `RequestPressure`. Before session activation, for an unserved slot, or after route withdrawal, the driver returns `OwnerUnavailable` before admission or transmission. The first turn opens the session; the next sends HELLO.
#[test]
fn an_operation_waits_for_engine_room_and_ends_owner_unavailable_where_admission_refuses_it() {
    let stored = payload(30_000, 7);
    let to_second_slot = |key: &[u8; 32], slots: u32| {
        assert_eq!(
            slots, 1,
            "the driver passes the count of the slots it serves"
        );
        u32::from(key[0] == 9)
    };
    scene_with(
        0x4D,
        to_second_slot,
        &[(key(1), 0, &stored)],
        |mut scene| {
            let unavailable = |scene: &mut Scene<'_, '_>, key, request| {
                let carried = scene.net.borrow().carried();
                scene.silent = true;
                let id = scene.submit(key, request, &[], 40_000);
                let terminal = scene.end(id, 1);
                scene.silent = false;
                assert_eq!(
                    (terminal.outcome, terminal.admitted_us, terminal.endpoint),
                    (Outcome::OwnerUnavailable, None, None)
                );
                scene.net.borrow().carried() - carried
            };
            let hello = unavailable(&mut scene, key(1), Request::Get);
            assert_eq!(
                hello, 0,
                "the first turn opens the session and sends nothing"
            );
            scene.open(1);
            assert_eq!(unavailable(&mut scene, key(9), Request::Get), 0, "no slot");
            scene.net.borrow_mut().set_tx_release(TxRelease::Withheld);
            let ids: Vec<_> = (0..ENTRIES)
                .map(|_| scene.submit(key(1), Request::Get, &[], 400_000))
                .collect();
            let ended: Vec<_> = ids.iter().map(|id| scene.end(*id, 2_000)).collect();
            let share = FOUR_SLOTS.peer_requests;
            let owner = scene.owner.as_ref().expect("an owner stands");
            let (census, refused) = (owner.census(), owner.serve_report().refused_pressure);
            assert_eq!(
                (census.active, census.draining),
                (0, share),
                "premise: the record of each completed get drains and fills the peer's share"
            );
            assert_eq!(
                (refused.peer, refused.busy),
                (2, 0),
                "the owner refuses both for the peer's share, on wire slots no request binds"
            );
            scene.net.borrow_mut().release_tx();
            scene.net.borrow_mut().set_tx_release(TxRelease::AtDelivery);
            for (at, terminal) in ended.iter().enumerate() {
                let (outcome, status) = if at < share as usize {
                    assert!(terminal.bytes() == stored.as_slice(), "the exact bytes");
                    (Outcome::Complete, None)
                } else {
                    (Outcome::Pressure, Some(Status::RequestPressure))
                };
                assert_eq!(
                    (terminal.outcome, terminal.status, terminal.endpoint),
                    (outcome, status, Some(0)),
                    "get {at}"
                );
            }
            let admitted: Vec<_> = ended.iter().map(|terminal| terminal.admitted_us).collect();
            assert!(
                admitted[..4].iter().all(|at| *at == admitted[0]),
                "four are admitted at once: {admitted:?}"
            );
            assert_eq!(
                admitted[4..],
                [Some(ended[0].decided_us), Some(ended[1].decided_us)],
                "the turn that retires a request admits one that waited"
            );
            // The four gets in flight hold the client's 16 receive boxes, so the fifth is refused for receive room in the first turn and counts once, however many turns it waits. The sixth stands behind it and is offered in no turn until the fifth is admitted: it counts once where that turn refuses it, and not at all where that turn admits it as well.
            let counted = scene.driver.counters().refusals;
            let sixth = u64::from(admitted[5] != admitted[4]);
            assert_eq!(
                (counted.receive_pressure, counted.request_pressure),
                (1 + sixth, 0),
                "the gets that waited, each once at its first refusal: {counted:?}"
            );
            scene.drain();
            scene.withdraw_route();
            scene.round();
            let asked = [
                Request::Get,
                Request::Invalidate { low: 0, high: 1 },
                Request::Put {
                    version: CacheVersion(1),
                    metadata_len: 0,
                    body_len: 8,
                    ttl_ms: 1,
                },
            ];
            for request in asked {
                assert_eq!(unavailable(&mut scene, key(1), request), 0, "no route");
            }
            let counted = scene.driver.counters().refusals;
            assert_eq!(
                (counted.no_session, counted.unrouted),
                (1, 1),
                "the get refused before any session and the get refused behind the withdrawn route, each once, and no put or invalidate"
            );
            scene.drain();
        },
    );
}

/// An invalidate whose client has spent its request numbers ends `OwnerUnavailable` in the turn that offers it, once and unsent, and the client goes on serving. The client's count of invalidate request fields stands at its last value, `u64::MAX`, under an active session, and the owner takes no turn, so what the driver sends stands on the link. An invalidate and a get are submitted together. The turn behind them writes the invalidate's one terminal, never admitted and decided by no endpoint, at its own time, and admits the get; the link carried no datagram in it, and the session policy's record, the session's epoch, the engine's state and the HELLOs sent stand as they stood, since the refusal is no sign of a lost or silent owner and opens nothing. The next turn sends the get's frame, no INVALIDATE stands toward the owner, and the record, the session and the HELLOs still stand as they stood, so no opening followed. The owner then answers the get, and no result is counted late.
#[test]
fn an_invalidate_whose_client_spent_its_request_numbers_ends_owner_unavailable_once() {
    scene(0x5BE, |mut scene| {
        scene.open(1);
        scene.driver.client_mut().seed_invalidate_request(u64::MAX);
        scene.silent = true;
        let stood = |scene: &Scene<'_, '_>| {
            let client = scene.driver.client();
            let session = (client.session_epoch(), client.state());
            (scene.driver.record(), session, scene.hellos.len())
        };
        let (before, carried) = (stood(&scene), scene.net.borrow().carried());
        assert!(before.0.up(), "premise: the policy's record reads up");
        let now = scene.now();
        let asked = Request::Invalidate { low: 0, high: 9 };
        let invalidate = scene.submit(key(1), asked, &[], 40_000);
        let get = scene.submit(key(1), Request::Get, &[], 40_000);
        let terminal = scene.end(invalidate, 1);
        assert_eq!(
            (terminal.outcome, terminal.admitted_us, terminal.endpoint),
            (Outcome::OwnerUnavailable, None, None),
            "the spent request numbers refuse it unsent"
        );
        assert_eq!(terminal.decided_us, now, "in the turn that offered it");
        assert_eq!(scene.take(invalidate), Taken::Gone, "its one terminal");
        assert_eq!(
            scene.driver.admitted_us(get),
            Some(now),
            "the get beside it is admitted"
        );
        assert_eq!(
            (stood(&scene), scene.net.borrow().carried()),
            (before, carried),
            "the refusal sends nothing and shows the session policy nothing"
        );
        scene.round();
        let mut toward_owner = Vec::new();
        scene.net.borrow_mut().retain(1, |bytes| {
            let header = Message::decode(0, 1, 0, bytes).header;
            toward_owner.extend(header.map(|header| header.kind));
            true
        });
        assert!(
            toward_owner.contains(&Kind::Get) && !toward_owner.contains(&Kind::Invalidate),
            "the get's frame stands toward the owner and no INVALIDATE: {toward_owner:?}"
        );
        assert_eq!(stood(&scene), before, "no opening followed the refusal");
        scene.silent = false;
        let terminal = scene.end(get, 100);
        assert_eq!(
            (terminal.outcome, terminal.endpoint),
            (Outcome::Missing, Some(0)),
            "the client still serves"
        );
        assert_eq!(scene.driver.counters().late_results, 0);
        scene.drain();
    });
}

/// What `asked` left where it waits for engine room to its deadline, `wait_us` behind its submit: its terminal, and the refusals for room counted from its submit through the turn that ended it: the engine's own for receive room and for a request slot, which the engine counts at each refused offer of a get and at none of a put, and then the driver's for each, which count a get once under a cause and no put. Under a silent owner four gets hold the engine's four request slots; `asked`, submitted behind them, is pending and unadmitted behind each turn ahead of its deadline while the four hold their slots, a premise held ahead of the return. Where `cancelled`, the operation takes the caller's cancel behind the last of those turns, so the cancel stands on it, with no turn between, when the next turn comes. That turn, the first at or after the deadline, then ends the operation and stamps it with its own time, and the driver sent no datagram and no PUT BEGIN for it.
fn still_waiting_at_its_deadline(
    asked: Request,
    bytes: &[u8],
    wait_us: u64,
    cancelled: bool,
) -> (Terminal, [u64; 4]) {
    let mut ended = None;
    scene(0x29, |mut scene| {
        scene.open(1);
        scene.silent = true;
        // The engine client's refused get calls for receive room and for a request slot, then the driver's refused gets for each.
        let refused = |scene: &Scene<'_, '_>| {
            let engine = scene.driver.client().refusals();
            let driver = scene.driver.counters().refusals;
            [
                engine.receive_pressure,
                engine.request_pressure,
                driver.receive_pressure,
                driver.request_pressure,
            ]
        };
        let holding: Vec<_> = (0..SHAPE.request_slots)
            .map(|_| scene.submit(key(1), Request::Get, &[], 400_000))
            .collect();
        // The first round admits the four, and the second's poll sends their GETs.
        scene.round();
        scene.round();
        let (carried, before) = (scene.net.borrow().carried(), refused(&scene));
        let deadline_us = scene.now() + wait_us;
        let waiting = scene.submit(key(1), asked, bytes, wait_us);
        while scene.now() < deadline_us {
            scene.round();
            let held = scene.driver.client().admission_state().0.active;
            assert_eq!(
                (scene.take(waiting), scene.driver.admitted_us(waiting), held),
                (Taken::Pending, None, SHAPE.request_slots),
                "premise: no engine room"
            );
        }
        if cancelled {
            assert!(
                scene.cancel(waiting),
                "a pending operation takes its cancel"
            );
        }
        let deciding_us = scene.now();
        scene.round();
        let Taken::Done(terminal) = scene.take(waiting) else {
            panic!("the first turn at or after the deadline ends the waiting operation");
        };
        assert_eq!(
            terminal.decided_us, deciding_us,
            "the first turn at or after the deadline"
        );
        let after = refused(&scene);
        let refusals = std::array::from_fn(|at| after[at] - before[at]);
        let carried = scene.net.borrow().carried() - carried;
        assert_eq!(
            (carried, scene.begins.len()),
            (0, 0),
            "no datagram and no BEGIN left for the waiting operation"
        );
        for id in holding {
            assert!(scene.cancel(id), "a pending get takes its cancel");
            assert_eq!(scene.end(id, 1).outcome, Outcome::Cancelled);
        }
        scene.drain();
        ended = Some((terminal, refusals));
    });
    ended.expect("the scene ran")
}

/// A get still waiting for engine room at its deadline never starts: it ends `Expired` in the first turn at or after its deadline, never admitted, by no endpoint, refused by the engine for receive room once in each of the five turns it waited and not in the turn that ended it, and the driver sent no datagram for it ([`still_waiting_at_its_deadline`]). The four gets in flight hold the engine's 16 receive boxes as well, and no request waits ahead of the get, so each of those turns offers it: the engine's own count holds the five refused offers, and the driver's count holds the one get. The deadline stands on that turn's time and, in the second run, one microsecond ahead of it. A put that waits so ends `NotStarted`, in the case below.
#[test]
fn a_get_still_waiting_at_its_deadline_never_starts_and_ends_expired() {
    for wait_us in [5 * ROUND_US, 5 * ROUND_US - 1] {
        let (terminal, refusals) = still_waiting_at_its_deadline(Request::Get, &[], wait_us, false);
        assert_eq!(
            (terminal.outcome, terminal.admitted_us, terminal.endpoint),
            (Outcome::Expired, None, None),
            "a wait of {wait_us}"
        );
        assert_eq!(
            refusals,
            [5, 0, 1, 0],
            "one refused offer a waiting turn in the engine's count, and the one get in the driver's"
        );
    }
}

/// A put still waiting for engine room at its deadline ends `NotStarted`: the engine never admitted it, so no send call was offered a frame of it, and its terminal carries no admission and no endpoint ([`still_waiting_at_its_deadline`]). It ends so in a turn on its deadline and in one that comes a microsecond behind it.
#[test]
fn a_put_still_waiting_at_its_deadline_never_starts_and_ends_not_started() {
    let (put, sent) = sessions::put_of(20_000, 4);
    for wait_us in [5 * ROUND_US, 5 * ROUND_US - 1] {
        let (terminal, _) = still_waiting_at_its_deadline(put, &sent, wait_us, false);
        assert_eq!(
            (terminal.outcome, terminal.admitted_us, terminal.endpoint),
            (Outcome::NotStarted, None, None),
            "a wait of {wait_us}"
        );
    }
}

/// A cancel that stands on an operation still waiting for engine room when the turn of its deadline comes changes no ending: the deadline decides first ([`still_waiting_at_its_deadline`]). The get ends `Expired`, where the cancel's arm would end it `Cancelled`, so the deadline's arm decided. The put ends `NotStarted`, never admitted and by no endpoint.
#[test]
fn a_cancel_standing_on_a_waiting_operation_at_its_deadline_changes_no_ending() {
    let (get, _) = still_waiting_at_its_deadline(Request::Get, &[], 5 * ROUND_US, true);
    assert_eq!(
        (get.outcome, get.admitted_us, get.endpoint),
        (Outcome::Expired, None, None)
    );
    let (put, sent) = sessions::put_of(20_000, 4);
    let (put, _) = still_waiting_at_its_deadline(put, &sent, 5 * ROUND_US, true);
    assert_eq!(
        (put.outcome, put.admitted_us, put.endpoint),
        (Outcome::NotStarted, None, None)
    );
}

/// A cancel that stands on a sent operation when the turn of its deadline comes changes no ending either: the deadline decides first. Under a silent owner a get, a put and an invalidate are admitted, and a frame of each has left: the first GET, the BEGIN and the INVALIDATE. The caller cancels all three behind the last turn ahead of their deadline, with no turn between, and the turn at the deadline ends each `Expired`, stamped with its time. The cancel's arm would end the get and the invalidate `Cancelled` and leave the put to the engine's settling, with no terminal in that turn.
#[test]
fn a_cancel_standing_on_a_sent_operation_at_its_deadline_changes_no_ending() {
    let (put, sent) = sessions::put_of(20_000, 4);
    scene(0x2C, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let wait_us = 3 * ROUND_US;
        let deadline_us = scene.now() + wait_us;
        let ids = [
            scene.submit(key(1), Request::Get, &[], wait_us),
            scene.submit(key(2), put, &sent, wait_us),
            scene.submit(
                key(3),
                Request::Invalidate { low: 0, high: 1 },
                &[],
                wait_us,
            ),
        ];
        // The first round admits the three and sends the INVALIDATE, and the second's poll sends the GET and the BEGIN.
        scene.round();
        scene.round();
        let admitted = ids.map(|id| scene.driver.admitted_us(id).is_some());
        let first_gets: u64 = scene.driver.counters().fetch.first_sends.iter().sum();
        assert_eq!(
            (admitted, first_gets, scene.begins.len()),
            ([true; 3], 1, 1),
            "premise: each is admitted, and the GET and the BEGIN left"
        );
        scene.round();
        assert_eq!(
            scene.now(),
            deadline_us,
            "premise: the next turn is the deadline's"
        );
        for id in ids {
            assert!(scene.cancel(id), "a pending operation takes its cancel");
        }
        scene.round();
        for id in ids {
            let Taken::Done(ended) = scene.take(id) else {
                panic!("the turn at the deadline left a cancelled operation pending: {id:?}");
            };
            assert_eq!(
                (ended.outcome, ended.decided_us),
                (Outcome::Expired, deadline_us),
                "{id:?}"
            );
        }
        scene.silent = false;
        scene.drain();
    });
}

/// A put the engine admitted in the turn ahead of its deadline's, of which no frame was yet offered to a send call, ends `Expired` in the first turn at or after that deadline, with its admission and by no endpoint, and no PUT BEGIN leaves for it. The deadline's `NotStarted` is said of a put the engine never admitted, and a due operation takes no ending from the engine, which settles such a put `NotStarted` at its cancel: so a cancel that stands on the put when that turn comes changes nothing. The deadline stands one round out, on the deciding turn's time, and one microsecond out, where that turn comes late.
#[test]
fn an_admitted_put_due_ahead_of_its_first_frame_ends_expired_with_or_without_a_cancel() {
    for (wait_us, cancelled) in [(ROUND_US, false), (ROUND_US, true), (1, false), (1, true)] {
        scene(0x2B, |mut scene| {
            scene.open(1);
            scene.silent = true;
            let (put, sent) = sessions::put_of(20_000, 4);
            let admitted_us = scene.now();
            let id = scene.submit(key(2), put, &sent, wait_us);
            // The round's offer admits the put, and no poll has run behind it to send its BEGIN.
            scene.round();
            assert_eq!(
                (
                    scene.take(id),
                    scene.driver.admitted_us(id),
                    scene.begins.len()
                ),
                (Taken::Pending, Some(admitted_us), 0),
                "premise: admitted, and no BEGIN left"
            );
            if cancelled {
                assert!(scene.cancel(id), "a pending put takes its cancel");
            }
            let ended = scene.end(id, 1);
            assert_eq!(
                (
                    ended.outcome,
                    ended.admitted_us,
                    ended.endpoint,
                    ended.decided_us
                ),
                (
                    Outcome::Expired,
                    Some(admitted_us),
                    None,
                    admitted_us + ROUND_US
                ),
                "a wait of {wait_us}, cancelled: {cancelled}"
            );
            assert_eq!(scene.begins.len(), 0, "no BEGIN left for the put");
            scene.drain();
        });
    }
}

/// An invalidate that no send call was offered a frame of at its deadline ends `Expired`, never admitted and by no endpoint: the deadline's `NotStarted` is a put's alone. Under a silent owner the first invalidate of a key and an interval is sent and stays pending; a second of that key and interval waits unoffered behind it to its deadline five rounds out, and the driver sends no datagram for it.
#[test]
fn an_invalidate_held_unoffered_to_its_deadline_ends_expired() {
    scene(0x2A, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let asked = Request::Invalidate { low: 0, high: 9 };
        let sent = scene.submit(key(1), asked, &[], 400_000);
        // The first round's offer sends the first INVALIDATE, which the silent owner never answers.
        scene.round();
        let first = scene.driver.admitted_us(sent);
        assert!(first.is_some(), "premise: the first invalidate is sent");
        let carried = scene.net.borrow().carried();
        let deadline_us = scene.now() + 5 * ROUND_US;
        let waiting = scene.submit(key(1), asked, &[], 5 * ROUND_US);
        while scene.now() < deadline_us {
            scene.round();
            assert_eq!(
                (scene.take(waiting), scene.driver.admitted_us(waiting)),
                (Taken::Pending, None),
                "premise: unoffered behind the sent invalidate"
            );
        }
        scene.round();
        let Taken::Done(terminal) = scene.take(waiting) else {
            panic!("the deadline's turn ends the waiting invalidate");
        };
        assert_eq!(
            (
                terminal.outcome,
                terminal.admitted_us,
                terminal.endpoint,
                terminal.decided_us
            ),
            (Outcome::Expired, None, None, deadline_us)
        );
        let carried = scene.net.borrow().carried() - carried;
        assert_eq!(carried, 0, "no datagram left for the waiting invalidate");
        assert!(scene.cancel(sent), "a pending invalidate takes its cancel");
        assert_eq!(scene.end(sent, 1).outcome, Outcome::Cancelled);
        scene.drain();
    });
}

/// A put a send call was offered a frame of, whose deadline's turn is the turn that takes the READY replacing its session, ends `Expired` there with the admission its first session gave it: the deadline's `NotStarted` rests on the admission of the put's whole life, and an admission under an earlier session is one. A second put, submitted while the driver takes no turn so that this turn is its first, ends `NotStarted` there, never admitted. The owner's replies to the first put are cut, the driver's own opening replaces the session, and the driver takes no turn from the round behind which the replacing READY stands on the link until the deadline of both puts.
#[test]
fn a_put_due_in_the_turn_of_a_replacing_ready_ends_by_the_admission_of_its_whole_life() {
    scene(0x2C, |mut scene| {
        scene.open(1);
        scene.cut_replies();
        let (put, sent) = sessions::put_of(20_000, 4);
        let admitted_us = scene.now();
        let deadline_us = admitted_us + 30 * ROUND_US;
        let first = scene.submit(key(2), put, &sent, 30 * ROUND_US);
        // The first round admits the put, and the second's poll sends its BEGIN.
        scene.round();
        scene.round();
        let now = scene.now();
        scene.counted(|driver| driver.lose_session(now));
        let mut standing = Vec::new();
        for _ in 0..10 {
            scene.round();
            standing.clear();
            sent_by_the_owner(&scene, &mut standing);
            if standing.iter().any(|header| header.kind == Kind::Ready) {
                break;
            }
        }
        assert!(
            standing.iter().any(|header| header.kind == Kind::Ready),
            "premise: the replacing READY stands on the link, unread"
        );
        assert_eq!(
            (
                scene.take(first),
                scene.driver.admitted_us(first),
                scene.begins.len(),
                scene.driver.session_generation(0)
            ),
            (Taken::Pending, Some(admitted_us), 1, 1),
            "premise: the put is sent and pending under its first session"
        );
        scene.held = true;
        let unoffered = scene.submit(key(3), put, &sent, deadline_us - scene.now());
        while scene.now() < deadline_us {
            scene.round();
        }
        scene.held = false;
        scene.round();
        assert_eq!(
            scene.driver.session_generation(0),
            2,
            "the deadline's turn took the replacing READY"
        );
        let (Taken::Done(first), Taken::Done(unoffered)) =
            (scene.take(first), scene.take(unoffered))
        else {
            panic!("the deadline's turn ends both puts");
        };
        assert_eq!(
            (
                first.outcome,
                first.admitted_us,
                first.endpoint,
                first.decided_us
            ),
            (Outcome::Expired, Some(admitted_us), None, deadline_us)
        );
        assert_eq!(
            (
                unoffered.outcome,
                unoffered.admitted_us,
                unoffered.endpoint,
                unoffered.decided_us
            ),
            (Outcome::NotStarted, None, None, deadline_us)
        );
        assert_eq!(scene.begins.len(), 1, "one BEGIN left, the first put's");
        let open = Chain::new(Vec::new(), &[], &MANIFEST).expect("an empty chain");
        scene.net.borrow_mut().set_rules(open);
        scene.drain();
    });
}

/// The session generation counts the activating READYs the engine accepted: none before the first session is active, one while it stands, none for an opening whose frames the link loses and which fails, and one more for each session that replaces the one before it: the one the policy opens by itself behind the failed opening's backoff, and one behind a lost session. An invalidate under the last session is acknowledged.
#[test]
fn the_session_generation_counts_each_activation_across_a_session_that_ends_and_a_new_one() {
    scene(0x6E, |mut scene| {
        let counts = |scene: &Scene<'_, '_>| {
            let client = scene.driver.client();
            (
                scene.driver.session_generation(0),
                client.session_report().activations,
                client.state(),
            )
        };
        assert_eq!(counts(&scene), (0, 0, SessionState::Idle));
        scene.round();
        assert_eq!(counts(&scene), (0, 0, SessionState::Opening));
        scene.open(1);
        for _ in 0..100 {
            scene.round();
        }
        assert_eq!(counts(&scene), (1, 1, SessionState::Active));
        scene.lost = true;
        let now = scene.now();
        scene.driver.lose_session(now);
        // The opening fails one opening time on, and the next waits one more behind it.
        for _ in 0..OPEN_US / ROUND_US + 50 {
            scene.round();
        }
        assert_eq!(
            counts(&scene),
            (1, 1, SessionState::Failed),
            "a failed opening"
        );
        scene.lost = false;
        scene.open(2);
        assert_eq!(counts(&scene), (2, 2, SessionState::Active));
        let now = scene.now();
        scene.driver.lose_session(now);
        scene.open(3);
        assert_eq!(counts(&scene), (3, 3, SessionState::Active));
        let id = scene.submit(key(1), Request::Invalidate { low: 0, high: 1 }, &[], 40_000);
        assert_eq!(scene.end(id, 100).outcome, Outcome::Acknowledged);
        scene.drain();
    });
}

/// At its last value the session generation stands, and invalidates end there as below it: the epoch an acknowledgment's record carries, not the count, ties it to the session of its invalidate. The session that reads the last value acknowledges an invalidate sent under it. A further session leaves the count where it stands, and the turn that takes its READY ends `Failed` an invalidate sent under the session before it, whose INVALIDATED the link holds back past that READY: the invalidate is pending behind each turn ahead of the one in which the engine's own count of activating READYs rises, and its terminal stands behind that turn, stamped with its time. A driver that ends the invalidate a turn behind the READY leaves it pending there.
#[test]
fn the_session_generation_stands_at_its_last_value_and_invalidates_end_there_as_below_it() {
    scene(0x6F, |mut scene| {
        scene.open(1);
        let asked = Request::Invalidate { low: 0, high: 1 };
        scene.driver.start_generation_at(u64::MAX - 1);
        let now = scene.now();
        scene.driver.lose_session(now);
        scene.open(u64::MAX);
        let standing = scene.submit(key(1), asked, &[], 40_000);
        let terminal = scene.end(standing, 100);
        assert_eq!(
            (terminal.outcome, terminal.endpoint),
            (Outcome::Acknowledged, Some(0)),
            "an INVALIDATED under the invalidate's own session, at the last generation"
        );
        let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Delay(50));
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let replaced = scene.submit(key(1), asked, &[], 40_000);
        scene.round();
        assert!(
            scene.driver.admitted_us(replaced).is_some(),
            "premise: the invalidate left under the session the READY replaces"
        );
        let now = scene.now();
        scene.driver.lose_session(now);
        let began = scene.turn;
        let ready_us = loop {
            assert!(
                scene.turn - began < 40,
                "premise: the replacing READY arrives ahead of the INVALIDATED the link holds back"
            );
            let now = scene.now();
            scene.round();
            if scene.driver.client().session_report().activations == 3 {
                break now;
            }
            assert_eq!(
                scene.take(replaced),
                Taken::Pending,
                "ahead of the replacing READY the invalidate is pending"
            );
        };
        let Taken::Done(terminal) = scene.take(replaced) else {
            panic!("the turn that took the replacing READY left the invalidate pending");
        };
        assert_eq!(
            (terminal.outcome, terminal.endpoint, terminal.decided_us),
            (Outcome::Failed, None, ready_us)
        );
        let client = scene.driver.client();
        assert_eq!(
            (
                scene.driver.session_generation(0),
                client.session_report().activations,
                client.state(),
                scene.driver.counters().late_results
            ),
            (u64::MAX, 3, SessionState::Active, 0),
            "the third session reads the generation the second read"
        );
        scene.drain();
    });
}

/// A session that ends with no activating READY behind it leaves its invalidate to the deadline. The session's send sequence is set to its last value while an invalidate's INVALIDATED has yet to reach the driver, which the link delivers five turns late: the engine deletes the session at its next send, which is the offer of a second invalidate, of another interval, and its state still reads `Active`, so the driver counts no generation. The engine refuses the INVALIDATED of the session it deleted. The second invalidate, which no session carries, ends `OwnerUnavailable`, and its refusal shows the session policy a lost session: the driver opens in that turn. The owner stays silent until the first invalidate's deadline has passed, so no READY comes ahead of it: the first invalidate ends `Expired` at its deadline, by no endpoint, with nothing counted late. The session the opening then brings is the next generation and acknowledges an invalidate.
#[test]
fn an_invalidate_whose_session_ends_with_no_successor_ends_expired_at_its_deadline() {
    scene(0x3E, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Delay(5)).window(0, 1);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let deadline_us = scene.now() + 3_000;
        let sent = scene.submit(key(1), asked, &[], 3_000);
        scene.round();
        let refused = |scene: &Scene<'_, '_>| {
            let report = scene.driver.client().session_report();
            report.stale + report.mismatched
        };
        let unrefused = refused(&scene);
        let sessions = scene.driver.client_mut().sessions_mut();
        sessions.set_send(PeerId(0), u64::MAX);
        // An invalidate of the first one's key and interval would wait unoffered behind it and spend no send, so the second names another interval.
        let other = Request::Invalidate { low: 10, high: 19 };
        let unsent = scene.submit(key(1), other, &[], 3_000);
        let terminal = scene.end(unsent, 2);
        assert_eq!(
            (terminal.outcome, terminal.admitted_us, terminal.endpoint),
            (Outcome::OwnerUnavailable, None, None),
            "the spent sequence deleted the session"
        );
        // The owner has answered the first invalidate, and the opening the refusal started has sent no HELLO yet; from here the owner answers none.
        scene.silent = true;
        let terminal = scene.end(sent, 30);
        assert_eq!(
            (terminal.outcome, terminal.endpoint, terminal.decided_us),
            (Outcome::Expired, None, deadline_us),
            "only the deadline ends an invalidate whose session ended with no successor"
        );
        let reached = refused(&scene) - unrefused;
        assert_eq!(
            reached, 1,
            "the INVALIDATED reached a poll, which refused it"
        );
        let client = scene.driver.client();
        assert_eq!(
            (
                scene.driver.session_generation(0),
                client.session_report().exhausted_sessions,
                client.state(),
                scene.driver.counters().late_results
            ),
            (1, 1, SessionState::Opening, 0),
            "no READY came ahead of the deadline"
        );
        scene.silent = false;
        scene.open(2);
        let next = scene.submit(key(1), asked, &[], 40_000);
        assert_eq!(scene.end(next, 100).outcome, Outcome::Acknowledged);
        scene.drain();
    });
}

/// An outcome the engine decides inside the turn's offers is written in that turn: an invalidate's send that finds the session's send sequence spent ends the session inside the engine, behind the turn's step, and with it the session's gets and puts. The owner is silent, so no reply gives a poll a frame to send. Where `sent`, a get and a put are admitted two turns before and their GET and BEGIN have left; else they are admitted in the offers of the exhausting turn itself, ahead of the invalidate, and no frame of the put was offered. The premise of each arm is held ahead of that turn: both admitted, with one first GET frame taken and one BEGIN on the link, or neither admitted and no frame of either. Their deadline is the time of the turn behind the exhausting one, where a driver that had left the engine's outcomes unread would end both `Expired`. Behind the exhausting turn both terminals stand, stamped with its time: the get `Failed` with the engine's status, the put `Unknown` where its BEGIN left and `NotStarted` where none did. The invalidate itself, which no session carries, is offered once in that turn and has no terminal behind it: it ends `OwnerUnavailable` in the next turn, stamped with that turn's time. A driver that offers again behind the pass that reads the engine's outcomes ends it a turn early.
fn an_outcome_decided_inside_the_offers_is_written_in_that_turn(sent: bool) {
    let body = payload(20_000, 4);
    scene(0x0FF, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let put = Request::Put {
            version: CacheVersion(1),
            metadata_len: 0,
            body_len: body.len() as u32,
            ttl_ms: 60_000,
        };
        let ahead = if sent { 2 } else { 0 };
        let wait_us = (ahead + 1) * ROUND_US;
        let get = scene.submit(key(1), Request::Get, &[], wait_us);
        let put = scene.submit(key(2), put, &body, wait_us);
        for _ in 0..ahead {
            scene.round();
        }
        let admitted = [get, put].map(|id| scene.driver.admitted_us(id).is_some());
        let first_gets: u64 = scene.driver.counters().fetch.first_sends.iter().sum();
        assert_eq!(
            (admitted, first_gets, scene.begins.len()),
            ([sent; 2], u64::from(sent), usize::from(sent)),
            "premise: the GET and the BEGIN left ahead of the exhausting turn, or no turn offered either: {sent}"
        );
        let sessions = scene.driver.client_mut().sessions_mut();
        sessions.set_send(PeerId(0), u64::MAX);
        let invalidate = scene.submit(key(1), Request::Invalidate { low: 0, high: 9 }, &[], 40_000);
        let now = scene.now();
        scene.round();
        let [get, put] = [get, put].map(|id| match scene.take(id) {
            Taken::Done(terminal) => terminal,
            taken => {
                panic!("an outcome the engine decided in the offers was left unread: {taken:?}")
            }
        });
        assert_eq!(
            (get.outcome, get.status, get.endpoint, get.decided_us),
            (Outcome::Failed, Some(Status::SessionMismatch), None, now)
        );
        let settled = if sent {
            Outcome::Unknown
        } else {
            Outcome::NotStarted
        };
        assert_eq!(
            (put.outcome, put.endpoint, put.decided_us),
            (settled, None, now),
            "a put whose BEGIN left: {sent}"
        );
        assert_eq!(
            scene.take(invalidate),
            Taken::Pending,
            "the turn that left the INVALIDATE unsent offered it once"
        );
        let ended = scene.end(invalidate, 1);
        assert_eq!(
            (ended.outcome, ended.decided_us),
            (Outcome::OwnerUnavailable, now + ROUND_US)
        );
        assert_eq!(scene.begins.len(), usize::from(sent), "the put's one BEGIN");
        scene.silent = false;
        scene.drain();
    });
}

/// [`an_outcome_decided_inside_the_offers_is_written_in_that_turn`] for a get and a put admitted in the exhausting turn's own offers, and for a get and a put whose frames left two turns before.
#[test]
fn an_outcome_the_engine_decides_inside_the_offers_is_written_in_that_turn() {
    an_outcome_decided_inside_the_offers_is_written_in_that_turn(false);
    an_outcome_decided_inside_the_offers_is_written_in_that_turn(true);
}

/// The pass that reads every operation's engine outcome once more, behind an INVALIDATE that stayed unsent, leaves an operation the engine has not decided as it stands: it supplies no fragment. The owner lets the driver's principal run two PUTs at once, and the link loses every PUT ACK, so the put that started first keeps its fragments in all four source slots, and the one admitted behind it, which stands ahead of it in entry order, waits for a slot. The caller cancels the slot holder and submits an invalidate while the transport refuses every send and the owner takes no turn. That turn's step reads the waiting put first, which finds no slot, and then cancels the holder, which frees all four; the offer of the INVALIDATE stays unsent, so the second pass runs over two undecided puts. Behind that turn the four slots are free: the waiting put took none in the second pass. The turn returns a time at most one interval of the engine's client on. The assertion bounds the turn and does not show the interval's arm: the engine's own time lies inside that bound here too, since the cancel's frame is due. Either bounds the wait of a put whose slot a later put's cancel freed behind its refusal. The next turn, whose poll receives nothing, supplies its two fragments in its step.
#[test]
fn an_undecided_put_is_supplied_no_fragment_in_the_pass_behind_an_unsent_invalidate() {
    let fragment = FRAGMENT_LEN as usize;
    let (held, waiting) = (payload(8 * fragment, 7), payload(2 * fragment, 8));
    let put = |body: &[u8]| Request::Put {
        version: CacheVersion(1),
        metadata_len: 0,
        body_len: body.len() as u32,
        ttl_ms: 60_000,
    };
    let asked = Request::Invalidate { low: 0, high: 1 };
    let two_a_peer = super::PutConfig {
        peer_puts: 2,
        ..OWNER.put
    };
    let sizes = Sizes {
        owner: super::OwnerConfig {
            peer_requests: 3,
            put: two_a_peer,
            ..OWNER
        },
        ..SIZES
    };
    scene_sized(0x5E7, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::PutAck), Effect::Drop);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        // An invalidate takes the first entry and frees it at its terminal, so the put submitted behind the holder takes that entry and stands ahead of the holder in the step's order.
        let first = scene.submit(key(1), asked, &[], 40_000);
        let holder = scene.submit(key(2), put(&held), &held, 400_000);
        assert_eq!(scene.end(first, 100).outcome, Outcome::Acknowledged);
        // The slots that hold a piece, and those of them a device reference holds.
        let slots = |scene: &Scene<'_, '_>| {
            let sources = scene.driver.client().sources();
            let pieces = sources.iter().filter(|slot| slot.piece().is_some());
            let lent = sources.iter().filter(|slot| slot.device_held());
            (pieces.count(), lent.count())
        };
        let waiter = scene.submit(key(3), put(&waiting), &waiting, 400_000);
        for _ in 0..20 {
            scene.round();
        }
        assert_eq!(
            slots(&scene),
            (4, 0),
            "the holder's fragments fill the slots, each delivered and none acknowledged"
        );
        let blocked = super::link::Faults {
            would_block: 100,
            ..Default::default()
        };
        scene.net.borrow_mut().set_faults(1, blocked);
        scene.silent = true;
        assert!(scene.cancel(holder));
        let unsent = scene.submit(key(1), asked, &[], 40_000);
        let now = scene.now();
        let next = scene.round();
        assert_eq!(
            scene.driver.admitted_us(unsent),
            None,
            "premise: the INVALIDATE stayed unsent, so the turn read every operation once more"
        );
        assert!(
            next.is_some_and(|at| at <= now + 3_000),
            "the put whose slot the cancel behind it freed, and the unsent INVALIDATE, wait past the engine's retry interval and the client's: {next:?}"
        );
        assert_eq!(
            (slots(&scene), scene.net.borrow().pending(0)),
            ((0, 0), 0),
            "an undecided put was supplied in the pass behind the unsent INVALIDATE"
        );
        scene.round();
        assert_eq!(
            slots(&scene),
            (2, 0),
            "the next turn's step supplies the put that waited for a slot"
        );
        scene.silent = false;
        scene.net.borrow_mut().set_faults(1, Default::default());
        let open = Chain::new(Vec::new(), &[], &MANIFEST).expect("an empty chain");
        scene.net.borrow_mut().set_rules(open);
        assert_eq!(scene.end(waiter, 2_000).outcome, Outcome::Published);
        assert_eq!(scene.end(unsent, 100).outcome, Outcome::Acknowledged);
        let cancelled = scene.end(holder, 2_000);
        assert_eq!(
            (cancelled.outcome, cancelled.status, cancelled.endpoint),
            (Outcome::Failed, Some(Status::Cancelled), Some(0)),
            "the owner answers the holder's PUT CANCEL"
        );
        scene.drain();
    });
}

/// A complete get of an object with no byte carries zero bytes, both lengths zero and no allocation: it has no fragment, so the driver took no lease and did not observe the manifest. Beside it, a complete get of one fragment carries its bytes, its lengths and the manifest's allocation.
#[test]
fn an_empty_objects_completion_carries_no_allocation_beside_one_that_does() {
    let stored = payload(100, 5);
    let published = [(key(1), 0, &[][..]), (key(2), 0, stored.as_slice())];
    scene_with(0xE0, slot_zero, &published, |mut scene| {
        scene.open(1);
        let [empty, full] = [key(1), key(2)].map(|key| {
            let id = scene.submit(key, Request::Get, &[], 40_000);
            scene.end(id, 100)
        });
        let none = Object {
            metadata_len: 0,
            body_len: 0,
            allocation: None,
        };
        assert_eq!(
            (empty.outcome, empty.object, empty.bytes(), empty.endpoint),
            (Outcome::Complete, Some(none), &[][..], Some(0))
        );
        let object = full.object.expect("a complete get names its object");
        assert_eq!(
            (
                full.outcome,
                object.metadata_len,
                object.body_len,
                full.bytes()
            ),
            (Outcome::Complete, 0, 100, stored.as_slice())
        );
        assert!(object.allocation.is_some(), "a lease gave the allocation");
        scene.drain();
    });
}

/// A complete get carries its manifest's allocation exactly as the owner's DATA frames gave it. A get whose manifest names allocation zero, which the wire admits on DATA and no owner gives an object, ends `Failed` under the integrity status with its endpoint, with no object and no byte, and its buffer comes back whole with the copied fragment cleared. The zero is planted where the driver reads the manifest of a fragment's lease.
#[test]
fn a_get_whose_manifest_allocates_zero_ends_failed_and_a_positive_allocation_is_carried_exactly() {
    let stored = payload(100, 5);
    scene_with(
        0xA110C,
        slot_zero,
        &[(key(2), 0, stored.as_slice())],
        |mut scene| {
            scene.open(1);
            let id = scene.submit(key(2), Request::Get, &[], 40_000);
            let mut seen = Vec::new();
            let full = end_noting(&mut scene, id, 100, &mut seen);
            let data =
                |frame: &&super::frame::Header| frame.kind == Kind::Data && frame.key == key(2);
            let sent = seen.iter().find(data).map(|frame| frame.allocation);
            assert!(
                sent.is_some_and(|allocation| allocation != 0),
                "the premise: the owner's DATA frame names a positive allocation"
            );
            assert_eq!(
                (
                    full.outcome,
                    full.object.and_then(|object| object.allocation)
                ),
                (Outcome::Complete, sent),
                "a positive allocation is carried exactly"
            );

            let _zero = plant(Plant::ZeroAllocation);
            let id = scene.submit(key(2), Request::Get, &[], 40_000);
            let failed = scene.end(id, 100);
            assert_eq!(
                (failed.outcome, failed.status, failed.endpoint),
                (Outcome::Failed, Some(Status::IntegrityError), Some(0)),
                "a manifest that allocates zero fails its get"
            );
            assert_eq!((failed.object, failed.bytes()), (None, &[][..]));
            let buffer = failed.into_buffer();
            assert_eq!(
                buffer.len(),
                (LIMITS.metadata_cap + LIMITS.body_cap) as usize,
                "the get's buffer comes back whole"
            );
            assert!(
                buffer.iter().all(|byte| *byte == 0),
                "the fragment the get copied is cleared"
            );
            scene.drain();
        },
    );
}

/// A turn returns the next time it has work: nothing while the driver is idle; the turn's own time while a cancelled get's request waits behind a transport that refuses its frames to retire; the turn's time plus the interval of the engine's client while an INVALIDATE alone waits for that transport; and the operation's deadline once the INVALIDATE was sent and only the deadline can end it. The INVALIDATED of an owner that answers after that deadline names no pending invalidate and is counted.
#[test]
fn a_turn_returns_the_next_time_it_has_work() {
    scene(0xDEAD, |mut scene| {
        scene.open(1);
        scene.round();
        assert_eq!(scene.round(), None, "an idle driver");
        scene.silent = true;
        let blocked = super::link::Faults {
            would_block: 100,
            ..Default::default()
        };
        scene.net.borrow_mut().set_faults(1, blocked);
        let get = scene.submit(key(1), Request::Get, &[], 40_000);
        scene.round();
        scene.round();
        assert!(scene.cancel(get));
        scene.round();
        let Taken::Done(cancelled) = scene.take(get) else {
            panic!("the cancel ended the get");
        };
        assert_eq!(cancelled.outcome, Outcome::Cancelled);
        let now = scene.now();
        assert_eq!(scene.round(), Some(now), "the CANCEL waits to leave");
        // The CANCEL leaves and the get's request retires, so the INVALIDATE below waits alone.
        scene.net.borrow_mut().set_faults(1, Default::default());
        scene.round();
        assert!(
            scene.driver.retired(get),
            "premise: the get left the engine"
        );
        scene.net.borrow_mut().set_faults(1, blocked);
        let deadline_us = scene.now() + 5_000;
        let id = scene.submit(key(1), Request::Invalidate { low: 0, high: 1 }, &[], 5_000);
        let now = scene.now();
        assert_eq!(
            scene.round(),
            Some(now + 3_000),
            "the INVALIDATE alone waits, and is offered again one interval of the engine's client on"
        );
        scene.net.borrow_mut().set_faults(1, Default::default());
        scene.round();
        assert_eq!(
            scene.round(),
            Some(deadline_us),
            "the deadline alone is left"
        );
        assert_eq!(scene.end(id, 60).outcome, Outcome::Expired);
        assert_eq!(scene.round(), None, "an idle driver");
        scene.silent = false;
        for _ in 0..20 {
            scene.round();
        }
        let late = scene.driver.counters().late_results;
        assert_eq!(late, 1, "the late INVALIDATED");
        scene.drain();
    });
}

/// The driver tells its caller an operation's admission and its retirement: no admission ahead of the turn whose engine call admits the operation, and that turn's time from then on, as the terminal carries it; not retired while the operation is pending, while its terminal stands untaken, and while the engine's request waits behind a transport that refuses its CANCEL, and retired once the request left the engine.
#[test]
fn the_driver_tells_an_operation_s_admission_and_its_retirement() {
    scene(0xAD41, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let get = scene.submit(key(1), Request::Get, &[], 40_000);
        assert_eq!(
            scene.driver.admitted_us(get),
            None,
            "no turn offered the get"
        );
        assert!(!scene.driver.retired(get));
        let admitted_us = scene.now();
        scene.round();
        assert_eq!(scene.driver.admitted_us(get), Some(admitted_us));
        let blocked = super::link::Faults {
            would_block: 100,
            ..Default::default()
        };
        scene.net.borrow_mut().set_faults(1, blocked);
        assert!(scene.cancel(get));
        scene.round();
        assert!(!scene.driver.retired(get), "the terminal stands untaken");
        let Taken::Done(cancelled) = scene.take(get) else {
            panic!("the cancel ended the get");
        };
        assert_eq!(cancelled.admitted_us, Some(admitted_us));
        assert!(!scene.driver.retired(get), "the CANCEL waits to leave");
        scene.net.borrow_mut().set_faults(1, Default::default());
        scene.silent = false;
        scene.drain();
        assert!(scene.driver.retired(get), "the request left the engine");
        assert_eq!(
            scene.driver.admitted_us(get),
            None,
            "a handle of no operation"
        );
    });
}

/// One poll makes one receive call, so a turn that received a datagram returns its own time: the transport may hold more than the call returned, whether the call filled its batch or brought one datagram. Five invalidates are sent, the link delivers each of the first four INVALIDATEDs twice, and the driver takes no turn for three rounds, so nine frames stand on the link against a batch of eight. The next turn reads the first four INVALIDATEDs with their copies, acknowledges four invalidates and returns its own time while the fifth's INVALIDATED stands in the transport. The turn behind it reads the one frame left, which the link's own count of the datagrams it handed the driver holds it to, acknowledges the fifth, which leaves the driver no other work, and returns its own time again. The third names no turn. A driver that asks for the next turn only behind two datagrams or more names none behind the second of these turns.
#[test]
fn a_turn_that_received_datagrams_returns_its_own_time() {
    scene(0xBA7C, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Duplicate).window(0, 4);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let ids = [1, 2, 3, 4, 5].map(|high| {
            let asked = Request::Invalidate { low: 0, high };
            scene.submit(key(1), asked, &[], 400_000)
        });
        scene.round();
        scene.held = true;
        for _ in 0..3 {
            scene.round();
        }
        scene.held = false;
        let standing = scene.net.borrow().pending(0);
        assert_eq!(
            standing, 9,
            "each INVALIDATED stands on the link, the first four with a copy"
        );
        let now = scene.now();
        assert_eq!(
            scene.round(),
            Some(now),
            "a turn that read a full batch returned another time than its own"
        );
        let taken = ids.map(|id| match scene.take(id) {
            Taken::Done(terminal) => Some(terminal.outcome),
            _ => None,
        });
        let acknowledged = Some(Outcome::Acknowledged);
        assert_eq!(
            taken,
            [acknowledged, acknowledged, acknowledged, acknowledged, None],
            "one batch holds four INVALIDATEDs and their copies"
        );
        let (now, delivered) = (scene.now(), scene.net.borrow().report(0).delivered);
        let next = scene.round();
        let received = scene.net.borrow().report(0).delivered - delivered;
        assert_eq!(
            received, 1,
            "premise: the turn's receive returned one datagram"
        );
        assert_eq!(
            next,
            Some(now),
            "a turn that read one datagram returned another time than its own"
        );
        let Taken::Done(last) = scene.take(ids[4]) else {
            panic!("the second turn reads the fifth's INVALIDATED");
        };
        assert_eq!(last.outcome, Outcome::Acknowledged);
        assert_eq!(scene.round(), None, "a turn with no work left");
        scene.drain();
    });
}

/// A `Missing` get names the endpoint and carries no status, whichever status the owner's reply gave: the engine's outcome keeps none. The owner answers a get of a key nothing published with ERROR `Missing`, and a get of an object past its time to live with ERROR `Expired`; both end `Missing`, decided by the endpoint, with no status and no object.
#[test]
fn a_missing_get_names_the_endpoint_and_no_status_under_either_wire_status() {
    let sent = payload(100, 6);
    scene(0x3155, |mut scene| {
        scene.open(1);
        let put = Request::Put {
            version: CacheVersion(1),
            metadata_len: 0,
            body_len: sent.len() as u32,
            ttl_ms: 1_000,
        };
        let published = scene.submit(key(2), put, &sent, 40_000);
        assert_eq!(scene.end(published, 400).outcome, Outcome::Published);
        // A record keeps its expiry in whole seconds of the storage's clock, which moves an hour on.
        set_clock(scene.storage, &[Some(3_600_000_000_000)]);
        for (name, status) in [(key(1), Status::Missing), (key(2), Status::Expired)] {
            let id = scene.submit(name, Request::Get, &[], 40_000);
            let (terminal, errors) = scene.end_seeing(id, 100, Kind::Error);
            assert_eq!(errors, [status as u16], "the owner's reply on the wire");
            assert_eq!(
                (
                    terminal.outcome,
                    terminal.status,
                    terminal.endpoint,
                    terminal.object
                ),
                (Outcome::Missing, None, Some(0), None),
                "a get the owner answered {status:?}"
            );
        }
        scene.drain();
    });
}

/// After a get returns `IntegrityError` and the owner removes the damaged record, the caller can republish the original bytes at the same version.
#[test]
fn a_put_heals_a_key_whose_get_ends_with_the_integrity_status() {
    use super::observe_tests::{bound_slots, flip};
    let source = payload(1_000, 8);
    let published = [(key(1), 0, source.as_slice())];
    scene_with(0x4EA1, slot_zero, &published, |mut scene| {
        scene.open(1);
        assert_eq!(bound_slots(scene.storage).len(), 1);
        // Byte 300 of the record lies in its payload, behind the header.
        flip(scene.storage, &scene.control, 300);
        let id = scene.submit(key(1), Request::Get, &[], 40_000);
        let (terminal, errors) = scene.end_seeing(id, 400, Kind::Error);
        assert_eq!(errors, [16], "the owner's reply on the wire");
        assert_eq!(
            (
                terminal.outcome,
                terminal.status,
                terminal.endpoint,
                terminal.object,
                terminal.bytes()
            ),
            (
                Outcome::Failed,
                Some(Status::IntegrityError),
                Some(0),
                None,
                &[][..]
            ),
            "the get of the damaged record"
        );
        let mut rounds = 0;
        while !bound_slots(scene.storage).is_empty() {
            assert!(rounds < 400, "the object leaves within 400 rounds");
            scene.round();
            rounds += 1;
        }
        let id = scene.submit(key(1), Request::Get, &[], 40_000);
        let missed = scene.end(id, 400);
        assert_eq!(
            (missed.outcome, missed.status, missed.endpoint),
            (Outcome::Missing, None, Some(0)),
            "the get behind the removal"
        );
        let counted = |scene: &Scene<'_, '_>| {
            let reads = (scene.owner.as_ref())
                .expect("an owner stands")
                .volume_report();
            (reads.chunk_mismatch, reads.header_mismatch, reads.complete)
        };
        assert_eq!(
            counted(&scene),
            (1, 0, 0),
            "the one get read the record and failed its payload's checksum"
        );
        // The version the fixture published the object at.
        let put = Request::Put {
            version: CacheVersion(0),
            metadata_len: 0,
            body_len: source.len() as u32,
            ttl_ms: 60_000,
        };
        let id = scene.submit(key(1), put, &source, 40_000);
        assert_eq!(scene.end(id, 400).outcome, Outcome::Published);
        let id = scene.submit(key(1), Request::Get, &[], 40_000);
        let healed = scene.end(id, 400);
        assert_eq!(
            (healed.outcome, healed.status),
            (Outcome::Complete, None),
            "the get behind the put"
        );
        assert!(
            healed.bytes() == source.as_slice(),
            "the get returns the put's bytes"
        );
        assert_eq!(
            counted(&scene),
            (1, 0, 1),
            "the refilled record counts no further failed read"
        );
        scene.drain();
    });
}

/// A put the owner's own PUT ERROR settled as unknown ends `Unknown` with no endpoint and no status: the engine's outcome names no reply there. The link loses the put's BEGIN, the caller cancels the put, and the owner, which holds no record of it, answers the engine's CANCEL with PUT ERROR `UnknownOutcome`. The put ends within a few rounds of that reply, long before the engine's own resends are spent.
#[test]
fn a_put_the_owner_settled_as_unknown_names_no_endpoint_and_no_status() {
    let sent = payload(20_000, 4);
    scene(0x0C8, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::PutBegin), Effect::Drop);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let put = Request::Put {
            version: CacheVersion(1),
            metadata_len: 0,
            body_len: sent.len() as u32,
            ttl_ms: 60_000,
        };
        let id = scene.submit(key(2), put, &sent, 40_000);
        scene.round();
        scene.round();
        assert!(scene.cancel(id), "a pending put takes its cancel");
        let (terminal, errors) = scene.end_seeing(id, 20, Kind::PutError);
        assert_eq!(
            errors,
            [Status::UnknownOutcome as u16],
            "the owner's own reply settled the put"
        );
        assert_eq!(
            (terminal.outcome, terminal.status, terminal.endpoint),
            (Outcome::Unknown, None, None)
        );
        scene.drain();
    });
}

/// The returned time is no statement about a transport whose receive returned none. An INVALIDATED stands on the link when the driver's receive returns none for one turn, in one run because it would block and in the other because it failed: that turn returns the time of the invalidate's first WHO HOLDS question, though the acknowledgment is queued, and counts a failed poll, with the link's error number, behind the failed receive alone. The wait is the caller's to bound: its own next turn reads the INVALIDATED, and the invalidate ends `Acknowledged`.
#[test]
fn a_receive_that_returned_none_leaves_the_wait_to_the_caller() {
    let none = |faults: super::link::Faults, failed: (u64, Option<Option<i32>>)| {
        scene(0xB10C, |mut scene| {
            scene.open(1);
            let asks_us = scene.now() + 3 * client_config(0).fetch.retry_us;
            let id = scene.submit(key(1), Request::Invalidate { low: 0, high: 9 }, &[], 40_000);
            scene.round();
            scene.held = true;
            scene.round();
            scene.held = false;
            let standing = scene.net.borrow().pending(0);
            assert_eq!(standing, 1, "the INVALIDATED stands on the link");
            scene.net.borrow_mut().set_faults(0, faults);
            assert_eq!(scene.round(), Some(asks_us), "no datagram was received");
            let counters = scene.driver.counters();
            assert_eq!(
                (
                    scene.take(id),
                    (counters.failed_polls, counters.last_failure)
                ),
                (Taken::Pending, failed),
                "a receive that returned none under {faults:?}"
            );
            scene.net.borrow_mut().set_faults(0, Default::default());
            assert_eq!(scene.end(id, 1).outcome, Outcome::Acknowledged);
            scene.drain();
        });
    };
    let blocked = super::link::Faults {
        would_block: 100,
        ..Default::default()
    };
    let failing = super::link::Faults {
        error: 100,
        ..Default::default()
    };
    none(blocked, (0, None));
    none(failing, (1, Some(Some(libc::EIO))));
}

/// The driver's count of failed polls and what the last of them named.
fn failed_polls(scene: &Scene<'_, '_>) -> (u64, Option<Option<i32>>) {
    let counters = scene.driver.counters();
    (counters.failed_polls, counters.last_failure)
}

/// A poll whose transport failed is counted, with the failure its report named, so a failing transport does not read as an idle turn to the one who holds the driver. The link fails every call toward the driver's end for three rounds, its receives and the owner's sends alike: each of those turns counts one failed poll and names the link's error number, and no turn before or behind them counts one. A failed poll's turn still steps its operations: an invalidate whose deadline is the second failing round's time ends `Expired` in that round. A get under way before the failure completes once the transport serves again.
#[test]
fn a_poll_whose_transport_failed_is_counted() {
    let stored = payload(100, 6);
    scene_with(0xFA11, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
        scene.open(1);
        assert_eq!(
            failed_polls(&scene),
            (0, None),
            "the transport served every poll"
        );
        let id = scene.submit(key(1), Request::Get, &[], 40_000);
        scene.round();
        // The second failing round's time is this invalidate's deadline: a failed poll's turn still ends it.
        let deadline_us = scene.now() + ROUND_US;
        let expiring = scene.submit(
            key(1),
            Request::Invalidate { low: 0, high: 1 },
            &[],
            ROUND_US,
        );
        let failing = super::link::Faults {
            error: 100,
            ..Default::default()
        };
        scene.net.borrow_mut().set_faults(0, failing);
        for turns in 1..=3 {
            scene.round();
            let named = Some(Some(libc::EIO));
            assert_eq!(
                failed_polls(&scene),
                (turns, named),
                "one failed poll a turn"
            );
            let ended = match scene.take(expiring) {
                Taken::Done(terminal) => Some((terminal.outcome, terminal.decided_us)),
                _ => None,
            };
            let expected = (turns == 2).then_some((Outcome::Expired, deadline_us));
            assert_eq!(ended, expected, "failing round {turns}");
        }
        scene.net.borrow_mut().set_faults(0, Default::default());
        let terminal = scene.end(id, 100);
        assert_eq!(terminal.outcome, Outcome::Complete);
        assert!(terminal.bytes() == stored.as_slice(), "the exact bytes");
        let kept = (3, Some(Some(libc::EIO)));
        assert_eq!(
            failed_polls(&scene),
            kept,
            "a poll the transport served counts none"
        );
        scene.drain();
    });
}

/// The last failure is the newest failed poll's, whatever call failed in it and whatever it named. Under a silent owner the link first fails a turn's receive, with its error number. It then refuses the datagram of a get's first GET as longer than its maximum: a failed send in a poll whose receive it served, under its other number. It last fails the send of a second get's first GET with no error number, by the link's seam for a failure it attributes to nothing. Each of the three turns counts one failed poll, and the last failure reads what that turn's poll named: the first number, then the second, then a failure with none. The turns between, whose polls the transport served, count none, and a served turn behind the last leaves both readings as they stood. A driver that keeps the first failure it saw reads the first number behind the second failing turn, and one that keeps the last number where a failure names none reads the second number behind the third. Both gets then end by the owner's answer to the engine's resend.
#[test]
fn the_last_failure_follows_each_failed_poll_through_a_failed_send_another_number_and_none() {
    scene(0xFA12, |mut scene| {
        scene.open(1);
        scene.silent = true;
        assert_eq!(
            failed_polls(&scene),
            (0, None),
            "premise: the transport served every poll"
        );
        let failing = super::link::Faults {
            error: 100,
            ..Default::default()
        };
        scene.net.borrow_mut().set_faults(0, failing);
        scene.round();
        scene.net.borrow_mut().set_faults(0, Default::default());
        assert_eq!(
            failed_polls(&scene),
            (1, Some(Some(libc::EIO))),
            "a failed receive"
        );
        // A get's first GET leaves in the poll of the turn behind the one that admits it.
        let first = scene.submit(key(1), Request::Get, &[], 40_000);
        scene.round();
        assert_eq!(
            failed_polls(&scene).0,
            1,
            "premise: the poll of the admitting turn was served"
        );
        scene.net.borrow_mut().set_max_len(1);
        scene.round();
        // The maximum every scene's link starts with.
        scene.net.borrow_mut().set_max_len(8400);
        assert_eq!(
            failed_polls(&scene),
            (2, Some(Some(libc::EMSGSIZE))),
            "a failed send behind a served receive, under another number"
        );
        let second = scene.submit(key(2), Request::Get, &[], 40_000);
        scene.round();
        assert_eq!(
            failed_polls(&scene).0,
            2,
            "premise: the poll of the admitting turn was served"
        );
        scene.net.borrow_mut().fail_unattributed();
        scene.round();
        assert_eq!(
            failed_polls(&scene),
            (3, Some(None)),
            "a failure with no error number"
        );
        scene.round();
        assert_eq!(
            failed_polls(&scene),
            (3, Some(None)),
            "a poll the transport served counts none"
        );
        scene.silent = false;
        for id in [first, second] {
            assert_eq!(scene.end(id, 2_000).outcome, Outcome::Missing);
        }
        scene.drain();
    });
}

/// An entry at its last generation retires with its operation: that operation ends as any other, its handle stays gone, the entry takes no later operation, and the table refuses a submit one entry earlier. The entry retires where its release runs: in the take of an acknowledged invalidate, which leaves the engine nothing, and, where `retiring`, in the turn that retires the engine request of a cancelled get whose terminal was taken first.
fn an_entry_at_its_last_generation_retires(retiring: bool) {
    scene(0x1A57, |mut scene| {
        scene.open(1);
        // The first submit takes entry 0.
        scene.driver.start_entry_at(0, u64::MAX);
        let asked = Request::Invalidate { low: 1, high: 1 };
        let last = if retiring {
            // The owner stays silent, so the cancel finds the get undecided and its CANCEL is the engine's to send.
            scene.silent = true;
            let get = scene.submit(key(1), Request::Get, &[], 5_000);
            scene.round();
            scene.round();
            assert!(scene.cancel(get), "a pending get takes its cancel");
            assert_eq!(scene.end(get, 1).outcome, Outcome::Cancelled);
            let held = scene.driver.counters().entries_in_use;
            assert_eq!(held, 1, "the get's CANCEL has yet to leave");
            scene.silent = false;
            get
        } else {
            let invalidate = scene.submit(key(1), asked, &[], 5_000);
            assert_eq!(scene.end(invalidate, 60).outcome, Outcome::Acknowledged);
            invalidate
        };
        scene.drain();
        assert_eq!((scene.take(last), scene.cancel(last)), (Taken::Gone, false));
        let ids: Vec<_> = (0..ENTRIES - 1)
            .map(|_| scene.submit(key(1), asked, &[], 5_000))
            .collect();
        let now = scene.now();
        let one_more = Submit {
            key: key(1),
            request: asked,
            intended_us: now,
            attempted_us: now,
            deadline_us: now + 5_000,
            buffer: Box::default(),
        };
        let refused = (scene.driver.submit(one_more, now)).expect_err("the retired entry is gone");
        assert_eq!(refused.cause, Refusal::Busy);
        for id in ids {
            scene.end(id, 60);
            assert_eq!((scene.take(last), scene.cancel(last)), (Taken::Gone, false));
        }
        scene.drain();
    });
}

/// [`an_entry_at_its_last_generation_retires`] for both places an entry is released: the take, and the turn.
#[test]
fn an_entry_at_its_last_generation_retires_with_its_operation() {
    an_entry_at_its_last_generation_retires(false);
    an_entry_at_its_last_generation_retires(true);
}

/// The fixtures' client, as the one client of a scene's driver.
static ONE_CLIENT: std::sync::LazyLock<[ClientConfig; 1]> =
    std::sync::LazyLock::new(|| [client_config(0)]);

/// The configuration of a scene's driver under the fixtures' client, for a case to change a field of.
fn config<'c>() -> DriverConfig<'c> {
    DriverConfig {
        clients: &ONE_CLIENT[..],
        entries: ENTRIES,
        limits: LIMITS,
        slots: &ONE_SLOT[..],
        key_function: slot_zero,
        policy: POLICY,
    }
}

/// What a build of [`refusal_over`] stands on beside its configuration: the receive pool's buffers and its control reserve, the receive ring the link keeps posted, the routes of the shard route table, the count of shards no slot declares whose READYs took a place of that table ahead of the build, the count of boards and sources in the memory where it is not the count of clients, and whether the fill hands every client one nonce.
#[derive(Debug, Clone, Copy)]
struct Stand {
    buffers: u32,
    reserve: u32,
    ring: usize,
    routes: u32,
    taken: u32,
    boards: Option<usize>,
    one_nonce: bool,
}

/// A pool of 65 reserved buffers beside 24 for data, a link with no ring, eight routes of which none is taken, a board for each client, and a nonce of its own for each.
const STAND: Stand = Stand {
    buffers: 65 + 24,
    reserve: 65,
    ring: 0,
    routes: 8,
    taken: 0,
    boards: None,
    one_nonce: false,
};

/// Builds a driver from `config` over a link and memory of its own on `stand`, charged to `budget`, and returns what refused the build, if anything did, with the count of nonces the build drew and the places and the refused frames of the shard route table, `(held(), refused())`, ahead of the build and behind it. A refused build left the budget as it was.
fn refusal_and_table(
    config: DriverConfig<'_>,
    budget: &mut EngineBudget,
    stand: Stand,
) -> (Option<DriverError>, u8, [(usize, u64); 2]) {
    let endpoints = stand.boards.unwrap_or(config.clients.len());
    let (packets, sourcing) = (
        test_arena(stand.buffers, 16384),
        arena(4 * endpoints.max(1) as u32),
    );
    let kind = crate::storage::PoolKind::PacketReceive;
    let receive = PacketPool::new(&packets, kind, stand.reserve).unwrap();
    let mut spare = EngineBudget::new(1 << 20);
    let boards: Vec<Releases> = (0..endpoints)
        .map(|_| Releases::new(SHAPE.request_slots, &mut spare).unwrap())
        .collect();
    let peers = (boards.iter())
        .map(|releases| PeerMemory {
            releases,
            sources: sources(&sourcing, 4, &mut spare).unwrap(),
        })
        .collect();
    let capacity = std::num::NonZeroU32::new(stand.routes).unwrap();
    let routes = Arc::new(ShardRoutes::new(capacity, &mut spare).unwrap());
    // Shards from 21 up, which no slot of a case declares, each bound by a READY ahead of the build.
    for other in 0..stand.taken {
        use super::client::route::tests::{SESSION, tenure};
        let shard = super::ownership::Shard::new(21 + other).expect("a nonzero shard number");
        assert!(routes.ready(shard, tenure(1, 1, 1), Some(SESSION)));
    }
    let table = Arc::clone(&routes);
    let ahead = (table.held(), table.refused());
    let memory = DriverMemory {
        receive: &receive,
        endpoint: SHAPE.validate(packets.config(), 0).unwrap(),
        peers,
        routes,
    };
    let (mut end, _owner_end) = super::link::link(64, 8400);
    end.set_ring(stand.ring);
    let before = *budget;
    let mut drawn = 0;
    let nonce = |nonce: &mut [u8; 16]| {
        drawn += 1;
        fixed(if stand.one_nonce { 0xC0 } else { 0xC0 + drawn })(nonce)
    };
    let built = Driver::new(config, memory, end, &entries()[..1], 1, budget, nonce);
    let refused = built.err();
    if let Some(refused) = refused {
        assert_eq!(*budget, before, "{refused:?} left the budget charged");
    }
    (refused, drawn, [ahead, (table.held(), table.refused())])
}

/// [`refusal_and_table`] without the table's counts.
fn refusal_over(
    config: DriverConfig<'_>,
    budget: &mut EngineBudget,
    stand: Stand,
) -> (Option<DriverError>, u8) {
    let (refused, drawn, _) = refusal_and_table(config, budget, stand);
    (refused, drawn)
}

/// [`refusal_over`] on [`STAND`] for a configuration of one client. A refused build drew a nonce only where the client's own checks were reached.
fn refusal(config: DriverConfig<'_>, budget: &mut EngineBudget) -> Option<DriverError> {
    let (refused, drawn) = refusal_over(config, budget, STAND);
    if let Some(refused) = refused {
        let reached = matches!(refused, DriverError::Client(_));
        assert_eq!(drawn > 0, reached, "{refused:?}");
    }
    refused
}

/// A driver of one client takes one slot that holds endpoint 0 alone, a table of at least one entry and a client batch of at most the engine's 64 INVALIDATED frames. A refused build leaves the budget as it was: for any other slots, for no entry and for a batch of 65, which draw no nonce, for a budget that cannot hold the table, and, one byte short of the whole charge, for the client's own refusal behind its nonce. A batch of 64 builds, and the receive pool reserves 65 buffers, so the driver's refusal alone stands between a batch of 65 and a build. The build's three charges are told apart by the refusals at their boundaries: a budget of one byte is refused for the table's charge, a budget of exactly that charge is refused for the request table's, which equals the endpoint's own account of it, and a budget of exactly the two is refused by the client's first charge with both charged. A build that charged the request table to another budget, or that tested a charge against the budget and did not keep it, fails at the second or the third boundary.
#[test]
fn a_driver_takes_one_slot_of_one_endpoint_and_charges_its_build_or_nothing() {
    let build = |slots: &[Slot<'_>], (capacity, batch): (u32, u32), budget: &mut EngineBudget| {
        let config = DriverConfig {
            clients: &[ClientConfig {
                batch,
                ..client_config(0)
            }],
            entries: capacity,
            slots,
            ..config()
        };
        refusal(config, budget)
    };
    let endpoint: super::memory::ValidEndpointConfig<super::client_namespace::ClientRequest> =
        SHAPE
            .validate(test_arena(65 + 24, 16384).config(), 0)
            .unwrap();
    let mut budget = EngineBudget::new(1 << 24);
    let fits = (ENTRIES, SHAPE.batch);
    let slot = |endpoints| Slot {
        endpoints,
        ..ONE_SLOT[0]
    };
    let other: [&[Slot<'_>]; 5] = [
        &[],
        &[slot(&[])],
        &[slot(&[1])],
        &[slot(&[0, 1])],
        &[slot(&[0]), slot(&[0])],
    ];
    for slots in other {
        assert_eq!(build(slots, fits, &mut budget), Some(DriverError::Slots));
    }
    let one = &ONE_SLOT[..];
    let empty = (0, SHAPE.batch);
    assert_eq!(build(one, empty, &mut budget), Some(DriverError::Entries));
    // The driver's bound on the batch stands at the engine's 64 INVALIDATED frames: 65 is refused ahead of every charge, and 64 builds.
    assert_eq!(
        build(one, (ENTRIES, 65), &mut budget),
        Some(DriverError::Batch),
        "a batch above the engine's inbox of INVALIDATED frames builds"
    );
    let at_bound = build(one, (ENTRIES, 64), &mut EngineBudget::new(1 << 24));
    assert_eq!(at_bound, None, "a batch of the engine's inbox builds");
    assert_eq!(build(one, fits, &mut budget), None, "the build fits");
    let charge = budget.used();
    let short = build(one, fits, &mut EngineBudget::new(charge - 1));
    let unfunded = |refused: ClientError| {
        matches!(
            refused,
            ClientError::Budget(_) | ClientError::Fetch(FetchCoreError::Budget(_))
        )
    };
    assert!(
        matches!(short, Some(DriverError::Client(refused)) if unfunded(refused)),
        "{short:?}"
    );
    let none = build(one, fits, &mut EngineBudget::new(1));
    let Some(DriverError::Budget(table)) = none else {
        panic!("a budget of one byte: {none:?}");
    };
    // EACH CHARGE TOLD APART: the refusal at a budget that holds the table alone names the next charge, the request table's, which the endpoint's own account gives.
    let at_table = build(one, fits, &mut EngineBudget::new(table.requested));
    let Some(DriverError::Budget(requests)) = at_table else {
        panic!("a budget of the table's charge alone: {at_table:?}");
    };
    assert_eq!(
        (requests.used, requests.requested),
        (table.requested, endpoint.charge()),
        "the request table is charged to the build's budget, behind the table"
    );
    // BOTH CHARGES ARE KEPT: at a budget that holds the two alone, the client's first charge, its key ring's, is refused with the two charged.
    let both = table.requested + endpoint.charge();
    let at_both = build(one, fits, &mut EngineBudget::new(both));
    let Some(DriverError::Client(ClientError::Keys(super::auth::KeyError::Budget(first)))) =
        at_both
    else {
        panic!("a budget of the table's and the request table's charges alone: {at_both:?}");
    };
    assert_eq!(
        first.used, both,
        "the client is built on the budget that holds both charges"
    );
}

/// A driver whose client batch stands at the bound of its build, the engine's 64 INVALIDATED frames, loses no acknowledgment of one receive. Sixty-four invalidates of one key, each of its own interval, leave in one turn; the driver then takes no turn while the owner answers each, so all 64 INVALIDATEDs stand on the link. The next turn's one receive takes the 64, and that turn ends every invalidate `Acknowledged`, by the endpoint, with nothing counted late. An engine that kept fewer than 64 would drop the rest of that receive, and their invalidates would have no terminal in that turn.
#[test]
fn a_batch_at_the_inbox_bound_acknowledges_every_invalidate_of_one_receive() {
    let sizes = Sizes {
        batch: 64,
        entries: 64,
        ..SIZES
    };
    scene_sized(0xB64, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let ids: Vec<OperationId> = (0..64)
            .map(|high| {
                let asked = Request::Invalidate { low: 0, high };
                scene.submit(key(1), asked, &[], 400_000)
            })
            .collect();
        scene.round();
        scene.held = true;
        for _ in 0..20 {
            scene.round();
        }
        scene.held = false;
        let tap = scene.net.borrow().pending(0);
        assert_eq!(
            tap, 64,
            "the INVALIDATED of each invalidate stands on the link"
        );
        let (now, received) = (scene.now(), scene.net.borrow().report(0).delivered);
        scene.round();
        let received = scene.net.borrow().report(0).delivered - received;
        assert_eq!(received, 64, "one receive took the 64");
        for id in ids {
            let Taken::Done(terminal) = scene.take(id) else {
                panic!("an INVALIDATED of the one receive acknowledged nothing");
            };
            assert_eq!(
                (terminal.outcome, terminal.endpoint, terminal.decided_us),
                (Outcome::Acknowledged, Some(0), now)
            );
        }
        let late = scene.driver.counters().late_results;
        assert_eq!(late, 0, "each INVALIDATED named its invalidate");
        scene.drain();
    });
}

/// Nine invalidates of one key, each of its own interval and so nine entries of one coverage page, are held by the owner when its one page write begins, and the owner's reply ring holds 8. Every one of the nine ends `Acknowledged`, by the endpoint, and the owner counts no reply dropped: the ring takes eight INVALIDATED at the write's end, and the owner keeps the ninth and sends it once a send made room. The rounds with the coverage set aside run the owner's poll with no cover call, so the nine stand held ahead of the write. An owner that dropped the ninth answer would leave its invalidate, which the driver sends once, to end `Expired` at its deadline.
#[test]
fn nine_invalidates_held_at_one_page_write_are_each_acknowledged_at_a_ring_of_eight() {
    assert_eq!(SIZES.owner.serve.replies, 8, "the fixture's reply ring");
    let sizes = Sizes {
        entries: 9,
        ..SIZES
    };
    scene_sized(0x9A8, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let ids: Vec<OperationId> = (0..9)
            .map(|high| {
                let asked = Request::Invalidate { low: 0, high };
                scene.submit(key(1), asked, &[], 20_000)
            })
            .collect();
        let coverage = scene.coverage.take();
        for _ in 0..3 {
            scene.round();
        }
        let owner = scene.owner.as_ref().expect("the owner stands");
        assert_eq!(owner.held_invalidations(), 9, "held ahead of the write");
        scene.coverage = coverage;
        for id in ids {
            let terminal = scene.end(id, 300);
            assert_eq!(
                (terminal.outcome, terminal.endpoint),
                (Outcome::Acknowledged, Some(0)),
                "an invalidate the owner applied ended without its acknowledgment"
            );
        }
        let owner = scene.owner.as_ref().expect("the owner stands");
        let dropped = owner.serve_report().dropped_replies;
        assert_eq!(dropped, 0, "the owner dropped no reply");
        scene.drain();
    });
}

/// A get the owner refused for size: `Failed` with the too-large status and the owner's endpoint, no object and no byte.
fn refused_for_size(terminal: &Terminal, what: &str) {
    assert_eq!(
        (
            terminal.outcome,
            terminal.status,
            terminal.endpoint,
            terminal.object,
            terminal.bytes()
        ),
        (
            Outcome::Failed,
            Some(Status::TooLarge),
            Some(0),
            None,
            &[][..]
        ),
        "{what}"
    );
}

/// The two byte limits are separate and inclusive, and spare room of one pays for none of the other. The owner's volume holds two objects of one sum: (63, 193) and (64, 192) bytes of metadata and body. A driver whose limits are (63, 193) reads the first exact, at both limits, and the owner refuses it the second, one byte above its metadata limit though one below its body limit; a driver of (64, 192) reads the second exact and is refused the first, one byte above its body limit; a driver of (64, 193) reads both exact, each one byte below one limit. Each refusal is the owner's reply, so it names the endpoint.
#[test]
fn a_get_s_two_limits_are_inclusive_and_the_owner_refuses_an_object_above_either() {
    let stored = [(63, 193), (64, 192)]
        .map(|(metadata, body): (usize, usize)| (metadata, payload(metadata + body, body as u64)));
    let published: Vec<_> = (1..)
        .zip(&stored)
        .map(|(name, (metadata, bytes))| (key(name), *metadata, bytes.as_slice()))
        .collect();
    for (metadata_cap, body_cap) in [(63, 193), (64, 192), (64, 193)] {
        let limits = Limits {
            metadata_cap,
            body_cap,
        };
        let sizes = Sizes { limits, ..SIZES };
        scene_sized(0x11A1, slot_zero, &published, sizes, |mut scene| {
            scene.open(1);
            for (name, metadata, bytes) in &published {
                let body = bytes.len() - metadata;
                let what = format!("({metadata}, {body}) under limits of {limits:?}");
                let id = scene.submit(*name, Request::Get, &[], 40_000);
                let terminal = scene.end(id, 200);
                if *metadata > metadata_cap as usize || body > body_cap as usize {
                    refused_for_size(&terminal, &what);
                    continue;
                }
                let Some(object) = terminal.object else {
                    panic!("{what} is read: {terminal:?}");
                };
                assert_eq!(
                    (
                        terminal.outcome,
                        object.metadata_len as usize,
                        object.body_len as usize
                    ),
                    (Outcome::Complete, *metadata, body),
                    "{what}"
                );
                assert!(terminal.bytes() == *bytes, "{what} reads its exact bytes");
            }
            scene.drain();
        });
    }
}

/// A limit of zero admits only an empty component, and no part of a longer one is returned. A driver whose limits are (3, 0) reads three metadata bytes with no body as `Complete`; the owner refuses it the same three bytes with one body byte for size; and a key the volume does not hold ends `Missing` with the endpoint and no status. A driver whose limits are (0, 4) reads four body bytes with no metadata and is refused one metadata byte with three of body. The volume's own limits are wider, and the objects were published into it apart from the driver.
#[test]
fn a_zero_limit_reads_the_other_component_alone_and_refuses_one_byte_of_its_own() {
    // The limits, the object that fills them, and the object that puts one byte into the component whose limit is zero, each as its metadata and body lengths.
    let rows = [((3, 0), (3, 0), (3, 1)), ((0, 4), (0, 4), (1, 3))];
    for ((metadata_cap, body_cap), fills, one_over) in rows {
        let stored = [fills, one_over]
            .map(|(metadata, body): (usize, usize)| (metadata, payload(metadata + body, 1)));
        let published = [
            (key(1), stored[0].0, stored[0].1.as_slice()),
            (key(2), stored[1].0, stored[1].1.as_slice()),
        ];
        let alone = &stored[0].1;
        let limits = Limits {
            metadata_cap,
            body_cap,
        };
        let sizes = Sizes { limits, ..SIZES };
        scene_sized(0x30, slot_zero, &published, sizes, |mut scene| {
            scene.open(1);
            let [read, refused, absent] = [key(1), key(2), key(3)].map(|key| {
                let id = scene.submit(key, Request::Get, &[], 40_000);
                scene.end(id, 200)
            });
            let object = read.object.expect("a complete get names its object");
            assert_eq!(
                (
                    read.outcome,
                    object.metadata_len,
                    object.body_len,
                    read.bytes()
                ),
                (Outcome::Complete, metadata_cap, body_cap, alone.as_slice()),
                "limits of {limits:?}"
            );
            refused_for_size(&refused, &format!("one byte above the zero of {limits:?}"));
            assert_eq!(
                (
                    absent.outcome,
                    absent.status,
                    absent.endpoint,
                    absent.object
                ),
                (Outcome::Missing, None, Some(0), None),
                "limits of {limits:?}"
            );
            scene.drain();
        });
    }
}

/// The store applies its own limits to a put the driver admitted: a replacement whose body is one byte above the store's body limit, and within the driver's, ends `Failed` with the too-large status and the owner's endpoint, and it replaced nothing: a get then reads the incumbent's exact bytes.
#[test]
fn a_put_above_the_store_s_narrower_limit_is_refused_for_size_and_replaces_nothing() {
    let incumbent = payload(100, 3);
    let published = [(key(1), 0, incumbent.as_slice())];
    let sizes = Sizes {
        store_body: FRAGMENT_LEN as usize,
        ..SIZES
    };
    scene_sized(0x570E, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        let wider = payload(sizes.store_body + 1, 4);
        let put = Request::Put {
            version: CacheVersion(2),
            metadata_len: 0,
            body_len: wider.len() as u32,
            ttl_ms: 60_000,
        };
        let id = scene.submit(key(1), put, &wider, 40_000);
        let refused = scene.end(id, 400);
        assert_eq!(
            (refused.outcome, refused.status, refused.endpoint),
            (Outcome::Failed, Some(Status::TooLarge), Some(0)),
            "the store's size refusal decides the put"
        );
        let id = scene.submit(key(1), Request::Get, &[], 40_000);
        let reread = scene.end(id, 200);
        assert_eq!(reread.outcome, Outcome::Complete);
        assert!(
            reread.bytes() == incumbent.as_slice(),
            "the refused put replaced nothing"
        );
        scene.drain();
    });
}

/// A get of a key behind an upload that stays one fragment short: the producer, a put of two fragments whose wait is `producer_us`, loses its last fragment and its own cancel on the link, so the owner's wait for it ends the fill; the reader, a get of the same key with a wait of `reader_us`, is submitted once the owner holds the fill open. Returns the reader's terminal and its deadline.
fn parked_behind_a_short_producer(producer_us: u64, reader_us: u64) -> (Terminal, u64) {
    let mut read = None;
    scene(0x9A2C, |mut scene| {
        scene.open(1);
        let last = Selector::All(vec![
            Selector::Kind(Kind::PutData),
            Selector::Fragments { first: 1, last: 1 },
        ]);
        let rules = vec![
            Rule::new(last, Effect::Drop),
            Rule::new(Selector::Kind(Kind::PutCancel), Effect::Drop),
        ];
        let chain = Chain::new(rules, &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let sent = payload(2 * FRAGMENT_LEN as usize, 9);
        let put = Request::Put {
            version: CacheVersion(1),
            metadata_len: 0,
            body_len: sent.len() as u32,
            ttl_ms: 60_000,
        };
        let producer = scene.submit(key(1), put, &sent, producer_us);
        // The owner grants the upload and takes its first fragment within these rounds, far inside either wait.
        for _ in 0..20 {
            scene.round();
        }
        let deadline_us = scene.now() + reader_us;
        let reader = scene.submit(key(1), Request::Get, &[], reader_us);
        for _ in 0..20 {
            scene.round();
        }
        assert!(
            matches!(scene.take(reader), Taken::Pending),
            "the get is parked behind the open fill"
        );
        let terminal = scene.end(reader, 2_000);
        let unpublished = scene.end(producer, 2_000);
        assert_ne!(unpublished.outcome, Outcome::Published);
        scene.net.borrow_mut().set_rules(
            Chain::new(Vec::new(), &[], &MANIFEST).expect("a chain within the manifest"),
        );
        scene.drain();
        read = Some((terminal, deadline_us));
    });
    read.expect("the scene ran")
}

/// A get parked behind a fill inherits the failure of the fill's producer: the producer's wait of 40 milliseconds ends the fill one fragment short, and the reader, whose own wait is 30 seconds, ends `Failed` with the timed-out status and the owner's endpoint, far ahead of its deadline, with no object and no byte.
#[test]
fn a_get_parked_behind_a_fill_ends_failed_with_the_producer_s_timeout() {
    let (terminal, deadline_us) = parked_behind_a_short_producer(40_000, 30_000_000);
    assert_eq!(
        (
            terminal.outcome,
            terminal.status,
            terminal.endpoint,
            terminal.object,
            terminal.bytes()
        ),
        (
            Outcome::Failed,
            Some(Status::TimedOut),
            Some(0),
            None,
            &[][..]
        )
    );
    assert!(
        terminal.decided_us < deadline_us / 2,
        "the producer's timeout decided, not the reader's deadline: {terminal:?}"
    );
}

/// A get parked behind a fill whose own deadline comes first ends `Expired` there, with no status, no endpoint, no object and no byte: the reader's wait is 20 milliseconds and the producer's 60.
#[test]
fn a_get_parked_behind_a_fill_expires_at_its_own_deadline_first() {
    let (terminal, deadline_us) = parked_behind_a_short_producer(60_000, 20_000);
    assert_eq!(
        (
            terminal.outcome,
            terminal.status,
            terminal.endpoint,
            terminal.object,
            terminal.bytes()
        ),
        (Outcome::Expired, None, None, None, &[][..])
    );
    assert!(
        terminal.decided_us >= deadline_us && terminal.decided_us <= deadline_us + ROUND_US,
        "the reader's own deadline decided: {terminal:?}"
    );
}

/// A get of a key through the request driver beside a put of that key, also through the driver, whose writes the owner's device holds so that its fill stays open. The get is submitted once the put's PUT READY stands on the link toward the driver or, with `same_turn`, in the turn of the put's submit; `follow` is the owner's follower caps. The writes are released once the get has ended or has stood undecided for forty rounds. Returns the get's outcome and endpoint, whether it had ended by the time the writes were released, with the put still unpublished, whether it returned the put's exact bytes, and the owner's counts of GETs that joined a fill and of parked GETs that a wake took out of the park, into a read or into the wait for a read seat.
fn a_get_beside_its_keys_put(
    follow: super::parked::FollowConfig,
    same_turn: bool,
) -> (Outcome, Option<u32>, bool, bool, (u64, u64)) {
    let sizes = Sizes {
        owner: super::OwnerConfig {
            follow,
            ..FOUR_SLOTS
        },
        ..SIZES
    };
    let mut shown = None;
    scene_sized(0x9A2D, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let sent = payload(2 * FRAGMENT_LEN as usize, 9);
        let put = Request::Put {
            version: CacheVersion(1),
            metadata_len: 0,
            body_len: sent.len() as u32,
            ttl_ms: 60_000,
        };
        let producer = scene.submit(key(1), put, &sent, 30_000_000);
        let early = same_turn.then(|| scene.submit(key(1), Request::Get, &[], 30_000_000));
        let mut seen = Vec::new();
        let ready =
            |seen: &[super::frame::Header]| seen.iter().any(|frame| frame.kind == Kind::PutReady);
        for _ in 0..200 {
            if ready(&seen) {
                break;
            }
            scene.round();
            hold_writes(&scene);
            sent_by_the_owner(&scene, &mut seen);
        }
        assert!(
            ready(&seen),
            "premise: the owner granted the put, and its READY stands toward the driver"
        );
        let reader = early.unwrap_or_else(|| scene.submit(key(1), Request::Get, &[], 30_000_000));
        let mut ended = None;
        for _ in 0..40 {
            scene.round();
            hold_writes(&scene);
            if let Taken::Done(terminal) = scene.take(reader) {
                ended = Some(terminal);
                break;
            }
        }
        let ended_before_release = ended.is_some();
        let open = matches!(scene.take(producer), Taken::Pending);
        let writes = pending_writes(&scene).len();
        assert!(
            open && (ended_before_release || writes > 0),
            "premise: the put has not published, and where the get stands undecided the device holds the put's writes, so its fill stands open: follow {follow:?}, same turn {same_turn}, put pending {open}, get ended {ended_before_release}, {writes} writes held"
        );
        let owner = scene.owner.as_ref().expect("an owner stands");
        let waits = u64::from(!ended_before_release);
        let joined = owner.report().parked;
        assert_eq!(
            (u64::from(owner.parked_count()), joined.joined, joined.woke),
            (waits, waits, 0),
            "ahead of the writes' release a get that stands undecided is parked behind the put's open fill, with one join counted and no wake, and a get that has ended joined none: follow {follow:?}, same turn {same_turn}"
        );
        release_writes(&scene);
        let terminal = ended.unwrap_or_else(|| scene.end(reader, 2_000));
        let published = scene.end(producer, 2_000);
        assert_eq!(
            published.outcome,
            Outcome::Published,
            "premise: the put publishes once the device returns its writes"
        );
        let parked = (scene.owner.as_ref())
            .expect("an owner stands")
            .report()
            .parked;
        let exact = terminal.bytes() == sent.as_slice();
        shown = Some((
            terminal.outcome,
            terminal.endpoint,
            ended_before_release,
            exact,
            (parked.joined, parked.woke),
        ));
        scene.drain();
    });
    shown.expect("the scene ran")
}

/// A get submitted through the request driver behind its key's put's READY joins the put's fill and reads what the put publishes: it stands undecided while the device holds the put's writes, parked behind the put's open fill with its join counted and no wake, and then ends `Complete` by the owner, with the put's exact bytes, and the owner counts one join and one wake. Two controls stand beside it. Under an owner with joins off the same get ends `Missing` while the fill is open, with no join. And a get submitted in the turn of the put's submit, under the owner with joins on, ends `Missing` with no join as well: its lookup runs at the owner before the put's fill is joinable. The row reads that outcome and the owner's counts, and not the order in which the two operations' first frames leave the driver.
#[test]
fn a_get_submitted_behind_its_keys_ready_reads_the_exact_bytes_with_one_join_and_one_wake() {
    use super::parked::FollowConfig;
    let rows = [
        (FOUR_SLOTS.follow, false),
        (FollowConfig::OFF, false),
        (FOUR_SLOTS.follow, true),
    ];
    assert_eq!(
        rows.map(|(follow, same_turn)| a_get_beside_its_keys_put(follow, same_turn)),
        [
            (Outcome::Complete, Some(0), false, true, (1, 1)),
            (Outcome::Missing, Some(0), true, false, (0, 0)),
            (Outcome::Missing, Some(0), true, false, (0, 0)),
        ],
        "the get's outcome and endpoint, whether it had ended ahead of the writes' release, whether it returned the put's exact bytes, and the owner's joins and wakes: behind the READY with joins on, behind the READY with joins off, and in the put's own turn with joins on"
    );
}

/// The sizes of the scene whose owner runs under [`WIDE_OWNER`]: its one principal runs the owner's whole PUT cap of 32, the table holds each of those PUTs, one get and one entry more, and an object's body is two fragments at the most, so the storage's 512 units hold 32 objects in flight beside its headroom.
const WIDE: Sizes = Sizes {
    entries: WIDE_OWNER.put.puts + 2,
    limits: Limits {
        metadata_cap: 64,
        body_cap: 2 * FRAGMENT_LEN,
    },
    store_body: 2 * FRAGMENT_LEN as usize,
    owner: WIDE_OWNER,
    ..SIZES
};

/// The writes the owner's device holds pending, read from the device's own commands: a write stays in reach however many events the device's bounded log has dropped since its submission. A completion that is posted and waits for its pick is no longer pending and is left out.
fn pending_writes(scene: &Scene<'_, '_>) -> Vec<crate::storage::CommandToken> {
    (scene.control.held().into_iter())
        .filter(|command| {
            !command.posted && matches!(command.operation, crate::storage::Operation::Write)
        })
        .map(|command| command.token)
        .collect()
}

/// Holds every write the owner's device has pending, so no fill of the scene lands its bytes and no PUT publishes until [`release_writes`]. A write the device already delivered is no longer pending and takes no hold.
fn hold_writes(scene: &Scene<'_, '_>) {
    for token in pending_writes(scene) {
        let _ = scene.control.try_hold(token);
    }
}

fn release_writes(scene: &Scene<'_, '_>) {
    for token in pending_writes(scene) {
        scene.control.release(token);
    }
}

/// The owner's live PUT records.
fn live_puts(scene: &Scene<'_, '_>) -> u32 {
    let owner = scene.owner.as_ref().expect("an owner stands");
    owner.put_occupancy().live
}

/// Through the driver, one client holds 32 PUTs in flight under the owner's table of 40 with a PUT cap of 32 for its one principal. The device holds each PUT's writes, so all 32 stay live at the owner while the driver offers a get of a key published before the owner started: the get completes with the object's bytes beside the 32 live PUTs. Once the writes are released each PUT publishes. No PUT and no get meets request pressure, and the owner's peak of live PUTs reads 32.
#[test]
fn one_client_holds_thirty_two_puts_in_flight_while_a_get_completes_and_each_put_publishes() {
    let stored = payload(FRAGMENT_LEN as usize + 500, 77);
    let width = WIDE_OWNER.put.puts;
    let published = [(key(200), 4, stored.as_slice())];
    scene_sized(0x5EED_0E32, slot_zero, &published, WIDE, |mut scene| {
        scene.open(1);
        let objects: Vec<Vec<u8>> = (0..u64::from(width))
            .map(|n| payload(FRAGMENT_LEN as usize + 100, n))
            .collect();
        let puts: Vec<OperationId> = (objects.iter().zip(1u8..))
            .map(|(object, name)| {
                let request = Request::Put {
                    version: CacheVersion(1),
                    metadata_len: 4,
                    body_len: object.len() as u32 - 4,
                    ttl_ms: 60_000,
                };
                scene.submit(key(name), request, object, 30_000_000)
            })
            .collect();
        for _ in 0..5_000 {
            if live_puts(&scene) == width {
                break;
            }
            scene.round();
            hold_writes(&scene);
        }
        assert_eq!(live_puts(&scene), width, "every PUT is live at the owner");

        let get = scene.submit(key(200), Request::Get, &[], 30_000_000);
        let mut answered = None;
        for _ in 0..5_000 {
            scene.round();
            hold_writes(&scene);
            if let Taken::Done(terminal) = scene.take(get) {
                answered = Some(terminal);
                break;
            }
        }
        let answered = answered.expect("the get ends beside the live PUTs");
        assert_eq!(
            (answered.outcome, answered.status, answered.endpoint),
            (Outcome::Complete, None, Some(0))
        );
        assert!(
            answered.bytes() == stored.as_slice(),
            "the get returned other bytes than the object's"
        );
        assert_eq!(
            live_puts(&scene),
            width,
            "the get completed while all 32 PUTs were in flight"
        );
        for &put in &puts {
            assert_eq!(scene.take(put), Taken::Pending, "no PUT ended while held");
        }

        release_writes(&scene);
        for &put in &puts {
            let terminal = scene.end(put, 50_000);
            assert_eq!(
                (terminal.outcome, terminal.status, terminal.endpoint),
                (Outcome::Published, None, Some(0)),
                "each PUT publishes"
            );
        }
        let owner = scene.owner.as_ref().expect("an owner stands");
        let (put, serve) = (owner.put_report(), owner.serve_report());
        assert_eq!(put.live_peak, width, "the owner's peak of live PUTs");
        let read_ops =
            serve.refused_of(Status::ReadOpsPressure) + serve.errors_of(Status::ReadOpsPressure);
        assert_eq!(
            (
                put.refused_live,
                serve.refused_of(Status::RequestPressure),
                serve.errors_of(Status::RequestPressure),
                read_ops,
            ),
            (0, 0, 0, 0),
            "no PUT and no get met request pressure or a volume out of read records"
        );
        assert_eq!(scene.begins.len(), width as usize, "one BEGIN a PUT");
        // Each key reads back as its own object, one get at a time behind the counts above: a PUT that published under another key, or with another PUT's bytes, ends here.
        for (object, name) in objects.iter().zip(1u8..) {
            let get = scene.submit(key(name), Request::Get, &[], 30_000_000);
            let read = scene.end(get, 50_000);
            assert_eq!(
                (read.outcome, read.status),
                (Outcome::Complete, None),
                "key {name} reads back"
            );
            assert!(
                read.bytes() == object.as_slice(),
                "key {name} read back other bytes than its object's"
            );
        }
        scene.drain();
    });
}

#[test]
fn of_twenty_puts_that_waited_for_runs_a_pass_grants_the_twelve_the_journal_has_room_for() {
    const WAITERS: usize = 20;
    const ROOM: u64 = 12;
    let sizes = Sizes {
        shape: Some(Shape {
            units: 512,
            slots: 256,
        }),
        ..WIDE
    };
    scene_sized(0x5EED_0E33, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        open_log_to(&scene, 64);
        let room =
            (scene.storage).with_suffix(|log| (log.admits_puts(ROOM), log.admits_puts(ROOM + 1)));
        assert_eq!(
            room,
            Ok((true, false)),
            "premise: the log's reserved end holds twelve records of the widest body"
        );
        let objects: Vec<Vec<u8>> = (0..WAITERS as u64)
            .map(|n| payload(FRAGMENT_LEN as usize + 100, n))
            .collect();
        let storage = scene.storage;
        let mut pins = Vec::new();
        let full = loop {
            let mut budget = crate::storage::WorkBudget::new(1 << 20);
            match storage.reserve(Some(4), Some(FRAGMENT_LEN as usize + 96), &mut budget) {
                Ok(pin) => pins.push(pin),
                Err(full) => break full,
            }
        };
        assert!(
            pins.len() > WAITERS,
            "premise: {} reservations of an object's size fill the volume, which then refuses {full:?}",
            pins.len()
        );
        let puts: Vec<OperationId> = (objects.iter().zip(1u8..))
            .map(|(object, name)| {
                let request = Request::Put {
                    version: CacheVersion(1),
                    metadata_len: 4,
                    body_len: object.len() as u32 - 4,
                    ttl_ms: 60_000,
                };
                scene.submit(key(name), request, object, 30_000_000)
            })
            .collect();
        let report = |scene: &Scene<'_, '_>| {
            let owner = scene.owner.as_ref().expect("an owner stands");
            owner.put_report()
        };
        for _ in 0..5_000 {
            if report(&scene).run_waiters as usize == WAITERS {
                break;
            }
            scene.round();
        }
        let waiting = report(&scene);
        assert_eq!(
            (
                waiting.run_waiters as usize,
                live_puts(&scene) as usize,
                waiting.journal_waits
            ),
            (WAITERS, WAITERS, 0),
            "premise: each PUT waits for a run, and none for the journal: {waiting:?}"
        );
        for pin in pins.drain(..WAITERS) {
            pin.cancel().expect("a reservation returns its units");
        }
        let mut seen = Vec::new();
        for _ in 0..300 {
            scene.round();
            hold_writes(&scene);
            sent_by_the_owner(&scene, &mut seen);
        }
        let granted: BTreeSet<u64> = (seen.iter())
            .filter(|frame| frame.kind == Kind::PutReady)
            .map(|frame| frame.request)
            .collect();
        let held = report(&scene);
        assert_eq!(
            (
                granted.len() as u64,
                u64::from(held.run_waiters),
                live_puts(&scene) as usize
            ),
            (ROOM, WAITERS as u64 - ROOM, WAITERS),
            "the runs came back for all twenty, and the pass grants the twelve whose records the journal has \
             room for while the eight behind them wait on with no byte asked; the wrong form grants all \
             twenty: {held:?}"
        );
        release_writes(&scene);
        for &put in &puts {
            let terminal = scene.end(put, 50_000);
            assert_eq!(
                (terminal.outcome, terminal.status, terminal.endpoint),
                (Outcome::Published, None, Some(0)),
                "each PUT publishes: a waiter is granted once the puts ahead of it have published"
            );
        }
        let ended = report(&scene);
        assert_eq!(
            (
                ended.published - waiting.published,
                ended.failed_publish,
                ended.refused_journal
            ),
            (WAITERS as u64, 0, 0),
            "no PUT sent a byte to a publication the log refused: {ended:?}"
        );
        drop(pins);
        scene.drain();
    });
}

/// Adds to `seen` the header of each frame that stands on the link toward the driver, and fails where a datagram there has no header that parses, so a note that is missing means that no frame stood there. What the owner sends in a round is in flight toward the driver until the next round's turn, so a call behind each round notes every frame the owner sent, and a frame that stands on the link for several rounds is noted once a round.
fn sent_by_the_owner(scene: &Scene<'_, '_>, seen: &mut Vec<super::frame::Header>) {
    scene.net.borrow_mut().retain(0, |bytes| {
        let header = Message::decode(0, 0, 0, bytes).header;
        seen.push(
            header.expect("each datagram that stands toward the driver has a header that parses"),
        );
        true
    });
}

/// [`Scene::end`], with the frames that stand toward the driver behind each round on the way added to `seen`.
fn end_noting(
    scene: &mut Scene<'_, '_>,
    id: OperationId,
    rounds: u64,
    seen: &mut Vec<super::frame::Header>,
) -> Terminal {
    for _ in 0..rounds {
        scene.round();
        sent_by_the_owner(scene, seen);
        if let Taken::Done(terminal) = scene.take(id) {
            return terminal;
        }
    }
    panic!("the operation ends within {rounds} rounds");
}

/// [`end_noting`], which returns beside the terminal the header of each frame that the link delivered to the driver no later than the turn that wrote the terminal. The frames that stand toward the driver ahead of a round are the ones that round's turn receives, which the link's own count of the datagrams it delivered there holds each round to. [`Scene::end_seeing`] holds the same observation in lines of its own, under the same limits on the scene, so a change to one is a change to the other. A frame that `seen` holds behind the last round and the returned list does not stood in flight behind that turn, and decided nothing of the terminal.
fn end_noting_received(
    scene: &mut Scene<'_, '_>,
    id: OperationId,
    rounds: u64,
    seen: &mut Vec<super::frame::Header>,
) -> (Terminal, Vec<super::frame::Header>) {
    let mut received = Vec::new();
    for _ in 0..rounds {
        let mut standing = Vec::new();
        sent_by_the_owner(scene, &mut standing);
        let before = scene.net.borrow().report(0).delivered;
        scene.round();
        let taken = scene.net.borrow().report(0).delivered - before;
        assert_eq!(
            taken,
            standing.len() as u64,
            "the round's turn received the datagrams that stood toward the driver, and no other"
        );
        received.extend(standing);
        sent_by_the_owner(scene, seen);
        if let Taken::Done(terminal) = scene.take(id) {
            return (terminal, received);
        }
    }
    panic!("the operation ends within {rounds} rounds");
}

/// The fewest rounds whose last one polls strictly behind the deadline of an operation submitted at the first of them with a wait of `wait_us`. The first round polls at the submit and each later one [`ROUND_US`] behind the one before it, so the last of `wait_us / ROUND_US + 1` rounds polls at the deadline or ahead of it, and one round more polls behind it.
fn rounds_past(wait_us: u64) -> u64 {
    wait_us / ROUND_US + 2
}

/// Requires of `rounds`, the bound of a wait that begins with the scene's next round, that the last round it allows polls strictly behind `deadline_us`, and returns the bound. It gives a horizon and nothing else: where the operation is still pending at its deadline, the wait runs on past that deadline.
fn reaching_past(scene: &Scene<'_, '_>, deadline_us: u64, rounds: u64) -> u64 {
    let last_us = scene.now() + rounds.saturating_sub(1) * ROUND_US;
    assert!(
        rounds > 0 && last_us > deadline_us,
        "the last of {rounds} rounds, at {last_us}, polls behind the deadline at {deadline_us}"
    );
    rounds
}

/// Lays on the owner's log the hold that a capture pass in flight lays on a log nothing else required, which leaves the log required with its admission closed, and requires both readings of the log behind the call. A warm install leaves a log as the hold does, required and unopened, from the tenure's first service to the end of its open: a fill's publication and a resident's removal read the one flag, `SuffixLog::required`.
fn hold_log(scene: &Scene<'_, '_>) {
    let read = (scene.storage).with_suffix(|log| {
        log.hold(true);
        (log.required(), log.is_open())
    });
    assert_eq!(
        read,
        Ok((true, false)),
        "under the hold the log is required and closed"
    );
}

/// Lifts the hold and opens the owner's log by the storage's own call, the one that ends a tenure's open: under the owner's own shard and session, over a suffix of its own, and with limits under which no flush comes due inside a scene, so each record a case writes behind the call stands in the log's open block and no block is sealed or written. Requires behind the call that the log opened and reads required and open.
fn open_log(scene: &Scene<'_, '_>) {
    open_log_to(scene, 16);
}

fn open_log_to(scene: &Scene<'_, '_>, end: u64) {
    use crate::failover::records::Suffix;
    use crate::storage::checkpoint::SuffixLimits;
    let owner = scene.owner.as_ref().expect("the scene's owner stands");
    let tenure = owner.tenure();
    let identity = (crate::storage::Crc32c::detect(), tenure.shard());
    let own = Suffix {
        session: tenure.get(),
        start: 0,
        certified: 0,
        end,
    };
    let limits = SuffixLimits {
        flush_ns: u32::MAX,
        queue_blocks: 8,
        oldest_ns: 1 << 41,
        uncertified: end,
        rest_ns: 50_000_000,
    };
    let layout = crate::failover::records::Layout {
        units: (4 * end).max(64),
        ..crate::failover::sim::layout()
    };
    let read = (scene.storage).with_suffix(|log| {
        log.hold(false);
        let opened = log.open(identity, (limits, &layout), own, 0);
        (opened, log.required(), log.is_open())
    });
    assert_eq!(
        read,
        Ok((true, true, true)),
        "behind the lift the log is open under the owner's tenure, and required"
    );
}

/// The datagrams and the packed frames the owner dropped as declined so far, by its own report. An INVALIDATE that the owner took from the link and refused counts here once.
fn declined_by_the_owner(scene: &Scene<'_, '_>) -> u64 {
    let owner = scene.owner.as_ref().expect("the scene's owner stands");
    let (report, declined) = (owner.report(), super::DropReason::Declined as usize);
    report.dropped_by[declined] + report.packed_dropped_by[declined]
}

/// The publications the owner's PUT core refused so far, by its own report.
fn refused_publications(scene: &Scene<'_, '_>) -> u64 {
    let owner = scene.owner.as_ref().expect("the scene's owner stands");
    owner.put_report().failed_publish
}

fn journal_refusals(scene: &Scene<'_, '_>) -> u64 {
    let owner = scene.owner.as_ref().expect("the scene's owner stands");
    owner.put_report().refused_journal
}

#[test]
fn an_invalidate_the_owner_cannot_record_gets_no_answer_and_ends_at_its_deadline() {
    let stored = payload(100, 8);
    scene_with(0x34A, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
        scene.open(1);
        open_log(&scene);
        (scene.storage.with_suffix(|log| log.close())).expect("the capture mutex is free");
        let asked = Request::Invalidate { low: 0, high: 9 };
        let submitted_us = scene.now();
        let declined = declined_by_the_owner(&scene);
        let first = scene.submit(key(1), asked, &[], 20_000);
        let mut seen = Vec::new();
        for _ in 0..30 {
            scene.round();
            sent_by_the_owner(&scene, &mut seen);
        }
        assert!(
            matches!(scene.take(first), Taken::Pending),
            "the invalidate has no terminal ahead of its deadline"
        );
        assert_eq!(
            (
                declined_by_the_owner(&scene) - declined,
                scene.driver.admitted_us(first)
            ),
            (1, Some(submitted_us)),
            "the INVALIDATE left in the turn of its submit, and the owner dropped it as declined"
        );
        assert!(
            seen.iter().all(|frame| frame.key != key(1)),
            "no frame of the owner names the key"
        );
        let got = scene.submit(key(1), Request::Get, &[], 10_000);
        // Rounds past the get's own deadline, so an owner that never answers it fails the assertion below and not the bound.
        let hit = end_noting(&mut scene, got, 150, &mut seen);
        assert_eq!(
            (hit.outcome, hit.bytes() == &stored[..]),
            (Outcome::Complete, true),
            "the named key is a hit"
        );
        let ended = end_noting(&mut scene, first, 300, &mut seen);
        assert_eq!(
            (ended.outcome, ended.endpoint, ended.decided_us),
            (Outcome::Expired, None, submitted_us + 20_000),
            "only the deadline ends an invalidate the owner declined"
        );
        let answers = (seen.iter())
            .filter(|frame| matches!(frame.kind, Kind::Invalidated | Kind::Error | Kind::PutError))
            .count();
        assert_eq!(
            answers, 0,
            "the owner answered no INVALIDATE up to that turn, with an INVALIDATED or with an error"
        );
        scene.drain();
    });
}

#[test]
fn an_invalidate_the_owner_holds_for_the_log_s_open_expires_at_its_deadline_and_its_resend_is_acknowledged_behind_the_open()
 {
    let stored = payload(100, 8);
    scene_with(0x34A, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
        scene.open(1);
        hold_log(&scene);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let submitted_us = scene.now();
        let declined = declined_by_the_owner(&scene);
        let first = scene.submit(key(1), asked, &[], 20_000);
        let behind = scene.submit(key(1), asked, &[], 60_000);
        let mut seen = Vec::new();
        let got = scene.submit(key(1), Request::Get, &[], 10_000);
        let hit = end_noting(&mut scene, got, 150, &mut seen);
        assert_eq!(
            (hit.outcome, hit.bytes() == &stored[..]),
            (Outcome::Complete, true),
            "the key is a hit while its removal waits"
        );
        let ended = end_noting(&mut scene, first, 300, &mut seen);
        assert_eq!(
            (ended.outcome, ended.endpoint, ended.decided_us),
            (Outcome::Expired, None, submitted_us + 20_000),
            "the caller's deadline ends its wait"
        );
        for _ in 0..30 {
            scene.round();
            sent_by_the_owner(&scene, &mut seen);
        }
        let waiting = |scene: &Scene<'_, '_>| {
            (scene.owner.as_ref()).map(|owner| owner.unremoved_invalidations())
        };
        assert_eq!(
            (
                scene.driver.admitted_us(behind),
                waiting(&scene),
                declined_by_the_owner(&scene) - declined,
                seen.iter().any(|frame| frame.kind == Kind::Invalidated)
            ),
            (Some(ended.decided_us), Some(1), 0, false),
            "the second INVALIDATE leaves in the turn that ends the first and joins the pair the owner holds"
        );
        open_log(&scene);
        let later = scene.end(behind, 500);
        assert_eq!(later.outcome, Outcome::Acknowledged);
        let recorded = (scene.storage).with_suffix(|log| log.next_seq());
        assert_eq!((recorded, waiting(&scene)), (Ok(1), Some(0)));
        let gone = scene.submit(key(1), Request::Get, &[], 10_000);
        assert_eq!(
            scene.end(gone, 150).outcome,
            Outcome::Missing,
            "a get behind the acknowledgment reads no removed object"
        );
        scene.drain();
    });
}

#[test]
fn a_put_begun_while_the_log_is_required_and_closed_ends_contended_ahead_of_its_grant() {
    let (put, sent) = sessions::put_of(20_000, 4);
    let waiting = super::PutConfig {
        run_wait_us: 60_000,
        ..OWNER.put
    };
    let sizes = Sizes {
        owner: super::OwnerConfig {
            put: waiting,
            ..OWNER
        },
        ..SIZES
    };
    // The wait of each put of the first scene, the two puts whose replies reach the driver. The bound of each wait allows rounds past its put's deadline, which `reaching_past` requires, so a put that is still pending at its deadline shows its end. The case requires of each terminal that the owner's reply decides that it was decided ahead of that deadline, and that it is taken no later than a round of its own, counted from the submit: the 800th for the refusal, which is the last that polls ahead of the deadline, and the 700th for the publication.
    let wait_us = 80_000;
    // The wait of the put of the two scenes behind the first, which the owner refuses as it refuses the first scene's: a whole count of rounds, so a round polls at its deadline.
    let short_us = 30_000;
    scene_sized(0x34B, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        hold_log(&scene);
        let waits = journal_refusals(&scene);
        let refusals = refused_publications(&scene);
        let deadline_us = scene.now() + wait_us;
        let began = scene.turn;
        let refused = scene.submit(key(2), put, &sent, wait_us);
        let rounds = reaching_past(&scene, deadline_us, rounds_past(wait_us));
        let mut seen = Vec::new();
        let (terminal, received) = end_noting_received(&mut scene, refused, rounds, &mut seen);
        assert_eq!(
            (terminal.outcome, terminal.status, terminal.endpoint),
            (Outcome::Failed, Some(Status::Contended), Some(0)),
            "a log that its tenure requires and that never opened reads as a volume starting up"
        );
        assert!(
            terminal.decided_us < deadline_us,
            "the owner's refusal ends the put ahead of its deadline at {deadline_us}: {terminal:?}"
        );
        let taken = scene.turn - began;
        assert!(
            taken <= 800,
            "the refusal is taken within 800 rounds of the put's submit, and was taken in round {taken}: {terminal:?}"
        );
        assert_eq!(
            (
                journal_refusals(&scene) - waits,
                refused_publications(&scene) - refusals
            ),
            (1, 0),
            "the owner ended the put for want of journal room and refused no publication"
        );
        let request = scene.begins.first().copied();
        assert_eq!(scene.begins.len(), 1, "the driver began one put");
        let of_put =
            |frame: &super::frame::Header| (Some(frame.request), frame.key) == (request, key(2));
        let at = |kind: Kind| (seen.iter()).position(|frame| frame.kind == kind && of_put(frame));
        let (ready, ack, error) = (at(Kind::PutReady), at(Kind::PutAck), at(Kind::PutError));
        let shown: Vec<_> = (seen.iter())
            .map(|note| (note.kind, note.status, note.total, note.index, note.count))
            .collect();
        assert_eq!(
            (ready, ack),
            (None, None),
            "the owner granted the put no byte, so no PUT READY and no PUT ACK names it: {shown:?}"
        );
        assert!(
            error.is_some_and(|error| seen[..error].iter().all(|frame| frame.status == 0)),
            "no frame ahead of the refusal carries a status: {shown:?}"
        );
        assert_eq!(
            error.map(|at| seen[at].status),
            Some(Status::Contended as u16),
            "the refusal on the wire"
        );
        // The notes above hold each frame that stood toward the driver behind a round, the one behind the terminal's round among them, which no turn had received. The refusal that decided the terminal is one the link delivered.
        let delivered: Vec<_> = (received.iter())
            .filter(|frame| frame.kind == Kind::PutError)
            .map(|frame| (frame.status, Some(frame.request), frame.key))
            .collect();
        assert_eq!(
            delivered,
            [(Status::Contended as u16, request, key(2))],
            "the link delivered one PUT ERROR to the driver no later than the turn that wrote the terminal, the put's refusal: {shown:?}"
        );
        open_log(&scene);
        let absent = scene.submit(key(2), Request::Get, &[], 10_000);
        // Rounds past this get's own deadline too, so an owner that never answers it fails the assertion below and not the bound.
        let missed = scene.end(absent, 150);
        assert_eq!(
            (missed.outcome, missed.endpoint),
            (Outcome::Missing, Some(0)),
            "the refused put left no object under its key"
        );
        let deadline_us = scene.now() + wait_us;
        let began = scene.turn;
        let published = scene.submit(key(3), put, &sent, wait_us);
        let rounds = reaching_past(&scene, deadline_us, rounds_past(wait_us));
        let terminal = scene.end(published, rounds);
        assert_eq!(
            (terminal.outcome, terminal.decided_us < deadline_us),
            (Outcome::Published, true),
            "the open log publishes the put ahead of its deadline at {deadline_us}: {terminal:?}"
        );
        let taken = scene.turn - began;
        assert!(
            taken <= 700,
            "the publication is taken within 700 rounds of the put's submit, and was taken in round {taken}: {terminal:?}"
        );
        let recorded = (scene.storage).with_suffix(|log| log.next_seq());
        assert!(
            matches!(recorded, Ok(records) if records > 0),
            "the open log took the publication's record: {recorded:?}"
        );
        scene.drain();
    });
    // The short fixture, run twice, each run in a scene of its own built as the first: under the hold, one put of the short wait, which the owner refuses ahead of that put's deadline. Where `lost`, each PUT ERROR that stands toward the driver behind a round is dropped there and noted with that round's time, so the refusal never reaches the driver and no reply ends the put, and the take behind each round notes the last round that left the put pending and the round that gave its terminal. Each run requires of its put the owner's counts and the look at the wire that the first scene requires of its refused put, and returns the refusals of its put: the ones the driver's turns received, or the ones the link lost.
    let short = |lost: bool| {
        let mut refusals = Vec::new();
        scene_sized(0x34B, slot_zero, &[], sizes, |mut scene| {
            scene.open(1);
            hold_log(&scene);
            let waits = journal_refusals(&scene);
            let unpublished = refused_publications(&scene);
            let deadline_us = scene.now() + short_us;
            let pending = scene.submit(key(4), put, &sent, short_us);
            let rounds = reaching_past(&scene, deadline_us, rounds_past(short_us));
            let mut seen = Vec::new();
            let mut dropped = Vec::new();
            let mut pending_us = None;
            let ended = if lost {
                (0..rounds).find_map(|_| {
                    let round_us = scene.now();
                    scene.round();
                    sent_by_the_owner(&scene, &mut seen);
                    scene.net.borrow_mut().retain(0, |bytes| {
                        let header = Message::decode(0, 0, 0, bytes).header;
                        let refusal = header.filter(|header| header.kind == Kind::PutError);
                        dropped.extend(refusal.map(|header| (round_us, header)));
                        refusal.is_none()
                    });
                    match scene.take(pending) {
                        Taken::Done(terminal) => Some((round_us, terminal)),
                        Taken::Pending => {
                            pending_us = Some(round_us);
                            None
                        }
                        Taken::Gone => {
                            panic!("the put's handle names it until its terminal is taken")
                        }
                    }
                })
            } else {
                let (terminal, received) =
                    end_noting_received(&mut scene, pending, rounds, &mut seen);
                let errors = received.into_iter();
                refusals.extend(errors.filter(|frame| frame.kind == Kind::PutError));
                Some((scene.now() - ROUND_US, terminal))
            };
            let (taken_us, terminal) = ended.expect("the put ends within its rounds");
            assert_eq!(
                (
                    journal_refusals(&scene) - waits,
                    refused_publications(&scene) - unpublished
                ),
                (1, 0),
                "the owner ended the put for want of journal room and refused no publication"
            );
            let request = scene.begins.first().copied();
            assert_eq!(scene.begins.len(), 1, "the driver began one put");
            let of_put = |frame: &super::frame::Header| {
                (Some(frame.request), frame.key) == (request, key(4))
            };
            let granted: Vec<_> = (seen.iter())
                .filter(|frame| matches!(frame.kind, Kind::PutReady | Kind::PutAck))
                .filter(|frame| of_put(frame))
                .map(|note| (note.kind, note.status, note.total, note.index, note.count))
                .collect();
            assert!(
                granted.is_empty(),
                "the owner granted the put no byte, so no PUT READY and no PUT ACK names it: {granted:?}"
            );
            let refusal = (Status::Contended as u16, request, key(4));
            let named = |frame: &super::frame::Header| {
                (frame.status, Some(frame.request), frame.key) == refusal
            };
            if lost {
                // The driver's turn one round behind a frame's round is the one that would have received it.
                let in_time = |round_us: u64| round_us + ROUND_US < deadline_us;
                assert!(
                    dropped.first().is_some_and(|first| in_time(first.0))
                        && dropped.iter().all(|(_, frame)| named(frame)),
                    "the owner refused the put as Contended in time for a turn ahead of its deadline at {deadline_us}, and the link dropped each such PUT ERROR of the put's request and key and no other frame: {dropped:?}"
                );
                assert_eq!(
                    (pending_us, taken_us, terminal.decided_us),
                    (Some(deadline_us - ROUND_US), deadline_us, deadline_us),
                    "the put is still pending behind the last round ahead of its deadline at {deadline_us}, and the turn at that deadline ends it and gives its terminal: {terminal:?}"
                );
                assert_eq!(
                    (
                        terminal.outcome,
                        terminal.admitted_us.is_some(),
                        terminal.status,
                        terminal.endpoint
                    ),
                    (Outcome::Expired, true, None, None),
                    "an admitted put that is still pending at its deadline ends expired, by no endpoint and with no status of the wire: {terminal:?}"
                );
                refusals.extend(dropped.iter().map(|(_, frame)| *frame));
            } else {
                assert_eq!(
                    (terminal.outcome, terminal.status, terminal.endpoint),
                    (Outcome::Failed, Some(Status::Contended), Some(0)),
                    "the refusal that the link delivers ends the put: {terminal:?}"
                );
                assert!(
                    terminal.decided_us < deadline_us && taken_us < deadline_us,
                    "the owner's refusal ends the put ahead of its deadline at {deadline_us}: {terminal:?}"
                );
                assert!(
                    refusals.len() == 1 && refusals.iter().all(named),
                    "the link delivered one PUT ERROR to the driver no later than the turn that wrote the terminal, the put's refusal: {refusals:?}"
                );
            }
            scene.drain();
        });
        refusals
    };
    let (delivered, lost) = (short(false), short(true));
    assert_eq!(
        lost.first(),
        delivered.first(),
        "the first refusal that the link lost is, field for field, the refusal that ended the put where the link delivered it"
    );
}
