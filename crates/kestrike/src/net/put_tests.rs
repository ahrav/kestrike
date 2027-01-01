use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use crate::sim::round::{Act, Actor, afresh, push_each, round};
use crate::storage::device::sim::{Event, Fault, Unwind};
use crate::storage::owner_fixture::write_tokens;
use crate::storage::owner_fixture::{
    BODY_CAP, Device, FIXTURE, INTERPOSE_BEFORE_REVALIDATION, PUTS, SimControl, SimDisk,
    TestPlatform, arena, cut_next_publication, publish, sequence_storage_with_metadata, set_clock,
    storage, storage_for_puts, storage_leasing, storage_marked, storage_watched,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::volume_fixture::{BUFFER, arena_classed};
use crate::storage::{
    AttachShape, BufferArena, CommandToken, Crc32c, DeviceStatus, EngineBudget, LENT, PoolKind,
    PoolSpec, PutClass, RawPartition, RefusalReason, SMALL_EXTENT, Storage, SubmitRefusal,
    VolumeWatermarks, WorkBudget,
};

use super::auth::{KeyEntry, KeyRing};
use super::client::route::ShardRoutes;
use super::client::{Client, ClientConfig, SessionState};
use super::datagram::{HEADER_LEN, MAX_DATAGRAM, PeerId};
use super::driver::{
    Driver, DriverConfig, DriverMemory, KeyFunction, Limits, PeerMemory, SessionPolicy, Slot,
    routes_needed,
};
use super::fetch::Releases;
use super::frame::{
    Direction, FrameError, Header, Kind, Status, encode, mac_input_for, parse, seal,
};
use super::frame_tests::{put_frame, reseal};
use super::geometry::{FRAGMENT_LEN, FragmentGeometry};
use super::link::{Faults, LinkEnd, Net, network};
use super::memory::EndpointConfig;
use super::observe::Media;
use super::owner::{Bundle, Keys, Owner, OwnerConfig, OwnerError, OwnerRekeyError, Refused};
use super::owner_tests::{
    CAPS, FOUR_SLOTS, Mux, ONE_REPLY_RING, OWNER, PRINCIPALS, RECLAIM_RECOVERS, TestOwner,
    client_config, configured_client, drive, entries, key, open, payload, pool, wide_key,
};
use super::ownership::Shard;
use super::packet::PacketPool;
use super::put::{
    Deadlines, Occupancy, PutConfig, PutCore, PutLimits, PutReport, ReserveRefusal, next_set,
    take_fill_reads, take_floor_reads, take_progress_visits, take_proven_run_waits,
    take_refused_walks, take_renumberings,
};
use super::requests::RequestId;
use super::requests::RequestTable;
use super::serve::ServeConfig;
use super::served::Requests;
use super::session::{Caps, RekeyError};

pub(super) mod suffix_log;

pub(crate) struct Scene<'s, 'm> {
    pub(crate) owner: TestOwner<'s, 'm, 'm>,
    pub(crate) control: SimControl,
    pub(super) nets: [Rc<RefCell<Net<'m>>>; 2],
    pub(crate) storage: &'s Storage<TestPlatform>,
    pub(super) clients: [Client<'m, LinkEnd<'m>>; 2],
    /// A replacement for client 0 under a new boot nonce, on a second end
    /// of client 0's link, with its own source slots and no session until a
    /// test opens one.
    pub(super) spare: Option<Client<'m, LinkEnd<'m>>>,
    /// The owner's buffer arena, which serves its read responses, scoped by
    /// its builder.
    pub(super) buffers: Option<Scoped<'m>>,
    /// Client 0's source arena, scoped by its builder.
    pub(super) sourcing: Scoped<'m>,
    pub(super) rings: [KeyRing; 2],
    templates: [Header; 2],
    /// The handle of the GET each peer's latest refresh admitted, `None` before its first refresh.
    template_ids: [Option<RequestId>; 2],
    sequences: [u64; 2],
    pub(crate) turn: u64,
    /// A check of the owner that every turn runs after its poll.
    pub(super) audit: Option<Box<TurnCheck<'s, 'm>>>,
}

/// A client or test-side step that [`Scene::turn_with`] runs as one action
/// of the turn's round, listed before the scene's link, disk and owner
/// actions. It receives the scene's clients, its links and the turn's time
/// in microseconds.
pub(super) type Step<'f, 'm> = (
    Actor,
    &'f mut dyn FnMut(&mut [Client<'m, LinkEnd<'m>>; 2], &[Rc<RefCell<Net<'m>>>; 2], u64),
);

/// A step [`Scene::turn_then`] runs in the owner's action after its poll,
/// over the device and both links.
pub(super) type After<'f, 'm> = dyn FnMut(&SimControl, &[Rc<RefCell<Net<'m>>>; 2]) + 'f;

/// A check [`Scene`] runs over its owner after each poll.
pub(super) type TurnCheck<'s, 'm> = dyn Fn(&TestOwner<'s, 'm, 'm>) + 's;

type Started<'s, 'a, 'm> = Result<(TestOwner<'s, 'a, 'm>, SimControl), (OwnerError, EngineBudget)>;

type Refusal<'s, 'a> = (
    Box<Refused<'s, 'a, TestPlatform, SimDisk, Mux<'a>>>,
    EngineBudget,
);

pub(super) fn start_owner<'s, 'a, 'm>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    receive: &'m PacketPool<'a>,
    ends: Vec<LinkEnd<'a>>,
    config: OwnerConfig,
    put: &[u32],
    nonce: impl FnMut(&mut [u8; 16]) -> Result<(), super::auth::EntropyError>,
) -> Started<'s, 'a, 'm> {
    let device = published(storage, Device::new(storage, buffers));
    start_on(device, storage, receive, ends, (config, put), nonce)
}

/// `device`, the volume of `storage`, with the object of key 1 published
/// through it.
fn published<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    mut device: Device<'s, 'a>,
) -> Device<'s, 'a> {
    publish(storage, &mut device, &key(1), 0, &payload(1000, 1));
    device
}

/// Starts an owner over `device`, the volume of `storage`, serving the peers
/// of `ends` under `config` with PUT granted to `put`.
pub(super) fn start_on<'s, 'a, 'm>(
    device: Device<'s, 'a>,
    storage: &'s Storage<TestPlatform>,
    receive: &'m PacketPool<'a>,
    ends: Vec<LinkEnd<'a>>,
    (config, put): (OwnerConfig, &[u32]),
    nonce: impl FnMut(&mut [u8; 16]) -> Result<(), super::auth::EntropyError>,
) -> Started<'s, 'a, 'm> {
    start_refusing(device, storage, receive, ends, (config, put), nonce)
        .map_err(|(refused, budget)| (refused.error, budget))
}

pub(super) fn start_keyed<'s, 'a, 'm>(
    device: Device<'s, 'a>,
    storage: &'s Storage<TestPlatform>,
    receive: &'m PacketPool<'a>,
    ends: Vec<LinkEnd<'a>>,
    (config, keys): (OwnerConfig, Keys<'_>),
    nonce: impl FnMut(&mut [u8; 16]) -> Result<(), super::auth::EntropyError>,
) -> Started<'s, 'a, 'm> {
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let mut budget = EngineBudget::new(1 << 28);
    let transport = Mux::new(ends);
    match Owner::start_with_nonce(config, bundle, keys, transport, receive, &mut budget, nonce) {
        Ok(owner) => Ok((owner, control)),
        Err(refused) => Err((refused.error, budget)),
    }
}

/// `start_refusing` returns the refused bundle and transport so callers can retry startup.
fn start_refusing<'s, 'a, 'm>(
    device: Device<'s, 'a>,
    storage: &'s Storage<TestPlatform>,
    receive: &'m PacketPool<'a>,
    ends: Vec<LinkEnd<'a>>,
    (config, put): (OwnerConfig, &[u32]),
    nonce: impl FnMut(&mut [u8; 16]) -> Result<(), super::auth::EntropyError>,
) -> Result<(TestOwner<'s, 'a, 'm>, SimControl), Refusal<'s, 'a>> {
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let entries = entries();
    let keys = keys(&entries[..ends.len()], put);
    let mut budget = EngineBudget::new(1 << 26);
    match Owner::start_with_nonce(
        config,
        Bundle {
            cache,
            registration,
            volume,
        },
        keys,
        Mux::new(ends),
        receive,
        &mut budget,
        nonce,
    ) {
        Ok(owner) => Ok((owner, control)),
        Err(refused) => Err((refused, budget)),
    }
}

fn keys<'k>(entries: &'k [KeyEntry<'k>], put: &'k [u32]) -> Keys<'k> {
    let principals: &'static [u32; 2] = &PRINCIPALS;
    Keys {
        principals: &principals[..entries.len()],
        entries,
        epoch: 1,
        put,
    }
}

pub(crate) fn scene(put: &[u32], body: impl FnOnce(Scene<'_, '_>)) {
    scene_with(OWNER, put, body);
}

pub(super) fn scene_with(config: OwnerConfig, put: &[u32], body: impl FnOnce(Scene<'_, '_>)) {
    scene_over(storage(8), config, put, body);
}

thread_local! {
    static ROOMY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The owner's receive pool holds `config.batch.max(8) + 32 * config.put.puts` packets and stands in the arena of the owner's
/// volume, as the product's does, so a fill lists an upload's packets in its write commands. A pool of an arena of its
/// own is foreign to the volume's command table, which takes no packet of it.
pub(super) fn scene_roomy(config: OwnerConfig, put: &[u32], body: impl FnOnce(Scene<'_, '_>)) {
    scene_roomy_over(storage(8), config, put, body);
}

pub(super) fn scene_roomy_over(
    storage: Storage<TestPlatform>,
    config: OwnerConfig,
    put: &[u32],
    body: impl FnOnce(Scene<'_, '_>),
) {
    ROOMY.set(true);
    scene_over(storage, config, put, |scene| {
        ROOMY.set(false);
        body(scene);
    });
}

/// Client 0 uses the owner's `caps` when opening its session.
pub(super) fn scene_roomy_capped(
    storage: Storage<TestPlatform>,
    config: OwnerConfig,
    drawn: Option<Drawn<'_>>,
    put: &[u32],
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_roomy_sourced(storage, config, drawn, SOURCES, put, body);
}

/// [`scene_roomy_capped`] with `sources` source slots at client 0.
pub(super) fn scene_roomy_sourced(
    storage: Storage<TestPlatform>,
    config: OwnerConfig,
    drawn: Option<Drawn<'_>>,
    sources: u32,
    put: &[u32],
    body: impl FnOnce(Scene<'_, '_>),
) {
    let client = ClientConfig {
        caps: config.caps,
        ..client_config(0)
    };
    ROOMY.set(true);
    scene_built(
        storage,
        (config, true),
        client,
        sources,
        put,
        drawn,
        |scene| {
            ROOMY.set(false);
            body(scene);
        },
    );
}

pub(super) fn scene_roomy_on(
    shape: AttachShape,
    config: OwnerConfig,
    put: &[u32],
    body: impl FnOnce(Scene<'_, '_>),
) {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let drawn = Drawn {
        nonces: [1, 2, 3].map(|actor| [16 + actor; 16]),
        draws: &draws,
        links: [5, 6],
    };
    let storage = crate::storage::owner_fixture::storage_of_extents(shape);
    ROOMY.set(true);
    scenes_drawn(vec![(storage, Some(shape), drawn)], config, put, |scenes| {
        ROOMY.set(false);
        body(scenes.next().expect("the one scene"));
    });
}

/// [`scene_with`] for an owner of eight request slots, such as [`FOUR_SLOTS`](super::owner_tests::FOUR_SLOTS): the scene stands over [`storage`]'s volume with eight read operation records.
pub(super) fn scene_four_slots(config: OwnerConfig, put: &[u32], body: impl FnOnce(Scene<'_, '_>)) {
    let storage = crate::storage::owner_fixture::storage_windowed(4, 8);
    scene_over(storage, config, put, body);
}

pub(crate) fn scene_over(
    storage: Storage<TestPlatform>,
    config: OwnerConfig,
    put: &[u32],
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_drawn(storage, config, put, None, body);
}

/// What a scene draws from a run's chooser: the owner's and two clients'
/// boot nonces, in that order, and its two links' faults at the sites of
/// the named link actors. Each nonce is nonzero, and so is client 0's with
/// its first byte flipped, which the spare takes ([`spare_nonce`]): a
/// scene's build panics on a zero nonce.
pub(super) struct Drawn<'d> {
    pub(super) nonces: [[u8; 16]; 3],
    pub(super) draws: &'d super::link::Draws,
    pub(super) links: [u16; 2],
}

/// Source slots client 0 of [`scene_drawn`], [`scene_unformatted`] and a
/// [`scenes_drawn`] scene on the fixture's geometry holds, and its spare as
/// well, and driver 0 of [`stands_drawn`] at an endpoint on the fixture's
/// geometry; client 1 holds none, except in a [`scene_relaunching`] scene
/// that gives it a count.
pub(crate) const SOURCES: u32 = 4;
pub(super) const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// Source slots client 0 of a [`scenes_drawn`] scene and its spare hold,
/// and driver 0 of a [`stands_drawn`] call at the endpoint of a cell:
/// [`SOURCES`] on the fixture's geometry and, on an attach shape, one for
/// each whole fragment of the shape's buffer: 32 on `ebs`, whose buffer
/// holds a whole extent, so an upload of one extent holds a slot for each
/// of its 31 fragments.
pub(crate) fn sources_on(attach: Option<AttachShape>) -> u32 {
    attach.map_or(SOURCES, |shape| shape.buffer_bytes / FRAGMENT_LEN)
}

/// [`scene_over`] whose owner and clients start from the drawn nonces and
/// whose links draw from the run's chooser when `drawn` is given, else from
/// the operating system's entropy and each link's own chooser.
///
/// # Panics
///
/// Before `body` runs, when `drawn` holds a nonce the doc of [`Drawn`]
/// rules out: the scene is built whole ahead of `body`.
pub(super) fn scene_drawn(
    storage: Storage<TestPlatform>,
    config: OwnerConfig,
    put: &[u32],
    drawn: Option<Drawn<'_>>,
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_built(
        storage,
        (config, true),
        client_config(0),
        SOURCES,
        put,
        drawn,
        body,
    );
}

/// [`scene_with`] whose client 0 and its spare run under `client`, each with `sources` source slots.
pub(super) fn scene_with_client(
    config: OwnerConfig,
    client: ClientConfig,
    sources: u32,
    put: &[u32],
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_built(storage(8), (config, true), client, sources, put, None, body);
}

/// A scene whose owner's volume attaches to a blank disk and is never formatted: its bootstrap, as the owner drives it, finds both root slots invalid and holds every fill at `Bootstrapping`; the scene publishes nothing.
pub(super) fn scene_unformatted(body: impl FnOnce(Scene<'_, '_>)) {
    scene_built(
        storage(8),
        (OWNER, false),
        client_config(0),
        SOURCES,
        &PRINCIPALS,
        None,
        body,
    );
}

/// The scene's owner starts over a published object on a formatted volume when `formatted`, else over [`scene_unformatted`]'s volume.
pub(super) fn scene_built(
    storage: Storage<TestPlatform>,
    settings: (OwnerConfig, bool),
    first: ClientConfig,
    sources: u32,
    put: &[u32],
    drawn: Option<Drawn<'_>>,
    body: impl FnOnce(Scene<'_, '_>),
) {
    let shape = (first, [sources, 0], put);
    scene_incarnations(storage, settings, shape, drawn, Vec::new(), |scene, _| {
        body(scene);
    });
}

/// What [`scene_relaunching`] builds one more scene's resources from: its
/// storage, its owner's and clients' boot nonces, each nonzero, and the
/// link actors its
/// two links draw at over the run's chooser. A relaunch's successor's links
/// draw only once that relaunch launches them as their actors' next
/// incarnations; a scene that starts beside the first launches its links
/// at once.
pub(super) struct Successor {
    pub(super) storage: Storage<TestPlatform>,
    pub(super) nonces: [[u8; 16]; 3],
    pub(super) links: [u16; 2],
    /// A relaunch starts the scene, which launches its links.
    pub(super) relaunched: bool,
}

/// [`scene_drawn`] beside the resources of one more scene per entry of
/// `successors`; client 1 of the first scene holds `second_sources` source
/// slots. A successor's resources fit the owner and the clients the
/// restart fixture starts over them
/// ([`restart::incarnate`](super::restart::incarnate)): an owner under
/// `config`, or under [`OWNER`] where the fixture launches it by itself,
/// client 0 under [`client_config`] with [`SOURCES`] source slots, and
/// client 1 with none. The read-response buffers are counted for a volume
/// that reads no command ahead ([`read_buffers`]): a successor whose
/// storage reads ahead fits only while its owner's need,
/// `BUFFERS_PER_READ + read_ahead` buffers a request slot past its PUT cap, stays within
/// that count, and its owner refuses to start over fewer. A successor's
/// arenas reach `body` scoped
/// ([`Scoped`]), as the first scene's do, so each device `body` attaches
/// over one, a relaunch's successor and a peer owner among them, registers
/// its control with the call. As it ends, on return and on unwind, the call
/// drops the pending commands of every such device and of the first
/// scene's, running none, ahead of the arenas they name. `body` can keep a
/// control of any of them past the call, and that control then holds no
/// pending command. A device `body` attaches over a scoped arena attaches
/// under the condition [`Scoped`] states for the thread's device unit.
///
/// # Panics
///
/// As [`scene_drawn`] for `drawn`. A successor's nonces are read as its
/// incarnation starts ([`restart::incarnate`](super::restart::incarnate)),
/// which panics on a zero one.
pub(super) fn scene_relaunching(
    storage: Storage<TestPlatform>,
    (config, second_sources): (OwnerConfig, u32),
    drawn: Drawn<'_>,
    successors: Vec<Successor>,
    body: impl for<'s, 'm> FnOnce(Scene<'s, 'm>, Vec<super::restart::Fresh<'s, 'm>>),
) {
    scene_incarnations(
        storage,
        (config, true),
        (client_config(0), [SOURCES, second_sources], &PRINCIPALS),
        Some(drawn),
        successors,
        body,
    );
}

/// The boot nonce of a drawn scene's spare client: the first client's drawn
/// nonce `drawn` with its first byte flipped, so the two clients differ.
pub(super) fn spare_nonce(drawn: [u8; 16]) -> [u8; 16] {
    let mut nonce = drawn;
    nonce[0] ^= 0xFF;
    nonce
}

/// [`scene_built`] that also builds each successor's [`Fresh`](super::restart::Fresh)
/// resources in the scene's scope, after the scene's own links. Its
/// [`Controls`] hold the control of the scene's device and of every device
/// `body` attaches over an arena of the scope, and at its end they drop
/// those devices' pending commands ahead of the arenas they name, as
/// [`scene_relaunching`] states.
fn scene_incarnations(
    storage: Storage<TestPlatform>,
    (config, formatted): (OwnerConfig, bool),
    (first, [sources, second_sources], put): (ClientConfig, [u32; 2], &[u32]),
    drawn: Option<Drawn<'_>>,
    successors: Vec<Successor>,
    body: impl for<'s, 'm> FnOnce(Scene<'s, 'm>, Vec<super::restart::Fresh<'s, 'm>>),
) {
    let later = successors.len();
    // A successor's owner starts under the first scene's configuration, or under `OWNER` where the restart fixture launches it by itself. Its arena holds the read-response buffers `read_buffers` gives the first scene's configuration, two a request slot, which cover the slots past its PUT cap over a volume that reads no command ahead and whose floor of sixteen serves `OWNER` too, and the four receive-write buffers of `arena` or the count its attach requires where that is more.
    let later_buffers: Vec<_> = successors
        .iter()
        .map(|successor| {
            let receive = attach_floor(&successor.storage).max(4);
            crate::storage::volume_fixture::arena_with(read_buffers(&config), receive)
        })
        .collect();
    // A successor's client 0 runs under `client_config(0)` and holds `SOURCES` source slots, whatever the first scene's client 0 runs under and holds.
    let later_sourcing: Vec<_> = (0..later).map(|_| arena(SOURCES)).collect();
    let later_packets: Vec<_> = (0..3 * later)
        .map(|_| super::packet::test_arena(32, 16384))
        .collect();
    let later_receive: Vec<_> = (0..later).map(|n| view(&later_packets[3 * n])).collect();
    let later_pools: Vec<[_; 2]> = (0..later)
        .map(|n| {
            [
                view(&later_packets[3 * n + 1]),
                view(&later_packets[3 * n + 2]),
            ]
        })
        .collect();
    let later_releases: Vec<[Releases; 2]> = (0..later)
        .map(|_| {
            [client_config(0).caps.slots, 4]
                .map(|slots| Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap())
        })
        .collect();
    // Every arena, pool and release set lives in this scope, so a scene returns every byte it took.
    let arenas = Arenas::new(&storage, &config, [sources, second_sources], None);
    let pools = Pools::over(&arenas, first, config.batch);
    let controls = Controls::default();
    let scene = built(
        &storage,
        &pools,
        &controls,
        (config, formatted),
        put,
        drawn.as_ref(),
    );
    let clean = [Faults::default(); 2];
    let mut links: Vec<_> = scene.nets.iter().map(Rc::clone).collect();
    let fresh = (0..later)
        .map(|n| {
            let drawn = drawn
                .as_ref()
                .expect("a relaunching scene draws its successors' links from the run's chooser");
            let successor = &successors[n];
            let [(end0, owner0, net0), (end1, owner1, net1)] = successor.links.map(|link| {
                if successor.relaunched {
                    super::link::network_later(64, 8400, clean, (drawn.draws, link))
                } else {
                    super::link::network_drawn(64, 8400, clean, (drawn.draws, link))
                }
            });
            links.extend([Rc::clone(&net0), Rc::clone(&net1)]);
            super::restart::Fresh {
                storage: &successors[n].storage,
                buffers: controls.scope(&later_buffers[n]),
                receive: &later_receive[n],
                sourcing: controls.scope(&later_sourcing[n]),
                links: super::restart::Links {
                    clients: [end0, end1],
                    owners: [owner0, owner1],
                    nets: [net0, net1],
                    pools: &later_pools[n],
                    releases: &later_releases[n],
                },
                nonces: successors[n].nonces,
            }
        })
        .collect();
    body(scene, fresh);
    recorded(&links);
}

/// One [`scene_drawn`] scene for each entry of `cells`, its storage and
/// its draws, every owner under `config` with PUT granted to `put`. Every
/// scene's arenas, pools and release sets live in this one scope, so the
/// scenes share one pair of lifetimes and one transport can join link ends
/// of several. `body` takes the scenes in the order of `cells`, and a scene
/// is built whole as `body` takes it: its links launch, its owner starts
/// and its clients open their sessions after everything `body` did with
/// the scene before it. Every scene's arenas and pools are made before the
/// first scene is taken. The maintenance buffer of each owner's buffer
/// arena is sized then, from the thread's device unit, and a scene's device
/// reads that unit when the scene is taken: the unit must stay as it is
/// from this call until the last scene is taken. At its end, on return and
/// on unwind, the call drops the pending commands of every scene's device,
/// and of every device `body` attaches over a scene's arena, running none,
/// ahead of the arenas they name; a control `body` keeps past the call then
/// holds no pending command. A device `body` attaches over a scene's arena
/// attaches under the condition [`Scoped`] states for the thread's device
/// unit.
///
/// Each cell names what its scene stands on: `None` for the fixture's
/// buffers, device and table depth, or an attach shape, whose buffer
/// length, queue and table depth the scene's arena and device then hold
/// and whose admission the scene asks ahead of its attach
/// ([`Device::shaped`]). Client 0 and its spare each hold the source slots
/// [`sources_on`] gives the cell's shape.
///
/// # Panics
///
/// As `body` takes a scene whose [`Drawn`] holds a nonce its doc rules
/// out, or whose cell names an attach shape that its storage, arena or
/// device departs from. If `body` returns with a scene left untaken, or
/// with a link still holding a draw the chooser refused. A body that
/// reports the refusal as its run's defect takes it from the link first.
pub(super) fn scenes_drawn(
    cells: Vec<(Storage<TestPlatform>, Option<AttachShape>, Drawn<'_>)>,
    config: OwnerConfig,
    put: &[u32],
    body: impl for<'s, 'm> FnOnce(&mut dyn Iterator<Item = Scene<'s, 'm>>),
) {
    let arenas: Vec<_> = cells
        .iter()
        .map(|(storage, attach, _)| {
            Arenas::new(storage, &config, [sources_on(*attach), 0], *attach)
        })
        .collect();
    let pools: Vec<_> = arenas
        .iter()
        .map(|arenas| Pools::over(arenas, client_config(0), config.batch))
        .collect();
    let controls = Controls::default();
    let mut links = Vec::new();
    let mut scenes = (cells.iter().zip(&pools)).map(|((storage, _, drawn), pools)| {
        let scene = built(storage, pools, &controls, (config, true), put, Some(drawn));
        links.extend(scene.nets.iter().map(Rc::clone));
        scene
    });
    body(&mut scenes);
    assert_eq!(links.len(), 2 * cells.len(), "the body took every scene");
    recorded(&links);
}

/// The owner side of one cell of a [`stands_drawn`] call: the owner, its
/// device's control, its two links, of which link `c` carries logical
/// client `c`, and its storage. No client stands beside it: the call's two
/// drivers hold the clients' ends of every cell's links.
pub(crate) struct Stand<'s, 'm> {
    pub(crate) owner: TestOwner<'s, 'm, 'm>,
    pub(crate) control: SimControl,
    pub(super) nets: [Rc<RefCell<Net<'m>>>; 2],
    pub(super) storage: &'s Storage<TestPlatform>,
}

impl<'s> Stand<'s, '_> {
    /// The owner's datagram accounts against what the links delivered
    /// toward it, end 1 of each link.
    pub(super) fn accounts(&self) -> Result<(), super::observe::Failure> {
        accounts_of(&self.owner, &self.nets)
    }

    pub(super) fn media(&self) -> Media<'s> {
        media_of(self.storage, &self.control, &self.owner)
    }
}

/// `owner`'s datagram accounts against what `nets` delivered toward it,
/// end 1 of each link.
fn accounts_of(
    owner: &TestOwner<'_, '_, '_>,
    nets: &[Rc<RefCell<Net<'_>>>; 2],
) -> Result<(), super::observe::Failure> {
    let links = nets.iter().map(|net| net.borrow().report(1));
    super::observe::accounts(&owner.report(), owner.poisoned(), links)
}

/// The media of `owner`'s volume over `storage`, read through `control`.
fn media_of<'s>(
    storage: &'s Storage<TestPlatform>,
    control: &SimControl,
    owner: &TestOwner<'s, '_, '_>,
) -> Media<'s> {
    Media::new(storage, control.clone(), owner.record_session())
}

/// What [`stands_drawn`] builds each logical client's request driver from,
/// beside the slot each cell declares: the one key function every client
/// of the shard set is given, the table's entries, the caps and the
/// session policy.
#[derive(Clone, Copy)]
pub(super) struct Routing {
    pub(super) key_function: KeyFunction,
    pub(super) entries: u32,
    pub(super) limits: Limits,
    pub(super) policy: SessionPolicy,
}

/// One cell of a [`stands_drawn`] call: its storage, what its stand is
/// built on, the shard its slot declares and the shard its owner
/// announces, and its draws.
pub(super) type CellDrawn<'d> = (
    Storage<TestPlatform>,
    Option<AttachShape>,
    [Shard; 2],
    Drawn<'d>,
);

/// One [`Stand`] for each entry of `cells`, its storage, its two shards
/// and its draws, every owner under `config` with PUT granted to `put`,
/// and the two logical clients' request drivers. Driver `c` holds one
/// engine client for each cell, in the order of `cells`, over a [`Mux`] of
/// the clients' ends of every cell's link `c`, so its endpoint `i` is the
/// owner of cell `i`; it runs the fixtures' client `c` at every endpoint,
/// under that client's drawn boot nonce of each cell, and routes by
/// `routing` over one slot for each cell. A cell's first shard is the one
/// its slot declares, and those rise in the order of `cells`; its second
/// is the one its owner announces: the owner's volume attaches under a
/// session of it. A cell names one shard twice unless its case builds a
/// slot's fault. Both drivers share one shard route table. The
/// call opens no session: each driver opens its own at its first turn.
///
/// Every stand's arenas and pools and both drivers' memory live in this
/// one scope, so the stands and the drivers share one pair of lifetimes.
/// The cells are built in order, each whole, its links' launch and its
/// owner's start, ahead of the next cell's links, and the drivers behind
/// the last cell. The maintenance buffer of each owner's buffer arena is
/// sized from the thread's device unit, which each device reads as its cell
/// is built. At its end, on return and on unwind, the call drops the
/// pending commands of every stand's device, running none, ahead of the
/// arenas they name; a control `body` keeps past the call then holds no
/// pending command.
///
/// Each cell names what its stand is built on: `None` for the fixture's
/// buffers, device and table depth, or an attach shape, whose buffer
/// length, queue and table depth the stand's arena and device then hold
/// and whose admission the stand asks ahead of its attach
/// ([`Device::announcing`]). Driver 0 holds, at each endpoint, the source
/// slots [`sources_on`] gives the cell's shape, and driver 1 holds none.
///
/// # Panics
///
/// Where a cell names an attach shape that its storage, arena or device
/// departs from, or a driver's build is refused: declared shards that do
/// not rise, or two endpoints of one driver under one drawn nonce. If `body`
/// returns with a link still holding a draw the chooser refused. A body
/// that reports the refusal as its run's defect takes it from the link
/// first.
pub(super) fn stands_drawn(
    cells: Vec<CellDrawn<'_>>,
    (config, put): (OwnerConfig, &[u32]),
    routing: Routing,
    body: impl for<'s, 'm> FnOnce(Vec<Stand<'s, 'm>>, [Driver<'m, Mux<'m>>; 2]),
) {
    let owners = cells.len();
    let arenas: Vec<_> = cells
        .iter()
        .map(|(storage, attach, ..)| {
            Arenas::new(storage, &config, [sources_on(*attach), 0], *attach)
        })
        .collect();
    let pools: Vec<_> = arenas
        .iter()
        .map(|arenas| Pools::over(arenas, client_config(0), config.batch))
        .collect();
    // Each driver's one receive view holds, above its reserve, the room a scene's client holds for one owner, once for each owner: the clients' fetch boxes are held together to its data capacity.
    let packets = [0, 1].map(|_| super::packet::test_arena(8 + 24 * owners as u32, 16384));
    let receive = packets.each_ref().map(view);
    let boards = [0, 1].map(|client| -> Vec<_> {
        let slots = client_config(client).caps.slots;
        (0..owners)
            .map(|_| Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap())
            .collect()
    });
    let capacity = std::num::NonZeroU32::new(routes_needed(owners, owners) as u32)
        .expect("a cell for the drivers to route to");
    let routes = Arc::new(ShardRoutes::new(capacity, &mut EngineBudget::new(1 << 20)).unwrap());
    let places: Vec<[u32; 1]> = (0..owners as u32).map(|at| [at]).collect();
    let slots: Vec<_> = (cells.iter().zip(&places))
        .map(|((_, _, [declared, _], _), endpoints)| Slot {
            shard: *declared,
            endpoints,
        })
        .collect();
    let controls = Controls::default();
    let mut links = Vec::new();
    let mut ends = [Vec::new(), Vec::new()];
    let stands: Vec<_> = (cells.iter().zip(&pools))
        .map(|((storage, attach, [_, announced], drawn), pools)| {
            let (stand, [first, second], _) = stood(
                storage,
                pools,
                &controls,
                (config, put),
                Some(drawn),
                |buffers| {
                    published(
                        storage,
                        buffers.device_announcing(storage, *attach, *announced),
                    )
                },
            );
            links.extend(stand.nets.iter().map(Rc::clone));
            ends[0].push(first);
            ends[1].push(second);
            stand
        })
        .collect();
    let mut ends = ends.into_iter();
    let drivers = [0, 1].map(|client| {
        let configured = client_config(client);
        let shape = EndpointConfig {
            peers: 1,
            request_slots: configured.caps.slots,
            peer_requests: configured.caps.slots,
            receive_reserve: 8,
            batch: configured.batch,
        };
        let mut budget = EngineBudget::new(1 << 26);
        let memory = DriverMemory {
            receive: &receive[client],
            endpoint: shape.validate(packets[client].config(), 0).unwrap(),
            peers: (boards[client].iter().zip(&arenas))
                .map(|(releases, arenas)| PeerMemory {
                    releases,
                    sources: match client {
                        0 => {
                            super::memory::sources(&arenas.sourcing, arenas.sources[0], &mut budget)
                                .unwrap()
                        }
                        _ => Box::default(),
                    },
                })
                .collect(),
            routes: routes.clone(),
        };
        let clients = vec![configured; owners];
        let config = DriverConfig {
            clients: &clients,
            entries: routing.entries,
            limits: routing.limits,
            slots: &slots,
            key_function: routing.key_function,
            policy: routing.policy,
        };
        let mut nonces = cells.iter().map(|(.., drawn)| drawn.nonces[1 + client]);
        let nonce = |filled: &mut [u8; 16]| {
            *filled = nonces.next().expect("one nonce for each endpoint");
            Ok(())
        };
        let transport = Mux::new(ends.next().expect("the ends of each client's links"));
        let keys = &entries()[client..=client];
        Driver::new(config, memory, transport, keys, 1, &mut budget, nonce)
            .expect("the driver builds")
    });
    body(stands, drivers);
    recorded(&links);
}

/// Asserts that no link of `links` still holds a draw the chooser refused.
fn recorded(links: &[Rc<RefCell<Net<'_>>>]) {
    for net in links {
        assert_eq!(
            net.borrow().draw_error(),
            None,
            "every link draw was a recorded choice"
        );
    }
}

pub(crate) use scope::{Controls, Scoped};

/// The controls of a builder's scope and the arenas a builder scopes through
/// them. The module keeps their fields from the cases of this file, so a
/// case reaches a scoped arena through the methods of [`Scoped`] alone.
mod scope {
    use std::cell::RefCell;
    use std::marker::PhantomData;

    use crate::failover::records::{Layout, ShardRecord};
    use crate::storage::device::sim::{Media, QuiesceMode};
    use crate::storage::owner_fixture::{
        BUFFER, DEPTH, Device, SimControl, TICK, TestPlatform, device_with,
    };
    use crate::storage::page_coverage::Coverage;
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::warm_sim::{LoadClock, warm_device};
    use crate::storage::{
        AttachShape, Buffer, BufferArena, BufferPoolReport, EngineBudget, PoolExhausted, PoolKind,
        ServingAuthority, Session, Storage, Volume,
    };

    use super::super::{SourceSlot, SourcesError};

    /// The device controls of one builder's scope: of every device made
    /// over an arena of the scope, the devices of the builder's own scenes
    /// among them. Its drop drops each registered device's pending
    /// commands, running none. Those commands name memory of the arenas,
    /// which the builder unmaps as it ends, so a builder declares its
    /// controls behind its arenas and ahead of the scenes that borrow them:
    /// the controls are then dropped ahead of the arenas on return and on
    /// unwind, and a control that a body keeps past the builder has no
    /// command to run. The controls hold each registered control, and with
    /// it the device's core and its handle on the media, until the builder
    /// ends.
    ///
    /// The drop retires a registered device whole: the device is gone at
    /// the builder's end wherever its driver is bound then, also where a
    /// body released the driver and bound it to a table over an arena of
    /// its own. Behind the dropped commands the drop disarms a driver-call
    /// unwind that a body left scripted and sets the device's quiesce mode
    /// to [`QuiesceMode::Reset`]; neither runs a command or logs an event
    /// by itself. A table that still holds the driver with commands
    /// outstanding then gets its stop proof from its next quiesce, which
    /// ends as many of those commands, and so returns as many of their
    /// buffers, as its output has room for: it reports `Delivering` while
    /// commands remain and `Quiesced(DeviceStopped)` with the last. The
    /// controls cover their own builder's arenas alone: such a table's
    /// commands name memory of the body's arena, which has to outlive the
    /// builder.
    ///
    /// `'a` is the lifetime of the arenas the builder scopes. The type is
    /// invariant in `'a` and has a destructor, so each arena it scopes
    /// outlives it: a builder that declares its controls ahead of one of
    /// those arenas does not compile.
    #[derive(Default)]
    pub(crate) struct Controls<'a> {
        devices: RefCell<Vec<SimControl>>,
        arenas: PhantomData<fn(&'a ()) -> &'a ()>,
    }

    impl<'a> Controls<'a> {
        /// `arena`, an arena of the scope these controls guard, as a body
        /// holds it.
        pub(crate) fn scope<'m>(&'m self, arena: &'a BufferArena<TestPlatform>) -> Scoped<'m> {
            Scoped {
                arena,
                devices: &self.devices,
            }
        }
    }

    impl Drop for Controls<'_> {
        fn drop(&mut self) {
            for control in self.devices.get_mut().iter() {
                control.drop_pending();
                control.unwind_next(None);
                control.set_quiesce(QuiesceMode::Reset);
            }
        }
    }

    /// A buffer arena of a builder's scope as a body holds it: with the
    /// builder's [`Controls`], and with no reference to the arena itself. A
    /// body takes buffers and reads the pools' counts through it, and it
    /// makes a device over the arena only through the `device` methods,
    /// each of which registers the device's control. So the builder drops
    /// the pending commands of every device over the arena before it unmaps
    /// the arena.
    ///
    /// The arena's maintenance buffer was sized as its builder made the
    /// arena, from the thread's device unit then, rounded up to a power of
    /// two. Each `device` method attaches under the thread's unit as it
    /// stands at that call, and the attach is refused where a block of that
    /// unit is longer than the maintenance buffer. So a body that attaches
    /// a device late, a second device over a scene's arena, a relaunch's
    /// successor or a peer owner, does so under a unit whose block fits the
    /// buffer sized at the builder's entry.
    #[derive(Clone, Copy)]
    pub(crate) struct Scoped<'m> {
        arena: &'m BufferArena<TestPlatform>,
        devices: &'m RefCell<Vec<SimControl>>,
    }

    impl<'m> Scoped<'m> {
        /// [`Device::new`] over the arena, its control registered.
        pub(crate) fn device<'s>(self, storage: &'s Storage<TestPlatform>) -> Device<'s, 'm> {
            self.registered(Device::new(storage, self.arena))
        }

        /// [`Device::shaped`] over the arena on `shape`, its control registered.
        pub(crate) fn device_shaped<'s>(
            self,
            storage: &'s Storage<TestPlatform>,
            shape: AttachShape,
        ) -> Device<'s, 'm> {
            self.registered(Device::shaped(storage, self.arena, shape))
        }

        /// [`Device::announcing`] over the arena on `shape` under `shard`, its control registered.
        pub(crate) fn device_announcing<'s>(
            self,
            storage: &'s Storage<TestPlatform>,
            shape: Option<AttachShape>,
            shard: crate::net::ownership::Shard,
        ) -> Device<'s, 'm> {
            self.registered(Device::announcing(storage, self.arena, shape, shard))
        }

        /// [`Device::over`] the arena, its control registered.
        pub(crate) fn device_over<'s>(
            self,
            storage: &'s Storage<TestPlatform>,
            media: Media,
        ) -> Device<'s, 'm> {
            self.registered(Device::over(storage, self.arena, media))
        }

        /// [`Device::attached`] over the arena under `authority`, its control
        /// registered.
        pub(crate) fn device_attached<'s>(
            self,
            storage: &'s Storage<TestPlatform>,
            media: Media,
            authority: ServingAuthority,
        ) -> Device<'s, 'm> {
            self.registered(Device::attached(storage, self.arena, media, authority))
        }

        /// [`warm_device`] over the arena, its control registered where the
        /// load builds a device.
        pub(crate) fn device_warm<'s>(
            self,
            storage: &'s Storage<TestPlatform>,
            media: &Media,
            named: (&ShardRecord, Layout, Session),
            clock: Option<LoadClock>,
            coverage: Option<&Coverage>,
        ) -> Option<Device<'s, 'm>> {
            warm_device(storage, self.arena, media, named, clock, coverage)
                .map(|device| self.registered(device))
        }

        /// A device over the arena whose volume attaches to a fresh
        /// simulated disk and is never formatted: the call drives no
        /// bootstrap, and the volume's bootstrap, once driven, finds both
        /// root slots invalid. Its control is registered.
        pub(crate) fn device_unformatted<'s>(
            self,
            storage: &'s Storage<TestPlatform>,
        ) -> Device<'s, 'm> {
            self.device_unformatted_under(storage, ServingAuthority::fixture())
        }

        /// [`device_unformatted`](Self::device_unformatted) under
        /// `authority`: the call polls nothing, so a volume whose authority
        /// starts ahead of the fencing boundary stays there at least until
        /// later polls of the volume, direct or through an owner, run the
        /// attach gate. Its control is registered.
        pub(crate) fn device_unformatted_under<'s>(
            self,
            storage: &'s Storage<TestPlatform>,
            authority: ServingAuthority,
        ) -> Device<'s, 'm> {
            let (disk, control) = device_with(7, BUFFER);
            let volume = Volume::attach(
                storage,
                self.arena,
                disk,
                ScriptedClock::trusted(),
                authority,
                DEPTH,
                TICK,
                &mut EngineBudget::new(1 << 24),
            )
            .map_err(|(error, _)| error)
            .expect("attach");
            self.registered(Device { volume, control })
        }

        /// `device`, which this arena's method made, with its control
        /// registered with the builder's [`Controls`].
        fn registered<'s>(self, device: Device<'s, 'm>) -> Device<'s, 'm> {
            self.devices.borrow_mut().push(device.control.clone());
            device
        }

        pub(crate) fn acquire(self, kind: PoolKind) -> Result<Buffer<'m>, PoolExhausted> {
            self.arena.acquire(kind)
        }

        pub(crate) fn report(self, kind: PoolKind) -> BufferPoolReport {
            self.arena.report(kind)
        }

        /// The buffers of the arena's `kind` pool that are neither free nor
        /// retired.
        pub(crate) fn held(self, kind: PoolKind) -> u32 {
            self.arena.pools().pool(kind).held()
        }

        /// Each buffer's device-reference count for `kind`, in index order,
        /// copied into `out`.
        pub(crate) fn device_counts_into(self, kind: PoolKind, out: &mut Vec<u16>) {
            self.arena.pools().device_counts_into(kind, out);
        }

        /// `count` of the arena's read-response buffers as source slots, as
        /// [`net::sources`](crate::net::sources) takes them.
        pub(crate) fn sources(
            self,
            count: u32,
            budget: &mut EngineBudget,
        ) -> Result<Box<[SourceSlot<'m>]>, SourcesError> {
            crate::net::sources(self.arena, count, budget)
        }
    }
}

/// A packet pool over `arena`'s receive buffers.
fn view(arena: &BufferArena<TestPlatform>) -> PacketPool<'_> {
    reserving(arena, 8)
}

fn reserving(arena: &BufferArena<TestPlatform>, reserve: u32) -> PacketPool<'_> {
    PacketPool::new(arena, crate::storage::PoolKind::PacketReceive, reserve).unwrap()
}

/// The receive-write buffers a volume's attach requires over `storage`: one more than its fill records.
pub(super) fn attach_floor(storage: &Storage<TestPlatform>) -> u32 {
    let records: usize = storage
        .index_geometry()
        .map_or(0, |index| index.fills().iter().sum());
    u32::try_from(records + 1).expect("a fixture storage's fill records fit a buffer count")
}

/// The read-response buffers a scene's owner under `config` takes over a volume that reads no command ahead: `BUFFERS_PER_READ` a request slot, and at least sixteen. An owner over a volume that reads `read_ahead` commands ahead needs `BUFFERS_PER_READ + read_ahead` for each request slot past its PUT cap and refuses to start over fewer, so this count serves such a volume only while that need stays within it.
fn read_buffers(config: &OwnerConfig) -> u32 {
    (super::BUFFERS_PER_READ * config.request_slots).max(16)
}

/// The arenas one scene takes its memory from.
struct Arenas {
    /// The owner's buffer arena, with its packets in a roomy scene.
    buffers: BufferArena<TestPlatform>,
    /// The packet arena of an owner with no room for its packets beside its volume's buffers.
    receive: Option<BufferArena<TestPlatform>>,
    /// The packet arenas of client 0, client 1 and the spare, in that order.
    packets: [BufferArena<TestPlatform>; 3],
    /// Client 0's source arena. Its read-response pool, which the source slots take their buffers from, holds one buffer where client 0 holds no source slot.
    sourcing: BufferArena<TestPlatform>,
    /// The spare's source arena, sized as client 0's.
    spare_sourcing: BufferArena<TestPlatform>,
    /// Client 1's source arena, when it holds source slots.
    second_sourcing: Option<BufferArena<TestPlatform>>,
    /// The source slots client 0 and its spare each hold, then client 1's.
    sources: [u32; 2],
    /// The attach shape the owner's buffers hold and its device grants, or `None` for the fixture's.
    attach: Option<AttachShape>,
}

impl Arenas {
    /// The arenas of a scene whose owner runs under `config` over `storage`, whose client 0 and its spare hold `sources` source slots each and whose client 1 holds `second_sources`. The owner's read-response and receive-write buffers hold `attach`'s buffer length, or the fixture's under `None`.
    fn new(
        storage: &Storage<TestPlatform>,
        config: &OwnerConfig,
        [sources, second_sources]: [u32; 2],
        attach: Option<AttachShape>,
    ) -> Self {
        // Two receive-write buffers for each fill the storage admits at once, so each upload stages a segment while another is at the device. A fill holds two lease credits, so the fills admitted at once are at most half the lease limit and the doubling fits a `usize`.
        let staged = u32::try_from(2 * storage.fill_capacity())
            .expect("a fixture storage's fill capacity fits a buffer count");
        // The read-response buffers `read_buffers` gives the owner's configuration: two a request slot, which cover the slots past its PUT cap over a volume that reads no command ahead. The receive-write buffers that stage the fills; at least the count attach requires, one more than the fill records, which is the greater where the fill records reach twice the fills admitted at once; and at least the four of `arena`.
        let (read, receive) = (
            read_buffers(config),
            staged.max(attach_floor(storage)).max(4),
        );
        let len = attach.map_or(BUFFER, |shape| shape.buffer_bytes);
        let maintenance = crate::storage::volume_fixture::maintenance_len();
        let mut pools =
            crate::storage::volume_fixture::specs_with((read, len), (receive, len), maintenance, 0);
        let roomy = ROOMY.get();
        if roomy {
            pools.push(PoolSpec {
                kind: PoolKind::PacketReceive,
                count: config.batch.max(8) + 32 * config.put.puts,
                buffer_len: 16384,
            });
        }
        Self {
            buffers: crate::storage::volume_fixture::arena_of(TestPlatform::heap(4096), &pools),
            receive: (!roomy).then(|| super::packet::test_arena(32, 16384)),
            packets: [32; 3].map(|count| super::packet::test_arena(count, 16384)),
            // A pool of no buffers is refused, so the read-response pool of the source arena of a client with no source slot holds one.
            sourcing: arena(sources.max(1)),
            spare_sourcing: arena(sources.max(1)),
            second_sourcing: (second_sources > 0).then(|| arena(second_sources)),
            sources: [sources, second_sources],
            attach,
        }
    }
}

/// What one scene borrows from the scope that outlives it: its [`Arenas`], the packet pools over them and its clients' release sets.
struct Pools<'m> {
    /// The arenas the pools view, which also hold the owner's buffers and the clients' sources.
    arenas: &'m Arenas,
    /// The owner's receive pool.
    receive: PacketPool<'m>,
    /// The pools of client 0, client 1 and the spare, in that order.
    clients: [PacketPool<'m>; 3],
    /// The release sets of client 0, client 1 and the spare, in that order.
    releases: [Releases; 3],
    /// The configuration client 0 and its spare run under.
    first: ClientConfig,
}

impl<'m> Pools<'m> {
    /// The pools over `arenas` for a scene whose client 0 and its spare run under `first`.
    fn over(arenas: &'m Arenas, first: ClientConfig, batch: u32) -> Self {
        let receive = arenas.receive.as_ref().unwrap_or(&arenas.buffers);
        Self {
            arenas,
            receive: reserving(receive, batch.max(8)),
            clients: arenas.packets.each_ref().map(view),
            releases: [first.caps.slots, 4, first.caps.slots]
                .map(|slots| Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap()),
            first,
        }
    }
}

/// The owner half of one scene over `storage` and its own `memory`: its two links launch, drawing from the run's chooser when `drawn` is given, and its owner starts under `config`, with PUT granted to `put`, over the device `device` makes over the owner's buffer arena as `controls` scope it, from the drawn owner nonce or, with no draw, the operating system's entropy. Returns the stand, the clients' ends of its two links in link order, and the scoped buffer arena.
fn stood<'s, 'm, 'a>(
    storage: &'s Storage<TestPlatform>,
    memory: &'m Pools<'a>,
    controls: &'m Controls<'a>,
    (config, put): (OwnerConfig, &[u32]),
    drawn: Option<&Drawn<'_>>,
    device: impl FnOnce(Scoped<'m>) -> Device<'s, 'm>,
) -> (Stand<'s, 'm>, [LinkEnd<'m>; 2], Scoped<'m>) {
    let clean = [Faults::default(); 2];
    let ((end0, owner0, net0), (end1, owner1, net1)) = match drawn {
        Some(drawn) => (
            super::link::network_drawn(64, 8400, clean, (drawn.draws, drawn.links[0])),
            super::link::network_drawn(64, 8400, clean, (drawn.draws, drawn.links[1])),
        ),
        None => (network(64, 8400, 102, clean), network(64, 8400, 103, clean)),
    };
    let ends = vec![owner0, owner1];
    let buffers = controls.scope(&memory.arenas.buffers);
    let device = device(buffers);
    let mut drawn_owner = drawn.map(|drawn| crate::entropy::fixed_draws(drawn.nonces[0]));
    let owner_draws = |bytes: &mut [u8; 16]| match &mut drawn_owner {
        Some(fixed) => fixed(bytes),
        None => super::auth::os_entropy(bytes),
    };
    let started = (config, put);
    let (owner, control) =
        start_on(device, storage, &memory.receive, ends, started, owner_draws).unwrap();
    let stand = Stand {
        owner,
        control,
        nets: [net0, net1],
        storage,
    };
    (stand, [end0, end1], buffers)
}

/// One scene over `storage` and its own `memory`, built whole: its two links launch, drawing from the run's chooser when `drawn` is given, its owner starts over a formatted volume when `formatted`, its two clients open their sessions from turn 0 when the owner is live, and the spare joins client 0's link. The clients run under the configuration and hold the source slots `memory` was made for; `storage` and `config` are those its arenas were made from. The scene holds its owner's buffer arena and client 0's source arena scoped by `controls`, which its device registers with.
fn built<'s, 'm, 'a>(
    storage: &'s Storage<TestPlatform>,
    memory: &'m Pools<'a>,
    controls: &'m Controls<'a>,
    (config, formatted): (OwnerConfig, bool),
    put: &[u32],
    drawn: Option<&Drawn<'_>>,
) -> Scene<'s, 'm> {
    let nonces = drawn.map(|drawn| drawn.nonces);
    let nonce = |actor: usize| {
        move |bytes: &mut [u8; 16]| match nonces {
            Some(drawn) => {
                *bytes = drawn[actor];
                Ok(())
            }
            None => super::auth::os_entropy(bytes),
        }
    };
    let (first, [sources, second_sources]) = (memory.first, memory.arenas.sources);
    let Pools {
        arenas,
        clients: pools,
        releases,
        ..
    } = memory;
    let Arenas {
        sourcing,
        spare_sourcing,
        second_sourcing,
        attach,
        ..
    } = arenas;
    let device = |buffers: Scoped<'m>| match (formatted, attach) {
        (true, None) => published(storage, buffers.device(storage)),
        (true, Some(shape)) => published(storage, buffers.device_shaped(storage, *shape)),
        (false, None) => buffers.device_unformatted(storage),
        // `scenes_drawn` alone passes a shape, and it builds formatted scenes.
        (false, Some(_)) => unreachable!("an unformatted scene stands on the fixture"),
    };
    let (stand, [end0, end1], buffers) =
        stood(storage, memory, controls, (config, put), drawn, device);
    let Stand {
        owner,
        control,
        nets,
        ..
    } = stand;
    let spare_end = end0.rejoin();
    let routes = super::client_tests::routes();
    let clients = [
        configured_client(
            0,
            first,
            &pools[0],
            &releases[0],
            end0,
            super::memory::sources(sourcing, sources, &mut EngineBudget::new(1 << 20)).unwrap(),
            nonce(1),
            routes.clone(),
        ),
        configured_client(
            1,
            super::owner_tests::client_config(1),
            &pools[1],
            &releases[1],
            end1,
            second_sourcing.as_ref().map_or_else(Box::default, |arena| {
                super::memory::sources(arena, second_sources, &mut EngineBudget::new(1 << 20))
                    .unwrap()
            }),
            nonce(2),
            routes,
        ),
    ];
    let sourcing = controls.scope(sourcing);
    let mut scene = assemble((owner, control), nets, storage, clients, sourcing, 0);
    let spare = move |bytes: &mut [u8; 16]| match nonces {
        Some(drawn) => {
            *bytes = spare_nonce(drawn[1]);
            Ok(())
        }
        None => super::auth::os_entropy(bytes),
    };
    scene.buffers = Some(buffers);
    scene.spare = Some(configured_client(
        0,
        first,
        &pools[2],
        &releases[2],
        spare_end,
        super::memory::sources(spare_sourcing, sources, &mut EngineBudget::new(1 << 20)).unwrap(),
        spare,
        super::client_tests::routes(),
    ));
    scene
}

/// A scene over a started owner and its two clients: the clients open their
/// sessions in order, starting at turn `turn`, and each learns a GET
/// template from a frame its link clears before the owner polls.
pub(super) fn assemble<'s, 'm>(
    (mut owner, control): (TestOwner<'s, 'm, 'm>, SimControl),
    nets: [Rc<RefCell<Net<'m>>>; 2],
    storage: &'s Storage<TestPlatform>,
    mut clients: [Client<'m, LinkEnd<'m>>; 2],
    sourcing: Scoped<'m>,
    mut turn: u64,
) -> Scene<'s, 'm> {
    let live = owner.readiness() == crate::storage::Readiness::Live;
    for client in &mut clients {
        if live {
            turn = open(client, &mut owner, &control, &nets, turn);
        }
    }
    let mut scene = unopened((owner, control), nets, storage, clients, sourcing, turn);
    if live {
        scene.refresh(0);
        scene.refresh(1);
    }
    scene
}

/// A scene over a started owner and its two clients at turn `turn`, whose
/// clients hold whatever sessions they opened before and whose GET
/// templates stay blank.
pub(super) fn unopened<'s, 'm>(
    (owner, control): (TestOwner<'s, 'm, 'm>, SimControl),
    nets: [Rc<RefCell<Net<'m>>>; 2],
    storage: &'s Storage<TestPlatform>,
    clients: [Client<'m, LinkEnd<'m>>; 2],
    sourcing: Scoped<'m>,
    turn: u64,
) -> Scene<'s, 'm> {
    let rings = [0, 1].map(|peer| {
        KeyRing::load(
            &PRINCIPALS[peer..=peer],
            &entries()[peer..=peer],
            1,
            &mut EngineBudget::new(1 << 20),
        )
        .unwrap()
    });
    let blank = super::serve::header(Kind::Get, 0, [0; 32]);
    Scene {
        owner,
        control,
        nets,
        storage,
        clients,
        spare: None,
        buffers: None,
        sourcing,
        rings,
        templates: [blank; 2],
        template_ids: [None; 2],
        sequences: [0; 2],
        turn,
        audit: None,
    }
}

pub(crate) fn request(slot: u16, generation: u64) -> u64 {
    u64::from(slot) << 48 | generation
}

pub(crate) fn prepare(serial: u64, body_len: u32, ttl_ms: u32) -> impl FnOnce(&mut Header) {
    move |header| {
        header.allocation = serial;
        header.metadata_len = 0;
        header.body_len = body_len;
        header.total = u64::from(body_len);
        header.count = FragmentGeometry::fragments(u64::from(body_len)) as u32;
        header.remaining_ms = ttl_ms;
    }
}

pub(super) fn cancel(serial: u64) -> impl FnOnce(&mut Header) {
    move |header| header.allocation = serial
}

pub(super) fn error(header: &Header) -> Option<Status> {
    (header.kind == Kind::PutError).then(|| Status::from_wire(header.status).unwrap())
}

pub(super) fn hits_answered(owner: &TestOwner<'_, '_, '_>) {
    let begun = std::time::Instant::now();
    while owner.uploads_and_hits_owed()[1]
        .iter()
        .any(|owed| *owed > 0)
    {
        assert!(
            begun.elapsed() < PATIENCE,
            "a checking thread left a hit's bytes unanswered"
        );
        std::thread::sleep(std::time::Duration::from_micros(50));
    }
}

impl<'s, 'm> Scene<'s, 'm> {
    pub(super) fn refresh(&mut self, peer: usize) {
        let crc = Crc32c::detect();
        // A decided earlier template leaves the client's table and frees its wire slot; an undecided one stays live beside the new template.
        if let Some(ended) = self.template_ids[peer].take() {
            let _ = self.clients[peer].retire(ended);
        }
        let id = self.clients[peer]
            .get(key(9), 0, 1 << 20, self.turn * 100, 30_000_000)
            .unwrap();
        self.template_ids[peer] = Some(id);
        self.clients[peer].poll(self.turn * 100);
        let template = self.nets[peer]
            .borrow()
            .peek(1)
            .and_then(|bytes| parse(crc, &bytes, false).ok().map(|frame| frame.header()))
            .expect("the GET toward the owner");
        self.nets[peer].borrow_mut().clear(1);
        self.sequences[peer] = template.sequence;
        self.templates[peer] = template;
    }

    /// The owner's datagram accounts against what the scene's links
    /// delivered toward it, end 1 of each link.
    pub(super) fn accounts(&self) -> Result<(), super::observe::Failure> {
        accounts_of(&self.owner, &self.nets)
    }

    pub(super) fn template(&self, peer: usize) -> Header {
        self.templates[peer]
    }

    /// The handle of the GET whose header [`template`](Self::template) returns.
    pub(super) fn template_id(&self, peer: usize) -> RequestId {
        self.template_ids[peer].expect("a refreshed template")
    }

    pub(super) fn reopen(&mut self, peer: usize) {
        self.open(peer);
        self.refresh(peer);
    }

    /// Opens a session for client `peer` and drives it until it is active.
    pub(super) fn open(&mut self, peer: usize) {
        let start = self.turn;
        self.clients[peer].session(start * 100);
        while self.clients[peer].state() != SessionState::Active {
            assert!(self.turn < start + 5_000, "the session opened");
            self.turn = drive(
                &mut [&mut self.clients[peer]],
                &mut self.owner,
                &self.control,
                &self.nets,
                self.turn,
                1,
                |_| false,
            );
            self.audited();
        }
    }

    pub(crate) fn frame(
        &mut self,
        peer: usize,
        kind: Kind,
        request: u64,
        name: u8,
        edit: impl FnOnce(&mut Header),
    ) -> Header {
        self.sequences[peer] += 1;
        let base = Header {
            request,
            sequence: self.sequences[peer],
            key: key(name),
            ..self.templates[peer]
        };
        let (mut header, _) = put_frame(kind, &base);
        edit(&mut header);
        header
    }

    /// The next GET from `peer` for `request` and key `name`: the peer's
    /// learned GET template under the session's next sequence number.
    pub(super) fn get(&mut self, peer: usize, request: u64, name: u8) -> Header {
        self.sequences[peer] += 1;
        Header {
            request,
            sequence: self.sequences[peer],
            key: key(name),
            ..self.templates[peer]
        }
    }

    /// The object that answered `request` toward `peer` since the last call, each piece at the offset that its frame
    /// states. `None` where a frame of another kind answered, where the frames state no one length, or where the
    /// fragments are not each of the stated count once; the link keeps none of its frames.
    pub(super) fn answered(&mut self, peer: usize, request: u64) -> Option<Vec<u8>> {
        let crc = Crc32c::detect();
        let (mut object, mut seen, mut whole) = (Vec::new(), Vec::new(), true);
        let mut stated = None;
        self.nets[peer].borrow_mut().retain(0, |bytes| {
            if let Ok(frame) = parse(crc, bytes, false)
                && frame.header().request == request
            {
                let header = frame.header();
                let (at, piece) = (header.offset as usize, frame.raw_body());
                // The first frame's length and count are the reply's: a later frame that states others fails it.
                let (total, count) = *stated.get_or_insert((header.total, header.count));
                object.resize(total as usize, 0);
                seen.resize(count as usize, 0_u32);
                whole &=
                    header.kind == Kind::Data && (total, count) == (header.total, header.count);
                match object.get_mut(at..at + piece.len()) {
                    Some(place) => place.copy_from_slice(piece),
                    None => whole = false,
                }
                match seen.get_mut(header.index as usize) {
                    Some(count) => *count += 1,
                    None => whole = false,
                }
            }
            false
        });
        (whole && !seen.is_empty() && seen.iter().all(|&count| count == 1)).then_some(object)
    }

    /// Every frame the owner sent toward `peer` since the last call, parsed,
    /// in send order; the link keeps none of them.
    pub(super) fn sent(&mut self, peer: usize) -> Vec<Header> {
        let sent = self.sent_whole(peer).into_iter();
        sent.map(|(header, _)| header).collect()
    }

    /// [`sent`](Self::sent) with the body of each frame.
    pub(super) fn sent_whole(&mut self, peer: usize) -> Vec<(Header, Vec<u8>)> {
        let crc = Crc32c::detect();
        let mut sent = Vec::new();
        self.nets[peer].borrow_mut().retain(0, |bytes| {
            if let Ok(frame) = parse(crc, bytes, false) {
                sent.push((frame.header(), frame.raw_body().to_vec()));
            }
            false
        });
        sent
    }

    /// The storage's raw byte ledger.
    fn ledger(&self) -> RawPartition {
        self.storage.pool_report().unwrap().ledger.unwrap().raw
    }

    /// Whether the owner's storage maps key `name` now: a lookup through a
    /// fresh registration acquires it.
    pub(super) fn visible(&self, name: u8) -> bool {
        let mut reader = self.storage.register().unwrap();
        reader
            .lookup(&key(name), 4, &mut WorkBudget::new(1 << 16))
            .is_ok()
    }

    pub(super) fn media(&self) -> Media<'s> {
        media_of(self.storage, &self.control, &self.owner)
    }

    pub(super) fn turns(&mut self, turns: u64) {
        for _ in 0..turns {
            self.turn_with(&mut []);
        }
    }

    /// One turn as one controller round of `lead`'s steps, every link's
    /// advance, the disk's tick and the owner's poll, in that listed order
    /// under the legacy schedule and in the order the thread's schedule
    /// picks otherwise.
    pub(super) fn turn_with(&mut self, lead: &mut [Step<'_, 'm>]) {
        self.turn_then(lead, &mut |_, _| {});
    }

    /// [`turn_with`](Self::turn_with), running `after` in the owner's action
    /// right after its poll, so `after` acts on what that poll did, such as a
    /// write it submitted or a frame it sent, before a later action of the
    /// round changes it.
    pub(super) fn turn_then(&mut self, lead: &mut [Step<'_, 'm>], after: &mut After<'_, 'm>) {
        let turn = self.turn;
        let now = turn * 100;
        {
            let clients = RefCell::new(&mut self.clients);
            let clients = &clients;
            let nets = &self.nets;
            let mut steps: Vec<_> = lead
                .iter_mut()
                .map(|(actor, step)| (*actor, move || step(&mut clients.borrow_mut(), nets, now)))
                .collect();
            let mut advances: Vec<_> = nets
                .iter()
                .map(|net| move || net.borrow_mut().advance(turn))
                .collect();
            let control = &self.control;
            let mut tick = || control.tick(64);
            let owner = &mut self.owner;
            let mut poll = || {
                owner.poll(now);
                after(control, nets);
            };
            let mut acts = Vec::new();
            for (actor, step) in &mut steps {
                acts.push(Act::new(*actor, step));
            }
            push_each(&mut acts, Actor::Link, &mut advances);
            acts.push(Act::new(Actor::Disk(0), &mut tick));
            acts.push(Act::new(Actor::Owner(0), &mut poll));
            round(&mut acts);
        }
        self.turn += 1;
        self.audited();
    }

    /// The audit checks the owner's state after each turn.
    fn audited(&self) {
        self.owner.assert_writes_counted();
        if let Some(audit) = &self.audit {
            audit(&self.owner);
        }
    }

    /// Turns every link and polls the owner as one controller round per
    /// poll, leaving the disk untouched.
    pub(crate) fn polls(&mut self, polls: u64) {
        for _ in 0..polls {
            let turn = self.turn;
            let nets = &self.nets;
            let mut advances: Vec<_> = nets
                .iter()
                .map(|net| move || net.borrow_mut().advance(turn))
                .collect();
            let owner = &mut self.owner;
            let mut poll = || owner.poll(turn * 100);
            let mut acts = Vec::new();
            push_each(&mut acts, Actor::Link, &mut advances);
            acts.push(Act::new(Actor::Owner(0), &mut poll));
            round(&mut acts);
            self.turn += 1;
            self.audited();
        }
    }

    pub(crate) fn inject(&mut self, peer: usize, header: &Header) {
        self.inject_edited(peer, header, &[], |_| {});
    }

    pub(super) fn inject_edited(
        &mut self,
        peer: usize,
        header: &Header,
        body: &[u8],
        edit: impl FnOnce(&mut [u8]),
    ) {
        let datagram = self.sealed(peer, header, body, edit);
        self.nets[peer].borrow_mut().inject(1, &datagram);
    }

    /// The datagram of `header` and `body` toward the owner, its encoded header edited by `edit` and then tagged under
    /// peer `peer`'s key.
    pub(super) fn sealed(
        &self,
        peer: usize,
        header: &Header,
        body: &[u8],
        edit: impl FnOnce(&mut [u8]),
    ) -> Vec<u8> {
        let crc = Crc32c::detect();
        let mut encoded = [0u8; HEADER_LEN];
        encode(crc, header, [body, &[]], &mut encoded).unwrap();
        edit(&mut encoded);
        let mut digest = [0; 16];
        let input = self.rings[peer]
            .mac_input(
                PeerId(0),
                &encoded,
                [body, &[]],
                (OWNER.endpoint, Direction::ClientToOwner),
                &mut digest,
            )
            .unwrap();
        let tag = self.rings[peer].tag(PeerId(0), &input).unwrap();
        seal(&mut encoded, tag);
        self.rings[peer].datagram(
            PeerId(0),
            (OWNER.endpoint, Direction::ClientToOwner),
            &encoded,
            body,
        )
    }

    pub(super) fn fragment(
        &mut self,
        at: u64,
        serial: u64,
        object: &[u8],
        index: u32,
    ) -> (Header, Vec<u8>) {
        self.fragment_from(1, at, serial, 5, object, index)
    }

    /// The DATA frame of fragment `index` of `object` from `peer` for key `name`.
    pub(super) fn fragment_from(
        &mut self,
        peer: usize,
        at: u64,
        serial: u64,
        name: u8,
        object: &[u8],
        index: u32,
    ) -> (Header, Vec<u8>) {
        let start = index as usize * FRAGMENT_LEN as usize;
        let body = object[start..(start + FRAGMENT_LEN as usize).min(object.len())].to_vec();
        let total = object.len() as u64;
        let header = self.frame(peer, Kind::PutData, at, name, |header| {
            header.allocation = serial;
            header.metadata_len = 0;
            header.body_len = total as u32;
            header.total = total;
            header.count = FragmentGeometry::fragments(total) as u32;
            header.index = index;
            header.offset = start as u64;
            header.datagram_len = body.len() as u32;
        });
        (header, body)
    }

    fn put_data(&mut self, header: &Header, body: &[u8]) -> Vec<Header> {
        self.inject_edited(1, header, body, |_| {});
        self.turns(4);
        self.replies(1)
    }

    pub(super) fn replies(&mut self, peer: usize) -> Vec<Header> {
        let crc = Crc32c::detect();
        let mut replies = Vec::new();
        self.nets[peer].borrow_mut().retain(0, |bytes| {
            if let Ok(frame) = parse(crc, bytes, false)
                && frame.header().kind.is_put()
            {
                replies.push(frame.header());
            }
            false
        });
        replies
    }

    /// PUT ACK grants are cumulative: the largest grant for `(request, serial)` authorizes fragment indices below that grant.
    fn take_put_grant(&mut self, peer: usize, request: u64, serial: u64) -> u32 {
        let crc = Crc32c::detect();
        let mut grant = 0;
        self.nets[peer].borrow_mut().retain(0, |bytes| {
            if let Ok(frame) = parse(crc, bytes, false) {
                let header = frame.header();
                if (header.kind, header.request, header.allocation)
                    == (Kind::PutAck, request, serial)
                {
                    grant = grant.max(header.grant);
                    return false;
                }
            }
            true
        });
        grant
    }

    fn send(&mut self, peer: usize, header: &Header) -> Vec<Header> {
        self.inject(peer, header);
        self.turns(4);
        self.replies(peer)
    }

    pub(super) fn one(&mut self, peer: usize, header: &Header) -> Header {
        let replies = self.send(peer, header);
        assert_eq!(replies.len(), 1, "{replies:?}");
        replies[0]
    }

    pub(super) fn fetch(&mut self, name: u8) -> Vec<u8> {
        let (outcome, bytes) = self.read(0, name, 0);
        assert_eq!(outcome, Some(super::fetch::Outcome::Complete));
        bytes
    }

    pub(super) fn read(
        &mut self,
        reader: usize,
        name: u8,
        metadata_cap: u32,
    ) -> (Option<super::fetch::Outcome>, Vec<u8>) {
        let id = self.clients[reader]
            .get(
                key(name),
                metadata_cap,
                1 << 20,
                self.turn * 100,
                30_000_000,
            )
            .unwrap();
        let mut bytes = Vec::new();
        let (mut outcome, mut left) = (None, 0);
        for _ in 0..4_000 {
            self.read_round(reader);
            hits_answered(&self.owner);
            if outcome.is_some() {
                left -= 1;
                if left == 0 {
                    break;
                }
                continue;
            }
            while let Some(fragment) = self.clients[reader].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
            outcome = self.clients[reader].outcome(id);
            if outcome.is_some() {
                assert!(self.clients[reader].retire(id));
                if outcome != Some(super::fetch::Outcome::Complete) {
                    break;
                }
                left = super::owner_tests::RECEIPT_TURNS;
            }
        }
        (outcome, bytes)
    }

    /// One round with `reader` as its one client: the links advance, the reader polls, the device ticks, the owner polls, and the scene's audit reads the owner.
    pub(super) fn read_round(&mut self, reader: usize) {
        let turn = self.turn;
        let now = turn * 100;
        {
            let nets = &self.nets;
            let mut advances: Vec<_> = nets
                .iter()
                .map(|net| move || net.borrow_mut().advance(turn))
                .collect();
            let client = &mut self.clients[reader];
            let mut client_poll = || {
                let _ = client.poll(now);
            };
            let control = &self.control;
            let mut tick = || control.tick(64);
            let owner = &mut self.owner;
            let mut owner_poll = || owner.poll(now);
            let mut acts = Vec::new();
            push_each(&mut acts, Actor::Link, &mut advances);
            acts.push(Act::new(Actor::Client(reader as u16), &mut client_poll));
            acts.push(Act::new(Actor::Disk(0), &mut tick));
            acts.push(Act::new(Actor::Owner(0), &mut owner_poll));
            round(&mut acts);
        }
        self.turn += 1;
        self.audited();
    }

    pub(super) fn live(&self) -> u32 {
        self.owner.census().live()
    }

    pub(crate) fn begin(&mut self, peer: usize, at: u64, name: u8) -> u64 {
        let begin = self.frame(peer, Kind::PutBegin, at, name, |_| {});
        let authority = self.one(peer, &begin);
        assert_eq!(authority.kind, Kind::PutAuthority, "{authority:?}");
        assert_ne!(authority.allocation, 0);
        authority.allocation
    }
}

/// A PUT BEGIN from each peer arrives in one receive batch, one next to the other. The owner computes both tags in one pass of two chains, and each BEGIN is answered with its authority.
#[test]
fn adjacent_put_control_frames_authenticate_in_one_paired_computation() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let dropped = scene.owner.report().dropped;
        super::owner::PAIRED_BARE.with(|count| count.set(0));
        for peer in 0..2 {
            let begin = scene.frame(peer, Kind::PutBegin, at, 5 + peer as u8, |_| {});
            scene.inject(peer, &begin);
        }
        scene.turns(4);
        assert_eq!(
            super::owner::PAIRED_BARE.with(std::cell::Cell::get),
            2,
            "the two BEGINs took their tags from one paired computation"
        );
        for peer in 0..2 {
            let kinds: Vec<_> = scene.replies(peer).iter().map(|reply| reply.kind).collect();
            assert_eq!(kinds, [Kind::PutAuthority], "peer {peer}");
        }
        assert_eq!(scene.owner.report().dropped, dropped);
    });
}

/// Of two adjacent PUT BEGINs, peer 0's carries a tag computed under peer 1's key. The paired computation refuses that frame alone: the owner drops it and answers peer 1's BEGIN.
#[test]
fn a_wrongly_tagged_control_frame_in_a_pair_is_dropped_alone() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let dropped = scene.owner.report().dropped;
        super::owner::PAIRED_BARE.with(|count| count.set(0));
        let forged = scene.frame(0, Kind::PutBegin, at, 5, |_| {});
        let encoded = scene.sealed(1, &forged, &[], |_| {});
        scene.nets[0].borrow_mut().inject(1, &encoded);
        let begin = scene.frame(1, Kind::PutBegin, at, 6, |_| {});
        scene.inject(1, &begin);
        scene.turns(4);
        assert_eq!(
            super::owner::PAIRED_BARE.with(std::cell::Cell::get),
            2,
            "the two BEGINs shared one paired computation"
        );
        assert_eq!(
            scene.owner.report().dropped,
            dropped + 1,
            "the wrongly tagged BEGIN is dropped"
        );
        assert!(scene.replies(0).is_empty(), "and gets no answer");
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutAuthority]);
    });
}

#[test]
fn a_lost_authority_or_ready_replays_the_same_attempt() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        assert_eq!(scene.begin(1, at, 5), serial);
        assert_eq!(scene.live(), 1);
        let first = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        let ready = scene.one(1, &first);
        let fields = |header: &Header| {
            (
                header.kind,
                header.allocation,
                header.total,
                header.count,
                header.grant,
            )
        };
        assert_eq!(fields(&ready), (Kind::PutReady, serial, 100, 1, 1));
        let resent = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(fields(&scene.one(1, &resent)), fields(&ready));
        assert_eq!(scene.begin(1, at, 5), serial);
        assert_eq!(scene.live(), 1);
        let counted = scene.owner.put_report().refused_in_progress;
        let other = scene.frame(0, Kind::PutBegin, request(1, 1), 5, |_| {});
        assert_eq!(error(&scene.one(0, &other)), Some(Status::InProgress));
        assert_eq!(scene.owner.put_report().refused_in_progress, counted + 1);
        assert_eq!(scene.live(), 1, "the key holds one attempt");
        assert_eq!(
            scene.begin(1, at, 5),
            serial,
            "the refused request left the upload as it was"
        );
        // The refusal was for the live upload alone: once it is cancelled, the key takes the other peer's next request.
        let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        assert_eq!(error(&scene.one(1, &stop)), Some(Status::Cancelled));
        scene.turns(20);
        assert_ne!(scene.begin(0, request(1, 2), 5), serial);
    });
}

/// A duplicate of a live upload's frame that names its request with a changed fingerprint is answered
/// `ConflictingRequest` and leaves the upload as it was: before its PREPARE, a BEGIN of another key, a BEGIN that
/// names version 1 where the upload began at version 0, a PREPARE of another serial and a CANCEL of another key;
/// once it is READY, a PREPARE of another length, time to live or serial and a BEGIN of another key. The
/// unchanged BEGIN is still answered with the AUTHORITY of the same serial, the unchanged PREPARE is answered
/// READY both times, and the upload then publishes its exact bytes.
#[test]
fn a_changed_prepare_conflicts_and_keeps_the_authority() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let changed = [
            scene.frame(1, Kind::PutBegin, at, 6, |_| {}),
            scene.frame(1, Kind::PutBegin, at, 5, |header| header.offset = 1),
            scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial + 1, 100, 60_000)),
            scene.frame(1, Kind::PutCancel, at, 6, cancel(serial)),
        ];
        for header in changed {
            assert_eq!(
                error(&scene.one(1, &header)),
                Some(Status::ConflictingRequest),
                "{:?} of version {} before the PREPARE",
                header.kind,
                header.offset
            );
            assert_eq!(scene.live(), 1);
        }
        assert_eq!(
            scene.begin(1, at, 5),
            serial,
            "the unchanged BEGIN still replays the upload's AUTHORITY"
        );
        let first = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(scene.one(1, &first).kind, Kind::PutReady);
        for changed in [
            prepare(serial, 200, 60_000),
            prepare(serial, 100, 120_000),
            prepare(serial + 1, 100, 60_000),
        ] {
            let header = scene.frame(1, Kind::PutPrepare, at, 5, changed);
            assert_eq!(
                error(&scene.one(1, &header)),
                Some(Status::ConflictingRequest)
            );
        }
        let rekeyed = scene.frame(1, Kind::PutBegin, at, 6, |_| {});
        assert_eq!(
            error(&scene.one(1, &rekeyed)),
            Some(Status::ConflictingRequest)
        );
        let resent = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(scene.one(1, &resent).kind, Kind::PutReady);
        assert_eq!(scene.live(), 1);
        let object = payload(100, 9);
        assert_eq!(finish_named(&mut scene, at, serial, 5, &object), None);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn prepare_refusals_end_the_attempt_with_their_status() {
    scene(&PRINCIPALS, |mut scene| {
        // Each row: what the storage clock reads at the PREPARE, in nanoseconds, whether the storage is closed first, the status the PREPARE ends with, the body length and the life in milliseconds. The `Expired` rows prepare a life of 400 ms. From a sample of 2.2 s it ends at 2.6 s, which rounds down to the whole second 2 that the sample has already passed; from a sample of 2.0 s it ends at 2.4 s, which rounds down to the sample itself, and a sample on the end's whole second has reached it. The `Closed` row stands last, since the closed storage refuses every later BEGIN.
        let cases = [
            (Some(1), false, Status::TooLarge, BODY_CAP + 1, 1_000),
            (None, false, Status::ClockUnavailable, 100, 1_000),
            (
                Some(u64::MAX - 1),
                false,
                Status::InvalidRequest,
                100,
                1_000,
            ),
            (
                Some((u64::from(u32::MAX) - 1) * 1_000_000_000),
                false,
                Status::InvalidRequest,
                100,
                1_000,
            ),
            (Some(2_200_000_000), false, Status::Expired, 100, 400),
            (Some(2_000_000_000), false, Status::Expired, 100, 400),
            (Some(1), true, Status::Closed, 100, 1_000),
        ];
        for (n, (clock, close, status, body, life)) in cases.into_iter().enumerate() {
            let at = request(1, n as u64 + 1);
            let name = 10 + n as u8;
            let serial = scene.begin(1, at, name);
            set_clock(scene.storage, &[clock]);
            if close {
                scene.storage.close();
            }
            let before = scene.owner.put_report();
            let header = scene.frame(1, Kind::PutPrepare, at, name, prepare(serial, body, life));
            scene.inject(1, &header);
            scene.turns(1);
            assert_eq!(scene.live(), 0, "{status:?} ended in the PREPARE's turn");
            scene.turns(3);
            let replies = scene.replies(1);
            assert_eq!(replies.len(), 1, "{status:?}: {replies:?}");
            assert_eq!(error(&replies[0]), Some(status), "{status:?}");
            set_clock(scene.storage, &[Some(1)]);
            assert_eq!(
                scene.ledger().reserved,
                0,
                "{status:?} left no extent reserved"
            );
            let refused = scene.owner.put_report();
            let counts = |report: &PutReport| {
                (
                    report.reserve_refused,
                    report.failed_other,
                    refusal_parts(report),
                )
            };
            assert_eq!(
                counts(&refused),
                (before.reserve_refused + 1, before.failed_other + 1, [0; 4]),
                "{status:?}"
            );
            let resent = scene.frame(1, Kind::PutPrepare, at, name, prepare(serial, body, life));
            assert_eq!(
                error(&scene.one(1, &resent)),
                Some(status),
                "the row replays"
            );
            assert_eq!(
                counts(&scene.owner.put_report()),
                counts(&refused),
                "{status:?}: the replay counts nothing"
            );
            // The refused row keeps the shape its PREPARE named. A resend whose life is one millisecond longer names the request with another fingerprint, so it is answered `ConflictingRequest` whatever refused the first PREPARE. A row that dropped its shape would match the resend and replay `status`.
            let longer = prepare(serial, body, life + 1);
            let changed = scene.frame(1, Kind::PutPrepare, at, name, longer);
            assert_eq!(
                error(&scene.one(1, &changed)),
                Some(Status::ConflictingRequest),
                "{status:?}: a resend with another life conflicts"
            );
            scene.turns(50);
        }
    });
}

/// The control of the refusals above: the same steps with a body inside the cap and admission open. The PREPARE is answered READY, the upload stays live, and neither it nor its resend moves `reserve_refused` or a pressure part, so a refusal alone accounts for the count.
#[test]
fn an_admitted_prepare_counts_no_refusal() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let counts = |report: &PutReport| (report.reserve_refused, refusal_parts(report));
        let before = counts(&scene.owner.put_report());
        let header = scene.frame(1, Kind::PutPrepare, at, 10, prepare(serial, 100, 1_000));
        let reply = scene.one(1, &header);
        assert_eq!(
            (reply.kind, error(&reply)),
            (Kind::PutReady, None),
            "the PREPARE is admitted"
        );
        assert_eq!(scene.live(), 1, "the upload stays live");
        assert_eq!(
            counts(&scene.owner.put_report()),
            before,
            "an admitted PREPARE counts no refusal"
        );
        let resent = scene.frame(1, Kind::PutPrepare, at, 10, prepare(serial, 100, 1_000));
        let reply = scene.one(1, &resent);
        assert_eq!(
            (reply.kind, error(&reply)),
            (Kind::PutReady, None),
            "the resent PREPARE is answered READY"
        );
        assert_eq!(
            counts(&scene.owner.put_report()),
            before,
            "a resent admitted PREPARE counts no refusal"
        );
    });
}

/// The control of the `Expired` rows above: the same life of 400 ms from a sample of 2.6 s ends at 3.0 s, a whole second the sample has not reached, so the PREPARE is answered READY and the upload stays live. The clock's next reading is that end itself: the reservation judges the end against the sample it computed it from, so a later reading refuses nothing.
#[test]
fn a_prepare_whose_end_lies_ahead_is_granted() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        set_clock(scene.storage, &[Some(2_600_000_000), Some(3_000_000_000)]);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, prepare(serial, 100, 400));
        let reply = scene.one(1, &header);
        assert_eq!(
            (reply.kind, error(&reply)),
            (Kind::PutReady, None),
            "the PREPARE is granted"
        );
        assert_eq!(scene.live(), 1, "the upload stays live");
    });
}

/// Two PREPAREs of one turn count their lives from one sample. The clock reads 9.9995 s at the first and 10.0005 s behind it, and each asks for 5 s. By hand: 14.9995 s rounds down to an end of 14 s for both, ahead of the 15.0005 s to which the second one's life runs. A reservation that reads the clock at each PREPARE ends the second at 15 s and serves it at 14 s.
#[test]
fn the_prepares_of_a_turn_count_their_lives_from_one_sample() {
    scene(&PRINCIPALS, |mut scene| {
        let prepares = [(0, 5), (1, 6)].map(|(peer, name)| {
            let at = request(1, 1);
            let serial = scene.begin(peer, at, name);
            let edit = prepare(serial, 0, 5_000);
            (peer, scene.frame(peer, Kind::PutPrepare, at, name, edit))
        });
        set_clock(scene.storage, &[Some(9_999_500_000), Some(10_000_500_000)]);
        for (peer, header) in &prepares {
            scene.inject(*peer, header);
        }
        scene.turns(8);
        assert_eq!(scene.owner.put_report().published, 2, "premise");
        for (clock, live) in [(13_999_999_999, true), (14_000_000_000, false)] {
            set_clock(scene.storage, &[Some(clock)]);
            let found = [5, 6].map(|name| scene.visible(name));
            assert_eq!(found, [live; 2], "the clock at {clock}");
        }
    });
}

/// A life that ends within a second is judged on a sample taken for its own PREPARE, behind another PREPARE of the turn. By hand: 400 ms from 2.6005 s end at 3 s, which lies ahead, so the upload is granted, where the turn's sample of 2.5995 s gives an end of 2 s that has passed. 1 ms from 3.0005 s ends at 3 s, which has passed, so the upload is refused, where the turn's sample of 2.9995 s gives an end of 3 s that lies ahead.
#[test]
fn a_life_that_ends_within_a_second_is_judged_on_its_own_sample() {
    let cases = [
        ([2_599_500_000, 2_600_500_000], 400, None),
        ([2_999_500_000, 3_000_500_000], 1, Some(Status::Expired)),
    ];
    for (clocks, ttl_ms, refusal) in cases {
        scene(&PRINCIPALS, |mut scene| {
            let prepares = [(0, 5, 60_000), (1, 6, ttl_ms)].map(|(peer, name, ttl_ms)| {
                let at = request(1, 1);
                let serial = scene.begin(peer, at, name);
                let edit = prepare(serial, 100, ttl_ms);
                (peer, scene.frame(peer, Kind::PutPrepare, at, name, edit))
            });
            set_clock(scene.storage, &clocks.map(Some));
            for (peer, header) in &prepares {
                scene.inject(*peer, header);
            }
            scene.turns(4);
            let told = [0, 1].map(|peer| {
                let replies = scene.replies(peer);
                replies.iter().map(error).collect::<Vec<_>>()
            });
            assert_eq!(told, [vec![None], vec![refusal]], "{clocks:?}");
        });
    }
}

/// The publications of one turn judge the age of the volume's wall-clock reading on one sample. The reading's own sample stands at 5 s. In a turn whose first sample reads 999,999 ns past it and whose later ones read 1,000,001 ns past it, two uploads publish. By hand: the reading is under its millisecond at the turn's sample, so it serves both, and the report keeps 5 s. A publication that reads the clock for the age takes a new reading for the second. The next turn's sample reads past the millisecond, so its publication takes a new reading.
#[test]
fn the_publications_of_a_turn_judge_the_wall_clock_reading_s_age_on_one_sample() {
    const READ_AT: u64 = 5_000_000_000;
    const PAST: u64 = READ_AT + 1_000_001;
    scene(&PRINCIPALS, |mut scene| {
        let trusted_at = |scene: &Scene<'_, '_>| scene.owner.volume_report().clock.last_trusted_at;
        let prepared = |scene: &mut Scene<'_, '_>, peer: usize, generation: u64| {
            let (at, name) = (
                request(1, generation),
                10 * peer as u8 + generation as u8 + 10,
            );
            scene.replies(peer);
            let serial = scene.begin(peer, at, name);
            scene.frame(peer, Kind::PutPrepare, at, name, prepare(serial, 0, 60_000))
        };
        set_clock(scene.storage, &[Some(READ_AT)]);
        let header = prepared(&mut scene, 1, 1);
        scene.inject(1, &header);
        scene.turns(8);
        assert_eq!(
            (scene.owner.put_report().published, trusted_at(&scene)),
            (1, Some(READ_AT)),
            "premise: the first publication takes the reading"
        );
        let headers = [(0, 1), (1, 2)]
            .map(|(peer, generation)| (peer, prepared(&mut scene, peer, generation)));
        for (peer, header) in &headers {
            scene.inject(*peer, header);
        }
        let mut counts = Vec::new();
        for _ in 0..8 {
            set_clock(scene.storage, &[Some(READ_AT + 999_999), Some(PAST)]);
            scene.turns(1);
            counts.push(scene.owner.put_report().published);
        }
        counts.dedup();
        assert_eq!(counts, [1, 3], "premise: both publish in one turn");
        assert_eq!(
            trusted_at(&scene),
            Some(READ_AT),
            "the reading serves both publications of the turn"
        );
        set_clock(scene.storage, &[Some(PAST)]);
        let header = prepared(&mut scene, 1, 3);
        scene.inject(1, &header);
        scene.turns(8);
        assert_eq!(
            (scene.owner.put_report().published, trusted_at(&scene)),
            (4, Some(PAST)),
            "a later turn takes a new reading"
        );
    });
}

/// The `Expired` refusal stands ahead of the storage claim. With the pool gate held, a PREPARE whose end lies ahead reaches the claim, which the held gate refuses, and ends `Contended`; under the same hold the PREPARE of the first `Expired` row reads `Expired` and not the claim's `Contended`. A check placed behind the claim, whose refusal `reserve` returns where the claim is made, would read `Contended` for both.
#[test]
fn a_prepare_whose_end_has_passed_is_refused_ahead_of_the_storage_claim() {
    scene(&PRINCIPALS, |mut scene| {
        let storage = scene.storage;
        let cases = [
            (2_600_000_000, Status::Contended),
            (2_200_000_000, Status::Expired),
        ];
        for (n, (clock, status)) in cases.into_iter().enumerate() {
            let at = request(1, n as u64 + 1);
            let name = 10 + n as u8;
            let serial = scene.begin(1, at, name);
            set_clock(storage, &[Some(clock)]);
            let header = scene.frame(1, Kind::PutPrepare, at, name, prepare(serial, 100, 400));
            let reply =
                crate::storage::owner_fixture::with_pool_held(storage, || scene.one(1, &header));
            assert_eq!(error(&reply), Some(status), "the sample {clock}");
            assert_eq!(scene.live(), 0, "{status:?} ended the attempt");
        }
    });
}

/// A PREPARE for an object of three extents reaches READY under reservation
/// work that funds the promise and one extent's placement per call, and
/// under work one step short of the promise and a placement, which places
/// nothing at the PREPARE: the placement spans progress turns, each funded
/// with the reservation work, and the fill then primes as a one-extent fill
/// does, with nothing left promised.
#[test]
fn a_multi_extent_prepare_places_over_turns_within_the_reservation_work() {
    for short in [false, true] {
        let (storage, steps, promise_cost) = three_extent_storage();
        let config = OwnerConfig {
            lookup_work: if short {
                promise_cost + steps - 1
            } else {
                promise_cost + steps + 2
            },
            ..OWNER
        };
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
            let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            scene.inject(1, &header);
            scene.polls(1);
            let mut kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
            assert_ne!(
                kinds,
                [Kind::PutError],
                "short {short}: the PREPARE kept its placement"
            );
            let report = scene.owner.put_report();
            assert_eq!(report.reserve_refused, 0, "short {short}");
            assert!(report.place_waits >= 1, "short {short}: {report:?}");
            scene.polls(6);
            kinds.extend(scene.replies(1).iter().map(|reply| reply.kind));
            assert_eq!(kinds, [Kind::PutReady], "short {short}");
            assert_eq!(
                scene.owner.put_report().reserve_refused,
                0,
                "short {short}: the progress turns' placements waited"
            );
            assert_eq!(scene.storage.pool_report().unwrap().escrow_units, 0);
            assert_eq!(scene.live(), 1, "short {short}");
        });
    }
}

/// A reservation work one step short of a placement leaves the PREPARE
/// placing, and the progress turn in the same poll then refuses the PUT with
/// `Contended`; that refusal counts in `reserve_refused` and in no part. The
/// PUT ERROR is the one frame that poll sends, and the later polls send the
/// peer nothing and refuse nothing more. The owner runs with joins off,
/// under which start admits a reservation work this low.
#[test]
fn a_progress_turn_short_of_a_placement_step_counts_in_the_total_alone() {
    let (storage, steps, _) = three_extent_storage();
    let config = OwnerConfig {
        lookup_work: steps - 1,
        follow: super::parked::FollowConfig::OFF,
        ..OWNER
    };
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        assert_eq!((header.metadata_len, header.body_len), THREE_EXTENT_LENGTHS);
        scene.inject(1, &header);
        scene.polls(1);
        let replies = scene.replies(1);
        let kinds: Vec<_> = replies.iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutError]);
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Contended]);
        let report = scene.owner.put_report();
        assert_eq!(report.place_waits, 1, "the PREPARE waited: {report:?}");
        assert_eq!(
            (
                report.reserve_refused,
                refusal_parts(&report),
                report.reserve_refused_bootstrapping
            ),
            (1, [0; 4], 0),
            "{report:?}"
        );
        assert_eq!(report.failed_other, 1, "{report:?}");
        assert_eq!(scene.storage.pool_report().unwrap().escrow_units, 0);
        assert_eq!(scene.live(), 0);
        scene.polls(4);
        assert_eq!(
            (
                scene.replies(1).len(),
                scene.owner.put_report().reserve_refused,
                scene.live()
            ),
            (0, 1, 0),
            "the later polls send and refuse nothing"
        );
    });
}

/// With exactly one placement's steps of reservation work, one step above
/// the refusal, the same BEGIN and PREPARE place over the progress turns and
/// reach READY, and no poll refuses the PUT. The owner runs with joins off,
/// as the refused one does.
#[test]
fn a_progress_turn_funded_for_one_placement_places_the_put_to_ready() {
    let (storage, steps, _) = three_extent_storage();
    let config = OwnerConfig {
        lookup_work: steps,
        follow: super::parked::FollowConfig::OFF,
        ..OWNER
    };
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        assert_eq!((header.metadata_len, header.body_len), THREE_EXTENT_LENGTHS);
        scene.inject(1, &header);
        scene.polls(1);
        let mut kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert!(!kinds.contains(&Kind::PutError), "{kinds:?}");
        assert_eq!(
            (scene.owner.put_report().reserve_refused, scene.live()),
            (0, 1),
            "the PREPARE's poll refuses nothing"
        );
        scene.polls(8);
        kinds.extend(scene.replies(1).iter().map(|reply| reply.kind));
        assert_eq!(kinds, [Kind::PutReady]);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.reserve_refused,
                refusal_parts(&report),
                report.reserve_refused_bootstrapping,
                report.failed_other,
                scene.live()
            ),
            (0, [0; 4], 0, 0, 1),
            "{report:?}"
        );
    });
}

const THREE_EXTENT_LENGTHS: (u32, u32) = (2 * 253_952, 1);

/// A sequence storage that admits an object of three extents. The first
/// number is one placement's steps, the gate try plus the extent work bound.
/// The second is the promise's cost: the steps a reservation spends funding
/// the promise before the first placement's preflight refuses. Service then
/// clears the probe attempt.
fn three_extent_storage() -> (Storage<TestPlatform>, usize, usize) {
    let (metadata_len, body_len) = THREE_EXTENT_LENGTHS;
    let lengths = (Some(metadata_len as usize), Some(body_len as usize));
    let storage = sequence_storage_with_metadata(metadata_len as usize);
    let crate::storage::Decision::Admit(admitted) = storage.decide_admission(lengths.0, lengths.1)
    else {
        panic!("the caps admit the object");
    };
    assert_eq!(admitted.extents(), 3);
    let steps = 1 + storage.pool_report().unwrap().extent_bound;
    let mut probe = WorkBudget::new(steps - 1);
    let refused = storage
        .begin_fill(
            &key(99),
            crate::storage::CacheVersion(0),
            3,
            &mut WorkBudget::new(1 << 10),
        )
        .unwrap()
        .reserve_storage(admitted, lengths.0, lengths.1, 3, &mut probe)
        .err();
    assert_eq!(
        refused,
        Some(crate::storage::FillReserveError::BudgetExhausted)
    );
    let promise_cost = steps - 1 - probe.remaining();
    for _ in 0..4 {
        storage
            .service_fills(
                crate::index::ShardIndex(0),
                3,
                &mut WorkBudget::new(1 << 10),
            )
            .unwrap();
        let _ = storage.service(&mut WorkBudget::new(1 << 10));
    }
    (storage, steps, promise_cost)
}

pub(super) fn three_extents(serial: u64) -> impl FnOnce(&mut Header) {
    let (metadata_len, body_len) = THREE_EXTENT_LENGTHS;
    move |header| {
        prepare(serial, body_len, 1_000)(header);
        header.metadata_len = metadata_len;
        header.total = u64::from(metadata_len + body_len);
        header.count = FragmentGeometry::fragments(header.total) as u32;
    }
}

#[test]
fn begin_refusals_admit_nothing() {
    scene(&PRINCIPALS[1..], |mut scene| {
        let volume = scene.owner.volume_report();
        let denied = scene.frame(0, Kind::PutBegin, request(1, 1), 5, |_| {});
        assert_eq!(
            error(&scene.one(0, &denied)),
            Some(Status::PermissionDenied)
        );
        assert_eq!(scene.live(), 0);
        assert_eq!(scene.owner.volume_report(), volume);
        scene.begin(1, request(1, 1), 5);
        let over = scene.frame(1, Kind::PutBegin, request(0, 1), 6, |_| {});
        assert_eq!(
            error(&scene.one(1, &over)),
            Some(Status::RequestPressure),
            "the peer holds its one PUT"
        );
        assert_eq!(scene.live(), 1);
    });
    scene(&PRINCIPALS, |mut scene| {
        scene.begin(1, request(1, 1), 5);
        scene.begin(0, request(1, 1), 6);
        assert_eq!(scene.live(), 2, "another peer's BEGIN is admitted");
    });
}

/// Peers' frames reach one receive batch in peer order, so peer 0's PREPARE loses the volume before peer 1's BEGIN in the same batch asks for authority.
#[test]
fn a_begin_behind_the_prepare_that_lost_the_volume_is_refused_in_the_same_batch() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(0, at, 5);
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        let empty = scene.frame(0, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        scene.inject(0, &empty);
        let begin = scene.frame(1, Kind::PutBegin, request(1, 1), 6, |_| {});
        scene.inject(1, &begin);
        scene.turns(4);
        assert_eq!(
            scene.replies(0).iter().map(error).collect::<Vec<_>>(),
            [Some(Status::OwnerUnavailable)],
            "the header write lost the volume"
        );
        let replies = scene.replies(1);
        assert_eq!(
            replies.iter().map(error).collect::<Vec<_>>(),
            [Some(Status::OwnerUnavailable)],
            "the BEGIN behind the losing PREPARE finds the lost volume: {replies:?}"
        );
        assert_eq!(scene.live(), 0, "the refused BEGIN acquired nothing");
    });
}

#[test]
fn a_volume_lost_to_a_put_write_refuses_later_begins() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        let empty = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        assert_eq!(
            error(&scene.one(1, &empty)),
            Some(Status::OwnerUnavailable),
            "the header write lost the volume"
        );
        assert_eq!(scene.live(), 0);
        for peer in [1, 0] {
            let begin = scene.frame(peer, Kind::PutBegin, request(0, 1), 6, |_| {});
            assert_eq!(
                error(&scene.one(peer, &begin)),
                Some(Status::OwnerUnavailable),
                "peer {peer}'s BEGIN finds the lost volume"
            );
            assert_eq!(scene.live(), 0, "the refused BEGIN acquired nothing");
        }
    });
}

#[test]
fn a_configuration_over_the_put_caps_refuses_start() {
    for (config, expected) in [
        (
            OwnerConfig {
                put: PutConfig {
                    peer_puts: 2,
                    ..OWNER.put
                },
                ..OWNER
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    puts: 3,
                    peer_puts: 1,
                    ..OWNER.put
                },
                ..OWNER
            },
            OwnerError::FillCapacity {
                puts: 3,
                capacity: 2,
            },
        ),
        (
            OwnerConfig {
                caps: Caps {
                    slots: 1,
                    ..OWNER.caps
                },
                request_slots: 1,
                peer_requests: 1,
                ..OWNER
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                request_slots: 1 << 16,
                ..OWNER
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    commands: 0,
                    ..OWNER.put
                },
                ..OWNER
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    get_backlog: 0,
                    ..OWNER.put
                },
                ..OWNER
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    command_bytes: 0,
                    ..OWNER.put
                },
                ..OWNER
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    command_bytes: 1,
                    ..OWNER.put
                },
                ..OWNER
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    publish_tries: 0,
                    ..PUTLESS.put
                },
                ..PUTLESS
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    publish_work: 0,
                    ahead: 0,
                    ahead_large: 0,
                    ..PUTLESS.put
                },
                ..PUTLESS
            },
            OwnerError::Puts,
        ),
        (
            OwnerConfig {
                put: PutConfig {
                    ahead: 3,
                    ..OWNER.put
                },
                ..OWNER
            },
            OwnerError::Puts,
        ),
    ] {
        let storage = storage(8);
        let buffers = arena(8);
        let receive = pool();
        let (_end, owner_end, _net) = network(64, 8400, 92, [Faults::default(); 2]);
        let ends = if config.request_slots == 1 {
            vec![owner_end]
        } else {
            let (_other, second, _net) = network(64, 8400, 93, [Faults::default(); 2]);
            vec![owner_end, second]
        };
        let refused = start_owner(
            &storage,
            &buffers,
            &receive,
            ends,
            config,
            &PRINCIPALS,
            super::auth::os_entropy,
        );
        let Err((error, budget)) = refused else {
            panic!("{config:?} started");
        };
        assert_eq!(error, expected, "{config:?}");
        assert_eq!(budget, EngineBudget::new(1 << 26));
    }
}

#[test]
fn a_start_whose_receive_pools_fall_short_of_a_put_class_is_refused() {
    use crate::storage::device::{PoolKind, PoolSpec, SMALL_EXTENT};
    use crate::storage::volume_fixture::{BUFFER, arena_of, maintenance_len, specs_with};
    let refused = |class, buffers, needed| {
        Some(OwnerError::PutBuffers {
            class,
            buffers,
            needed,
        })
    };
    for ((write, small), (small_puts, peer_small_puts), expected) in [
        ((2, 1), (0, 0), refused(PutClass::Large, 2, 3)),
        ((3, 1), (0, 0), None),
        ((3, 1), (2, 1), refused(PutClass::Small, 1, 2)),
    ] {
        let storage = storage(8);
        let mut pools = specs_with((8, BUFFER), (write, BUFFER), maintenance_len(), 0);
        pools.push(PoolSpec {
            kind: PoolKind::ReceiveSmall,
            count: small,
            buffer_len: SMALL_EXTENT,
        });
        let buffers = arena_of(TestPlatform::heap(4096), &pools);
        let receive = pool();
        let (_end, owner_end, _net) = network(64, 8384, 92, [Faults::default(); 2]);
        let (_other, second, _net) = network(64, 8384, 93, [Faults::default(); 2]);
        let config = OwnerConfig {
            put: PutConfig {
                small_puts,
                peer_small_puts,
                ..OWNER.put
            },
            ..OWNER
        };
        let started = start_owner(
            &storage,
            &buffers,
            &receive,
            vec![owner_end, second],
            config,
            &PRINCIPALS,
            super::auth::os_entropy,
        );
        let error = started.err().map(|(error, _)| error);
        assert_eq!(error, expected, "{write} {small} {small_puts}");
    }
}

#[test]
fn a_receive_write_pool_that_the_first_segments_of_large_fills_can_hold_whole_refuses_start() {
    let refused = |buffers, needed| {
        Err(OwnerError::PutBuffers {
            class: PutClass::Large,
            buffers,
            needed,
        })
    };
    for (receive, small, (puts, small_puts), expected) in [
        (3, 2, (4, 0), refused(3, 5)),
        (3, 2, (4, 2), Ok(())),
        (2, 3, (4, 2), refused(2, 3)),
        (3, 2, (2, 0), refused(3, 5)),
        (4, 2, (0, 0), refused(4, 5)),
    ] {
        let storage = storage_for_puts(4, 4);
        let buffers = arena_classed((receive, BUFFER), (small, SMALL_EXTENT));
        let pool = pool();
        let (_end, first, _net) = network(64, 8384, 92, [Faults::default(); 2]);
        let (_other, second, _net) = network(64, 8384, 93, [Faults::default(); 2]);
        let config = OwnerConfig {
            put: PutConfig {
                puts,
                peer_puts: puts / 2,
                small_puts,
                peer_small_puts: small_puts / 2,
                ..OWNER.put
            },
            ..FOUR_SLOTS
        };
        let started = start_owner(
            &storage,
            &buffers,
            &pool,
            vec![first, second],
            config,
            &PRINCIPALS,
            super::auth::os_entropy,
        );
        let started = started.map(|_| ()).map_err(|(error, budget)| {
            assert_eq!(budget, EngineBudget::new(1 << 26), "{error:?}");
            error
        });
        assert_eq!(started, expected, "{receive} {small} {puts} {small_puts}");
    }
}

/// Each reserved fill holds two lease credits, the publisher's and its
/// terminal read right's. A lease limit of twice the PUT cap starts the
/// owner, so the fill records hold that many fills and the lease limit alone
/// decides below it: one credit short of two per fill, and one credit per
/// fill, each refuse `FillCapacity` naming half the lease limit, with the
/// budget and the storage unchanged and the bundle whole.
#[test]
fn a_lease_limit_below_the_put_cap_refuses_start() {
    let puts = OWNER.put.puts as usize;
    assert!(puts > 0, "the owner serves PUTs");
    let refused = |lease_limit: usize| {
        Err(OwnerError::FillCapacity {
            puts: OWNER.put.puts,
            capacity: lease_limit / 2,
        })
    };
    for (lease_limit, expected) in [
        (2 * puts, Ok(())),
        (2 * puts - 1, refused(2 * puts - 1)),
        (puts, refused(puts)),
    ] {
        assert_eq!(
            start_or_retry(&storage_leasing(lease_limit), OWNER),
            expected,
            "a lease limit of {lease_limit}"
        );
    }
}

/// [`storage_watched`] at the structural floor of [`OWNER`]'s PUTs, `T`
/// the largest charge, less `below` units, and that floor.
fn floored(below: u64) -> (Storage<TestPlatform>, u64) {
    assert_eq!(
        OWNER.put.puts, PUTS,
        "the default watermarks cover the owner's PUTs"
    );
    let mut floor = 0;
    let storage = storage_watched(|marks| {
        floor = marks.low_units;
        Some(VolumeWatermarks {
            low_units: marks.low_units - below,
            ..marks
        })
    });
    (storage, floor)
}

/// Starts an owner under `config` over `storage`'s volume serving two
/// peers. A refusal comes back with the budget and the storage unchanged,
/// and an owner without PUTs starts over the bundle it returned, so the
/// refusal handed the bundle back whole.
pub(super) fn start_or_retry(
    storage: &Storage<TestPlatform>,
    config: OwnerConfig,
) -> Result<(), OwnerError> {
    let buffers = arena(8);
    let receive = pool();
    let mut device = Device::new(storage, &buffers);
    publish(storage, &mut device, &key(1), 0, &payload(1000, 1));
    let domain = storage.domain_report();
    let (_end, first, _net) = network(64, 8400, 92, [Faults::default(); 2]);
    let (_other, second, _net2) = network(64, 8400, 93, [Faults::default(); 2]);
    let ends = vec![first, second];
    let refusing = start_refusing(
        device,
        storage,
        &receive,
        ends,
        (config, &PRINCIPALS),
        super::auth::os_entropy,
    );
    let Err((refused, mut budget)) = refusing else {
        return Ok(());
    };
    assert_eq!(budget, EngineBudget::new(1 << 26), "{:?}", refused.error);
    assert_eq!(storage.domain_report(), domain, "{:?}", refused.error);
    let entries = entries();
    let keys = keys(&entries, &PRINCIPALS);
    let Refused {
        error,
        bundle,
        transport,
    } = *refused;
    let retried = Owner::start(PUTLESS, bundle, keys, transport, &receive, &mut budget);
    assert!(retried.is_ok(), "the returned bundle starts: {error:?}");
    Err(error)
}

/// [`OWNER`] with no PUTs.
pub(crate) const PUTLESS: OwnerConfig = OwnerConfig {
    put: PutConfig {
        puts: 0,
        peer_puts: 0,
        ..OWNER.put
    },
    ..OWNER
};

/// An owner with PUTs starts at `low_units` equal to the structural floor
/// of its PUTs and refuses one unit below it, naming both values, with the
/// budget and the storage unchanged and the bundle whole.
#[test]
fn an_owner_with_puts_starts_at_the_structural_floor_and_refuses_one_unit_below() {
    let (at, floor) = floored(0);
    assert_eq!(start_or_retry(&at, OWNER), Ok(()));
    let (below, _) = floored(1);
    assert_eq!(
        start_or_retry(&below, OWNER),
        Err(OwnerError::WatermarkFloor {
            low_units: floor - 1,
            floor: Ok(floor),
        })
    );
}

/// Start takes the floor check after the fill-capacity check and before
/// the GET-reserve check: below the floor, a PUT cap over the fill records
/// still refuses `FillCapacity`, and a zero GET reserve refuses
/// `WatermarkFloor`.
#[test]
fn the_floor_check_runs_after_fill_capacity_and_before_the_get_reserve() {
    let over = OwnerConfig {
        put: PutConfig {
            puts: 3,
            ..OWNER.put
        },
        ..OWNER
    };
    assert_eq!(
        start_or_retry(&floored(1).0, over),
        Err(OwnerError::FillCapacity {
            puts: 3,
            capacity: 2,
        })
    );
    let unreserved = OwnerConfig {
        get_reserve: 0,
        ..OWNER
    };
    let (below, floor) = floored(1);
    assert_eq!(
        start_or_retry(&below, unreserved),
        Err(OwnerError::WatermarkFloor {
            low_units: floor - 1,
            floor: Ok(floor),
        })
    );
}

/// An undefined floor refuses an owner with PUTs: a retired allowance
/// whose sum with the floor's other terms passes `u64::MAX` names the
/// floor method's error. An owner without PUTs starts below the floor and
/// over storage without watermarks.
#[test]
fn an_undefined_floor_refuses_and_an_owner_without_puts_starts_below_the_floor_and_without_watermarks()
 {
    let mut low_units = 0;
    let unbounded = storage_watched(|marks| {
        low_units = marks.low_units;
        Some(VolumeWatermarks {
            retired_units: u64::MAX,
            ..marks
        })
    });
    assert_eq!(
        start_or_retry(&unbounded, OWNER),
        Err(OwnerError::WatermarkFloor {
            low_units,
            floor: Err(crate::storage::ConfigError::FloorOverflow {
                promises: OWNER.put.puts,
            }),
        })
    );
    let under_its_own = storage_watched(|marks| {
        let largest = marks.retired_units;
        Some(VolumeWatermarks {
            low_units: marks.low_units - 2 * largest,
            retired_units: 2 * largest,
            ..marks
        })
    });
    assert_eq!(start_or_retry(&under_its_own, PUTLESS), Ok(()));
    let unwatched = storage_watched(|_| None);
    assert_eq!(start_or_retry(&unwatched, PUTLESS), Ok(()));
}

#[test]
fn a_floor_above_the_placeable_ceiling_refuses_an_owner_with_puts() {
    let payload_units = FIXTURE.units as u64;
    let (mut low_units, mut floor) = (0, 0);
    let exceeding = storage_watched(|marks| {
        (low_units, floor) = (
            marks.low_units,
            marks.low_units - marks.retired_units + payload_units,
        );
        Some(VolumeWatermarks {
            retired_units: payload_units,
            ..marks
        })
    });
    let ceiling = exceeding.domain_report().unwrap().placeable_units;
    assert!(
        ceiling < floor,
        "the empty volume holds {ceiling} placeable units"
    );
    assert_eq!(
        start_or_retry(&exceeding, OWNER),
        Err(OwnerError::WatermarkFloor {
            low_units,
            floor: Err(crate::storage::ConfigError::FloorExceedsCeiling { floor, ceiling }),
        })
    );
}

#[test]
fn a_cancel_before_data_ends_the_attempt_and_retains_its_terminal() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let header = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        assert_eq!(error(&scene.one(1, &header)), Some(Status::Cancelled));
        assert_eq!(scene.live(), 0);
        let again = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        assert_eq!(error(&scene.one(1, &again)), Some(Status::Cancelled));
        let late = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(error(&scene.one(1, &late)), Some(Status::Cancelled));
        assert_eq!(scene.live(), 0);
    });
}

/// A turn that unwinds inside a PUT's reservation takes the record's stage with it. The record's next frame ends it with `UnknownOutcome`: the owner holds no attempt to replay authority for and no fill to make READY.
#[test]
fn an_unwound_stage_ends_the_put_on_its_next_frame() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let header = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        INTERPOSE_BEFORE_REVALIDATION.with(|hook| {
            hook.set(Some(|_| {
                std::panic::resume_unwind(Box::new("the reservation unwound"))
            }));
        });
        let unwound =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scene.send(1, &header)));
        assert!(unwound.is_err(), "the reservation unwound the turn");
        assert!(scene.owner.poisoned());
        assert_eq!(scene.live(), 1, "the record outlives the unwind");
        let again = scene.frame(1, Kind::PutBegin, at, 5, |_| {});
        assert_eq!(error(&scene.one(1, &again)), Some(Status::UnknownOutcome));
        assert_eq!(scene.live(), 0);
        let late = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(error(&scene.one(1, &late)), Some(Status::UnknownOutcome));
    });
}

/// Polls the owner once with the simulated driver's next submit unwinding,
/// and requires that unwind and the owner's poison; any other unwind resumes.
fn unwound_write_submit(scene: &mut Scene<'_, '_>) {
    unwound_poll(scene, 0, Unwind::Submit);
}

/// Polls the owner once while the simulated driver unwinds the call of kind `at` that follows `skips` returned calls of that kind. The poll must unwind with the driver's payload and leave the owner poisoned; an unwind with another payload propagates.
fn unwound_poll(scene: &mut Scene<'_, '_>, skips: usize, at: Unwind) {
    scene.control.unwind_after(skips, Some(at));
    let now = scene.turn * 100;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scene.owner.poll(now)));
    scene.control.unwind_next(None);
    scene.turn += 1;
    match unwound {
        Ok(()) => panic!("the driver's call of kind {at:?} unwound the turn"),
        Err(payload) if payload.downcast_ref::<&str>() == Some(&"the driver unwound") => {}
        Err(payload) => std::panic::resume_unwind(payload),
    }
    assert!(scene.owner.poisoned());
}

/// A turn that unwinds retrying an upload's staged final segment, with no
/// new DATA, takes the upload's stage with it as a fragment's receive does:
/// later turns return, and the next PREPARE ends the upload with
/// `UnknownOutcome` and its key unpublished.
/// The unwinding turn drops the upload's fill, which returns its two lease credits.
#[test]
fn a_turn_after_an_unwound_final_segment_retry_returns_and_ends_the_upload_unknown() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(100, 25);
        let credits = scene.storage.lease_report().unwrap().reserved;
        let (at, serial) = ready_upload(&mut scene, &object);
        let (zero, body) = scene.fragment(at, serial, &object, 0);
        for _ in 0..2 {
            scene.control.refuse_next(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: None,
            });
        }
        scene.inject_edited(1, &zero, &body, |_| {});
        scene.polls(1);
        assert_eq!(scene.owner.put_report().receive_waits, 1);
        assert_eq!(scene.owner.put_ready_lanes(), [(0, 0)]);
        assert_eq!(
            scene.storage.lease_report().unwrap().reserved,
            credits + 2,
            "the ready upload's fill holds its two credits"
        );
        unwound_write_submit(&mut scene);
        assert_eq!(scene.live(), 1, "the record outlives the unwind");
        scene.turns(4);
        assert_eq!(scene.owner.put_ready_lanes(), []);
        scene.replies(1);
        let prepare = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            5,
            prepare(serial, object.len() as u32, 60_000),
        );
        assert_eq!(error(&scene.one(1, &prepare)), Some(Status::UnknownOutcome));
        assert_eq!(scene.live(), 0);
        assert_eq!(
            scene.storage.lease_report().unwrap().reserved,
            credits,
            "the unwound receive dropped the fill, which returned its credits"
        );
        assert!(!scene.visible(5));
    });
}

/// A turn that unwinds in the device submit of an upload's write takes the
/// upload's stage with it: the owner's later turns return with no ready
/// upload whose held count differs from its lane ring, a resent DATA finds
/// no ready upload to take it, the upload's next PREPARE ends it with
/// `UnknownOutcome`, and its key stays unpublished.
/// The unwinding turn drops the upload's fill, which returns its two lease credits.
#[test]
fn a_turn_after_an_unwound_write_submit_returns_and_ends_the_upload_unknown() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 63);
        let credits = scene.storage.lease_report().unwrap().reserved;
        let (at, serial) = ready_upload(&mut scene, &object);
        assert_eq!(scene.owner.put_ready_lanes(), [(0, 0)]);
        let (ahead, body) = scene.fragment(at, serial, &object, 1);
        scene.inject_edited(1, &ahead, &body, |_| {});
        scene.polls(1);
        assert_eq!(
            scene.owner.put_ready_lanes(),
            [(1, 1)],
            "the fragment past the hole waits in the ring"
        );
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        assert_eq!(
            scene.storage.lease_report().unwrap().reserved,
            credits + 2,
            "the ready upload's fill holds its two credits"
        );
        unwound_write_submit(&mut scene);
        assert_eq!(scene.live(), 1, "the record outlives the unwind");
        scene.turns(4);
        assert_eq!(
            scene.owner.put_ready_lanes(),
            [],
            "the unwound upload left its ready stage"
        );
        scene.replies(1);
        let (again, body) = scene.fragment(at, serial, &object, 0);
        assert!(scene.put_data(&again, &body).is_empty());
        assert_eq!(scene.live(), 1, "the resent DATA leaves the record");
        let prepare = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            5,
            prepare(serial, object.len() as u32, 60_000),
        );
        assert_eq!(error(&scene.one(1, &prepare)), Some(Status::UnknownOutcome));
        assert_eq!(scene.live(), 0);
        assert_eq!(
            scene.storage.lease_report().unwrap().reserved,
            credits,
            "the unwound receive dropped the fill, which returned its credits"
        );
        assert!(!scene.visible(5));
    });
}

/// A turn that unwinds in the device submit of an empty object's header
/// segment, the write its priming receive makes, takes the upload's stage
/// with it as a ready upload's receive does: later turns return and answer
/// nothing for the upload, its next PREPARE ends it with `UnknownOutcome`,
/// and its key stays unpublished.
/// The unwinding turn drops the upload's fill, which returns its two lease credits.
#[test]
fn a_turn_after_an_unwound_priming_submit_returns_and_ends_the_upload_unknown() {
    scene(&PRINCIPALS, |mut scene| {
        let credits = scene.storage.lease_report().unwrap().reserved;
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let header = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        scene.inject(1, &header);
        unwound_write_submit(&mut scene);
        assert_eq!(scene.live(), 1, "the record outlives the unwind");
        scene.turns(4);
        let later: Vec<_> = scene.replies(1).iter().map(error).collect();
        assert_eq!(
            later,
            [],
            "later turns answer nothing for the upload the unwind left without a stage"
        );
        let again = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        assert_eq!(error(&scene.one(1, &again)), Some(Status::UnknownOutcome));
        assert_eq!(scene.live(), 0);
        assert_eq!(
            scene.storage.lease_report().unwrap().reserved,
            credits,
            "the unwound receive dropped the fill, which returned its credits"
        );
        assert!(!scene.visible(5));
    });
}

#[test]
fn session_replacement_retires_put_evidence() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        assert_eq!(scene.live(), 1);
        scene.reopen(1);
        assert_eq!(scene.live(), 0, "the replaced session's PUT ended");
        let header = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(error(&scene.one(1, &header)), Some(Status::UnknownOutcome));
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn a_published_empty_object_replays_until_its_window_ends() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| header.remaining_ms = 10);
        let serial = scene.one(1, &begin).allocation;
        let before = scene.owner.volume_report().writes_submitted;
        let header = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        let replies = scene.send(1, &header);
        let kinds: Vec<_> = replies.iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutReady, Kind::PutResult]);
        assert_eq!((replies[0].grant, replies[1].allocation), (0, serial));
        assert_eq!(scene.live(), 0);
        let writes = scene.owner.volume_report().writes_submitted;
        assert_eq!(writes, before + 1, "the header's one write");
        let mut budget = WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(5), 4, &mut budget).unwrap();
        let resent = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        assert_eq!(
            scene.one(1, &resent).kind,
            Kind::PutResult,
            "success outlives invalidation"
        );
        assert_eq!(scene.owner.volume_report().writes_submitted, writes);
        let unbegun = scene.frame(1, Kind::PutPrepare, request(0, 1), 5, prepare(9, 0, 60_000));
        assert_eq!(error(&scene.one(1, &unbegun)), Some(Status::UnknownOutcome));
        scene.turns((OWNER.serve.linger_us + 10_000) / 100 + 1);
        let expired = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        assert_eq!(error(&scene.one(1, &expired)), Some(Status::UnknownOutcome));
        let older = scene.frame(1, Kind::PutBegin, request(1, 0), 5, |_| {});
        assert_eq!(error(&scene.one(1, &older)), Some(Status::UnknownOutcome));
        assert_eq!(scene.live(), 0);
        assert_eq!(scene.owner.volume_report().writes_submitted, writes);
    });
}

#[test]
fn the_progress_scan_visits_only_waiting_puts() {
    scene(&PRINCIPALS, |mut scene| {
        let held = request(1, 1);
        let serial = scene.begin(0, held, 5);
        let header = scene.frame(0, Kind::PutPrepare, held, 5, prepare(serial, 100, 60_000));
        assert_eq!(scene.one(0, &header).kind, Kind::PutReady);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 6);
        let header = scene.frame(1, Kind::PutPrepare, at, 6, prepare(serial, 0, 60_000));
        scene.inject(1, &header);
        scene.polls(1);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutReady], "the header write is outstanding");
        assert_eq!(scene.live(), 2);
        take_progress_visits();
        scene.polls(5);
        assert_eq!(
            take_progress_visits(),
            0,
            "no turn visits the PUT whose write is at the device, nor the primed one"
        );
        scene.turns(2);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutResult]);
        let visits = take_progress_visits();
        if crate::sim::round::legacy() {
            assert_eq!(
                visits, 0,
                "the ends pass publishes without a progress visit"
            );
        }
        scene.polls(3);
        assert_eq!(take_progress_visits(), 0, "nothing waits after the publish");
        assert_eq!(scene.live(), 1, "the primed PUT stays");
    });
}

#[test]
fn renumbering_the_admission_order_keeps_a_waiting_upload_first() {
    scene(&PRINCIPALS, |mut scene| {
        let first = request(1, 1);
        let begun = scene.begin(0, first, 39);
        let header = scene.frame(0, Kind::PutCancel, first, 39, cancel(begun));
        assert_eq!(error(&scene.one(0, &header)), Some(Status::Cancelled));
        let object = payload(FRAGMENT_LEN as usize, 29);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.polls(3);
        let held = super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        );
        assert_eq!(held.len(), 1, "the upload's one write is at the device");
        scene
            .control
            .hold(crate::storage::CommandToken::from_raw(held[0].token));
        let upload = scene.owner.put_admission_order();
        assert_eq!(upload.len(), 1);
        take_renumberings();
        for n in 0..16u8 {
            let other = request(1, u64::from(n) + 2);
            let begun = scene.begin(0, other, 40 + n);
            let header = scene.frame(0, Kind::PutCancel, other, 40 + n, cancel(begun));
            assert_eq!(error(&scene.one(0, &header)), Some(Status::Cancelled));
        }
        assert!(take_renumberings() >= 2, "the begins renumbered the order");
        let last = request(1, 18);
        let begun = scene.begin(0, last, 60);
        let order = scene.owner.put_admission_order();
        assert_eq!(order.len(), 2);
        assert_eq!(order[0], upload[0], "the upload stays first: {order:?}");
        let header = scene.frame(0, Kind::PutCancel, last, 60, cancel(begun));
        assert_eq!(error(&scene.one(0, &header)), Some(Status::Cancelled));
        take_progress_visits();
        scene.polls(1);
        assert_eq!(
            (take_progress_visits(), scene.live()),
            (0, 1),
            "the upload still waits, and no write of its own ended"
        );
        scene
            .control
            .release(crate::storage::CommandToken::from_raw(held[0].token));
        scene.turns(10);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert!(kinds.contains(&Kind::PutResult), "{kinds:?}");
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn a_turn_visits_the_one_upload_whose_write_ended_and_no_other_that_waits_for_the_device() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT_LEN as usize, 31);
        let mut held = Vec::new();
        for (peer, name) in [(0, 61_u8), (1, 62)] {
            let at = request(1, 1);
            let serial = ready_upload_from(&mut scene, peer, at, name, &object);
            let (header, body) = scene.fragment_from(peer, at, serial, name, &object, 0);
            scene.inject_edited(peer, &header, &body, |_| {});
            scene.polls(3);
            let commands = super::adapters::written_commands(
                scene.owner.volume_bound(),
                &scene.control.capture(),
                serial,
            );
            assert_eq!(commands.len(), 1, "the upload's one write is at the device");
            let token = crate::storage::CommandToken::from_raw(commands[0].token);
            if held.is_empty() {
                scene.control.hold(token);
            }
            held.push(token);
        }
        take_progress_visits();
        scene.polls(5);
        assert_eq!(
            (take_progress_visits(), scene.live()),
            (0, 2),
            "no write ended, so five turns visit neither upload"
        );
        scene.turns(2);
        let visits = take_progress_visits();
        assert_eq!(
            scene.live(),
            1,
            "the turn behind the second upload's terminal publishes it alone"
        );
        scene.control.release(held[0]);
        scene.turns(2);
        let last = take_progress_visits();
        assert_eq!(scene.live(), 0);
        if crate::sim::round::legacy() {
            assert_eq!(
                (visits, last),
                (0, 0),
                "the ends pass publishes each upload behind its terminal with no progress visit, and the \
                 upload whose write is held is visited by neither"
            );
        } else {
            assert!(visits <= 1 && last <= 1, "{visits} {last}");
        }
        let published = scene.owner.put_report().published;
        assert_eq!(published, 2);
    });
}

#[test]
fn a_fully_submitted_fill_is_read_again_only_after_one_of_its_commands_ends() {
    for fixture_clock in [false, true] {
        scene(&PRINCIPALS, |mut scene| {
            if fixture_clock {
                scene.owner.set_serving_clock(Box::new(
                    crate::storage::volume_fixture::ServingTime(Rc::new(std::cell::Cell::new(0))),
                ));
            }
            let object = payload(FRAGMENT_LEN as usize, 25);
            let (at, serial) = ready_upload(&mut scene, &object);
            let (header, body) = scene.fragment(at, serial, &object, 0);
            scene.inject_edited(1, &header, &body, |_| {});
            // The polls leave the disk untouched, so the upload's one write stays at the device.
            scene.polls(3);
            let report = scene.owner.volume_report();
            assert_eq!(report.writes_submitted - report.writes_done, 1);
            let before = scene.owner.put_report();
            take_progress_visits();
            take_fill_reads();
            scene.polls(5);
            assert_eq!(
                take_progress_visits(),
                0,
                "no command ended, so no turn visits the upload"
            );
            assert_eq!(
                take_fill_reads(),
                0,
                "no command ended, so no turn reads the fill"
            );
            scene.turns(2);
            assert!(take_fill_reads() >= 1, "the terminal's turn reads the fill");
            let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
            assert!(kinds.contains(&Kind::PutResult), "{kinds:?}");
            let after = scene.owner.put_report();
            let report = scene.owner.volume_report();
            assert_eq!(
                (
                    after.published,
                    after.failed_other,
                    report.writes_submitted - report.writes_done
                ),
                (before.published + 1, before.failed_other, 0),
                "fixture clock {fixture_clock}: the upload publishes once its write ends"
            );
        });
    }
}

#[test]
fn a_fully_submitted_upload_fails_in_the_turn_its_token_stops_admitting_fills() {
    scene(&PRINCIPALS, |mut scene| {
        let time = Rc::new(std::cell::Cell::new(0));
        scene
            .owner
            .set_serving_clock(Box::new(crate::storage::volume_fixture::ServingTime(
                Rc::clone(&time),
            )));
        let object = payload(FRAGMENT_LEN as usize, 26);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.polls(5);
        let report = scene.owner.volume_report();
        assert_eq!(report.writes_submitted - report.writes_done, 1);
        take_progress_visits();
        take_fill_reads();
        scene.polls(5);
        assert_eq!(
            (take_progress_visits(), take_fill_reads(), scene.live()),
            (0, 0, 1),
            "under an admitting token no poll visits the live upload or reads its fill"
        );
        let serving = scene.owner.authority_report();
        assert_eq!(serving.state, crate::failover::serving::State::Serving);
        let before = scene.owner.put_report();
        time.set(u64::MAX);
        scene.polls(1);
        assert!(take_fill_reads() >= 1, "that turn reads the fill again");
        let report = scene.owner.authority_report();
        assert_eq!(
            (report.state, report.tenure),
            (crate::failover::serving::State::Serving, serving.tenure),
            "the machine serves under the same tenure"
        );
        let after = scene.owner.put_report();
        assert_eq!(
            after.failed_other,
            before.failed_other + 1,
            "the upload fails in the turn its token stops admitting fills"
        );
        assert_eq!(
            after.published, before.published,
            "a failed upload publishes nothing"
        );
        let report = scene.owner.volume_report();
        assert_eq!(
            report.writes_submitted - report.writes_done,
            1,
            "none of the upload's commands ended in that turn"
        );
    });
}

/// An empty object has no write, so its PREPARE is followed at once by its
/// publication. The PREPARE arrives with the storage clock at 2.5 s and a
/// TTL of one second: the storage's deadline is 3.5 s rounded down to 3 s.
/// A publication at 2.9 s ends with one PUT RESULT and a GET completes with
/// no byte; one at 3.2 s or 10 s ends with one PUT ERROR `Expired`, counts a
/// failed publication and none published, and a GET ends `Missing`. Either
/// way the PUT record is released.
#[test]
fn the_storage_deadline_rounds_down_to_whole_seconds() {
    use super::fetch::Outcome;
    let clocks = [
        (2_900_000_000, true),
        (3_200_000_000, false),
        (10_000_000_000, false),
    ];
    for (late, published) in clocks {
        scene(&PRINCIPALS, |mut scene| {
            let at = request(1, 1);
            let serial = scene.begin(1, at, 5);
            set_clock(scene.storage, &[Some(2_500_000_000)]);
            let header = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 1_000));
            scene.inject(1, &header);
            scene.turns(1);
            set_clock(scene.storage, &[Some(late)]);
            scene.turns(4);
            let mut replies = scene.replies(1);
            let last = replies.last().expect("a terminal");
            if published {
                assert_eq!(last.kind, Kind::PutResult, "{replies:?}");
            } else {
                assert_eq!(error(last), Some(Status::Expired), "{replies:?}");
            }
            scene.turns(4);
            replies.extend(scene.replies(1));
            let terminals = replies
                .iter()
                .filter(|reply| matches!(reply.kind, Kind::PutResult | Kind::PutError))
                .count();
            assert_eq!(terminals, 1, "clock {late}: one terminal: {replies:?}");
            let report = scene.owner.put_report();
            assert_eq!(
                (scene.live(), report.published, report.failed_publish),
                (0, u64::from(published), u64::from(!published)),
                "clock {late}"
            );
            let (outcome, bytes) = scene.read(0, 5, 0);
            let read = if published {
                Outcome::Complete
            } else {
                Outcome::Missing
            };
            assert_eq!((outcome, bytes.len()), (Some(read), 0), "clock {late}");
        });
    }
}

#[test]
fn an_idle_authority_times_out_and_retains_the_timeout() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| header.remaining_ms = 5);
        let serial = scene.one(1, &begin).allocation;
        scene.turns(60);
        let replies = scene.replies(1);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(error(&replies[0]), Some(Status::TimedOut));
        assert_eq!(scene.live(), 0);
        let late = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(error(&scene.one(1, &late)), Some(Status::TimedOut));
    });
}

#[test]
fn a_shorter_begin_replay_moves_the_deadline() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| {
            header.remaining_ms = 20_000
        });
        scene.one(1, &begin);
        let shorter = scene.frame(1, Kind::PutBegin, at, 5, |header| header.remaining_ms = 5);
        assert_eq!(scene.one(1, &shorter).kind, Kind::PutAuthority);
        let longer = scene.frame(1, Kind::PutBegin, at, 5, |header| {
            header.remaining_ms = 30_000
        });
        assert_eq!(scene.one(1, &longer).kind, Kind::PutAuthority);
        scene.turns(60);
        let replies = scene.replies(1);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(error(&replies[0]), Some(Status::TimedOut));
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn a_duplicate_prepare_keeps_the_sampled_expiry() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        set_clock(scene.storage, &[Some(2_500_000_000)]);
        let first = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 1_000));
        scene.inject(1, &first);
        scene.polls(2);
        set_clock(scene.storage, &[Some(3_100_000_000)]);
        let again = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 1_000));
        scene.inject(1, &again);
        scene.polls(2);
        set_clock(scene.storage, &[Some(3_200_000_000)]);
        scene.turns(4);
        let replies = scene.replies(1);
        let kinds: Vec<_> = replies.iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutReady, Kind::PutReady, Kind::PutError]);
        assert_eq!(error(&replies[2]), Some(Status::Expired));
    });
}

#[test]
fn a_zero_ttl_prepare_drops_at_parse_and_keeps_the_attempt() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let dropped = scene.owner.report().dropped;
        let zero = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 1));
        scene.inject_edited(1, &zero, &[], |bytes| {
            bytes[124..128].fill(0);
            reseal(bytes);
        });
        scene.turns(4);
        assert!(scene.replies(1).is_empty());
        assert_eq!(scene.owner.report().dropped, dropped + 1);
        assert_eq!(scene.live(), 1);
        let valid = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 1_000));
        assert_eq!(scene.one(1, &valid).kind, Kind::PutReady);
    });
}

#[test]
fn a_begin_the_namespace_refuses_repeats_its_refusal() {
    scene_with(
        super::owner_tests::MEASURED_OWNER,
        &PRINCIPALS,
        |mut scene| {
            for slot in [0, 1] {
                scene.sequences[1] += 1;
                let get = Header {
                    request: request(slot, 1),
                    sequence: scene.sequences[1],
                    key: key(1),
                    ..scene.templates[1]
                };
                scene.inject(1, &get);
            }
            scene.polls(2);
            assert_eq!(scene.live(), 2, "two GETs fill peer 1's share");
            for _ in 0..2 {
                let full = scene.frame(1, Kind::PutBegin, request(2, 1), 5, |_| {});
                let replies = scene.send(1, &full);
                let put: Vec<_> = replies.iter().filter_map(error).collect();
                assert_eq!(put, [Status::RequestPressure]);
            }
            let report = scene.owner.put_report();
            assert_eq!(
                (report.refused_live, report.refused_namespace),
                (0, 1),
                "the namespace, not the PUT capacity, refused once and its row answered the repeat: {report:?}"
            );
            assert_eq!(
                scene.begin(0, request(1, 1), 5),
                scene.begin(0, request(1, 1), 5)
            );
        },
    );
}

#[test]
fn a_begin_on_a_get_s_wire_slot_supersedes_the_get_and_is_admitted() {
    scene(&PRINCIPALS, |mut scene| {
        scene.sequences[1] += 1;
        let get = Header {
            request: request(1, 1),
            sequence: scene.sequences[1],
            key: key(1),
            ..scene.templates[1]
        };
        scene.inject(1, &get);
        scene.polls(2);
        assert_eq!(scene.live(), 1, "the GET holds wire slot 1");
        let superseded = scene.owner.serve_report().superseded;
        scene.begin(1, request(1, 2), 5);
        let (serve, put) = (scene.owner.serve_report(), scene.owner.put_report());
        assert_eq!(
            (
                serve.superseded - superseded,
                put.begun,
                put.refused_namespace,
                scene.owner.put_occupancy().live
            ),
            (1, 1, 0, 1),
            "the BEGIN ends the GET on its wire slot and takes the slot: {put:?}"
        );
        let slot = scene.owner.request_slot(PeerId(1), 1).expect("a wire slot");
        assert_eq!(
            (slot.watermark, slot.active.is_some(), slot.refused),
            (Some(2), true, None),
            "the slot binds the PUT at its generation"
        );
    });
}

#[test]
fn typed_refusals_precede_admission_and_a_wrong_serial_conflicts() {
    scene(&PRINCIPALS, |mut scene| {
        let last = request(1, crate::net::GENERATION_LIMIT);
        let exhausted = scene.frame(1, Kind::PutBegin, last, 5, |_| {});
        assert_eq!(
            error(&scene.one(1, &exhausted)),
            Some(Status::CounterExhausted)
        );
        let outside = scene.frame(1, Kind::PutBegin, request(4, 1), 5, |_| {});
        assert_eq!(error(&scene.one(1, &outside)), Some(Status::InvalidRequest));
        assert_eq!(scene.live(), 0);
        let serial = scene.begin(1, request(1, 1), 5);
        let wrong = scene.frame(1, Kind::PutCancel, request(1, 1), 5, cancel(serial + 1));
        assert_eq!(
            error(&scene.one(1, &wrong)),
            Some(Status::ConflictingRequest)
        );
        assert_eq!(scene.live(), 1);
    });
}

#[test]
fn a_session_slot_cap_below_the_namespace_width_refuses_the_begin() {
    let config = OwnerConfig {
        serve: ServeConfig {
            slots: 8,
            ..OWNER.serve
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let beyond = scene.frame(1, Kind::PutBegin, request(5, 1), 5, |_| {});
        assert_eq!(error(&scene.one(1, &beyond)), Some(Status::InvalidRequest));
        assert_eq!(scene.live(), 0);
    });
}

/// A peer's two GET records hold its whole share. One GET is live on wire
/// slot 1. The peer cancelled the other, on wire slot 0: the cancel frees
/// the wire slot, and the record drains the read the device still holds.
/// The owner returns `RequestPressure` for the peer's BEGIN on wire slot 0
/// and for the same BEGIN resent. The refusal leaves the key free: the
/// owner admits the other peer's BEGIN of the same key.
#[test]
fn a_peer_whose_share_gets_hold_refuses_the_begin_and_leaves_the_key_free() {
    scene(&PRINCIPALS, |mut scene| {
        for slot in [0, 1] {
            let get = scene.get(1, request(slot, 1), 1);
            scene.inject(1, &get);
        }
        // The device must still hold wire slot 0's read at the cancel for that GET's record to drain.
        scene.polls(4);
        assert_eq!(scene.live(), 2, "the peer's GETs hold its share");
        let cancel = super::window_tests::cancel_frame(&mut scene, 1, request(0, 1));
        scene.inject(1, &cancel);
        scene.polls(4);
        let census = scene.owner.peer_census(PeerId(1));
        assert_eq!(
            (census.active, census.draining),
            (1, 1),
            "the cancelled GET's record drains its held read"
        );
        let freed = scene.owner.request_slot(PeerId(1), 0);
        assert!(
            freed.is_some_and(|slot| slot.active.is_none()),
            "the cancel freed wire slot 0: {freed:?}"
        );
        for _ in 0..2 {
            let begin = scene.frame(1, Kind::PutBegin, request(0, 2), 5, |_| {});
            scene.inject(1, &begin);
            scene.polls(4);
            let put: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
            assert_eq!(put, [Status::RequestPressure]);
        }
        scene.begin(0, request(1, 1), 5);
    });
}

/// The owner's admission state: its live requests, the PUT occupancy and the
/// BEGINs that acquired fill authority.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Admission {
    live: u32,
    occupancy: Occupancy,
    begun: u64,
}

fn admission(scene: &Scene<'_, '_>) -> Admission {
    Admission {
        live: scene.live(),
        occupancy: scene.owner.put_occupancy(),
        begun: scene.owner.put_report().begun,
    }
}

/// How long a cancelled upload drains before the next frame.
#[derive(Debug, Clone, Copy)]
enum Drain {
    /// Twenty turns.
    Turns,
    /// Single turns, at most 64, up to the first that leaves no live request
    /// and no live PUT: the next frame arrives as soon as the share is free.
    Released,
}

/// Peer 1 holds its one PUT with an upload of key 5 on wire slot 1. With
/// `refuse`, a BEGIN of `identity` for key 6 beside it is refused
/// `RequestPressure`, counts once under the peer's share and changes no
/// admission state. The upload is cancelled and drains by `drain`, which
/// ends the cause of the refusal. Returns the reply to the BEGIN of
/// `identity` sent after the drain, with the admission state it arrived at.
fn begin_after_release(
    scene: &mut Scene<'_, '_>,
    identity: u64,
    refuse: bool,
    drain: Drain,
) -> (Header, Admission) {
    let holder = scene.begin(1, request(1, 1), 5);
    let held = admission(scene);
    assert_eq!(held.live, 1, "the upload is the one live request");
    let share = scene.owner.put_report().refused_peer_share;
    if refuse {
        let beside = scene.frame(1, Kind::PutBegin, identity, 6, |_| {});
        assert_eq!(error(&scene.one(1, &beside)), Some(Status::RequestPressure));
    }
    assert_eq!(
        scene.owner.put_report().refused_peer_share - share,
        u64::from(refuse),
        "the peer's share is the cause of the refusal"
    );
    assert_eq!(
        admission(scene),
        held,
        "the refusal left the live requests, the PUT occupancy and the BEGINs begun unchanged"
    );
    let stop = scene.frame(1, Kind::PutCancel, request(1, 1), 5, cancel(holder));
    assert_eq!(error(&scene.one(1, &stop)), Some(Status::Cancelled));
    match drain {
        Drain::Turns => scene.turns(20),
        Drain::Released => {
            for _ in 0..64 {
                if scene.live() == 0 && scene.owner.put_occupancy().live == 0 {
                    break;
                }
                scene.turns(1);
            }
        }
    }
    let drained = admission(scene);
    assert_eq!(
        (drained.live, drained.occupancy.live, drained.begun),
        (0, 0, held.begun),
        "{drain:?}: the cancelled upload released its record and the share, and no BEGIN acquired authority"
    );
    let again = scene.frame(1, Kind::PutBegin, identity, 6, |_| {});
    (scene.one(1, &again), drained)
}

/// A BEGIN refused under the peer's PUT share settles its wire identity:
/// once the share frees, the same BEGIN resent replays the refusal and
/// admits no attempt, whether it arrives as soon as the share is free or
/// twenty turns after the cancel. A client that took the refusal as final
/// otherwise leaves an attempt holding the share, a lane and the key until
/// its deadline. The wire slot's next generation is admitted.
#[test]
fn a_refused_begin_resent_after_the_share_frees_replays_its_refusal() {
    for drain in [Drain::Turns, Drain::Released] {
        scene(&PRINCIPALS, |mut scene| {
            let (reply, drained) = begin_after_release(&mut scene, request(0, 1), true, drain);
            assert_eq!(
                (reply.kind, error(&reply)),
                (Kind::PutError, Some(Status::RequestPressure)),
                "{drain:?}: {reply:?}"
            );
            assert_eq!(
                admission(&scene),
                drained,
                "{drain:?}: the refused identity admits no attempt"
            );
            scene.begin(1, request(0, 2), 6);
            assert_eq!(
                (scene.live(), scene.owner.put_report().begun),
                (1, drained.begun + 1),
                "{drain:?}: the next generation is the one live request and the one new attempt"
            );
        });
    }
}

/// The same BEGIN first sent once the share is free is admitted, so the
/// resent BEGIN of
/// `a_refused_begin_resent_after_the_share_frees_replays_its_refusal` is
/// refused for its earlier refusal alone.
#[test]
fn a_begin_first_sent_after_the_share_frees_is_admitted() {
    scene(&PRINCIPALS, |mut scene| {
        let (reply, drained) =
            begin_after_release(&mut scene, request(0, 1), false, Drain::Released);
        assert_eq!(reply.kind, Kind::PutAuthority, "{reply:?}");
        assert_eq!(
            (scene.live(), scene.owner.put_report().begun),
            (1, drained.begun + 1),
            "the admitted BEGIN is the one live request and the one new attempt"
        );
    });
}

/// A BEGIN refused while a live upload still binds its wire slot settles
/// its identity with the refused generation alone: once that upload ends
/// and frees the slot, the same BEGIN resent is answered `UnknownOutcome`
/// and admits no attempt. The wire slot's next generation is admitted.
#[test]
fn a_begin_refused_on_a_bound_wire_slot_admits_no_attempt_after_the_slot_frees() {
    scene(&PRINCIPALS, |mut scene| {
        let (reply, drained) = begin_after_release(&mut scene, request(1, 2), true, Drain::Turns);
        assert_eq!(
            (reply.kind, error(&reply)),
            (Kind::PutError, Some(Status::UnknownOutcome)),
            "{reply:?}"
        );
        assert_eq!(
            admission(&scene),
            drained,
            "the refused identity admits no attempt"
        );
        scene.begin(1, request(1, 3), 6);
        assert_eq!(
            (scene.live(), scene.owner.put_report().begun),
            (1, drained.begun + 1),
            "the next generation is the one live request and the one new attempt"
        );
    });
}

/// The same BEGIN first sent once the upload freed the wire slot is
/// admitted, so the resent BEGIN of
/// `a_begin_refused_on_a_bound_wire_slot_admits_no_attempt_after_the_slot_frees`
/// is refused for its earlier refusal alone.
#[test]
fn a_begin_first_sent_after_the_wire_slot_frees_is_admitted() {
    scene(&PRINCIPALS, |mut scene| {
        let (reply, drained) = begin_after_release(&mut scene, request(1, 2), false, Drain::Turns);
        assert_eq!(reply.kind, Kind::PutAuthority, "{reply:?}");
        assert_eq!(
            (scene.live(), scene.owner.put_report().begun),
            (1, drained.begun + 1),
            "the admitted BEGIN is the one live request and the one new attempt"
        );
    });
}

/// A CANCEL or PREPARE that reaches the owner ahead of its BEGIN is
/// answered `UnknownOutcome` and settles the identity, so the BEGIN that
/// arrives after it admits no attempt the settled client would never drive.
#[test]
fn a_begin_behind_a_frame_answered_unknown_admits_no_attempt() {
    for kind in [Kind::PutCancel, Kind::PutPrepare] {
        for version in [0, 4] {
            scene(&PRINCIPALS, |scene| {
                begin_behind_unknown(scene, kind, version)
            });
        }
    }
}

/// `version` is the cache version the late BEGIN names.
fn begin_behind_unknown(mut scene: Scene<'_, '_>, kind: Kind, version: u64) {
    let early = match kind {
        Kind::PutCancel => scene.frame(1, kind, request(1, 1), 5, cancel(0)),
        _ => scene.frame(1, kind, request(1, 1), 5, prepare(7, 100, 60_000)),
    };
    assert_eq!(
        error(&scene.one(1, &early)),
        Some(Status::UnknownOutcome),
        "{version:?} {kind:?}"
    );
    let late = scene.frame(1, Kind::PutBegin, request(1, 1), 5, |header| {
        header.offset = version;
    });
    let reply = scene.one(1, &late);
    assert_eq!(
        (reply.kind, error(&reply)),
        (Kind::PutError, Some(Status::UnknownOutcome)),
        "{version:?} {kind:?}: {reply:?}"
    );
    assert_eq!(scene.live(), 0, "{version:?} {kind:?}");
    scene.begin(1, request(1, 2), 5);
}

/// A GET refused under its peer's request share settles its wire identity:
/// once the share frees, the same GET resent replays the refusal and starts
/// no read, so a client that took the refusal as final leaves no request on
/// the owner. A GET parked on an upload and the record of a cancelled GET,
/// draining the read the device still holds, fill the share; the refused
/// GET arrives on the wire slot the cancel freed.
#[test]
fn a_refused_get_resent_after_the_share_frees_replays_its_refusal() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 47);
        let (at, serial) = ready_upload(&mut scene, &object);
        let parked = scene.get(0, request(1, 1), 5);
        scene.inject(0, &parked);
        scene.turns(4);
        assert_eq!(scene.owner.parked_count(), 1, "the GET parks on the upload");
        // The device must still hold the read at the cancel for the cancelled GET's record to drain.
        let held = scene.get(0, request(0, 1), 1);
        scene.inject(0, &held);
        scene.polls(4);
        let stop = super::window_tests::cancel_frame(&mut scene, 0, request(0, 1));
        scene.inject(0, &stop);
        scene.polls(4);
        let census = scene.owner.peer_census(PeerId(0));
        assert_eq!(
            (census.active, census.draining),
            (1, 1),
            "the parked GET and the draining record hold the peer's share"
        );
        let answers = |scene: &mut Scene<'_, '_>| -> Vec<(Kind, Option<Status>)> {
            scene
                .sent(0)
                .iter()
                .filter(|header| header.request == request(0, 2))
                .map(|header| (header.kind, Status::from_wire(header.status)))
                .collect()
        };
        let waits = scene.get(0, request(0, 2), 5);
        scene.inject(0, &waits);
        scene.polls(4);
        assert_eq!(
            (answers(&mut scene), scene.owner.serve_report().waited),
            (vec![], 1),
            "the GET waits behind the draining record"
        );
        let refused = scene.get(0, request(0, 2), 5);
        scene.inject(0, &refused);
        scene.polls(4);
        assert_eq!(
            answers(&mut scene),
            [(Kind::Error, Some(Status::RequestPressure))]
        );
        let refused = scene.owner.serve_report().refused_pressure;
        assert_eq!(
            (refused.peer, refused.busy),
            (1, 0),
            "the owner refuses for the peer's share, on a wire slot no request binds"
        );
        let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        scene.inject(1, &stop);
        scene.turns(40);
        let census = scene.owner.peer_census(PeerId(0));
        assert_eq!(
            census.active + census.draining,
            0,
            "the parked GET ended, the held read drained, and both released the share"
        );
        let resent = scene.get(0, request(0, 2), 5);
        scene.inject(0, &resent);
        scene.turns(4);
        assert_eq!(
            answers(&mut scene),
            [(Kind::Error, Some(Status::RequestPressure))],
            "the refused identity replays its refusal"
        );
        let census = scene.owner.peer_census(PeerId(0));
        assert_eq!(census.active + census.draining, 0, "and starts no request");
    });
}

#[test]
fn an_ended_put_frees_its_key_for_a_later_begin() {
    scene(&PRINCIPALS, |mut scene| {
        let first = scene.begin(1, request(1, 1), 5);
        let ready = scene.frame(
            1,
            Kind::PutPrepare,
            request(1, 1),
            5,
            prepare(first, 100, 60_000),
        );
        assert_eq!(scene.one(1, &ready).kind, Kind::PutReady);
        let stop = scene.frame(1, Kind::PutCancel, request(1, 1), 5, cancel(0));
        assert_eq!(error(&scene.one(1, &stop)), Some(Status::Cancelled));
        scene.turns(20);
        let second = scene.begin(1, request(1, 2), 5);
        assert_ne!(second, first);
    });
}

pub(super) fn ready_upload(scene: &mut Scene<'_, '_>, object: &[u8]) -> (u64, u64) {
    let at = request(1, 1);
    (at, ready_upload_at(scene, at, 5, object))
}

fn ready_upload_at(scene: &mut Scene<'_, '_>, at: u64, name: u8, object: &[u8]) -> u64 {
    ready_upload_from(scene, 1, at, name, object)
}

pub(super) fn ready_upload_from(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    at: u64,
    name: u8,
    object: &[u8],
) -> u64 {
    let serial = scene.begin(peer, at, name);
    let header = scene.frame(
        peer,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, object.len() as u32, 60_000),
    );
    let ready = scene.one(peer, &header);
    let count = FragmentGeometry::fragments(object.len() as u64) as u32;
    assert_eq!((ready.kind, ready.grant), (Kind::PutReady, count.min(4)));
    serial
}

fn acks(replies: &[Header]) -> Vec<(u32, u64, u32)> {
    replies
        .iter()
        .filter(|reply| reply.kind == Kind::PutAck)
        .map(|reply| (reply.index, reply.offset, reply.grant))
        .collect()
}

/// Whether the PUT ACK `(base, mask, grant)` counts only fragments of `delivered`, which holds bit `n` for fragment `n`. The ACK counts every fragment below its base and each fragment `base + 1 + n` whose bit `n` its mask holds, so a sound base is at most the fragments delivered contiguously from index 0. `delivered` holds fragments 0 to 63, so an ACK that counts a fragment at index 64 or above is unsound.
fn sound(ack: (u32, u64, u32), delivered: u64) -> bool {
    let held = |fragment: u64| fragment < 64 && (delivered >> fragment) & 1 == 1;
    let base = u64::from(ack.0);
    (0..base).all(held)
        && (0..64u64)
            .filter(|bit| (ack.1 >> bit) & 1 == 1)
            .all(|bit| held(base + 1 + bit))
}

/// `sound` refuses an ACK that counts a fragment at index 64 or above although `delivered` holds every fragment it can: through the mask's last bit at base 0, through a mask bit that a base of 3 carries to index 64, through the mask's first bit at base 63, through a base of 65, and at the largest base. The controls: a base of 64 counts fragments 0 to 63 and is sound, a mask is sound when the fragments it names from `base + 1` on were delivered, and a base over a fragment that was not delivered is unsound.
#[test]
fn sound_refuses_an_ack_that_counts_a_fragment_at_index_64_or_above() {
    let passed: Vec<(u32, u64, u32)> = [
        (0, 1 << 63, 4),
        (3, 1 << 60, 6),
        (63, 1, 64),
        (65, 0, 65),
        (u32::MAX, 0, 0),
    ]
    .into_iter()
    .filter(|ack| sound(*ack, u64::MAX))
    .collect();
    assert!(
        passed.is_empty(),
        "sound passed an ACK that counts a fragment at index 64 or above: {passed:?}"
    );
    assert!(sound((64, 0, 64), u64::MAX), "fragments 0 to 63");
    assert!(sound((0, 0b11, 4), 0b110), "fragments 1 and 2");
    assert!(!sound((1, 0, 4), 0), "fragment 0 was not delivered");
}

/// Delivers the fragments `order` names, in that order, to a ready upload of a six-fragment object of payload `seed` and runs four turns after each. With `at_the_grant`, the fragment whose index equals the READY's grant of four goes first: the owner must receive and drop its datagram and answer nothing. Every PUT ACK must count only fragments delivered before it, and the upload must be answered one PUT RESULT and serve its exact bytes. Returns the ACKs each delivery of `order` drew.
fn delivered_acks(seed: u64, order: &[u32], at_the_grant: bool) -> Vec<Vec<(u32, u64, u32)>> {
    let mut drawn = Vec::new();
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, seed);
        let (at, serial) = ready_upload(&mut scene, &object);
        if at_the_grant {
            let before = scene.owner.report();
            let (beyond, body) = scene.fragment(at, serial, &object, 4);
            assert!(scene.put_data(&beyond, &body).is_empty());
            let after = scene.owner.report();
            assert_eq!(
                (
                    after.received - before.received,
                    after.dropped - before.dropped
                ),
                (1, 1)
            );
        }
        let (mut delivered, mut results) = (0u64, 0);
        for &index in order {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
            delivered |= 1 << index;
            scene.turns(4);
            let replies = scene.replies(1);
            results += replies
                .iter()
                .filter(|reply| reply.kind == Kind::PutResult)
                .count();
            let acks = acks(&replies);
            for ack in &acks {
                assert!(
                    sound(*ack, delivered),
                    "after fragment {index} the ACK {ack:?} counts a fragment outside {delivered:#b}"
                );
            }
            drawn.push(acks);
        }
        scene.turns(10);
        let replies = scene.replies(1);
        results += replies
            .iter()
            .filter(|reply| reply.kind == Kind::PutResult)
            .count();
        assert_eq!(results, 1, "{replies:?}");
        assert_eq!(scene.fetch(5), object);
    });
    drawn
}

/// The last ACK each delivery drew, as `(base, mask, grant)`.
fn settled(drawn: &[Vec<(u32, u64, u32)>]) -> Vec<Option<(u32, u64, u32)>> {
    drawn.iter().map(|acks| acks.last().copied()).collect()
}

/// Fragments 1 and 2 reach the owner while fragment 0 is missing. No ACK counts a fragment that was not delivered: the base stays 0 until fragment 0 arrives, and the mask names fragment 1, then fragments 1 and 2. A resend of a fragment the owner holds, and a resend of one it took below the base, repeat the base and the grant of the ACK before. Fragment 0 moves the base to 3, the last fragment moves it to 6, and the upload publishes its bytes.
#[test]
fn a_put_acks_base_stays_within_the_fragments_delivered_contiguously_from_index_0() {
    let settled = settled(&delivered_acks(1264, &[1, 2, 1, 0, 0, 3, 4, 5], false));
    let receipts: Vec<_> = settled
        .iter()
        .map(|ack| ack.map(|(base, mask, _)| (base, mask)))
        .collect();
    assert_eq!(
        receipts[..4],
        [
            Some((0, 0b1)),
            Some((0, 0b11)),
            Some((0, 0b11)),
            Some((3, 0))
        ],
        "(base, mask) after fragment 1, fragment 2, the resend of fragment 1 and fragment 0"
    );
    let granted = |step: usize| settled[step].map(|(base, _, grant)| (base, grant));
    assert_eq!(
        (granted(2), granted(4)),
        (granted(1), granted(3)),
        "each resend repeats the base and the grant of the ACK before it"
    );
    assert_eq!(receipts[7].map(|(base, _)| base), Some(6));
}

/// The same object delivered in order: every ACK counts only delivered fragments, and the base after each fragment equals the count delivered.
#[test]
fn a_put_acks_base_equals_the_count_delivered_when_fragments_arrive_in_order() {
    let bases: Vec<_> = settled(&delivered_acks(1264, &[0, 1, 2, 3, 4, 5], false))
        .iter()
        .map(|ack| ack.map(|(base, _, _)| base))
        .collect();
    assert_eq!(bases, (1..=6).map(Some).collect::<Vec<_>>());
}

/// Fragments that arrive reordered, duplicated and late reassemble across the receive ring: the upload is answered one PUT RESULT and serves its exact bytes, and every ACK on the way counts only fragments delivered before it.
#[test]
fn reordered_duplicate_and_lost_fragments_reassemble_across_the_ring() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 7);
        let (at, serial) = ready_upload(&mut scene, &object);
        let writes = scene.owner.volume_report().writes_submitted;
        let (one, body) = scene.fragment(at, serial, &object, 1);
        assert_eq!(acks(&scene.put_data(&one, &body)), [(0, 1, 4)]);
        let (zero, body) = scene.fragment(at, serial, &object, 0);
        let replies = scene.put_data(&zero, &body);
        assert_eq!(
            acks(&replies).last().map(|ack| (ack.0, ack.2)),
            Some((2, 6))
        );
        assert!(acks(&replies).iter().all(|ack| sound(*ack, 0b11)));
        let (again, body) = scene.fragment(at, serial, &object, 0);
        assert_eq!(
            acks(&scene.put_data(&again, &body)).len(),
            1,
            "a consumed duplicate repeats the ACK"
        );
        let mut replies = Vec::new();
        let mut delivered = 0b11u64;
        for index in [3, 5, 2, 4, 5] {
            let (header, body) = scene.fragment(at, serial, &object, index);
            let drawn = scene.put_data(&header, &body);
            delivered |= 1 << index;
            assert!(
                acks(&drawn).iter().all(|ack| sound(*ack, delivered)),
                "after fragment {index}: {drawn:?}"
            );
            replies.extend(drawn);
        }
        scene.turns(10);
        replies.extend(scene.replies(1));
        assert_eq!(acks(&replies).iter().map(|ack| ack.0).max(), Some(6));
        let results = replies.iter().filter(|reply| reply.kind == Kind::PutResult);
        assert_eq!(results.count(), 1, "{replies:?}");
        assert_eq!(scene.live(), 0);
        assert!(scene.owner.volume_report().writes_submitted > writes);
        assert_eq!(scene.fetch(5), object);
    });
}

/// Three PUT DATA frames of one receive batch authenticate through one pass of three chains, and the upload they complete publishes its bytes.
#[test]
fn three_data_frames_of_one_batch_authenticate_in_one_pass() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(3 * FRAGMENT_LEN as usize, 27);
        let (at, serial) = ready_upload(&mut scene, &object);
        super::owner::TRIPLED_DATA.with(|count| count.set(0));
        for index in 0..3 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.turns(10);
        assert_eq!(
            super::owner::TRIPLED_DATA.with(std::cell::Cell::get),
            3,
            "one pass of three chains"
        );
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert!(kinds.contains(&Kind::PutResult), "{kinds:?}");
        assert_eq!(scene.fetch(5), object);
    });
}

/// In a batch of three PUT DATA frames, the receiver drops only the frame whose body byte changed after sealing. The receiver retains the other two frames and publishes the object when the original frame arrives.
#[test]
fn a_changed_frame_among_three_is_refused_alone() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(3 * FRAGMENT_LEN as usize, 28);
        let (at, serial) = ready_upload(&mut scene, &object);
        super::owner::TRIPLED_DATA.with(|count| count.set(0));
        let dropped = scene.owner.report().dropped;
        let mut sent = Vec::new();
        for index in 0..3 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            if index != 1 {
                scene.inject_edited(1, &header, &body, |_| {});
                continue;
            }
            sent = scene.sealed(1, &header, &body, |_| {});
            let mut datagram = sent.clone();
            datagram[HEADER_LEN + 100] ^= 1;
            scene.nets[1].borrow_mut().inject(1, &datagram);
        }
        scene.turns(4);
        assert_eq!(
            super::owner::TRIPLED_DATA.with(std::cell::Cell::get),
            3,
            "the three frames shared one pass"
        );
        assert_eq!(
            scene.owner.report().dropped,
            dropped + 1,
            "the changed frame is dropped alone"
        );
        scene.turns(10);
        let replies = scene.replies(1);
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [], "{replies:?}");
        assert!(replies.iter().all(|reply| reply.kind != Kind::PutResult));
        assert_eq!(scene.live(), 1);
        assert!(!scene.visible(5), "nothing is published");
        scene.nets[1].borrow_mut().inject(1, &sent);
        scene.turns(14);
        let replies = scene.replies(1);
        assert!(replies.iter().any(|reply| reply.kind == Kind::PutResult));
        assert_eq!(scene.owner.report().dropped, dropped + 1);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_prepare_that_carries_the_flag_is_dropped_and_the_upload_s_own_prepare_is_answered() {
    let declined = super::DropReason::Declined as usize;
    scene(&PRINCIPALS, |mut scene| {
        let len = 3 * FRAGMENT_LEN;
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let unnamed = scene.frame(1, Kind::PutPrepare, at, 5, |header| {
            prepare(0, len, 60_000)(header);
            header.flags = super::frame::PUT_AHEAD;
            (header.grant, header.offset, header.count) = (2, 120, 4);
        });
        let before = scene.owner.report();
        scene.inject(1, &unnamed);
        scene.turns(4);
        let after = scene.owner.report();
        assert_eq!(
            (
                after.dropped - before.dropped,
                after.dropped_by[declined] - before.dropped_by[declined]
            ),
            (1, 1)
        );
        assert_eq!(scene.replies(1), [], "no reply");
        assert_eq!(scene.live(), 1, "the upload stands");
        let named = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, len, 60_000));
        let ready = scene.one(1, &named);
        assert_eq!(
            (ready.kind, ready.flags, ready.count, ready.grant),
            (Kind::PutReady, 0, 3, 3)
        );
    });
}

#[test]
fn a_prepare_that_names_a_grant_and_a_cut_under_its_serial_is_answered_as_one_that_names_neither() {
    scene(&PRINCIPALS, |mut scene| {
        let len = 3 * FRAGMENT_LEN;
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let ahead = scene.frame(1, Kind::PutPrepare, at, 5, |header| {
            prepare(serial, len, 60_000)(header);
            (header.grant, header.offset, header.count) = (2, 120, 4);
        });
        let ready = scene.one(1, &ahead);
        assert_eq!(
            (ready.kind, ready.flags, ready.count, ready.grant),
            (Kind::PutReady, 0, 3, 3)
        );
        assert_eq!(scene.live(), 1);
    });
}

#[test]
fn a_put_data_frame_that_carries_the_flag_is_dropped_and_the_fragment_s_own_frame_is_received() {
    let declined = super::DropReason::Declined as usize;
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 37);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        let unnamed = Header {
            allocation: 0,
            flags: super::frame::PUT_AHEAD,
            ..header
        };
        let before = scene.owner.report();
        scene.inject_edited(1, &unnamed, &body, |_| {});
        scene.turns(4);
        let after = scene.owner.report();
        assert_eq!(
            (
                after.dropped - before.dropped,
                after.dropped_by[declined] - before.dropped_by[declined]
            ),
            (1, 1)
        );
        assert_eq!(acks(&scene.replies(1)), [], "no fragment is received");
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(4);
        let base = acks(&scene.replies(1)).last().map(|ack| ack.0);
        assert_eq!(base, Some(1), "fragment 0 is received");
    });
}

/// Dropping an authentic version 3 PUT DATA frame at parse time leaves its replay position available for the version 5 copy at the same sequence number.
#[test]
fn a_put_data_of_another_version_is_dropped_alone_and_within_a_data_group() {
    let version = super::DropReason::Version as usize;
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(4 * FRAGMENT_LEN as usize, 29);
        let (at, serial) = ready_upload(&mut scene, &object);
        let datagrams: Vec<Vec<u8>> = (0..4)
            .map(|index| {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.sealed(1, &header, &body, |_| {})
            })
            .collect();
        let other = |scene: &Scene<'_, '_>, index: usize| {
            super::frame_tests::recast_to_version(
                &scene.rings[1],
                PeerId(0),
                OWNER.endpoint,
                &datagrams[index],
                Direction::ClientToOwner,
                3,
            )
        };
        let before = scene.owner.report();
        let lone = other(&scene, 0);
        scene.nets[1].borrow_mut().inject(1, &lone);
        scene.turns(4);
        let alone = scene.owner.report();
        assert_eq!(
            (alone.received, alone.dropped, alone.dropped_by[version]),
            (
                before.received + 1,
                before.dropped + 1,
                before.dropped_by[version] + 1
            ),
            "the lone version 3 fragment reaches the owner and is dropped for its version"
        );
        assert_eq!(acks(&scene.replies(1)), [], "no fragment is received");
        let grouped = other(&scene, 1);
        for recast in [&lone, &grouped] {
            assert_eq!(
                parse(Crc32c::detect(), recast, false).err(),
                Some(FrameError::Version { found: 3 })
            );
        }
        super::owner::TRIPLED_DATA.with(|count| count.set(0));
        for datagram in [&datagrams[0], &grouped, &datagrams[2], &datagrams[3]] {
            scene.nets[1].borrow_mut().inject(1, datagram);
        }
        scene.turns(4);
        assert_eq!(
            super::owner::TRIPLED_DATA.with(std::cell::Cell::get),
            3,
            "the group's three version 5 fragments share one pass"
        );
        let group = scene.owner.report();
        assert_eq!(
            (group.received, group.dropped, group.dropped_by[version]),
            (
                alone.received + 4,
                alone.dropped + 1,
                alone.dropped_by[version] + 1
            ),
            "the group's version 3 fragment alone is dropped for its version"
        );
        let replies = scene.replies(1);
        assert_eq!(
            acks(&replies).last().map(|ack| (ack.0, ack.1)),
            Some((1, 0b11)),
            "fragments 0, 2 and 3 are received and fragment 1 is missing: {replies:?}"
        );
        scene.nets[1].borrow_mut().inject(1, &datagrams[1]);
        scene.turns(10);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert!(kinds.contains(&Kind::PutResult), "{kinds:?}");
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_changed_duplicate_ends_the_upload_with_conflicting_data() {
    for consumed in [false, true] {
        let config = OwnerConfig {
            put: PutConfig {
                copy_bytes: 1 << 16,
                ..OWNER.put
            },
            ..OWNER
        };
        scene_with(config, &PRINCIPALS, |mut scene| {
            let object = payload(4 * FRAGMENT_LEN as usize, 8);
            let (at, serial) = ready_upload(&mut scene, &object);
            let index = u32::from(!consumed);
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.put_data(&header, &body);
            let (changed, mut body) = scene.fragment(at, serial, &object, index);
            body[0] ^= 1;
            let replies = scene.put_data(&changed, &body);
            let errors: Vec<_> = replies.iter().filter_map(error).collect();
            assert_eq!(errors, [Status::ConflictingData], "consumed {consumed}");
            scene.turns(20);
            assert_eq!(scene.live(), 0, "the drain ended, consumed {consumed}");
        });
    }
}

#[test]
fn a_consumed_short_final_fragment_compares_by_its_retained_bytes() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize + 100, 14);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..3 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(4);
        scene.replies(1);
        assert_eq!(scene.live(), 1, "unfinished writes hold publication");
        let writes = scene.owner.volume_report().writes_submitted;
        let (again, body) = scene.fragment(at, serial, &object, 2);
        scene.inject_edited(1, &again, &body, |_| {});
        scene.polls(4);
        assert_eq!(
            acks(&scene.replies(1)),
            [(3, 0, 3)],
            "an equal duplicate repeats the ACK"
        );
        assert_eq!(scene.owner.volume_report().writes_submitted, writes);
        let (changed, mut body) = scene.fragment(at, serial, &object, 2);
        body[99] ^= 1;
        scene.inject_edited(1, &changed, &body, |_| {});
        scene.polls(4);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::ConflictingData]);
        scene.turns(20);
        assert_eq!(scene.live(), 0, "the drain ended");
    });
}

/// Witness `consumed-crc-collision`: fragment 1 of a 3-fragment upload is consumed while the owner holds the attempt `Ready`, its writes unfinished so publication waits. An equal resend repeats the ACK before it with no new credit or write. A resend whose body differs, whether it keeps the same crc32c or not, sealed by the uploading session under a fresh sequence, ends the attempt `ConflictingData` with no ACK and no write; the fill drains and the key stays unpublished. The owner compares each resend alone, as a resend of a consumed fragment. The cases are a payload and a flipped byte each: the colliding and the plain flip of byte 40, and a plain flip of byte 10 of another payload.
#[test]
fn a_consumed_fragment_resent_with_a_colliding_crc_ends_the_upload() {
    for (seed, flipped, same_crc) in [(15, 40, true), (15, 40, false), (0x1241, 10, false)] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(3 * FRAGMENT_LEN as usize, seed);
            let (at, serial) = ready_upload(&mut scene, &object);
            let before = scene.owner.volume_report().writes_submitted;
            let mut sent = 0;
            for index in 0..3 {
                let (header, body) = scene.fragment(at, serial, &object, index);
                sent = header.sequence;
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(4);
            let consumed = scene.replies(1);
            assert!(consumed.iter().all(|reply| error(reply).is_none()));
            let last = acks(&consumed).last().copied();
            assert_eq!(last, Some((3, 0, 3)), "the last ACK covers all three");
            assert_eq!(scene.live(), 1, "unfinished writes hold publication");
            let writes = scene.owner.volume_report().writes_submitted;
            assert!(
                writes > before,
                "the owner submitted writes, so its consume pass ran"
            );
            let mut compared = resend_comparisons();
            let (again, body) = scene.fragment(at, serial, &object, 1);
            assert!(again.sequence > sent, "the resend's sequence is fresh");
            scene.inject_edited(1, &again, &body, |_| {});
            scene.polls(4);
            let replies = scene.replies(1);
            assert!(replies.iter().all(|reply| error(reply).is_none()));
            assert_eq!(
                acks(&replies),
                Vec::from_iter(last),
                "an equal resend repeats the ACK before it"
            );
            assert_eq!(scene.owner.volume_report().writes_submitted, writes);
            compared += 1;
            assert_eq!(
                resend_comparisons(),
                compared,
                "the equal resend was compared alone, as a resend of a consumed fragment"
            );
            let (changed, mut body) = scene.fragment(at, serial, &object, 1);
            if same_crc {
                super::auth_tests::crc_preserving_flip(&mut body, flipped);
            } else {
                body[flipped] ^= 1;
            }
            let crc = Crc32c::detect();
            assert_ne!(body, fragment_bytes(&object, 1));
            assert_eq!(
                crc.checksum(&body) == crc.checksum(fragment_bytes(&object, 1)),
                same_crc,
                "the resend keeps the fragment's crc32c only where the case says so"
            );
            scene.inject_edited(1, &changed, &body, |_| {});
            scene.polls(4);
            let replies = scene.replies(1);
            let errors: Vec<_> = replies.iter().filter_map(error).collect();
            assert_eq!(
                errors,
                [Status::ConflictingData],
                "payload {seed}, same crc {same_crc}"
            );
            assert_eq!(
                acks(&replies),
                [],
                "same crc {same_crc}: a differing resend is not acknowledged"
            );
            assert_eq!(
                scene.owner.volume_report().writes_submitted,
                writes,
                "the conflicting resend writes nothing"
            );
            compared += 1;
            assert_eq!(
                resend_comparisons(),
                compared,
                "the changed resend was compared alone, as a resend of a consumed fragment"
            );
            scene.turns(20);
            assert_eq!(scene.live(), 0, "the drain ended");
            assert!(!scene.visible(5), "the conflicting attempt never published");
        });
    }
}

/// Equal resends of a consumed fragment change nothing the upload does next: each repeats the ACK alone, with no write and the upload still live, and once the writes end the upload is answered one PUT RESULT, publishes once and serves its exact bytes, as the same upload does with no resend. The cases are a payload and a count of resends each.
#[test]
fn an_upload_publishes_after_equal_resends_of_a_consumed_fragment() {
    for (seed, resends) in [(15, 2), (0x1241, 1), (0x1241, 0)] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(3 * FRAGMENT_LEN as usize, seed);
            let (at, serial) = ready_upload(&mut scene, &object);
            let published = scene.owner.put_report().published;
            for index in 0..3 {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(4);
            let consumed = scene.replies(1);
            assert!(consumed.iter().all(|reply| error(reply).is_none()));
            let last = acks(&consumed).last().copied();
            assert_eq!(last, Some((3, 0, 3)), "the last ACK covers all three");
            assert_eq!(scene.live(), 1, "unfinished writes hold publication");
            let writes = scene.owner.volume_report().writes_submitted;
            let mut compared = resend_comparisons();
            for resend in 0..resends {
                let (again, body) = scene.fragment(at, serial, &object, 1);
                scene.inject_edited(1, &again, &body, |_| {});
                scene.polls(4);
                let replies = scene.replies(1);
                assert_eq!(
                    acks(&replies),
                    Vec::from_iter(last),
                    "resend {resend} repeats the ACK before it"
                );
                assert!(replies.iter().all(|reply| error(reply).is_none()));
                compared += 1;
                assert_eq!(
                    resend_comparisons(),
                    compared,
                    "resend {resend} was compared alone"
                );
                assert_eq!(
                    (
                        scene.owner.volume_report().writes_submitted,
                        scene.owner.put_report().published,
                        scene.live()
                    ),
                    (writes, published, 1),
                    "resend {resend}"
                );
            }
            scene.turns(20);
            let replies = scene.replies(1);
            assert!(replies.iter().all(|reply| error(reply).is_none()));
            let results = replies
                .iter()
                .filter(|reply| reply.kind == Kind::PutResult)
                .count();
            assert_eq!(
                (results, scene.owner.put_report().published, scene.live()),
                (1, published + 1, 0),
                "payload {seed}, {resends} resends: {replies:?}"
            );
            assert_eq!(scene.fetch(5), object);
        });
    }
}

/// Fragments 0, 4 and 8 share ring entry 0. After the ring wraps, the owner checks each resend against the original fragment's evidence: it repeats the ACK for an identical body and reports `ConflictingData` for a changed body with the same CRC32C.
#[test]
fn consumed_fragments_past_the_ring_wrap_compare_their_own_evidence() {
    for changed in [4, 5] {
        let storage = crate::storage::owner_fixture::sequence_storage_with_body(
            9 * FRAGMENT_LEN as usize,
            crate::storage::owner_fixture::Shape {
                units: 512,
                slots: 8,
            },
        );
        scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
            let object = payload(9 * FRAGMENT_LEN as usize, 16);
            let (at, serial) = ready_upload(&mut scene, &object);
            let before = scene.owner.volume_report().writes_submitted;
            for window in [0..4, 4..8, 8..9] {
                for index in window {
                    let (header, body) = scene.fragment(at, serial, &object, index);
                    scene.inject_edited(1, &header, &body, |_| {});
                }
                scene.polls(4);
                scene.replies(1);
            }
            assert_eq!(scene.live(), 1, "unfinished writes hold publication");
            let writes = scene.owner.volume_report().writes_submitted;
            assert!(
                writes > before,
                "the owner submitted writes, so its consume pass ran"
            );
            for equal in [0, 4] {
                let (again, body) = scene.fragment(at, serial, &object, equal);
                scene.inject_edited(1, &again, &body, |_| {});
                scene.polls(4);
                assert_eq!(
                    acks(&scene.replies(1)),
                    [(9, 0, 9)],
                    "an equal resend of fragment {equal} repeats the ACK"
                );
            }
            let (resent, mut body) = scene.fragment(at, serial, &object, changed);
            super::auth_tests::crc_preserving_flip(&mut body, 40);
            scene.inject_edited(1, &resent, &body, |_| {});
            scene.polls(4);
            let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
            assert_eq!(errors, [Status::ConflictingData], "fragment {changed}");
            assert_eq!(scene.owner.volume_report().writes_submitted, writes);
            scene.turns(20);
            assert_eq!(scene.live(), 0, "the drain ended");
        });
    }
}

#[test]
fn a_group_of_consumed_resends_compares_each_with_its_own_evidence() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 17);
        let (at, serial) = ready_upload(&mut scene, &object);
        for window in [0..4, 4..6] {
            for index in window {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(4);
            scene.replies(1);
        }
        let writes = scene.owner.volume_report().writes_submitted;
        let dropped = scene.owner.report().dropped;
        let compared = resend_comparisons();
        for index in 0..4 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(1);
        assert_eq!(
            resend_comparisons(),
            compared + 4,
            "each of the four resends was compared"
        );
        assert_eq!(
            acks(&scene.replies(1)),
            [(6, 0, 6)],
            "the equal burst repeats the ACK"
        );
        assert_eq!(
            scene.owner.report().dropped,
            dropped,
            "every resend compared"
        );
        for index in 0..4 {
            let (header, mut body) = scene.fragment(at, serial, &object, index);
            if index == 2 {
                super::auth_tests::crc_preserving_flip(&mut body, 100);
            }
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(4);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::ConflictingData]);
        assert_eq!(scene.owner.volume_report().writes_submitted, writes);
        scene.turns(20);
        assert_eq!(scene.live(), 0, "the drain ended");
        assert!(!scene.visible(5), "the conflicting attempt never published");
    });
}

#[test]
fn three_resends_around_a_fresh_fragment_keep_their_positions() {
    for flipped in [None, Some(1), Some(2)] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(6 * FRAGMENT_LEN as usize, 20);
            let (at, serial) = ready_upload(&mut scene, &object);
            for index in 0..4 {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(4);
            scene.replies(1);
            let dropped = scene.owner.report().dropped;
            let compared = resend_comparisons();
            for index in [0, 1, 4, 2] {
                let (header, mut body) = scene.fragment(at, serial, &object, index);
                if flipped == Some(index) {
                    super::auth_tests::crc_preserving_flip(&mut body, 33);
                }
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(1);
            // The owner's final comparison is the first conflicting resend. Flipping fragment 1 makes fragments 0 and 1 the two comparisons.
            let expected = if flipped == Some(1) { 2 } else { 3 };
            assert_eq!(
                resend_comparisons(),
                compared + expected,
                "flipped {flipped:?}: each resend up to the first conflict was compared"
            );
            let replies = scene.replies(1);
            let errors: Vec<_> = replies.iter().filter_map(error).collect();
            match flipped {
                None => {
                    assert_eq!(errors, []);
                    assert_eq!(acks(&replies).last().map(|ack| ack.0), Some(5));
                    assert_eq!(scene.owner.report().dropped, dropped);
                }
                Some(index) => {
                    assert_eq!(errors, [Status::ConflictingData], "flipped {index}");
                    scene.turns(20);
                    assert!(!scene.visible(5));
                }
            }
        });
    }
}

#[test]
fn a_resend_ahead_of_fresh_fragments_acts_before_them() {
    for conflicting in [false, true] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(6 * FRAGMENT_LEN as usize, 18);
            let (at, serial) = ready_upload(&mut scene, &object);
            for index in 0..4 {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(4);
            scene.replies(1);
            let writes = scene.owner.volume_report().writes_submitted;
            let dropped = scene.owner.report().dropped;
            for index in [0, 4, 1, 5] {
                let (header, mut body) = scene.fragment(at, serial, &object, index);
                if conflicting && index == 0 {
                    super::auth_tests::crc_preserving_flip(&mut body, 7);
                }
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(4);
            let replies = scene.replies(1);
            let errors: Vec<_> = replies.iter().filter_map(error).collect();
            if conflicting {
                assert_eq!(errors, [Status::ConflictingData]);
                assert_eq!(
                    scene.owner.report().dropped - dropped,
                    3,
                    "fragments 4, 1 and 5 arrived after the attempt ended"
                );
                assert_eq!(scene.owner.volume_report().writes_submitted, writes);
                scene.turns(20);
                assert!(!scene.visible(5));
            } else {
                assert_eq!(errors, []);
                assert_eq!(scene.owner.report().dropped, dropped);
                assert_eq!(acks(&replies).last().map(|ack| ack.0), Some(6));
                scene.turns(20);
                assert_eq!(scene.fetch(5), object);
            }
        });
    }
}

#[test]
fn resends_of_two_peers_in_one_group_compare_under_their_own_keys() {
    for conflicting in [false, true] {
        scene(&PRINCIPALS, |mut scene| {
            let names = [6, 5];
            let objects = [21, 22].map(|seed| payload(3 * FRAGMENT_LEN as usize, seed));
            let mut uploads = [(0, 0); 2];
            for peer in 0..2 {
                let at = request(1, 1);
                let serial = scene.begin(peer, at, names[peer]);
                let len = objects[peer].len() as u32;
                let header = scene.frame(
                    peer,
                    Kind::PutPrepare,
                    at,
                    names[peer],
                    prepare(serial, len, 60_000),
                );
                assert_eq!(scene.one(peer, &header).kind, Kind::PutReady);
                uploads[peer] = (at, serial);
            }
            for (peer, &(at, serial)) in uploads.iter().enumerate() {
                for index in 0..3 {
                    let (header, body) =
                        scene.fragment_from(peer, at, serial, names[peer], &objects[peer], index);
                    scene.inject_edited(peer, &header, &body, |_| {});
                }
            }
            scene.polls(4);
            for peer in 0..2 {
                assert_eq!(acks(&scene.replies(peer)).last().map(|ack| ack.0), Some(3));
            }
            let compared = resend_comparisons();
            for (peer, index) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let (at, serial) = uploads[peer];
                let (header, mut body) =
                    scene.fragment_from(peer, at, serial, names[peer], &objects[peer], index);
                if conflicting && (peer, index) == (1, 1) {
                    super::auth_tests::crc_preserving_flip(&mut body, 50);
                }
                scene.inject_edited(peer, &header, &body, |_| {});
            }
            scene.polls(1);
            assert_eq!(
                resend_comparisons(),
                compared + 4,
                "both peers' resends were compared"
            );
            let errors = [0, 1].map(|peer| {
                scene
                    .replies(peer)
                    .iter()
                    .filter_map(error)
                    .collect::<Vec<_>>()
            });
            let expected: &[Status] = if conflicting {
                &[Status::ConflictingData]
            } else {
                &[]
            };
            assert_eq!(errors[0], [], "peer 0's resends match");
            assert_eq!(errors[1], expected);
            scene.turns(20);
            assert!(scene.visible(names[0]));
            assert_eq!(scene.visible(names[1]), !conflicting);
        });
    }
}

#[test]
fn resend_comparisons_spend_the_copy_budget() {
    let config = OwnerConfig {
        put: PutConfig {
            copy_bytes: 4 * MAX_DATAGRAM,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload(4 * FRAGMENT_LEN as usize, 19);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..4 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(6);
        assert_eq!(acks(&scene.replies(1)).last().map(|ack| ack.0), Some(4));
        let dropped = scene.owner.report().dropped;
        let compared = resend_comparisons();
        for index in 0..4 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(1);
        assert_eq!(
            scene.owner.report().dropped - dropped,
            2,
            "the budget compares two resends"
        );
        assert_eq!(
            resend_comparisons(),
            compared + 2,
            "only the two paid resends were compared"
        );
        assert_eq!(acks(&scene.replies(1)), [(4, 0, 4)]);
        for index in 2..4 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(1);
        assert_eq!(scene.owner.report().dropped - dropped, 2);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, []);
    });
}

#[test]
fn held_resend_comparisons_spend_the_copy_budget() {
    let config = OwnerConfig {
        put: PutConfig {
            copy_bytes: 4 * MAX_DATAGRAM,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload(4 * FRAGMENT_LEN as usize, 23);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 1..4 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(4);
        scene.replies(1);
        let dropped = scene.owner.report().dropped;
        let compared = resend_comparisons();
        for index in 1..4 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(1);
        assert_eq!(
            scene.owner.report().dropped - dropped,
            1,
            "the budget compares two held resends"
        );
        assert_eq!(resend_comparisons(), compared, "held resends compare bytes");
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, []);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(20);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_peer_that_resends_its_share_of_each_batch_leaves_the_other_peer_s_upload_its_copies() {
    let fragment = FRAGMENT_LEN as usize;
    let resends = OWNER.batch as usize / PRINCIPALS.len();
    let config = OwnerConfig {
        put: PutConfig {
            copy_bytes: resends * fragment,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let (other, object) = (payload(4 * fragment, 29), payload(4 * fragment, 23));
        let from = request(1, 1);
        let resent = ready_upload_from(&mut scene, 0, from, 6, &other);
        let (header, body) = scene.fragment_from(0, from, resent, 6, &other, 0);
        scene.inject_edited(0, &header, &body, |_| {});
        scene.turns(4);
        let (at, serial) = ready_upload(&mut scene, &object);
        for turn in 0..40 {
            if turn < 4 {
                let (header, body) = scene.fragment(at, serial, &object, turn);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            for _ in 0..resends {
                let (header, body) = scene.fragment_from(0, from, resent, 6, &other, 0);
                scene.inject_edited(0, &header, &body, |_| {});
            }
            scene.turns(1);
        }
        let errors = [0, 1].map(|peer| {
            let replies = scene.replies(peer);
            replies.iter().filter_map(error).collect::<Vec<_>>()
        });
        assert_eq!(errors, [[], []], "premise: both uploads stay open");
        assert!(
            scene.visible(5),
            "peer 1 delivered its four fragments in the first four turns, and 36 turns later its upload is \
             published, while peer 0 resends a consumed fragment {resends} times a turn, its link's half of a \
             receive batch, under a copy budget of {resends} fragments"
        );
    });
}

fn resend_comparisons() -> usize {
    super::put::RESEND_COMPARISONS.with(std::cell::Cell::get)
}

/// Fragment `index` of `object`.
fn fragment_bytes(object: &[u8], index: usize) -> &[u8] {
    let start = index * FRAGMENT_LEN as usize;
    &object[start..object.len().min(start + FRAGMENT_LEN as usize)]
}

/// The owner validates nothing for a fragment whose index equals the grant it last sent: the datagram is received and dropped and draws no PUT reply. The upload then runs as it does with no such frame. The receipt base is still 0 when fragment 1 is acknowledged, so the frame left nothing at index 0 of the ring; every ACK equals that of the same upload without the frame; each grant lies between its receipt base and one window past it; and the upload publishes its bytes.
#[test]
fn a_fragment_above_the_grant_is_dropped() {
    let order = [1, 0, 2, 3, 4, 5];
    let [faulted, plain] =
        [true, false].map(|at_the_grant| delivered_acks(4106, &order, at_the_grant));
    assert_eq!(
        faulted, plain,
        "the fragment at the grant changed nothing the owner acknowledged"
    );
    let bases: Vec<_> = settled(&plain)
        .iter()
        .map(|ack| ack.map(|(base, _, _)| base))
        .collect();
    assert_eq!(
        bases,
        [Some(0), Some(2), Some(3), Some(4), Some(5), Some(6)],
        "the receipt base after fragments 1, 0, 2, 3, 4 and 5"
    );
    assert!(
        plain
            .iter()
            .flatten()
            .all(|&(base, _, grant)| base <= grant && grant <= (base + 4).min(6)),
        "{plain:?}"
    );
}

#[test]
fn a_cancel_during_writes_keeps_the_fill_until_its_writes_end() {
    cancel_after_both_fragments(false);
}

/// The disk runs both writes to their end ahead of the cancel, so the
/// upload publishes and leaves the census before the cancel arrives, and
/// the census reading that requires one draining upload behind the cancel
/// finds none.
#[test]
#[should_panic(expected = "the fill drains its writes")]
fn negative_control_a_cancel_after_the_writes_ended_keeps_no_fill_live() {
    cancel_after_both_fragments(true);
}

/// A cancel of an upload whose two fragments arrived. With `writes_ended`
/// the disk runs for twenty turns between the fragments and the cancel, in
/// which both writes end and the upload publishes; otherwise the owner polls
/// with the disk untouched, so both writes are in flight at the cancel,
/// which the premise ahead of the cancel reads from the device's capture.
fn cancel_after_both_fragments(writes_ended: bool) {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 10);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..2 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        if writes_ended {
            scene.turns(20);
            let published = scene
                .replies(1)
                .iter()
                .any(|reply| reply.kind == Kind::PutResult);
            assert!(
                published,
                "premise: the upload publishes ahead of the cancel"
            );
            assert_eq!(
                scene.live(),
                0,
                "premise: the published upload left the census ahead of the cancel"
            );
        } else {
            scene.polls(2);
            let written = written_by(&scene, serial);
            assert!(
                written.len() == 2 && written.iter().all(|write| write.delivered.is_none()),
                "premise: the device holds the upload's two writes, neither delivered, at the cancel: {written:?}"
            );
        }
        let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        scene.inject(1, &stop);
        scene.polls(2);
        let census = scene.owner.census();
        if writes_ended {
            assert_eq!(
                (census.active, census.draining),
                (0, 0),
                "premise: the late cancel leaves the census empty"
            );
        }
        assert_eq!(
            (census.active, census.draining),
            (0, 1),
            "the fill drains its writes"
        );
        scene.turns(20);
        assert_eq!(scene.live(), 0);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Cancelled]);
    });
}

/// When two peers share a write command, `put_peer_commands` counts each peer's in-flight member, and `write_ends` counts completions per member.
#[test]
fn a_joined_command_counts_one_command_a_member_on_each_peer_and_ends_once_a_member() {
    let storage =
        crate::storage::owner_fixture::storage_joining(2 * crate::storage::IO_UNIT as u32);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let objects = [41, 42].map(|seed| payload(1000, seed));
        let uploads = [(7, 0), (8, 1)].map(|(name, peer)| {
            (
                name,
                ready_upload_from(&mut scene, peer, at, name, &objects[peer]),
            )
        });
        let (before, ends) = (scene.owner.volume_report(), scene.owner.write_ends());
        for (peer, (name, serial)) in uploads.into_iter().enumerate() {
            let (header, body) = scene.fragment_from(peer, at, serial, name, &objects[peer], 0);
            scene.inject_edited(peer, &header, &body, |_| {});
        }
        scene.polls(3);
        let report = scene.owner.volume_report();
        assert_eq!(
            (
                report.writes_submitted - before.writes_submitted,
                report.write_members - before.write_members
            ),
            (1, 2),
            "the two segments ride one command"
        );
        assert_eq!(
            [0, 1].map(|peer| scene.owner.put_peer_commands(PeerId(peer))),
            [1, 1],
            "each peer counts its own member in flight"
        );
        assert_eq!(
            scene.owner.write_ends(),
            ends,
            "premise: the command is in flight"
        );
        scene.turns(20);
        let report = scene.owner.volume_report();
        assert_eq!(
            scene.owner.write_ends() - ends,
            report.write_members - before.write_members,
            "one end a member"
        );
        assert!(
            report.writes_submitted - before.writes_submitted
                < report.write_members - before.write_members,
            "{report:?}"
        );
        assert_eq!(
            [0, 1].map(|peer| scene.owner.put_peer_commands(PeerId(peer))),
            [0, 0]
        );
    });
}

/// A peer's upload spends its PUT share while it is active and, once
/// cancelled, while it drains its writes. With the owner-wide cap free, the
/// peer's fresh BEGIN is each time refused `RequestPressure`, counted once
/// under the peer's share alone, and changes no admission state; beside the
/// draining upload the other peer's BEGIN is admitted. Once the writes end
/// and the record is released, the peer's BEGIN is admitted on the first
/// refused slot's next generation.
#[test]
fn a_draining_upload_spends_its_peers_put_share_until_its_writes_end() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 63);
        let (at, serial) = ready_upload(&mut scene, &object);
        assert_eq!(scene.owner.peer_census(PeerId(1)).active, 1);
        // The polls leave the device untouched, so the upload's writes stay in flight under a BEGIN.
        let refused_at_the_share = |scene: &mut Scene<'_, '_>, at: u64, name: u8, when: &str| {
            let held = (admission(scene), scene.owner.census());
            assert!(held.0.occupancy.live < OWNER.put.puts, "{when}: {held:?}");
            assert_eq!(
                held.0.occupancy.peers[1], OWNER.put.peer_puts,
                "{when}: {held:?}"
            );
            let before = scene.owner.put_report();
            let beside = scene.frame(1, Kind::PutBegin, at, name, |_| {});
            scene.inject(1, &beside);
            scene.polls(4);
            let replies: Vec<_> = scene
                .replies(1)
                .iter()
                .filter(|reply| reply.request == at)
                .map(|reply| (reply.kind, error(reply)))
                .collect();
            assert_eq!(
                replies,
                [(Kind::PutError, Some(Status::RequestPressure))],
                "{when}: the BEGIN draws one PUT ERROR and no PUT AUTHORITY"
            );
            assert_eq!(
                (admission(scene), scene.owner.census()),
                held,
                "{when}: the refusal acquires nothing"
            );
            let after = scene.owner.put_report();
            assert_eq!(
                (
                    after.refused_peer_share - before.refused_peer_share,
                    after.refused_global_cap - before.refused_global_cap,
                    after.refused_live - before.refused_live
                ),
                (1, 0, 1),
                "{when}: the refusal counts once, under the peer's share"
            );
        };
        refused_at_the_share(&mut scene, request(0, 1), 6, "the upload active");
        for index in 0..2 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(2);
        let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        scene.inject(1, &stop);
        scene.polls(2);
        let ended: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(ended, [Status::Cancelled]);
        let peer = scene.owner.peer_census(PeerId(1));
        assert_eq!(
            (peer.active, peer.draining),
            (0, 1),
            "the cancelled upload drains its writes"
        );
        refused_at_the_share(&mut scene, request(1, 2), 7, "the upload draining");
        let other = scene.frame(0, Kind::PutBegin, request(1, 1), 8, |_| {});
        scene.inject(0, &other);
        scene.polls(4);
        let kinds: Vec<_> = scene.replies(0).iter().map(|reply| reply.kind).collect();
        assert_eq!(
            kinds,
            [Kind::PutAuthority],
            "the other peer's BEGIN is admitted"
        );
        let occupancy = scene.owner.put_occupancy();
        assert_eq!(
            (occupancy.live, occupancy.peers.as_slice()),
            (2, &[1, 1][..])
        );
        scene.turns(20);
        assert_eq!(
            scene.owner.put_occupancy().peers[1],
            0,
            "the drained record is released"
        );
        scene.begin(1, request(0, 2), 6);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.begun,
                report.refused_peer_share,
                report.refused_global_cap
            ),
            (3, 2, 0)
        );
    });
}

/// The BEGIN the draining test's peer is first refused, sent while the peer
/// holds no upload, is admitted and counts no refusal: one attempt begun,
/// one live PUT charged to the peer and one live request.
#[test]
fn the_same_begin_is_admitted_while_the_peer_holds_no_upload() {
    scene(&PRINCIPALS, |mut scene| {
        let before = (admission(&scene), scene.owner.census().live());
        assert_eq!(before.0.occupancy.peers[1], 0);
        let begin = scene.frame(1, Kind::PutBegin, request(0, 1), 6, |_| {});
        scene.inject(1, &begin);
        scene.polls(4);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutAuthority]);
        let after = admission(&scene);
        assert_eq!(
            (
                after.begun,
                after.occupancy.live,
                after.occupancy.peers[1],
                scene.owner.census().live()
            ),
            (
                before.0.begun + 1,
                before.0.occupancy.live + 1,
                1,
                before.1 + 1
            )
        );
        let report = scene.owner.put_report();
        assert_eq!((report.refused_live, report.refused_peer_share), (0, 0));
    });
}

#[test]
fn a_window_over_the_receive_data_cap_refuses_start() {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let (_end, owner_end, _net) = network(64, 8400, 94, [Faults::default(); 2]);
    let (_other, second, _net2) = network(64, 8400, 95, [Faults::default(); 2]);
    let config = OwnerConfig {
        put: PutConfig {
            window: 16,
            ..OWNER.put
        },
        ..OWNER
    };
    let refused = start_owner(
        &storage,
        &buffers,
        &receive,
        vec![owner_end, second],
        config,
        &PRINCIPALS,
        super::auth::os_entropy,
    );
    assert!(matches!(refused, Err((OwnerError::Puts, _))));
}

#[test]
fn fits_holds_each_bound_of_a_put_s_data_phase_at_its_edge() {
    let segment_len = 16_384;
    let base = PutConfig {
        commands: 1,
        command_bytes: segment_len,
        window: 4,
        copy_bytes: 2 * MAX_DATAGRAM,
        ..OWNER.put
    };
    let (peers, slots) = (2u16, base.puts);
    let writes = u64::from(peers);
    let fits = |put: PutConfig, (data_cap, write_cap): (u32, u64)| {
        put.fits((peers, slots), (data_cap, write_cap, segment_len, false))
    };
    let data_cap = base.puts * base.window;
    assert!(
        fits(base, (data_cap, writes)),
        "premise: the base sits on every bound"
    );
    let with = |edit: fn(&mut PutConfig)| {
        let mut put = base;
        edit(&mut put);
        put
    };
    for (what, put, caps, expected) in [
        (
            "no write command",
            with(|put| put.commands = 0),
            (data_cap, writes),
            false,
        ),
        (
            "command bytes one below a segment",
            with(|put| put.command_bytes -= 1),
            (data_cap, writes),
            false,
        ),
        (
            "the windows one above the data cap",
            base,
            (data_cap - 1, writes),
            false,
        ),
        (
            "a write capacity one below the peer count",
            base,
            (data_cap, writes - 1),
            false,
        ),
        (
            "a window of one",
            with(|put| put.window = 1),
            (data_cap, writes),
            true,
        ),
        (
            "a window of zero",
            with(|put| put.window = 0),
            (data_cap, writes),
            false,
        ),
        (
            "the largest window",
            with(|put| put.window = super::frame::MAX_WINDOW),
            (base.puts * super::frame::MAX_WINDOW, writes),
            true,
        ),
        (
            "a window one above the largest",
            with(|put| put.window = super::frame::MAX_WINDOW + 1),
            (u32::MAX, writes),
            false,
        ),
        (
            "copy bytes one below two datagrams",
            with(|put| put.copy_bytes -= 1),
            (data_cap, writes),
            false,
        ),
        (
            "ahead_large beside ahead",
            with(|put| (put.ahead, put.ahead_large) = (1, 1)),
            (data_cap, writes),
            true,
        ),
        (
            "ahead_large above ahead",
            with(|put| put.ahead_large = 1),
            (data_cap, writes),
            false,
        ),
        (
            "ahead_large of the window",
            with(|put| (put.ahead, put.ahead_large) = (1, put.window)),
            (data_cap, writes),
            true,
        ),
        (
            "ahead_large one above the window",
            with(|put| (put.ahead, put.ahead_large) = (1, put.window + 1)),
            (data_cap, writes),
            false,
        ),
        (
            "ahead_large of a byte's most",
            with(|put| (put.ahead, put.ahead_large, put.window) = (1, 255, 256)),
            (base.puts * 256, writes),
            true,
        ),
        (
            "ahead_large above a byte",
            with(|put| (put.ahead, put.ahead_large, put.window) = (1, 256, 256)),
            (base.puts * 256, writes),
            false,
        ),
        (
            "ahead_large of the window beside a share of one",
            with(|put| (put.ahead, put.ahead_large) = (2, put.window)),
            (data_cap, writes),
            true,
        ),
        (
            "ahead_large one above the window beside a share of one",
            with(|put| (put.ahead, put.ahead_large) = (2, put.window + 1)),
            (data_cap, writes),
            false,
        ),
    ] {
        assert_eq!(fits(put, caps), expected, "{what}");
    }
    let putless = PutConfig {
        puts: 0,
        peer_puts: 0,
        ..base
    };
    for (commands, joins, expected) in [
        (0, false, true),
        (0, true, false),
        (1, false, true),
        (1, true, true),
    ] {
        let put = PutConfig {
            commands,
            ..putless
        };
        assert_eq!(
            put.fits((peers, slots), (data_cap, writes, segment_len, joins)),
            expected,
            "no PUT, {commands} write commands a turn, a volume that joins: {joins}"
        );
    }
    assert!(
        base.fits((peers, slots), (data_cap, writes, segment_len, true)),
        "the base fits a volume that joins"
    );
    for (what, put, slots, expected) in [
        ("PUTs in a table of 65,535 slots", base, 65_535, true),
        ("PUTs in a table of 65,536 slots", base, 65_536, false),
        ("no PUT in a table of 65,536 slots", putless, 65_536, true),
    ] {
        assert_eq!(
            put.fits((peers, slots), (data_cap, writes, segment_len, false)),
            expected,
            "{what}"
        );
    }
}

#[test]
fn a_write_allowance_of_zero_refuses_start_on_a_volume_that_joins() {
    let unit = crate::storage::IO_UNIT as u32;
    let none = OwnerConfig {
        put: PutConfig {
            commands: 0,
            ..PUTLESS.put
        },
        ..PUTLESS
    };
    for (join, config, expected) in [
        (0, none, Ok(())),
        (2 * unit, none, Err(OwnerError::Puts)),
        (2 * unit, PUTLESS, Ok(())),
    ] {
        let storage = crate::storage::owner_fixture::storage_joining(join);
        assert_eq!(
            start_or_retry(&storage, config),
            expected,
            "write_join {join}, {} write commands a turn",
            config.put.commands
        );
    }
}

#[test]
fn a_full_window_burst_acknowledges_only_the_window() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 11);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..5 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.turns(4);
        let acks = acks(&scene.replies(1));
        // One ACK per turn carries the base the turn's fragments reached and a grant at most one window past the fragments still held; the ring holds four of the five, so the fifth waits for a later grant.
        assert!(!acks.is_empty(), "{acks:?}");
        assert!(acks.iter().all(|ack| ack.2 <= ack.0 + 4), "{acks:?}");
        assert!(acks[0].0 >= 4, "{acks:?}");
        assert!(
            acks.windows(2).all(|pair| pair[1].0 <= pair[0].2),
            "above the grant: {acks:?}"
        );
        assert_eq!(scene.live(), 1);
    });
}

#[test]
fn a_duplicate_prepare_beside_data_shares_the_turns_one_ack() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 12);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (zero, body) = scene.fragment(at, serial, &object, 0);
        assert_eq!(acks(&scene.put_data(&zero, &body)), [(1, 0, 5)]);
        let (one, body) = scene.fragment(at, serial, &object, 1);
        scene.inject_edited(1, &one, &body, |_| {});
        let again = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            5,
            prepare(serial, object.len() as u32, 60_000),
        );
        scene.inject(1, &again);
        scene.turns(4);
        let acks = acks(&scene.replies(1));
        assert_eq!(acks, [(2, 0, 6)], "one ACK per PUT per turn");
    });
}

#[test]
fn an_ended_upload_returns_its_ring_for_the_next() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(4 * FRAGMENT_LEN as usize, 12);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (one, body) = scene.fragment(at, serial, &object, 1);
        scene.put_data(&one, &body);
        let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        assert_eq!(error(&scene.one(1, &stop)), Some(Status::Cancelled));
        scene.turns(20);
        assert_eq!(scene.live(), 0);
        let next = request(1, 2);
        let serial = scene.begin(1, next, 5);
        let prepare = scene.frame(
            1,
            Kind::PutPrepare,
            next,
            5,
            prepare(serial, object.len() as u32, 60_000),
        );
        assert_eq!(scene.one(1, &prepare).kind, Kind::PutReady);
        let other = payload(4 * FRAGMENT_LEN as usize, 13);
        let (fresh, body) = scene.fragment(next, serial, &other, 1);
        assert_eq!(acks(&scene.put_data(&fresh, &body)), [(0, 1, 4)]);
    });
}

#[test]
fn the_count_of_grants_stands_through_a_cancel_and_the_uploads_behind_it() {
    scene(&PRINCIPALS, |mut scene| {
        scene.audit = Some(Box::new(|owner| {
            assert_eq!(owner.check_put_holding(), Ok(()));
        }));
        let object = payload(4 * FRAGMENT_LEN as usize, 12);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..2 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.put_data(&header, &body);
        }
        let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        assert_eq!(error(&scene.one(1, &stop)), Some(Status::Cancelled));
        scene.turns(20);
        assert_eq!(scene.live(), 0, "the cancelled upload drained");
        for generation in 2..5 {
            publish_upload(&mut scene, request(1, generation), 5, &object);
            assert_eq!(scene.live(), 0, "upload {generation} published");
        }
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn an_uploaded_object_publishes_once_and_serves_its_exact_bytes() {
    for len in [
        FRAGMENT_LEN as usize,
        2 * FRAGMENT_LEN as usize,
        30_000,
        4 * FRAGMENT_LEN as usize,
        6 * FRAGMENT_LEN as usize,
    ] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(len, len as u64);
            let (at, serial) = ready_upload(&mut scene, &object);
            let count = FragmentGeometry::fragments(len as u64) as u32;
            let mut kinds = Vec::new();
            for index in 0..count {
                let (header, body) = scene.fragment(at, serial, &object, index);
                kinds.extend(
                    scene
                        .put_data(&header, &body)
                        .iter()
                        .map(|reply| reply.kind),
                );
            }
            scene.turns(10);
            kinds.extend(scene.replies(1).iter().map(|reply| reply.kind));
            let results = kinds
                .iter()
                .filter(|kind| **kind == Kind::PutResult)
                .count();
            assert_eq!(results, 1, "{len}: {kinds:?}");
            assert_eq!(scene.live(), 0);
            let resent = scene.frame(
                1,
                Kind::PutPrepare,
                at,
                5,
                prepare(serial, len as u32, 60_000),
            );
            assert_eq!(scene.one(1, &resent).kind, Kind::PutResult);
            assert_eq!(scene.fetch(5), object, "{len}");
        });
    }
}

#[test]
fn a_publish_error_ends_the_upload_with_its_status() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT_LEN as usize, 14);
        set_clock(scene.storage, &[Some(1)]);
        let (at, serial) = ready_upload(&mut scene, &object);
        set_clock(scene.storage, &[Some(120 * 1_000_000_000)]);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        let mut replies = scene.put_data(&header, &body);
        scene.turns(10);
        replies.extend(scene.replies(1));
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(
            errors,
            [Status::Expired],
            "{replies:?} live {}",
            scene.live()
        );
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn close_drains_a_writing_upload_before_shutdown() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 15);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..2 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(2);
        let report = scene.owner.volume_report();
        assert!(report.writes_submitted > report.writes_done);
        assert!(matches!(
            scene.owner.rekey(&entries(), 2, scene.turn * 100),
            Err(OwnerRekeyError::Rekey(RekeyError::Busy { .. }))
        ));
        scene.owner.close(scene.turn * 100);
        scene.polls(5);
        assert_eq!(scene.live(), 1, "the fill stays until its writes end");
        assert!(scene.owner.blockers().is_some());
        scene.turns(40);
        assert_eq!(scene.live(), 0);
        assert!(scene.owner.blockers().is_none());
    });
}

/// With the other peer idle, a peer's upload holds all four of its segment
/// writes at once, twice the peer's share of two.
#[test]
fn a_peer_takes_the_write_commands_an_idle_peer_leaves() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 16);
        let (at, serial) = ready_upload(&mut scene, &object);
        let mut peak = 0;
        for batch in [0..2, 2..6] {
            for index in batch {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            for _ in 0..3 {
                scene.polls(1);
                let report = scene.owner.volume_report();
                peak = peak.max(report.writes_submitted - report.writes_done);
            }
        }
        assert_eq!(peak, 4);
    });
}

/// `Feeding` tracks one upload's fragments across calls. `grant` starts at `total.min(4)` and grows when an ACK advertises a higher limit.
pub(super) struct Feeding<'o> {
    peer: usize,
    at: u64,
    upload: (u64, u8),
    object: &'o [u8],
    total: u32,
    sent: u32,
    grant: u32,
}

impl<'o> Feeding<'o> {
    pub(super) fn new(peer: usize, at: u64, upload: (u64, u8), object: &'o [u8]) -> Self {
        let total = FragmentGeometry::fragments(object.len() as u64) as u32;
        Self {
            peer,
            at,
            upload,
            object,
            total,
            sent: 0,
            grant: total.min(4),
        }
    }

    /// `fill_to` returns if the upload has at least `held` outstanding write commands before a step. Each step sends at most one granted fragment, then calls `scene.polls(1)`. If every pre-step check falls short, `fill_to` panics immediately after step `4 * total + 1`.
    pub(super) fn fill_to(&mut self, scene: &mut Scene<'_, '_>, held: usize) {
        for _ in 0..=4 * self.total {
            let outstanding = written_by(scene, self.upload.0)
                .iter()
                .filter(|command| command.delivered.is_none())
                .count();
            if outstanding >= held {
                return;
            }
            self.step(scene);
        }
        panic!(
            "the upload holds fewer than {held} commands after {} fragments",
            self.sent
        );
    }

    pub(super) fn feed(&mut self, scene: &mut Scene<'_, '_>, steps: u32) {
        for _ in 0..steps {
            self.step(scene);
        }
    }

    fn step(&mut self, scene: &mut Scene<'_, '_>) {
        let granted = scene.take_put_grant(self.peer, self.at, self.upload.0);
        self.grant = self.grant.max(granted);
        if self.sent < self.grant.min(self.total) {
            let (serial, name) = self.upload;
            let (header, body) =
                scene.fragment_from(self.peer, self.at, serial, name, self.object, self.sent);
            scene.inject_edited(self.peer, &header, &body, |_| {});
            self.sent += 1;
        }
        scene.polls(1);
    }
}

pub(super) fn lending_storage(read_ops: u32, puts: u32, fills: usize) -> Storage<TestPlatform> {
    crate::storage::owner_fixture::sequence_storage_for_puts(
        33 * FRAGMENT_LEN as usize,
        crate::storage::owner_fixture::Shape {
            units: 512,
            slots: 8,
        },
        (read_ops, puts, fills),
    )
}

/// Fragments of peer 1's upload in the freed-command scene, whose segments outnumber the write commands the idle volume admits.
pub(super) const LENDING_FRAGMENTS: usize = 28;

#[test]
fn a_feeder_takes_the_put_acks_of_its_own_upload_alone() {
    let config = OwnerConfig {
        request_slots: 6,
        peer_requests: 3,
        serve: ServeConfig {
            slots: 6,
            ..OWNER.serve
        },
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            ..OWNER.put
        },
        ..OWNER
    };
    let storage = lending_storage(6, 4, 6);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let (at, second) = (request(1, 1), request(0, 1));
        let objects = [35, 36].map(|seed| payload(8 * FRAGMENT_LEN as usize, seed));
        let other = ready_upload_from(&mut scene, 0, at, 6, &objects[0]);
        let fed = ready_upload_from(&mut scene, 0, second, 7, &objects[1]);
        let (header, body) = scene.fragment_from(0, at, other, 6, &objects[0], 0);
        scene.inject_edited(0, &header, &body, |_| {});
        scene.polls(1);
        let mut feeding = Feeding::new(0, second, (fed, 7), &objects[1]);
        feeding.step(&mut scene);
        let left: Vec<_> = (scene.replies(0).iter())
            .map(|reply| (reply.kind, reply.request, reply.allocation))
            .collect();
        assert!(
            left.contains(&(Kind::PutAck, at, other)),
            "the other upload's PUT ACK stays queued after the feeder's step: {left:?}"
        );
        assert_eq!(
            (feeding.sent, feeding.grant),
            (1, 4),
            "the feeder sent one fragment under its own PUT READY grant"
        );
    });
}

/// What one run of the freed-command scene showed.
struct FreedCommand {
    /// The PUT core's count of command waits before peer 0's fragments could arrive.
    waits: u64,
    /// After each owner poll between the hold and the release: the count of command waits and whether the turn lent.
    polls: Vec<(u64, bool)>,
    /// The device ordinal of the first write command accepted after the release for peer 0's upload and for peer 1's.
    next: [Option<u64>; 2],
}

/// Peer 1 fills the idle volume's write-command capacity, beyond its share, with a segment still waiting, and the device holds those commands. `borrower_fed` selects whether peer 0 also waits for a command or stays prepared. The scene releases one command and runs three turns. The progress pass visits uploads in admission order, so `lender_first` selects which peer gets the first visit after the release.
fn freed_command(lender_first: bool, borrower_fed: bool) -> FreedCommand {
    let at = request(1, 1);
    let mut shown = None;
    let storage = lending_storage(4, crate::storage::owner_fixture::PUTS, 5);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let (room, share) = (
            scene.owner.volume_write_room(),
            scene.owner.put_peer_share(),
        );
        let lending = payload(LENDING_FRAGMENTS * FRAGMENT_LEN as usize, 21);
        let borrowing = payload(6 * FRAGMENT_LEN as usize, 22);
        let (borrower, lender) = if lender_first {
            let lender = ready_upload_from(&mut scene, 1, at, 5, &lending);
            (ready_upload_from(&mut scene, 0, at, 6, &borrowing), lender)
        } else {
            let borrower = ready_upload_from(&mut scene, 0, at, 6, &borrowing);
            (borrower, ready_upload_from(&mut scene, 1, at, 5, &lending))
        };
        let mut feeding = Feeding::new(1, at, (lender, 5), &lending);
        feeding.fill_to(&mut scene, room);
        let waited = scene.owner.put_report().command_waits;
        feeding.feed(&mut scene, 4);
        let held: Vec<_> = written_by(&scene, lender)
            .into_iter()
            .filter(|command| command.delivered.is_none())
            .collect();
        assert_eq!(
            held.len(),
            room,
            "peer 1 holds every write command the idle volume admits, beyond its share of {share}"
        );
        assert!(
            scene.owner.put_report().command_waits > waited,
            "peer 1's upload has a received fragment waiting for a command"
        );
        for command in &held {
            scene
                .control
                .hold(crate::storage::CommandToken::from_raw(command.token));
        }
        let waits = scene.owner.put_report().command_waits;
        let mut polls = Vec::new();
        for batch in [0..2, 2..6] {
            if borrower_fed {
                for index in batch {
                    let (header, body) = scene.fragment_from(0, at, borrower, 6, &borrowing, index);
                    scene.inject_edited(0, &header, &body, |_| {});
                }
            }
            for _ in 0..3 {
                scene.polls(1);
                polls.push((
                    scene.owner.put_report().command_waits,
                    scene.owner.put_lends(),
                ));
            }
        }
        assert!(
            written_by(&scene, borrower).is_empty(),
            "peer 0's upload holds no command while peer 1's are held"
        );
        let last = held.iter().map(|command| command.ordinal).max();
        scene
            .control
            .release(crate::storage::CommandToken::from_raw(held[0].token));
        scene.turns(3);
        let next = [borrower, lender].map(|serial| {
            written_by(&scene, serial)
                .iter()
                .map(|command| command.ordinal)
                .filter(|ordinal| Some(*ordinal) > last)
                .min()
        });
        shown = Some(FreedCommand { waits, polls, next });
    });
    shown.expect("the scene ran its body")
}

/// Peer 1's upload holds every write command the idle volume admits, beyond its share of two,
/// and has a segment waiting when peer 0's upload
/// has writes to submit. The turn after the one in which peer 0's upload
/// first finds no command lends nothing, and the first command the device
/// accepts after one of peer 1's ends is peer 0's, whichever upload was
/// admitted first and so whichever the progress pass visits first.
#[test]
fn a_freed_write_command_goes_to_the_peer_below_its_share() {
    for lender_first in [false, true] {
        let run = freed_command(lender_first, true);
        // Only peer 1 waits in the unfed twin, so the first poll where the fed run gains more waits since baseline than the twin does identifies a wait by peer 0's upload.
        let twin = freed_command(lender_first, false);
        let waited = (run.polls.iter().zip(&twin.polls))
            .position(|(&(fed, _), &(unfed, _))| fed - run.waits > unfed - twin.waits)
            .expect("peer 0's upload waits for a command");
        let &(_, lent) = run
            .polls
            .get(waited + 1)
            .expect("a turn follows the turn in which peer 0's upload waited");
        assert!(
            !lent,
            "the turn after poll {waited}, in which a PUT of a peer below its share found no command, lends nothing"
        );
        let [below, over] = run.next;
        let first = below.expect("peer 0's upload wrote");
        assert!(
            over.is_none_or(|ordinal| ordinal > first),
            "the freed command goes to the peer below its share"
        );
    }
}

/// The sibling without the wait: peer 0's upload is prepared and receives
/// no fragment, so no PUT of a peer below its share has a write to submit.
/// Every turn lends, and the freed command goes to peer 1's waiting segment
/// although peer 1 holds more than its share.
#[test]
fn a_freed_command_goes_to_the_over_share_upload_while_no_peer_below_its_share_waits() {
    let run = freed_command(true, false);
    assert_eq!(
        run.polls.iter().position(|&(_, lent)| !lent),
        None,
        "every turn lends while no PUT of a peer below its share has a write to submit"
    );
    let [below, over] = run.next;
    assert!(
        over.is_some(),
        "peer 1's waiting segment takes the command that freed in a turn that lends"
    );
    assert_eq!(
        below, None,
        "peer 0's upload, with no fragment received, takes no command"
    );
}

#[test]
fn an_upload_that_waits_for_a_write_command_is_visited_only_while_the_volume_has_write_room() {
    let commands = |scene: &Scene<'_, '_>, serial: u64| written_by(scene, serial).len();
    let config = OwnerConfig {
        request_slots: 6,
        peer_requests: 3,
        serve: ServeConfig {
            slots: 6,
            ..OWNER.serve
        },
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            ..OWNER.put
        },
        ..OWNER
    };
    let storage = lending_storage(6, 4, 6);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let (at, other) = (request(1, 1), request(0, 1));
        let room = scene.owner.volume_write_room();
        let large = payload(LENDING_FRAGMENTS * FRAGMENT_LEN as usize, 31);
        let small = payload(FRAGMENT_LEN as usize, 32);
        let lender = ready_upload_from(&mut scene, 1, at, 5, &large);
        let first = ready_upload_from(&mut scene, 0, at, 6, &small);
        let second = ready_upload_from(&mut scene, 0, other, 7, &small);
        let mut lending = Feeding::new(1, at, (lender, 5), &large);
        lending.fill_to(&mut scene, room);
        lending.feed(&mut scene, 4);
        let held = written_by(&scene, lender);
        assert_eq!(
            held.len(),
            room,
            "premise: peer 1's upload holds every write command the volume admits, with a segment waiting"
        );
        for command in &held {
            scene
                .control
                .hold(crate::storage::CommandToken::from_raw(command.token));
        }
        for (serial, at, name) in [(first, at, 6), (second, other, 7)] {
            let (header, body) = scene.fragment_from(0, at, serial, name, &small, 0);
            scene.inject_edited(0, &header, &body, |_| {});
        }
        scene.polls(2);
        assert_eq!(
            (
                scene.owner.volume_write_room(),
                commands(&scene, first),
                commands(&scene, second)
            ),
            (0, 0, 0),
            "premise: three uploads have a write to submit and the volume has no write room"
        );
        take_progress_visits();
        scene.polls(8);
        assert_eq!(
            (take_progress_visits(), scene.owner.put_lends()),
            (0, false),
            "while the volume has no write room, eight polls visit none of the three uploads, and peer 0's two keep the turns from lending"
        );

        scene
            .control
            .release(crate::storage::CommandToken::from_raw(held[0].token));
        let mut visits = 0;
        for _ in 0..4 {
            scene.control.tick(1);
            scene.polls(1);
            visits += take_progress_visits();
            if commands(&scene, first) == 1 {
                break;
            }
        }
        assert_eq!(
            (
                visits,
                commands(&scene, lender),
                commands(&scene, first),
                commands(&scene, second)
            ),
            (2, room, 1, 0),
            "the freed command brings two visits: peer 1's upload, admitted first and beyond its share, and peer 0's first upload, which takes it; the upload behind it is passed by"
        );
        scene.polls(1);
        let after = take_progress_visits();
        scene.polls(4);
        assert_eq!(
            (after, take_progress_visits(), commands(&scene, second)),
            (2, 0, 0),
            "the next poll visits peer 1's upload, which finds no write room and stands again, and peer 0's first upload, which parks behind its one command; four more polls visit none"
        );

        for command in &held[1..] {
            scene
                .control
                .release(crate::storage::CommandToken::from_raw(command.token));
        }
        for _ in 0..8 {
            scene.control.tick(1);
            scene.polls(1);
        }
        assert_eq!(
            commands(&scene, second),
            1,
            "once the device ends the commands, the upload that stood writes"
        );
    });
}

/// Two uploads, one per peer, hold every write command the idle volume admits: the younger upload its peer's share and the older upload the rest. Each has a segment waiting.
/// One of the younger upload's commands ends. The freed command goes to the upload
/// whose BEGIN was admitted first, whichever peer began first, with the
/// terminal seen after zero or one idle turn.
#[test]
fn a_freed_write_command_goes_to_the_upload_admitted_first() {
    let at = request(1, 1);
    for (older, younger) in [(0, 1), (1, 0)] {
        for idle in 0..2 {
            let storage = lending_storage(4, crate::storage::owner_fixture::PUTS, 5);
            scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
                let room = scene.owner.volume_write_room();
                let share = scene.owner.put_peer_share();
                let objects =
                    [31, 32].map(|seed| payload(LENDING_FRAGMENTS * FRAGMENT_LEN as usize, seed));
                let first = ready_upload_from(&mut scene, older, at, 7, &objects[0]);
                let second = ready_upload_from(&mut scene, younger, at, 8, &objects[1]);
                let mut feeds = [
                    Feeding::new(older, at, (first, 7), &objects[0]),
                    Feeding::new(younger, at, (second, 8), &objects[1]),
                ];
                feeds[0].fill_to(&mut scene, room - share);
                feeds[1].fill_to(&mut scene, share);
                for feed in &mut feeds {
                    feed.feed(&mut scene, 4);
                }
                let held = [first, second].map(|serial| written_by(&scene, serial));
                assert_eq!(
                    held.each_ref().map(Vec::len),
                    [room - share, share],
                    "the older upload holds every write command of the idle volume's room but the younger's share, each at least its peer's share, with segments of both waiting"
                );
                scene.polls(idle);
                for command in held[0].iter().chain(&held[1][1..]) {
                    scene
                        .control
                        .hold(crate::storage::CommandToken::from_raw(command.token));
                }
                scene.turns(1);
                assert_eq!(
                    [first, second].map(|serial| written_by(&scene, serial).len()),
                    [room - share + 1, share],
                    "older {older}, idle {idle}: the freed command goes to the upload admitted first"
                );
                for command in &held[1][1..] {
                    scene
                        .control
                        .release(crate::storage::CommandToken::from_raw(command.token));
                }
                scene.turns(1);
                let after = [first, second].map(|serial| written_by(&scene, serial).len());
                assert!(
                    after[0] == room - share + 1 && after[1] > share,
                    "older {older}, idle {idle}: the younger upload, below its share with a segment waiting, takes the next freed command in a turn that lends nothing: {after:?}"
                );
            });
        }
    }
}

/// Peer 1 has submitted every unit and holds `room - 1` write commands, exceeding its share. Peer 0 submits its only segment with the remaining command and stays below its two-command share. That turn lends, and lending continues while both uploads await terminals because neither needs another write command.
#[test]
fn an_upload_waiting_for_its_terminals_alone_leaves_the_turn_lending() {
    let at = request(1, 1);
    let storage = lending_storage(4, crate::storage::owner_fixture::PUTS, 5);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let room = scene.owner.volume_write_room();
        let small = payload(FRAGMENT_LEN as usize, 23);
        // With `2 * (room - 1) - 1` fragments, the borrower's object fills `room - 1` write commands.
        let large = payload((2 * (room - 1) - 1) * FRAGMENT_LEN as usize, 24);
        let waiter = ready_upload_from(&mut scene, 0, at, 6, &small);
        let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
        let before = scene.owner.volume_report().writes_submitted;
        Feeding::new(1, at, (borrower, 5), &large).fill_to(&mut scene, room - 1);
        assert_eq!(
            written_by(&scene, borrower).len(),
            room - 1,
            "peer 1 holds every command of the idle room but one, beyond its share of {}",
            scene.owner.put_peer_share()
        );
        let (header, body) = scene.fragment_from(0, at, waiter, 6, &small, 0);
        scene.inject_edited(0, &header, &body, |_| {});
        for turn in 0..4 {
            scene.polls(1);
            assert!(
                scene.owner.put_lends(),
                "turn {turn}: no PUT with a write to submit found the commands taken"
            );
        }
        assert_eq!(
            written_by(&scene, waiter).len(),
            1,
            "peer 0's one segment is at the device"
        );
        assert_eq!(
            (
                scene.owner.volume_report().writes_submitted,
                scene.owner.volume_write_room()
            ),
            (before + room as u64, 0),
            "the two uploads hold every write command the volume admits"
        );
    });
}

/// A turn's budget is one write command, fewer than the volume admits.
/// Peer 1's upload was admitted first, holds its share of two write commands
/// and has two more segments to submit when peer 0's upload has one. The
/// upload admitted first takes the next turn's command, its peer's third.
/// Peer 0's upload, below its share with commands free at the device, takes
/// the command after that one.
#[test]
fn a_spent_turn_budget_gives_the_next_command_to_the_peer_below_its_share() {
    let at = request(1, 1);
    let commands = |scene: &Scene<'_, '_>, serial: u64| {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .len()
    };
    let config = OwnerConfig {
        put: PutConfig {
            commands: 1,
            ..OWNER.put
        },
        ..OWNER
    };
    // Four read records leave two write slots per peer, and three fill records provide six receive-write buffers. The turn allows only one command across both peers.
    let storage = crate::storage::owner_fixture::storage_filling(4, 3);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let small = payload(FRAGMENT_LEN as usize, 25);
        let large = payload(6 * FRAGMENT_LEN as usize, 26);
        let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
        let waiter = ready_upload_from(&mut scene, 0, at, 6, &small);
        for index in 0..2 {
            let (header, body) = scene.fragment_from(1, at, borrower, 5, &large, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(3);
        for index in 2..6 {
            let (header, body) = scene.fragment_from(1, at, borrower, 5, &large, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        for _ in 0..8 {
            if commands(&scene, borrower) == 2 {
                break;
            }
            scene.polls(1);
        }
        assert_eq!(
            commands(&scene, borrower),
            2,
            "peer 1 holds its share, with two segments waiting"
        );
        let (header, body) = scene.fragment_from(0, at, waiter, 6, &small, 0);
        scene.inject_edited(0, &header, &body, |_| {});
        let mut held = Vec::new();
        for _ in 0..4 {
            scene.polls(1);
            held.push((commands(&scene, borrower), commands(&scene, waiter)));
            if held.last().is_some_and(|&(_, waiter)| waiter == 1) {
                break;
            }
        }
        assert_eq!(
            held.last(),
            Some(&(3, 1)),
            "peer 0's upload writes before peer 1 takes a second command beyond its share: {held:?}"
        );
    });
}

/// A turn copies two fragments and a window holds four. The upload admitted
/// first keeps more fragments held than a turn copies, and the other peer's
/// upload, admitted after it, holds its one fragment from before the first
/// turn. Each turn's copy budget goes to the upload admitted first, whichever
/// peer began first, so the later upload's write is submitted only after the
/// earlier upload submitted all four of its own. Every turn lends: both
/// peers find a write command, and the wait is for the copy budget alone.
#[test]
fn the_copy_budget_goes_to_the_upload_admitted_first() {
    let at = request(1, 1);
    let commands = |scene: &Scene<'_, '_>, serial: u64| {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .len()
    };
    let config = OwnerConfig {
        put: PutConfig {
            copy_bytes: 2 * MAX_DATAGRAM,
            ..OWNER.put
        },
        ..OWNER
    };
    for (older, younger) in [(1, 0), (0, 1)] {
        // Four read records leave two write slots per peer, and three fill records provide six receive-write buffers.
        let storage = crate::storage::owner_fixture::storage_filling(4, 3);
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let large = payload(6 * FRAGMENT_LEN as usize, 27);
            let small = payload(FRAGMENT_LEN as usize, 28);
            let first = ready_upload_from(&mut scene, older, at, 5, &large);
            let second = ready_upload_from(&mut scene, younger, at, 6, &small);
            for index in 0..4 {
                let (header, body) = scene.fragment_from(older, at, first, 5, &large, index);
                scene.inject_edited(older, &header, &body, |_| {});
            }
            let (header, body) = scene.fragment_from(younger, at, second, 6, &small, 0);
            scene.inject_edited(younger, &header, &body, |_| {});
            let mut held = Vec::new();
            for turn in 0..6 {
                scene.polls(1);
                assert!(
                    scene.owner.put_lends(),
                    "older {older}, turn {turn}: each upload found a write command"
                );
                held.push((commands(&scene, first), commands(&scene, second)));
                if held.last().is_some_and(|&(_, second)| second == 1) {
                    break;
                }
                if turn == 0 {
                    for index in 4..6 {
                        let (header, body) =
                            scene.fragment_from(older, at, first, 5, &large, index);
                        scene.inject_edited(older, &header, &body, |_| {});
                    }
                }
            }
            assert_eq!(
                held.last(),
                Some(&(4, 1)),
                "older {older}: the later upload writes once the earlier one submitted every segment: {held:?}"
            );
            assert!(
                held.len() > 2,
                "older {older}: the later upload held its fragment through turns that copied the earlier upload's: {held:?}"
            );
        });
    }
}

#[test]
fn a_whole_upload_submits_every_segment_after_its_last_fragment() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 17);
        let (at, serial) = ready_upload(&mut scene, &object);
        let before = scene.owner.volume_report().writes_submitted;
        for index in 0..6 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.put_data(&header, &body);
        }
        scene.turns(20);
        let report = scene.owner.volume_report();
        assert_eq!(report.writes_submitted - before, 4, "{report:?}");
        assert_eq!(report.writes_submitted, report.writes_done);
    });
}

pub(super) fn upload_within(
    scene: &mut Scene<'_, '_>,
    object: &[u8],
    remaining_ms: u32,
) -> (u64, u64) {
    upload_at(scene, request(1, 1), object, remaining_ms)
}

pub(super) fn upload_at(
    scene: &mut Scene<'_, '_>,
    at: u64,
    object: &[u8],
    remaining_ms: u32,
) -> (u64, u64) {
    let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| {
        header.remaining_ms = remaining_ms
    });
    let serial = scene.one(1, &begin).allocation;
    let header = scene.frame(
        1,
        Kind::PutPrepare,
        at,
        5,
        prepare(serial, object.len() as u32, 60_000),
    );
    assert_eq!(scene.one(1, &header).kind, Kind::PutReady);
    (at, serial)
}

/// Begins a one-fragment upload of key 5 with a wait of 5 ms on peer 1 and
/// hands its fragment to the owner's link. Returns the object.
fn begin_brief_upload(scene: &mut Scene<'_, '_>) -> Vec<u8> {
    let object = payload(FRAGMENT_LEN as usize, 19);
    let (at, serial) = upload_within(scene, &object, 5);
    let (header, body) = scene.fragment(at, serial, &object, 0);
    scene.inject_edited(1, &header, &body, |_| {});
    object
}

/// The turn of the first owner poll at the deadline of
/// [`begin_brief_upload`]'s upload: with the disk held for the whole run,
/// the turn whose poll ends the upload `TimedOut`. The owner's count of
/// timed-out uploads changes in that poll.
fn brief_upload_deadline() -> u64 {
    let mut deadline = 0;
    afresh(|| {
        scene(&PRINCIPALS, |mut scene| {
            begin_brief_upload(&mut scene);
            while scene.owner.put_report().failed_timed_out == 0 {
                scene.polls(1);
                assert!(scene.turn < 10_000);
            }
            deadline = scene.turn - 1;
        })
    });
    deadline
}

/// The owner's write commands the device has not ended, its live requests,
/// and its uploads ended `TimedOut` and published.
fn upload_counts(scene: &Scene<'_, '_>) -> (u64, u32, u64, u64) {
    let volume = scene.owner.volume_report();
    let put = scene.owner.put_report();
    (
        volume.writes_submitted - volume.writes_done,
        scene.live(),
        put.failed_timed_out,
        put.published,
    )
}

/// Runs [`begin_brief_upload`]'s upload with the disk held until turn
/// `write_end`, whose disk tick ends the write before the owner's poll of
/// that turn, then five more turns. With `publishes` the upload publishes in
/// that turn, draws a PUT RESULT and no PUT ERROR, and a GET returns its
/// bytes; otherwise that poll ends it `TimedOut` with no PUT RESULT, nothing
/// is published and a GET of the key ends `Missing`.
fn brief_upload_whose_write_ends_in(write_end: u64, publishes: bool) {
    use super::fetch::Outcome;
    afresh(|| {
        scene(&PRINCIPALS, |mut scene| {
            let object = begin_brief_upload(&mut scene);
            scene.polls(write_end - scene.turn);
            assert_eq!(
                upload_counts(&scene),
                (1, 1, 0, 0),
                "before the write's turn the upload is live with its one write held by the disk"
            );
            let early = scene.replies(1);
            assert!(
                early
                    .iter()
                    .all(|reply| !matches!(reply.kind, Kind::PutError | Kind::PutResult)),
                "the owner sent no terminal before the write's turn: {early:?}"
            );
            scene.turns(1);
            let (held, _, timed_out, published) = upload_counts(&scene);
            assert_eq!(held, 0, "the turn's disk tick ended the write");
            assert_eq!(
                (timed_out, published),
                if publishes { (0, 1) } else { (1, 0) },
                "the poll of the turn the write ended in decides the upload"
            );
            scene.turns(5);
            let drained = upload_counts(&scene);
            let replies = scene.replies(1);
            let errors: Vec<_> = replies.iter().filter_map(error).collect();
            let results = replies
                .iter()
                .filter(|reply| reply.kind == Kind::PutResult)
                .count();
            let visible = scene.visible(5);
            let (outcome, bytes) = scene.read(0, 5, 0);
            if publishes {
                assert_eq!(errors, [], "{replies:?}");
                assert!(results >= 1, "{replies:?}");
                assert_eq!((drained.2, drained.3), (0, 1));
                assert!(visible, "the storage holds the object under the key");
                assert_eq!((outcome, bytes == object), (Some(Outcome::Complete), true));
            } else {
                assert_eq!(errors, [Status::TimedOut], "{replies:?}");
                assert_eq!(results, 0, "{replies:?}");
                assert_eq!(drained, (0, 0, 1, 0));
                assert!(!visible, "the storage holds no object under the key");
                assert_eq!((outcome, bytes == object), (Some(Outcome::Missing), false));
            }
        })
    });
}

/// A write that ends in the turn whose owner poll is the first at the
/// upload's deadline: that poll ends the upload `TimedOut` before it would
/// publish, with one PUT ERROR, no PUT RESULT and the key missing.
#[test]
fn a_deadline_in_the_publishing_turn_ends_the_upload_before_publication() {
    brief_upload_whose_write_ends_in(brief_upload_deadline(), false);
}

/// The same write ending one turn before the deadline publishes in that
/// turn, and the deadline's turn, which follows, leaves it published.
#[test]
fn a_write_ending_a_turn_before_the_deadline_publishes() {
    brief_upload_whose_write_ends_in(brief_upload_deadline() - 1, true);
}

#[test]
fn an_unwound_publication_ends_unknown_and_refuses_new_uploads() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT_LEN as usize, 18);
        let (at, serial) = upload_within(&mut scene, &object, 20);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        cut_next_publication();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scene.inject_edited(1, &header, &body, |_| {});
            scene.turns(10);
        }));
        assert!(unwound.is_err());
        let mut replies = Vec::new();
        scene.turns(300);
        assert!(scene.owner.poisoned());
        replies.extend(scene.replies(1));
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [Status::UnknownOutcome], "{replies:?}");
        assert!(replies.iter().all(|reply| reply.kind != Kind::PutResult));
        let next = scene.frame(1, Kind::PutBegin, request(1, 2), 6, |_| {});
        assert_eq!(error(&scene.one(1, &next)), Some(Status::OwnerUnavailable));
    });
}

#[test]
fn a_publish_allowance_below_one_publication_ends_contended() {
    let config = OwnerConfig {
        put: PutConfig {
            publish_work: 1,
            ahead: 0,
            ahead_large: 0,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT_LEN as usize, 20);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        let mut replies = scene.put_data(&header, &body);
        scene.turns(10);
        replies.extend(scene.replies(1));
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Contended], "{replies:?}");
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn a_get_progresses_while_an_upload_fills_its_window() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 21);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..6 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        let start = scene.turn;
        assert_eq!(scene.fetch(1), payload(1000, 1));
        assert!(scene.turn - start < 100, "{}", scene.turn - start);
        let mut replies = Vec::new();
        for index in 4..6 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            replies.extend(scene.put_data(&header, &body));
        }
        scene.turns(10);
        replies.extend(scene.replies(1));
        assert!(
            replies.iter().any(|reply| reply.kind == Kind::PutResult),
            "{replies:?}"
        );
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn an_invalidation_during_writes_keeps_the_upload_unpublished() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 22);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in 0..2 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(2);
        let mut budget = WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(5), 4, &mut budget).unwrap();
        scene.turns(20);
        let replies = scene.replies(1);
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Contended], "{replies:?}");
        assert!(replies.iter().all(|reply| reply.kind != Kind::PutResult));
        assert_eq!(scene.live(), 0);
        let id = scene.clients[0]
            .get(key(5), 0, 1 << 20, scene.turn * 100, 30_000_000)
            .unwrap();
        for _ in 0..50 {
            scene.turn_with(&mut [(Actor::Client(0), &mut |clients, _, now| {
                let _ = clients[0].poll(now);
            })]);
        }
        assert_eq!(
            scene.clients[0].outcome(id),
            Some(super::fetch::Outcome::Missing)
        );
    });
}

/// Sends fragments `indices` of `object` for the attempt `serial` at `at`,
/// polls the owner without ticking the device, and returns the write commands
/// the device accepted meanwhile, each still in flight.
pub(super) fn send_all(
    scene: &mut Scene<'_, '_>,
    at: u64,
    serial: u64,
    object: &[u8],
    indices: std::ops::Range<u32>,
) -> Vec<CommandToken> {
    let before = write_tokens(&scene.control).len();
    for index in indices {
        let (header, body) = scene.fragment(at, serial, object, index);
        scene.inject_edited(1, &header, &body, |_| {});
    }
    scene.polls(4);
    let writes = write_tokens(&scene.control).split_off(before);
    assert!(
        !writes.is_empty(),
        "the device accepted the upload's writes"
    );
    writes
}

/// A failed header write, the record's last write after its payload write,
/// ends the upload with `DeviceError`: no RESULT, the fill drains, and a GET
/// finds the key missing.
#[test]
fn a_failed_final_header_write_ends_the_upload_unpublished() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 41);
        let (at, serial) = ready_upload(&mut scene, &object);
        let writes = send_all(&mut scene, at, serial, &object, 0..2);
        assert_eq!(writes.len(), 2, "one payload write, then the header write");
        let header = writes[1];
        scene
            .control
            .fault(header, Fault::Status(DeviceStatus::Kernel(-5)));
        scene.turns(20);
        let replies = scene.replies(1);
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [Status::DeviceError], "{replies:?}");
        assert!(replies.iter().all(|reply| reply.kind != Kind::PutResult));
        assert_eq!(scene.live(), 0);
        assert!(!scene.visible(5));
        assert_eq!(scene.read(0, 5, 0).0, Some(super::fetch::Outcome::Missing));
    });
}

/// A follower joined to an upload whose header write fails reports the
/// upload's `DeviceError` once the fill drains, the cause the producer
/// recorded before it departed.
#[test]
fn a_failed_upload_records_its_cause_for_its_followers() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 44);
        let (at, serial) = ready_upload(&mut scene, &object);
        let follower = scene
            .storage
            .join_fill(&key(5), u64::MAX, 4, &mut WorkBudget::new(1 << 12))
            .unwrap();
        assert_eq!(follower.serial(), serial);
        let writes = send_all(&mut scene, at, serial, &object, 0..2);
        scene
            .control
            .fault(writes[1], Fault::Status(DeviceStatus::Kernel(-5)));
        scene.turns(20);
        assert_eq!(
            follower.observe(4, &mut WorkBudget::new(1 << 12)),
            Ok(crate::storage::Observed::Ended(
                crate::storage::FillEnd::Failed(crate::storage::FillFailure::DeviceError)
            ))
        );
    });
}

#[test]
fn a_cancelled_upload_leaves_its_followers_missing() {
    for status in [Status::Cancelled, Status::TimedOut] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(2 * FRAGMENT_LEN as usize, 45);
            let (at, serial) = ready_upload(&mut scene, &object);
            let follower = scene
                .storage
                .join_fill(&key(5), u64::MAX, 4, &mut WorkBudget::new(1 << 12))
                .unwrap();
            assert_eq!(follower.serial(), serial);
            let stop = scene.frame(1, Kind::PutCancel, at, 5, |header| {
                cancel(serial)(header);
                header.status = status as u16;
            });
            assert_eq!(error(&scene.one(1, &stop)), Some(status));
            scene.turns(20);
            assert_eq!(
                follower.observe(4, &mut WorkBudget::new(1 << 12)),
                Ok(crate::storage::Observed::Ended(
                    crate::storage::FillEnd::Missing
                )),
                "{status:?}"
            );
        });
    }
}

#[test]
fn a_parked_get_answers_missing_at_its_wake_once_the_withhold_holds() {
    use crate::failover::serving::Event as Authority;
    use crate::failover::withhold::{M_US, W_US};
    struct Clock;
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(W_US + 1)
        }
    }
    scene(&PRINCIPALS, |mut scene| {
        scene.owner.set_serving_clock(Box::new(Clock));
        let object = payload(2 * FRAGMENT_LEN as usize, 47);
        let (at, serial) = ready_upload(&mut scene, &object);
        let get = scene.get(0, request(1, 1), 5);
        scene.inject(0, &get);
        scene.turns(4);
        assert_eq!(scene.owner.parked_count(), 1, "the GET parks on the upload");
        assert!(scene.sent(0).iter().all(|reply| reply.kind != Kind::Error));
        scene.owner.authority_event(Authority::Refresh { at: 0 }, 0);
        scene
            .owner
            .authority_event(Authority::ReadFailed { sent_at: 1 }, 0);
        scene.owner.authority_event(
            Authority::Peer {
                read_at: Some(M_US + 2),
            },
            0,
        );
        assert!(scene.owner.authority_report().withheld);
        for index in 0..2 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.turns(20);
        assert!(scene.visible(5), "the producer completes");
        assert_eq!(scene.owner.parked_count(), 0, "the follower detached");
        let statuses: Vec<_> = scene
            .sent(0)
            .iter()
            .filter(|reply| reply.kind == Kind::Error)
            .map(|reply| Status::from_wire(reply.status))
            .collect();
        assert_eq!(
            statuses,
            [Some(Status::Missing)],
            "the woken GET answers a miss"
        );
    });
}

#[test]
fn a_closed_owner_records_closed_for_its_uploads_followers() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 46);
        let (_, serial) = ready_upload(&mut scene, &object);
        let follower = scene
            .storage
            .join_fill(&key(5), u64::MAX, 4, &mut WorkBudget::new(1 << 12))
            .unwrap();
        assert_eq!(follower.serial(), serial);
        scene.owner.close(scene.turn * 100);
        scene.turns(20);
        assert_eq!(scene.live(), 0);
        assert_eq!(
            follower.observe(4, &mut WorkBudget::new(1 << 12)),
            Ok(crate::storage::Observed::Ended(
                crate::storage::FillEnd::Failed(crate::storage::FillFailure::Closed)
            ))
        );
    });
}

/// Every upload status that names a producer outcome a GET can carry maps to
/// the failure its followers report, and every other status, a
/// cancellation, an expiry or a status of PUT alone, maps to none.
#[test]
fn upload_statuses_map_to_the_failures_followers_report() {
    use crate::storage::FillFailure;
    for wire in 1..=28u16 {
        let status = Status::from_wire(wire).unwrap();
        let expected = match status {
            Status::DeviceError => Some(FillFailure::DeviceError),
            Status::TimedOut => Some(FillFailure::TimedOut),
            Status::Closed => Some(FillFailure::Closed),
            Status::OwnerUnavailable => Some(FillFailure::OwnerUnavailable),
            Status::ClockUnavailable => Some(FillFailure::ClockUnavailable),
            Status::Contended => Some(FillFailure::Contended),
            Status::StoragePressure => Some(FillFailure::StoragePressure),
            Status::ObjectPressure => Some(FillFailure::ObjectPressure),
            _ => None,
        };
        assert_eq!(super::put::fill_failure(status), expected, "{status:?}");
        if expected.is_some() {
            assert!(status.is_get(), "{status:?} reaches a GET follower");
        }
    }
}

/// A write of a revoked attempt held past its successor's publication: the
/// successor takes a new serial and publishes its own bytes while the old
/// fill drains, and the old write's late terminal leaves the successor's
/// record readable and exact.
#[test]
fn an_old_write_terminal_after_revocation_leaves_the_live_successor_intact() {
    scene(&PRINCIPALS, |mut scene| {
        let first = payload(2 * FRAGMENT_LEN as usize, 42);
        let (at, serial) = ready_upload(&mut scene, &first);
        let old = send_all(&mut scene, at, serial, &first, 0..2);
        scene.control.hold(old[0]);
        let mut budget = WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(5), 4, &mut budget).unwrap();
        scene.turns(20);
        assert!(
            scene
                .replies(1)
                .iter()
                .all(|reply| reply.kind != Kind::PutResult)
        );
        assert_eq!(scene.live(), 1, "the revoked fill keeps its held write");
        // The successor arrives from the other peer, whose PUT lane is free.
        let next = payload(FRAGMENT_LEN as usize, 43);
        let later = request(1, 1);
        let successor = scene.begin(0, later, 5);
        assert_ne!(successor, serial);
        let prepared = scene.frame(
            0,
            Kind::PutPrepare,
            later,
            5,
            prepare(successor, next.len() as u32, 60_000),
        );
        assert_eq!(scene.one(0, &prepared).kind, Kind::PutReady);
        let (header, body) = scene.fragment_from(0, later, successor, 5, &next, 0);
        scene.inject_edited(0, &header, &body, |_| {});
        scene.turns(20);
        let replies = scene.replies(0);
        assert!(
            replies.iter().any(|reply| reply.kind == Kind::PutResult),
            "{replies:?}"
        );
        assert_eq!(scene.live(), 1, "the old fill still holds its write");
        scene.control.release(old[0]);
        scene.turns(20);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(
            errors,
            [Status::Contended],
            "the revoked attempt ends unpublished"
        );
        assert_eq!(scene.live(), 0, "the old fill ends at its late terminal");
        // The raw frames above spent client 0's session sequence; a new session reads.
        scene.reopen(0);
        assert_eq!(
            scene.fetch(5),
            next,
            "the late terminal leaves the successor exact"
        );
    });
}

/// A refused submit that loses the volume after another write of the same
/// upload was accepted: the upload ends `OwnerUnavailable` unpublished, the
/// ended fill keeps the accepted write until its terminal, and the lost volume
/// refuses a later BEGIN.
#[test]
fn an_owner_loss_after_an_accepted_submit_ends_unpublished_and_refuses_later_begins() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(6 * FRAGMENT_LEN as usize, 44);
        let (at, serial) = ready_upload(&mut scene, &object);
        let accepted = send_all(&mut scene, at, serial, &object, 0..4);
        for &token in &accepted {
            scene.control.hold(token);
        }
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        for index in 4..6 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(8);
        assert!(
            scene.control.events().iter().any(|event| matches!(
                event,
                Event::Refused {
                    reason: RefusalReason::DeviceGone,
                    ..
                }
            )),
            "this upload's next write met the refusal"
        );
        let replies = scene.replies(1);
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(
            errors,
            [Status::OwnerUnavailable],
            "the refused submit lost the volume"
        );
        assert!(replies.iter().all(|reply| reply.kind != Kind::PutResult));
        assert_eq!(scene.live(), 1, "the ended fill keeps its accepted write");
        let begin = scene.frame(0, Kind::PutBegin, request(1, 3), 6, |_| {});
        assert_eq!(
            error(&scene.one(0, &begin)),
            Some(Status::OwnerUnavailable),
            "the lost volume refuses a later BEGIN"
        );
        for &token in &accepted {
            scene.control.release(token);
        }
        scene.turns(20);
        assert_eq!(scene.live(), 0, "the fill ends at its write's terminal");
        assert!(!scene.visible(5));
    });
}

/// Stale frames of a published upload on a wire slot a successor now holds: a
/// DATA frame of the older generation drops with a count, its PREPARE answers
/// `UnknownOutcome`, the successor's receipt stays where it was, and the
/// successor's own matching PREPARE still replays its ACK.
#[test]
fn stale_frames_of_a_released_upload_reach_no_successor_on_the_same_wire_slot() {
    scene(&PRINCIPALS, |mut scene| {
        let first = payload(FRAGMENT_LEN as usize, 48);
        let (at, serial) = ready_upload(&mut scene, &first);
        let (header, body) = scene.fragment(at, serial, &first, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(20);
        assert!(scene.replies(1).iter().any(|r| r.kind == Kind::PutResult));
        assert_eq!(scene.live(), 0);
        // The successor takes the same wire slot under the next generation.
        let next = payload(2 * FRAGMENT_LEN as usize, 49);
        let later = request(1, 2);
        let successor = scene.begin(1, later, 5);
        assert_ne!(successor, serial);
        let prepared = scene.frame(
            1,
            Kind::PutPrepare,
            later,
            5,
            prepare(successor, next.len() as u32, 60_000),
        );
        assert_eq!(scene.one(1, &prepared).kind, Kind::PutReady);
        let (header, body) = scene.fragment(later, successor, &next, 0);
        assert_eq!(
            acks(&scene.put_data(&header, &body)).last(),
            Some(&(1, 0, 2))
        );
        // Stale DATA of the released upload drops with a count; its PREPARE
        // answers UnknownOutcome.
        let dropped = scene.owner.report().dropped;
        let (stale, body) = scene.fragment(at, serial, &first, 0);
        assert!(scene.put_data(&stale, &body).is_empty());
        assert_eq!(scene.owner.report().dropped, dropped + 1);
        let retry = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            5,
            prepare(serial, first.len() as u32, 60_000),
        );
        assert_eq!(error(&scene.one(1, &retry)), Some(Status::UnknownOutcome));
        // The successor's receipt is unchanged and its matching PREPARE replays the ACK.
        let again = scene.frame(
            1,
            Kind::PutPrepare,
            later,
            5,
            prepare(successor, next.len() as u32, 60_000),
        );
        assert_eq!(acks(&[scene.one(1, &again)]), [(1, 0, 2)]);
        assert_eq!(scene.live(), 1);
    });
}

/// Session replacement after DATA was accepted, with the upload's writes held:
/// the replaced upload's logical work ends and its fill drains until its own
/// writes end, keeping the extent reserved, its wire slot bound, the peer's
/// one PUT share and the key's fill authority; the peer's BEGIN in the new
/// session is refused while the fill drains and admitted on the old slot once
/// it released; the other peer's successor on another key is admitted and
/// published beside the draining custody from its own share; stale DATA,
/// PREPARE and CANCEL of the old serial, delivered before
/// and after the successor's admission, drop or answer without touching the
/// successor's receipt or publication; the old writes' terminals, one before
/// and one after the successor's admission, end only the old fill, whose
/// extent returns unpublished.
#[test]
fn a_replaced_upload_drains_its_own_writes_while_a_successor_publishes_beside_it() {
    scene(&PRINCIPALS, |mut scene| {
        let old = payload(2 * FRAGMENT_LEN as usize, 51);
        let (at, serial) = ready_upload(&mut scene, &old);
        let writes = send_all(&mut scene, at, serial, &old, 0..2);
        for &token in &writes {
            scene.control.hold(token);
        }
        let reserved = scene.ledger();
        assert_eq!(
            reserved.reserved,
            old.len(),
            "the fill holds the old bytes reserved"
        );
        scene.reopen(1);
        assert_eq!(
            scene.live(),
            1,
            "the replaced upload's fill drains its held writes"
        );
        assert_eq!(scene.ledger(), reserved);
        // Stale frames of the old serial before any successor exists.
        let (stale, body) = scene.fragment(at, serial, &old, 1);
        assert!(scene.put_data(&stale, &body).is_empty());
        let retry = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            5,
            prepare(serial, old.len() as u32, 60_000),
        );
        assert_eq!(
            error(&scene.one(1, &retry)),
            Some(Status::UnknownOutcome),
            "the old serial answers UnknownOutcome in the new session"
        );
        // One write's terminal before any successor: the fill keeps draining
        // on the other, with its extent reserved.
        scene.control.release(writes[0]);
        scene.turns(20);
        assert_eq!(
            scene.live(),
            1,
            "one held write keeps the old fill draining"
        );
        assert_eq!(scene.ledger(), reserved);
        // The peer's one PUT share stays the draining fill's, and the key's
        // fill authority is the old fill's until it ends. The wire binding's
        // own refusal is `namespace_tests::retirement_forgets_evidence_and_keeps_a_drain_bound_until_its_own_release`.
        let begin = scene.frame(1, Kind::PutBegin, at, 5, |_| {});
        assert_eq!(
            error(&scene.one(1, &begin)),
            Some(Status::RequestPressure),
            "the draining fill holds the peer's share"
        );
        let same_key = scene.frame(0, Kind::PutBegin, request(1, 1), 5, |_| {});
        assert_eq!(
            error(&scene.one(0, &same_key)),
            Some(Status::InProgress),
            "the draining fill keeps the key's authority"
        );
        // The InProgress refusal settled peer 0's generation 1 on wire slot 1,
        // so its successor takes the next generation.
        let new = payload(FRAGMENT_LEN as usize, 52);
        let later = request(1, 2);
        let successor = scene.begin(0, later, 6);
        assert_ne!(successor, serial);
        let prepared = scene.frame(
            0,
            Kind::PutPrepare,
            later,
            6,
            prepare(successor, new.len() as u32, 60_000),
        );
        assert_eq!(scene.one(0, &prepared).kind, Kind::PutReady);
        let (header, body) = scene.fragment_from(0, later, successor, 6, &new, 0);
        scene.inject_edited(0, &header, &body, |_| {});
        scene.turns(20);
        let replies = scene.replies(0);
        assert!(
            replies.iter().any(|reply| reply.kind == Kind::PutResult),
            "{replies:?}"
        );
        assert_eq!(scene.live(), 1, "the old fill is still draining");
        assert_eq!(
            scene.ledger().reserved,
            reserved.reserved,
            "the old extent stays reserved"
        );
        // Stale frames of the old serial after the successor published.
        let (stale, body) = scene.fragment(at, serial, &old, 0);
        assert!(scene.put_data(&stale, &body).is_empty());
        let cancel_old = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        assert_eq!(
            error(&scene.one(1, &cancel_old)),
            Some(Status::UnknownOutcome)
        );
        let again = scene.frame(
            0,
            Kind::PutPrepare,
            later,
            6,
            prepare(successor, new.len() as u32, 60_000),
        );
        assert_eq!(
            scene.one(0, &again).kind,
            Kind::PutResult,
            "the successor replays its own result"
        );
        scene.reopen(0);
        assert_eq!(scene.fetch(6), new, "the successor's bytes are published");
        assert!(!scene.visible(5), "the old upload published nothing");
        // The old fill's last write ends: the fill aborts and its extent returns unpublished.
        scene.control.release(writes[1]);
        scene.turns(20);
        assert_eq!(scene.live(), 0, "the old fill ended at its own terminals");
        assert_eq!(scene.ledger().reserved, 0);
        assert!(!scene.visible(5));
        assert_eq!(
            scene.fetch(6),
            new,
            "the old terminals left the successor's record exact"
        );
        // The old slot and the key are reusable once the old binding released;
        // the new session's refused BEGIN settled generation 1 on the slot, so
        // its next BEGIN there takes generation 2.
        let reuse = scene.begin(1, request(1, 2), 5);
        assert_ne!(reuse, serial);
        assert_eq!(scene.live(), 1);
    });
}

/// An upload cancelled with its writes held beside a healthy GET of another
/// key: the GET completes exact while the cancelled fill holds its writes,
/// and the fill ends only after the late writes reach their terminals.
#[test]
fn late_writes_after_a_cancel_drain_beside_a_healthy_get() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 45);
        let (at, serial) = ready_upload(&mut scene, &object);
        let writes = send_all(&mut scene, at, serial, &object, 0..2);
        for &token in &writes {
            scene.control.hold(token);
        }
        let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
        scene.inject(1, &stop);
        scene.turns(4);
        let census = scene.owner.census();
        assert_eq!(
            (census.active, census.draining),
            (0, 1),
            "the cancelled fill holds its writes"
        );
        assert_eq!(
            scene.fetch(1),
            payload(1000, 1),
            "a healthy GET beside the held writes"
        );
        // A generated order can deliver the GET's COMPLETE in the round the
        // owner sends it, before the owner's next turn releases the ended
        // GET, so the scene turns, bounded, until that release.
        crate::sim::round::catch_up(|| {
            scene.live() == 1 || {
                scene.turns(1);
                false
            }
        });
        let census = scene.owner.census();
        assert_eq!(
            (census.active, census.draining),
            (0, 1),
            "the GET left the census and the cancelled fill drains"
        );
        for &token in &writes {
            scene.control.release(token);
        }
        scene.turns(20);
        assert_eq!(scene.live(), 0);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Cancelled]);
        assert!(!scene.visible(5));
    });
}

/// An upload that ends with a device write outstanding frees its wire slot
/// once its PUT ERROR is sent, whichever end sends it: a GET of the same peer
/// on that slot at the next generation is admitted and starts while the ended
/// fill still holds its write, and the fill drains once the write returns.
/// The wire binding is the only state the end releases early; the draining
/// record keeps its table slot until the write's terminal.
#[test]
fn an_ended_upload_frees_its_wire_slot_while_its_write_drains() {
    for end in [Status::Cancelled, Status::TimedOut, Status::DeviceError] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(2 * FRAGMENT_LEN as usize, 62);
            let remaining_ms = if end == Status::TimedOut { 30 } else { 60_000 };
            let (at, serial) = upload_at(&mut scene, request(1, 1), &object, remaining_ms);
            let writes = send_all(&mut scene, at, serial, &object, 0..2);
            let held = match end {
                Status::Cancelled => {
                    writes.iter().for_each(|&token| scene.control.hold(token));
                    let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
                    scene.inject(1, &stop);
                    writes.clone()
                }
                Status::TimedOut => {
                    writes.iter().for_each(|&token| scene.control.hold(token));
                    while scene.owner.put_report().failed_timed_out == 0 {
                        scene.turns(1);
                        assert!(scene.turn < 5_000, "the upload's deadline passed");
                    }
                    writes.clone()
                }
                _ => {
                    scene.control.hold(writes[0]);
                    scene
                        .control
                        .fault(writes[1], Fault::Status(DeviceStatus::Kernel(-5)));
                    vec![writes[0]]
                }
            };
            scene.turns(4);
            let sent = scene.sent(1);
            assert_eq!(
                sent.iter()
                    .filter(|frame| frame.request == at)
                    .filter_map(error)
                    .collect::<Vec<_>>(),
                [end],
                "{end:?}: the owner sent the upload's terminal: {sent:?}"
            );
            assert_eq!(
                scene.owner.put_occupancy().live,
                1,
                "{end:?}: the ended fill holds its write"
            );
            assert!(
                !slot_bound(&scene, 1),
                "{end:?}: the sent terminal freed the slot"
            );
            let again = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
            assert_eq!(
                error(&scene.one(1, &again)),
                Some(end),
                "{end:?}: the unbound draining record's terminal replays"
            );
            reused_while_draining(&mut scene, &held, &format!("{end:?}"));
        });
    }
}

/// Whether peer 1's wire slot `slot` binds a request.
pub(super) fn slot_bound(scene: &Scene<'_, '_>, slot: u16) -> bool {
    scene
        .owner
        .request_slot(PeerId(1), slot)
        .is_some_and(|row| row.active.is_some())
}

/// A GET of peer 1 on wire slot 1 at generation 2 is admitted and starts
/// while the ended fill still holds the writes `held`, and the fill drains
/// once they return, its key unpublished.
fn reused_while_draining(scene: &mut Scene<'_, '_>, held: &[CommandToken], label: &str) {
    let reuse = request(1, 2);
    let get = scene.get(1, reuse, 1);
    scene.inject(1, &get);
    scene.turns(4);
    let answers: Vec<_> = scene
        .sent(1)
        .into_iter()
        .filter(|frame| frame.request == reuse)
        .collect();
    assert_eq!(
        answers.first().map(|frame| frame.kind),
        Some(Kind::Data),
        "{label}: the GET on the ended upload's wire slot is admitted: {answers:?}"
    );
    assert_eq!(
        scene.owner.put_occupancy().live,
        1,
        "{label}: the write is still held"
    );
    for &token in held {
        scene.control.release(token);
    }
    scene.turns(20);
    assert_eq!(
        scene.owner.put_occupancy().live,
        0,
        "{label}: the ended fill drains at its write's terminal"
    );
    assert!(!scene.visible(5));
}

/// An upload whose first PUT ERROR a full reply ring dropped still holds its
/// wire slot while its write drains; the answer its client's resent CANCEL
/// draws, under that CANCEL's request and key, frees the slot once sent:
/// the replayed terminal while the retained
/// row lasts, under the serial that CANCEL carried, and `UnknownOutcome`
/// after it expired, under that serial or none, as its client takes it.
/// A GET of the same peer
/// on that slot at the next generation is then admitted while the ended
/// fill still holds its write.
#[test]
fn a_replayed_put_error_frees_the_wire_slot_its_dropped_terminal_kept() {
    for (remaining_ms, answer) in [(60_000, Status::Cancelled), (30, Status::UnknownOutcome)] {
        scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
            let object = payload(2 * FRAGMENT_LEN as usize, 64);
            let (at, serial) = upload_at(&mut scene, request(1, 1), &object, remaining_ms);
            let writes = send_all(&mut scene, at, serial, &object, 0..2);
            writes.iter().for_each(|&token| scene.control.hold(token));
            scene.turns(4);
            scene.sent(1);
            let dropped = scene.owner.serve_report().dropped_replies;
            let other = scene.frame(1, Kind::PutCancel, request(0, 1), 6, cancel(serial));
            let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
            scene.inject(1, &other);
            scene.inject(1, &stop);
            scene.turns(4);
            let sent = scene.sent(1);
            assert!(
                sent.iter().all(|frame| frame.request != at),
                "{answer:?}: the full ring dropped the upload's terminal: {sent:?}"
            );
            assert_eq!(scene.owner.serve_report().dropped_replies, dropped + 1);
            assert_eq!(scene.owner.put_report().cancelled, 1);
            if answer == Status::UnknownOutcome {
                scene.turns(
                    (u64::from(remaining_ms) * 1_000 + ONE_REPLY_RING.serve.linger_us) / 100 + 20,
                );
                scene.sent(1);
            }
            assert!(
                slot_bound(&scene, 1),
                "{answer:?}: the unsent terminal left the slot bound"
            );
            let again = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
            let replay = scene.one(1, &again);
            assert_eq!(error(&replay), Some(answer));
            assert_eq!(
                (replay.request, replay.key),
                (again.request, again.key),
                "{answer:?}: the answer names its CANCEL's request and key"
            );
            if answer == Status::Cancelled {
                assert_eq!(
                    replay.allocation, again.allocation,
                    "the replayed terminal names the serial its CANCEL carried"
                );
            } else {
                // Past BEGIN the upload client takes a PUT ERROR under its own serial or under none.
                assert!(
                    [0, again.allocation].contains(&replay.allocation),
                    "the answer behind the row's end names a serial its client takes: {}",
                    replay.allocation
                );
            }
            reused_while_draining(&mut scene, &writes, &format!("{answer:?}"));
        });
    }
}

#[test]
fn a_forged_fragment_in_a_pair_is_refused_alone() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(4 * FRAGMENT_LEN as usize, 23);
        let (at, serial) = ready_upload(&mut scene, &object);
        let dropped = scene.owner.report().dropped;
        let mut sent = Vec::new();
        for index in 0..4 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            if index != 1 {
                scene.inject_edited(1, &header, &body, |_| {});
                continue;
            }
            sent = scene.sealed(1, &header, &body, |_| {});
            let mut forged = sent.clone();
            forged[HEADER_LEN + 4000] ^= 1;
            scene.nets[1].borrow_mut().inject(1, &forged);
        }
        scene.turns(14);
        assert_eq!(
            scene.owner.report().dropped,
            dropped + 1,
            "the forged fragment is dropped alone"
        );
        let replies = scene.replies(1);
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [], "{replies:?}");
        assert!(replies.iter().all(|reply| reply.kind != Kind::PutResult));
        assert_eq!(scene.live(), 1);
        assert!(!scene.visible(5), "nothing is published");
        scene.nets[1].borrow_mut().inject(1, &sent);
        scene.turns(14);
        let replies = scene.replies(1);
        assert!(replies.iter().any(|reply| reply.kind == Kind::PutResult));
        assert_eq!(scene.owner.report().dropped, dropped + 1);
        assert_eq!(scene.fetch(5), object);
    });
}

/// The owner reports `DropReason::Body` for a sealed one-bit body CRC mismatch in any of four batch positions or in a lone frame. Retransmitting the fragment with the correct CRC completes the upload byte-for-byte. On little-endian AArch64 with NEON, AES, SHA3, and CRC, the folded digest uses the retained data key and checks the lone frame's CRC in the same pass (`Kernel::CrcPmull` runs zero times).
#[test]
fn a_put_data_frame_sealed_over_a_wrong_body_crc_ends_the_upload_in_each_position_of_a_group() {
    use crate::isa_witness::{Kernel, detected, runs};
    let crc = Crc32c::detect();
    let full = FRAGMENT_LEN as usize;
    for wrong in 1..=5 {
        let alone = wrong == 5;
        scene(&PRINCIPALS, |mut scene| {
            let body_refusals = |scene: &Scene<'_, '_>| {
                scene.owner.report().dropped_by[super::DropReason::Body as usize]
            };
            let object = payload(5 * full, 24);
            let (at, serial) = ready_upload(&mut scene, &object);
            let (header, body) = scene.fragment(at, serial, &object, 0);
            scene.inject_edited(1, &header, &body, |_| {});
            scene.polls(4);
            assert_eq!(
                acks(&scene.replies(1)).last().copied(),
                Some((1, 0, 5)),
                "premise: fragment 0 is consumed and its frame left the session's data key kept"
            );
            let refused = body_refusals(&scene);
            let sealed_wrong = |scene: &mut Scene<'_, '_>, index: u32| {
                let (header, body) = scene.fragment(at, serial, &object, index);
                let wrong_crc = crc.checksum(&body) ^ 1;
                scene.sealed(1, &header, &body, |encoded| {
                    let encoded: &mut [u8; HEADER_LEN] = encoded.try_into().unwrap();
                    super::frame::encode_with_body_crc(
                        crc,
                        &header,
                        [&body, &[]],
                        wrong_crc,
                        encoded,
                    )
                    .unwrap();
                })
            };
            let group = if alone { 1..4 } else { 1..5 };
            for index in group {
                if index == wrong {
                    let datagram = sealed_wrong(&mut scene, index);
                    scene.nets[1].borrow_mut().inject(1, &datagram);
                } else {
                    let (header, body) = scene.fragment(at, serial, &object, index);
                    scene.inject_edited(1, &header, &body, |_| {});
                }
            }
            scene.polls(4);
            if alone {
                assert_eq!(
                    body_refusals(&scene),
                    refused,
                    "premise: three whole fragments"
                );
                let datagram = sealed_wrong(&mut scene, 4);
                scene.nets[1].borrow_mut().inject(1, &datagram);
                let scans = runs(Kernel::CrcPmull);
                scene.polls(1);
                let scans = runs(Kernel::CrcPmull) - scans;
                if cfg!(target_endian = "little")
                    && detected!(aarch64: "neon", "aes", "sha3", "crc").present
                {
                    assert_eq!(scans, 0, "the folded checksum refused the lone frame");
                }
            }
            assert_eq!(body_refusals(&scene), refused + 1, "position {wrong}");
            scene.turns(14);
            let replies = scene.replies(1);
            let errors: Vec<_> = replies.iter().filter_map(error).collect();
            assert_eq!(
                errors,
                [Status::IntegrityError],
                "position {wrong}: {replies:?}"
            );
            assert!(
                replies.iter().all(|reply| reply.kind != Kind::PutResult),
                "position {wrong}"
            );
            assert_eq!(scene.live(), 0, "position {wrong}");
            assert!(!scene.visible(5), "position {wrong}");
        });
    }
}

/// On little-endian AArch64 with NEON, AES, SHA3, and CRC, the digest pass computes the body's CRC32C, including the final partial step. On AArch64 with CRC and AES outside that configuration, `Kernel::CrcPmull` reads the body once.
#[test]
fn a_short_put_data_frame_sealed_over_a_wrong_body_crc_is_refused_with_one_read_of_its_body() {
    use crate::isa_witness::{Kernel, detected, runs};
    let crc = Crc32c::detect();
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT_LEN as usize + 3_000, 25);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.polls(4);
        assert_eq!(
            acks(&scene.replies(1)).last().copied(),
            Some((1, 0, 2)),
            "premise: fragment 0 is consumed and its frame left the session's data key kept"
        );
        let refused = scene.owner.report().dropped_by[super::DropReason::Body as usize];
        let (header, body) = scene.fragment(at, serial, &object, 1);
        let wrong_crc = crc.checksum(&body) ^ 1;
        let datagram = scene.sealed(1, &header, &body, |encoded| {
            let encoded: &mut [u8; HEADER_LEN] = encoded.try_into().unwrap();
            super::frame::encode_with_body_crc(crc, &header, [&body, &[]], wrong_crc, encoded)
                .unwrap();
        });
        scene.nets[1].borrow_mut().inject(1, &datagram);
        let scans = runs(Kernel::CrcPmull);
        scene.polls(1);
        let scans = runs(Kernel::CrcPmull) - scans;
        if cfg!(target_endian = "little")
            && detected!(aarch64: "neon", "aes", "sha3", "crc").present
        {
            assert_eq!(scans, 0, "the folded checksum refused the short frame");
        } else if detected!(aarch64: "crc", "aes").present {
            assert_eq!(scans, 1, "the checksum kernel read the short body once");
        }
        assert_eq!(
            scene.owner.report().dropped_by[super::DropReason::Body as usize],
            refused + 1
        );
        scene.turns(14);
        let replies = scene.replies(1);
        assert_eq!(acks(&replies), [], "the frame is not acknowledged");
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [Status::IntegrityError], "{replies:?}");
        assert_eq!(scene.live(), 0);
        assert!(!scene.visible(5), "nothing is published");
    });
}

/// The later frame of a receive batch that opens with fragment 0 of a ready upload.
#[derive(Debug, Clone, Copy)]
enum Later {
    /// The upload's PREPARE, sent again.
    Prepare,
    /// A GET of a key the owner does not hold.
    Get,
}

/// What the owner did with such a batch and with the upload's last fragment after it.
#[derive(Debug)]
struct Batch {
    /// How far the later frame's sequence lies above fragment 0's.
    distance: u64,
    /// Frames the owner dropped over the batch's turns.
    dropped: u64,
    /// The highest base a PUT ACK of those turns carried; `None` when the owner sent no PUT ACK.
    base: Option<u32>,
    /// The statuses of the PUT ERRORs the owner sent, over the batch's turns and the turns after fragment 1.
    errors: Vec<Status>,
    /// PUT RESULTs the owner sent once fragment 1 followed.
    results: usize,
}

/// The replay window's size in sequences under the owner's caps.
pub(super) fn replay_window() -> u64 {
    super::session::Sessions::words(OWNER.caps.window) as u64 * 64
}

/// Readies a two-fragment upload, then injects fragment 0 and, behind it, a `later` frame of the same peer whose
/// sequence lies `distance` above the fragment's, both before the owner's next turn. The owner holds PUT DATA
/// frames in a group and handles other frames as it meets them. Admitting a later frame one replay window or more
/// above the fragment would age the fragment out, so the owner takes the pending group before such a frame. After
/// the owner's turns fragment 1 follows and the upload runs out.
fn batch_of_fragment_then(later: Later, distance: u64) -> Batch {
    let mut batch = None;
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 24);
        let (at, serial) = ready_upload(&mut scene, &object);
        let dropped = scene.owner.report().dropped;
        let (zero, body) = scene.fragment(at, serial, &object, 0);
        let sequence = zero.sequence + distance;
        let behind = match later {
            Later::Prepare => scene.frame(1, Kind::PutPrepare, at, 5, |header| {
                prepare(serial, object.len() as u32, 60_000)(header);
                header.sequence = sequence;
            }),
            Later::Get => Header {
                sequence,
                ..scene.get(1, request(0, 1), 9)
            },
        };
        scene.inject_edited(1, &zero, &body, |_| {});
        scene.inject(1, &behind);
        scene.turns(4);
        let first = scene.replies(1);
        let dropped = scene.owner.report().dropped - dropped;
        // The scene numbers its frames from its own counter, which the later frame's sequence left behind.
        let (last, body) = scene.fragment(at, serial, &object, 1);
        let last = Header {
            sequence: behind.sequence + 1,
            ..last
        };
        scene.inject_edited(1, &last, &body, |_| {});
        scene.turns(12);
        let rest = scene.replies(1);
        batch = Some(Batch {
            distance: behind.sequence - zero.sequence,
            dropped,
            base: acks(&first).iter().map(|ack| ack.0).max(),
            errors: first.iter().chain(&rest).filter_map(error).collect(),
            results: (rest.iter())
                .filter(|reply| reply.kind == Kind::PutResult)
                .count(),
        });
    });
    batch.expect("the scene ran its body")
}

/// The outcome every distance must give: the batch loses no frame, fragment 0 is receipted and the upload
/// publishes once.
fn kept_and_receipted(batch: &Batch) {
    assert_eq!(batch.dropped, 0, "no frame dropped: {batch:?}");
    assert_eq!(batch.base, Some(1), "fragment 0 taken: {batch:?}");
    assert_eq!(batch.errors, [], "no PUT ERROR: {batch:?}");
    assert_eq!(batch.results, 1, "the upload publishes once: {batch:?}");
}

/// A resent PREPARE exactly one replay window above the pending fragment would age the fragment out; the owner
/// takes the fragment first.
#[test]
fn a_fragment_ahead_of_a_frame_a_replay_window_later_is_taken() {
    let batch = batch_of_fragment_then(Later::Prepare, replay_window());
    assert_eq!(batch.distance, replay_window());
    kept_and_receipted(&batch);
}

/// A GET three replay windows above the pending fragment would age the fragment out as well; the owner takes the
/// fragment first.
#[test]
fn a_fragment_ahead_of_a_get_three_replay_windows_later_is_taken() {
    let batch = batch_of_fragment_then(Later::Get, 3 * replay_window());
    assert_eq!(batch.distance, 3 * replay_window());
    kept_and_receipted(&batch);
}

/// The control: a PREPARE one sequence short of a window leaves the fragment inside the window whichever frame
/// the session admits first, and the outcome is the same.
#[test]
fn a_fragment_ahead_of_a_frame_inside_its_replay_window_is_taken() {
    let batch = batch_of_fragment_then(Later::Prepare, replay_window() - 1);
    assert_eq!(batch.distance, replay_window() - 1);
    kept_and_receipted(&batch);
}

/// A put's fragments leave from eight source ports as a get's do. The full PUT DATA frames, of 8,426 bytes on the wire, that a link of 100 gigabits a second carries in the 500 microseconds a client waits before it sends a fragment again.
const PASSED: u64 = 742;

/// The owner takes a put's fragment 0 where an earlier turn admitted a GET of the same client [`PASSED`] numbers behind it, and the upload publishes with no fragment sent twice.
#[test]
fn a_put_s_fragment_that_a_slower_flow_brings_inside_a_gap_s_wait_is_taken() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 24);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (zero, body) = scene.fragment(at, serial, &object, 0);
        let passed = Header {
            sequence: zero.sequence + PASSED,
            ..scene.get(1, request(0, 1), 9)
        };
        scene.inject(1, &passed);
        scene.turns(4);
        let dropped = scene.owner.report().dropped;
        scene.inject_edited(1, &zero, &body, |_| {});
        scene.turns(4);
        assert_eq!(scene.owner.report().dropped, dropped, "fragment 0 is taken");
        let (last, body) = scene.fragment(at, serial, &object, 1);
        let last = Header {
            sequence: passed.sequence + 1,
            ..last
        };
        scene.inject_edited(1, &last, &body, |_| {});
        scene.turns(12);
        let results = scene
            .replies(1)
            .iter()
            .filter(|reply| reply.kind == Kind::PutResult)
            .count();
        assert_eq!(results, 1, "the upload publishes");
    });
}

#[test]
fn the_put_core_charges_exactly_the_bytes_it_allocates() {
    let (slots, peers) = (130, 3);
    let requests = Requests::<(), ()>::new(
        RequestTable::new(slots, peers, 2),
        4,
        &mut EngineBudget::new(1 << 24),
    )
    .unwrap();
    let config = PutConfig {
        puts: 3,
        ..OWNER.put
    };
    let limits = PutLimits {
        linger_us: 0,
        max_wait_us: 0,
        tries: 1,
        work: 1,
        fragments: 7,
        write_cap: 8,
        lends: false,
    };
    let charge = PutCore::charge(&config, (peers, slots), limits.fragments).unwrap();
    let mut exact = EngineBudget::new(charge);
    let bytes = crate::instrument::allocated_bytes();
    let core = PutCore::new(config, &limits, [7; 16], &requests, &mut exact);
    assert_eq!(
        crate::instrument::allocated_bytes() - bytes,
        charge,
        "the charge is the bytes the core allocates"
    );
    assert!(core.is_ok());
    assert_eq!(exact.used(), charge);
    let wider = PutCore::charge(&config, (peers, slots), limits.fragments + 1).unwrap();
    assert_eq!(
        wider - charge,
        config.puts as usize * 16,
        "each lane holds a 16-byte digest per fragment"
    );
}

#[test]
fn the_reserve_tally_counts_each_refusal_once_and_a_pressure_cause_in_its_one_part() {
    use crate::storage::{FillReserveError as Error, LayoutError};
    use ReserveRefusal::{Before, Fill};
    const SLOTS: usize = 0;
    const PAYLOAD: usize = 1;
    const CLEAN: usize = 2;
    const RETIRED: usize = 3;
    const WRITES: usize = 4;
    let rows = [
        (Fill(Error::TornDown), Status::OwnerUnavailable, None),
        (
            Fill(Error::Layout(LayoutError::UnknownLength)),
            Status::TooLarge,
            None,
        ),
        (Fill(Error::Closed), Status::Closed, None),
        (Fill(Error::Withdrawn), Status::Closed, None),
        (Fill(Error::BudgetExhausted), Status::Contended, None),
        (Fill(Error::Contended), Status::Contended, None),
        (
            Fill(Error::ObjectSlotsFull),
            Status::StoragePressure,
            Some(SLOTS),
        ),
        (
            Fill(Error::PayloadFull),
            Status::StoragePressure,
            Some(PAYLOAD),
        ),
        (
            Fill(Error::CleanReserve),
            Status::StoragePressure,
            Some(CLEAN),
        ),
        (
            Fill(Error::RetiredPressure),
            Status::StoragePressure,
            Some(RETIRED),
        ),
        (
            Fill(Error::WritesFailed),
            Status::StoragePressure,
            Some(WRITES),
        ),
        (Fill(Error::Superseded), Status::Contended, None),
        (Fill(Error::Bootstrapping), Status::Contended, None),
        (Fill(Error::Corrupt), Status::OwnerUnavailable, None),
        (Fill(Error::IndexFull), Status::ObjectPressure, None),
        (Fill(Error::LeaseLimit), Status::LeasePressure, None),
        (Fill(Error::HistoryUnready), Status::Contended, None),
        (Fill(Error::HistoryFull), Status::ObjectPressure, None),
        (Before(Status::TooLarge), Status::TooLarge, None),
        (
            Before(Status::OwnerUnavailable),
            Status::OwnerUnavailable,
            None,
        ),
        (Before(Status::Closed), Status::Closed, None),
        (
            Before(Status::ClockUnavailable),
            Status::ClockUnavailable,
            None,
        ),
        (Before(Status::InvalidRequest), Status::InvalidRequest, None),
        (Before(Status::Expired), Status::Expired, None),
    ];
    let requests = Requests::<(), ()>::new(
        RequestTable::new(4, 2, 2),
        4,
        &mut EngineBudget::new(1 << 24),
    )
    .unwrap();
    let limits = PutLimits {
        linger_us: 0,
        max_wait_us: 0,
        tries: 1,
        work: 1,
        fragments: 7,
        write_cap: 8,
        lends: false,
    };
    for (refusal, status, part) in rows {
        let mut core = PutCore::new(
            OWNER.put,
            &limits,
            [7; 16],
            &requests,
            &mut EngineBudget::new(1 << 24),
        )
        .unwrap();
        assert_eq!(core.report(), PutReport::default());
        assert_eq!(core.reserve_status(refusal), status, "{refusal:?}");
        assert_eq!(
            part.is_some(),
            status == Status::StoragePressure,
            "{refusal:?}: the pressure causes are the StoragePressure refusals"
        );
        let report = core.report();
        let mut expected = [0; 5];
        if let Some(part) = part {
            expected[part] = 1;
        }
        let [slots, payload, clean, retired] = refusal_parts(&report);
        let writes = report.reserve_refused_writes_failed;
        assert_eq!(
            (
                report.reserve_refused,
                [slots, payload, clean, retired, writes]
            ),
            (1, expected),
            "{refusal:?}"
        );
        assert_eq!(
            report.reserve_refused_bootstrapping,
            u64::from(matches!(refusal, Fill(Error::Bootstrapping))),
            "{refusal:?}"
        );
        assert_eq!(
            (
                report.reserve_refused_history_unready,
                report.reserve_refused_history_full
            ),
            (
                u64::from(matches!(refusal, Fill(Error::HistoryUnready))),
                u64::from(matches!(refusal, Fill(Error::HistoryFull)))
            ),
            "{refusal:?}: each history cause counts in its own counter and in no other cause's"
        );
        assert_eq!(
            PutReport {
                reserve_refused: 0,
                reserve_refused_slots: 0,
                reserve_refused_payload: 0,
                reserve_refused_clean_reserve: 0,
                reserve_refused_retired: 0,
                reserve_refused_writes_failed: 0,
                reserve_refused_bootstrapping: 0,
                reserve_refused_history_unready: 0,
                reserve_refused_history_full: 0,
                ..report
            },
            PutReport::default(),
            "{refusal:?} moves no other counter"
        );
    }
}

pub(super) fn refusal_parts(report: &PutReport) -> [u64; 4] {
    [
        report.reserve_refused_slots,
        report.reserve_refused_payload,
        report.reserve_refused_clean_reserve,
        report.reserve_refused_retired,
    ]
}

/// Uploads `object` under key `name` at request `at` from peer 1 and runs
/// the turns that publish it.
fn publish_upload(scene: &mut Scene<'_, '_>, at: u64, name: u8, object: &[u8]) {
    let serial = ready_upload_at(scene, at, name, object);
    for index in 0..FragmentGeometry::fragments(object.len() as u64) as u32 {
        let (header, body) = scene.fragment_from(1, at, serial, name, object, index);
        scene.put_data(&header, &body);
    }
    scene.turns(10);
}

/// With the clean reserve `UNITS - 3 × Cmax` and `T = Cmax`, the structural
/// floor of the owner's two PUTs is the payload units, so the owner starts.
/// Two published uploads of the largest charge and the scene's one-unit
/// object leave `Cmax - 1` units claimable with maintenance idle, and a
/// third PREPARE of the largest body waits on the clean reserve and ends
/// after two turns. The owner counts the refusal against the clean reserve;
/// the ledger and escrow retain their prior values.
#[test]
fn a_prepare_short_of_the_clean_reserve_counts_under_its_part() {
    const UNITS: u64 = 130;
    let storage = storage_marked(UNITS as usize, |largest| {
        UNITS - (u64::from(PUTS) + 1) * largest
    });
    assert_eq!(
        storage.domain_report().unwrap().placeable_units,
        UNITS,
        "the largest charge divides the payload units"
    );
    let idle = OwnerConfig {
        maintain_work: 0,
        caller_maintains: true,
        put: PutConfig {
            run_wait_us: 200,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_over(storage, idle, &PRINCIPALS, |mut scene| {
        for (generation, name) in [(1, 6), (2, 7)] {
            let object = payload(BODY_CAP as usize, u64::from(name));
            publish_upload(&mut scene, request(1, generation), name, &object);
            // Service frees the published upload's fill record for the next BEGIN.
            scene
                .storage
                .service_fills(
                    crate::index::ShardIndex(0),
                    3,
                    &mut WorkBudget::new(1 << 10),
                )
                .unwrap();
        }
        assert_eq!(scene.owner.put_report().published, 2);
        let domain = scene.storage.domain_report().unwrap();
        assert_eq!(domain.low_units, UNITS, "the floor is the payload units");
        assert_eq!(
            (u64::from(PUTS) + 1) * (domain.claimable_units + 1),
            UNITS - domain.reserve_units,
            "one unit short of the largest charge: {domain:?}"
        );
        let at = request(1, 3);
        let serial = scene.begin(1, at, 10);
        let (ledger, escrowed) = (scene.ledger(), escrow(&scene));
        let header = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            10,
            prepare(serial, BODY_CAP, 1_000),
        );
        assert_eq!(
            error(&scene.one(1, &header)),
            Some(Status::StoragePressure),
            "the PREPARE waits out its span of two turns for units and ends on the clean reserve"
        );
        assert_eq!(scene.live(), 0, "the refusal ended the attempt");
        assert_eq!((scene.ledger(), escrow(&scene)), (ledger, escrowed));
        let report = scene.owner.put_report();
        assert_eq!(
            (report.reserve_refused, refusal_parts(&report)),
            (1, [0, 0, 1, 0]),
            "{report:?}"
        );
        assert_eq!(report.failed_other, 1, "{report:?}");
    });
}

/// Over the storage of the case above, with maintenance idle, a third PREPARE of the largest body waits one unit short of the clean reserve. The invalidation of one published object then retires its charge, which is the whole retired allowance, so each later claim of the waiter meets retired pressure.
#[test]
fn a_waiting_claim_at_the_retired_allowance_waits_on_and_claims_once_the_retired_units_return() {
    const UNITS: u64 = 130;
    let storage = storage_marked(UNITS as usize, |largest| {
        UNITS - (u64::from(PUTS) + 1) * largest
    });
    let idle = OwnerConfig {
        maintain_work: 0,
        caller_maintains: true,
        ..OWNER
    };
    scene_over(storage, idle, &PRINCIPALS, |mut scene| {
        for (generation, name) in [(1, 6), (2, 7)] {
            let object = payload(BODY_CAP as usize, u64::from(name));
            publish_upload(&mut scene, request(1, generation), name, &object);
            scene
                .storage
                .service_fills(
                    crate::index::ShardIndex(0),
                    3,
                    &mut WorkBudget::new(1 << 10),
                )
                .unwrap();
        }
        let pin = scene
            .storage
            .reserve(Some(0), Some(0), &mut WorkBudget::new(1 << 20))
            .expect("premise: a direct claim of one unit");
        let at = request(1, 3);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            10,
            prepare(serial, BODY_CAP, 1_000),
        );
        scene.inject(1, &header);
        scene.polls(2);
        let before = scene.owner.put_report();
        let replies = |scene: &mut Scene<'_, '_>| -> Vec<_> {
            let replies = scene.replies(1);
            replies
                .iter()
                .map(|reply| (reply.kind, error(reply)))
                .collect()
        };
        assert_eq!(
            (replies(&mut scene), before.run_waiters),
            (vec![], 1),
            "premise: the claim waits short of the clean reserve: {before:?}"
        );
        scene
            .owner
            .invalidate(&key(6), 4, &mut WorkBudget::new(1 << 12))
            .unwrap();
        let domain = scene.storage.domain_report().unwrap();
        assert_eq!(
            domain.retired_units, domain.retired_limit,
            "premise: the removal spent the retired allowance while the claim waits: {domain:?}"
        );
        scene.polls(3);
        assert_eq!(
            scene.owner.put_report().run_waits,
            before.run_waits,
            "no unit came back to the pool, so no poll claims for the waiter"
        );
        pin.cancel().unwrap();
        scene.polls(3);
        let report = scene.owner.put_report();
        assert_eq!(
            (replies(&mut scene), report.run_waiters, scene.live()),
            (vec![], 1, 1),
            "the claim behind the returned unit meets retired pressure, and the waiter waits on for the \
             retired units' return, as a waiting placement does; the wrong form ends it StoragePressure at \
             that claim: {report:?}"
        );
        assert_eq!(
            (
                report.run_waits,
                report.reserve_refused,
                refusal_parts(&report)
            ),
            (
                before.run_waits + 1,
                before.reserve_refused,
                refusal_parts(&before)
            ),
            "one claim behind the one return, and no refusal: {report:?}"
        );
        for _ in 0..64 {
            if scene.storage.domain_report().unwrap().retired_units == 0 {
                break;
            }
            scene
                .storage
                .maintain(&mut WorkBudget::new(1 << 12))
                .unwrap();
        }
        assert_eq!(
            scene.storage.domain_report().unwrap().retired_units,
            0,
            "premise: maintenance returned the retired units"
        );
        scene.polls(2);
        let report = scene.owner.put_report();
        assert_eq!(
            (replies(&mut scene), report.run_waiters, scene.live()),
            (vec![(Kind::PutReady, None)], 0, 1),
            "the waiter claims once the retired units are free: {report:?}"
        );
        assert_eq!(
            (report.reserve_refused, refusal_parts(&report)),
            (before.reserve_refused, refusal_parts(&before)),
            "{report:?}"
        );
    });
}

/// An unformatted recovery owner keeps READY and payload work withheld.
#[test]
fn recovering_withholds_ready_and_put_under_received_client_traffic() {
    scene_unformatted(|mut scene| {
        let before = scene.owner.report();
        let ledger = scene.ledger();
        scene.clients[0].session(0);
        for turn in 1..16 {
            let _ = scene.clients[0].poll(turn * 100);
            scene.nets[0].borrow_mut().advance(turn);
            scene.owner.poll(turn * 100);
        }
        assert!(scene.owner.report().received > before.received);
        assert_ne!(scene.clients[0].state(), SessionState::Active);
        assert_eq!(
            scene.owner.authority_report().state,
            crate::failover::serving::State::Recovering
        );
        assert_eq!(scene.owner.report().sent, before.sent);
        assert_eq!(scene.live(), 0);
        assert_eq!(scene.ledger(), ledger);
        assert_eq!(scene.owner.put_report().published, 0);
    });
}

#[test]
fn a_prepare_after_a_withdrawal_ends_closed() {
    scene(&PRINCIPALS, |mut scene| {
        assert_eq!(
            scene.storage.withdraw(),
            crate::storage::Readiness::Withheld
        );
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let ledger = scene.ledger();
        let header = scene.frame(1, Kind::PutPrepare, at, 10, prepare(serial, 100, 1_000));
        assert_eq!(error(&scene.one(1, &header)), Some(Status::Closed));
        assert_eq!(scene.live(), 0, "the refusal ended the attempt");
        assert_eq!(scene.ledger(), ledger);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.reserve_refused,
                report.reserve_refused_bootstrapping,
                refusal_parts(&report)
            ),
            (1, 0, [0; 4]),
            "{report:?}"
        );
    });
}

#[test]
fn a_prepare_at_the_retired_allowance_counts_under_its_part_and_keeps_the_incumbent() {
    const SPAN_US: u64 = 4_000;
    let storage = storage(8);
    let idle = OwnerConfig {
        maintain_work: 0,
        caller_maintains: true,
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_over(storage, idle, &PRINCIPALS, |mut scene| {
        let object = payload(BODY_CAP as usize, 31);
        publish_upload(&mut scene, request(1, 1), 5, &object);
        assert_eq!(scene.owner.put_report().published, 1);
        let mut budget = WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(5), 4, &mut budget).unwrap();
        let domain = scene.storage.domain_report().unwrap();
        assert_eq!(domain.retired_units, domain.retired_limit, "{domain:?}");
        let incumbent = scene.fetch(1);
        scene
            .storage
            .service_fills(
                crate::index::ShardIndex(0),
                3,
                &mut WorkBudget::new(1 << 10),
            )
            .unwrap();
        assert_eq!(scene.storage.domain_report(), Some(domain));
        let at = request(1, 2);
        let serial = scene.begin(1, at, 1);
        let (ledger, escrowed) = (scene.ledger(), escrow(&scene));
        let header = scene.frame(1, Kind::PutPrepare, at, 1, prepare(serial, 100, 1_000));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            (scene.replies(1).len(), scene.live()),
            (0, 1),
            "a retired slot awaits its return, so the PREPARE waits for the retired units; the wrong form \
             ends it in its turn"
        );
        assert_eq!((scene.ledger(), escrow(&scene)), (ledger, escrowed));
        scene.turns(SPAN_US / 100 + 4);
        let ends: Vec<_> = scene.replies(1).iter().map(error).collect();
        assert_eq!(
            ends,
            [Some(Status::StoragePressure)],
            "no maintenance returns the units, so the wait ends at its span"
        );
        assert_eq!(scene.live(), 0, "the refusal ended the attempt");
        assert_eq!((scene.ledger(), escrow(&scene)), (ledger, escrowed));
        let report = scene.owner.put_report();
        assert_eq!(
            (report.reserve_refused, refusal_parts(&report)),
            (1, [0, 0, 0, 1]),
            "{report:?}"
        );
        assert_eq!(report.failed_other, 1, "{report:?}");
        assert_eq!(scene.fetch(1), incumbent, "the incumbent stays readable");
    });
}

pub(super) fn escrow(scene: &Scene<'_, '_>) -> u64 {
    scene.storage.pool_report().unwrap().escrow_units
}

#[test]
fn a_refused_priming_receive_counts_as_a_receive_wait() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        });
        let empty = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        scene.inject(1, &empty);
        scene.polls(1);
        assert_eq!(scene.owner.put_report().receive_waits, 1);
        scene.turns(20);
        assert_eq!(scene.owner.put_report().published, 1);
    });
}

#[test]
fn a_terminal_priming_receive_counts_as_a_failed_receive() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        });
        let empty = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        scene.inject(1, &empty);
        scene.polls(1);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::DeviceError]);
        let report = scene.owner.put_report();
        assert_eq!((report.failed_receive, report.failed_other), (1, 1));
    });
}

#[test]
fn a_refused_final_segment_receive_counts_as_a_receive_wait() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(100, 25);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (zero, body) = scene.fragment(at, serial, &object, 0);
        for _ in 0..2 {
            scene.control.refuse_next(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: None,
            });
        }
        scene.inject_edited(1, &zero, &body, |_| {});
        scene.polls(1);
        assert_eq!(
            scene.owner.put_report().receive_waits,
            1,
            "the fragment's receive keeps its refused segment staged, and the last-segment receive waits"
        );
        scene.turns(20);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_put_in_a_slot_an_ended_put_freed_still_times_out() {
    scene(&PRINCIPALS, |mut scene| {
        scene.begin(1, request(1, 1), 5);
        let stop = scene.frame(1, Kind::PutCancel, request(1, 1), 5, cancel(0));
        assert_eq!(error(&scene.one(1, &stop)), Some(Status::Cancelled));
        assert_eq!(scene.live(), 0);
        let begin = scene.frame(1, Kind::PutBegin, request(1, 2), 5, |header| {
            header.remaining_ms = 5
        });
        assert_eq!(scene.one(1, &begin).kind, Kind::PutAuthority);
        scene.turns(60);
        let replies = scene.replies(1);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(error(&replies[0]), Some(Status::TimedOut));
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn the_put_slot_scan_agrees_with_a_model_across_word_boundaries() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut patterns = vec![
        [0; 3],
        [1, 0, 0],
        [1 << 63, 0, 0],
        [0, 1, 0],
        [0, 0, 1 << 63],
    ];
    for _ in 0..32 {
        let mut words = [0; 3];
        for word in &mut words {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            *word = seed & (seed >> 17) & (seed >> 31);
        }
        patterns.push(words);
    }
    for words in patterns {
        let set = |bit: u32| words[bit as usize / 64] & (1 << (bit % 64)) != 0;
        for from in 0..=200 {
            let model = (from..192).find(|&bit| set(bit));
            assert_eq!(next_set(&words, from), model, "{words:x?} from {from}");
        }
    }
}

#[test]
fn puts_time_out_in_deadline_order_whatever_their_admission_order() {
    scene(&PRINCIPALS, |mut scene| {
        let long = scene.frame(0, Kind::PutBegin, request(1, 1), 5, |header| {
            header.remaining_ms = 20
        });
        assert_eq!(scene.one(0, &long).kind, Kind::PutAuthority);
        let short = scene.frame(1, Kind::PutBegin, request(1, 1), 6, |header| {
            header.remaining_ms = 5
        });
        assert_eq!(scene.one(1, &short).kind, Kind::PutAuthority);
        scene.turns(60);
        let replies = scene.replies(1);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(error(&replies[0]), Some(Status::TimedOut));
        assert!(scene.replies(0).is_empty(), "the later deadline holds");
        assert_eq!(scene.live(), 1);
        scene.turns(200);
        let replies = scene.replies(0);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(error(&replies[0]), Some(Status::TimedOut));
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn empty_objects_prepared_together_both_publish() {
    scene(&PRINCIPALS, |mut scene| {
        let serials = [
            scene.begin(0, request(1, 1), 5),
            scene.begin(1, request(1, 1), 6),
        ];
        for (peer, name) in [(0, 5), (1, 6)] {
            let empty = prepare(serials[peer], 0, 60_000);
            let header = scene.frame(peer, Kind::PutPrepare, request(1, 1), name, empty);
            scene.inject(peer, &header);
        }
        scene.turns(4);
        for peer in 0..2 {
            let kinds: Vec<_> = scene.replies(peer).iter().map(|reply| reply.kind).collect();
            assert_eq!(kinds, [Kind::PutReady, Kind::PutResult], "peer {peer}");
        }
        assert_eq!(scene.live(), 0);
    });
}

/// Draws arrivals, changes, ends and turns over the deadlines and over an ordered set of the same deadlines. A plant that leaves the floor above a held deadline, returns a slot that is not due or ends a pass ahead of its last due slot fails the case.
#[test]
fn deadlines_fall_due_as_an_ordered_set_of_them_does() {
    let (puts, slots) = (24_usize, 128_u16);
    let mut rng = SplitMix64::new(0x2545_F491_4F6C_DD1D);
    let mut deadlines = Deadlines::new(u32::from(slots));
    let mut model = BTreeSet::new();
    let mut ended = 0;
    for step in 0..40_000 {
        let drawn = model.iter().copied().nth(rng.below(puts as u64) as usize);
        match (rng.below(5), drawn) {
            (0, _) if model.len() < puts => {
                let free = |slot: &u16| model.iter().all(|&(_, held)| held != *slot);
                let from = rng.below(u64::from(slots)) as usize;
                let slot = (0..slots).cycle().skip(from).find(free).unwrap();
                let deadline_us = rng.below(1_000);
                deadlines.set(slot, deadline_us);
                model.insert((deadline_us, slot));
            }
            (1, Some(held)) => {
                let deadline_us = rng.below(1_000);
                let lowered = rng.below(2) == 0;
                match lowered {
                    true => deadlines.lower(held.1, deadline_us),
                    false => deadlines.set(held.1, deadline_us),
                }
                model.remove(&held);
                let kept = if lowered {
                    held.0.min(deadline_us)
                } else {
                    deadline_us
                };
                model.insert((kept, held.1));
            }
            (2, Some(held)) => {
                deadlines.remove(held.1);
                deadlines.remove(held.1);
                deadlines.lower(held.1, 0);
                model.remove(&held);
            }
            _ => {
                let now_us = rng.below(1_000);
                let most = rng.below(2 * puts as u64);
                let mut whole = false;
                for _ in 0..most {
                    let Some(slot) = deadlines.pop_due(now_us) else {
                        whole = true;
                        break;
                    };
                    let held = model.iter().copied().find(|&(_, held)| held == slot);
                    let held = held.expect("a slot falls due once");
                    assert!(held.0 <= now_us, "step {step}");
                    model.remove(&held);
                    ended += 1;
                    // The tick gives a PUT in the journal's line its next deadline inside the pass.
                    if rng.below(4) == 0 {
                        let deadline_us = now_us + rng.below(100);
                        deadlines.set(slot, deadline_us);
                        model.insert((deadline_us, slot));
                    }
                }
                let least = model.first().map(|&(deadline_us, _)| deadline_us);
                assert!(!whole || least.is_none_or(|at| at > now_us), "step {step}");
            }
        }
        let (held, floor) = deadlines.held();
        assert_eq!(
            held,
            model.iter().copied().collect::<Vec<_>>(),
            "step {step}"
        );
        let least = held
            .first()
            .map_or(u64::MAX, |&(deadline_us, _)| deadline_us);
        assert!(floor.is_none_or(|floor| floor <= least), "step {step}");
    }
    assert!(ended > 5_000, "{ended} deadlines fell due");
}

/// Every deadline of a full house falls due in one turn. Slot 0 gets a new deadline, due as well, once it is taken: it comes last, so each call goes on where the one before it stopped.
#[test]
fn a_turn_in_which_every_deadline_falls_due_passes_over_the_slots_once() {
    let slots = 1_024_u16;
    let mut deadlines = Deadlines::new(u32::from(slots));
    for slot in (0..slots).rev() {
        deadlines.set(slot, 1_000 + u64::from(slot * 7 % 100));
    }
    assert_eq!(deadlines.pop_due(999), None);
    assert_eq!(deadlines.pop_due(1_100), Some(0));
    deadlines.set(0, 1_050);
    let taken = std::iter::from_fn(|| deadlines.pop_due(1_100)).collect::<Vec<_>>();
    assert_eq!(taken, (1..slots).chain([0]).collect::<Vec<_>>());
    assert_eq!(deadlines.held(), (Vec::new(), Some(u64::MAX)));
}

/// 24 PUTs arrive 4 us apart, live for 96 us and end 20,000 us ahead of their deadlines. A look at `now` that takes nothing leaves the floor at the least held deadline, at least `now + 19,904`, so a second of turns holds at most 51 such looks.
#[test]
fn a_full_house_of_uploads_that_end_in_time_looks_for_a_deadline_once_a_deadline_s_length() {
    let (puts, life_us, ahead_us) = (24_u16, 96_u64, 20_000_u64);
    let mut deadlines = Deadlines::new(u32::from(puts));
    let mut looks = 0;
    for turn in 0..250_000_u64 {
        let (now_us, slot) = (
            turn * life_us / u64::from(puts),
            (turn % u64::from(puts)) as u16,
        );
        deadlines.remove(slot);
        deadlines.set(slot, now_us + ahead_us);
        let floor = deadlines.held().1.unwrap();
        looks += u32::from(floor <= now_us);
        assert_eq!(deadlines.pop_due(now_us), None);
    }
    assert_eq!(looks, 50);
}

mod oracle_writes {
    use crate::oracle::{
        ActionKind, Checkpoint, Custodian, Obligation, Outcome, Recorder, ReportKind, ReportState,
        ResourceKind, Row, check,
    };
    use crate::storage::device::sim::Event;
    use crate::storage::device::slot_of;
    use crate::storage::{CommandToken, Operation};

    use super::{FRAGMENT_LEN, Kind, PRINCIPALS, Scene, cancel, payload, ready_upload, scene};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Write {
        Submitted(CommandToken),
        Delivered(CommandToken),
    }

    /// The event ring must retain every write submission and delivery, so
    /// their counts match the simulator's life-long counters.
    fn device_writes(scene: &Scene<'_, '_>) -> Vec<Write> {
        let mut writes = Vec::new();
        let mut submitted = Vec::new();
        for event in scene.control.events() {
            match event {
                Event::Submitted(token, Operation::Write) => {
                    submitted.push(token);
                    writes.push(Write::Submitted(token));
                }
                Event::Delivered(token) if submitted.contains(&token) => {
                    writes.push(Write::Delivered(token));
                }
                _ => {}
            }
        }
        let delivered = writes.len() - submitted.len();
        assert_eq!(
            (submitted.len(), delivered),
            (
                scene.control.accepted(Operation::Write),
                scene.control.delivered(Operation::Write)
            ),
            "the event ring holds every write\n{}",
            scene.control.describe()
        );
        writes
    }

    fn in_flight(writes: &[Write]) -> Vec<CommandToken> {
        writes
            .iter()
            .filter_map(|write| match *write {
                Write::Submitted(token) if !writes.contains(&Write::Delivered(token)) => {
                    Some(token)
                }
                _ => None,
            })
            .collect()
    }

    fn command(token: CommandToken) -> (ResourceKind, u32, u64) {
        (
            ResourceKind::Command,
            u32::from(slot_of(token)),
            token.raw(),
        )
    }

    /// The scene models successful device writes, so each write terminal is
    /// `Outcome::Complete`.
    #[derive(Default)]
    struct Writes {
        seen: usize,
    }

    impl Writes {
        /// Records the device's new writes and the volume's report, and
        /// returns the device's writes with the write commands the volume
        /// counts as submitted and not done.
        fn observe(&mut self, scene: &Scene<'_, '_>, rec: &mut Recorder) -> (Vec<Write>, u64) {
            let writes = device_writes(scene);
            for write in &writes[self.seen..] {
                match *write {
                    Write::Submitted(token) => {
                        rec.take(command(token), Custodian::Storage, None);
                    }
                    Write::Delivered(token) => {
                        rec.terminal(command(token), Outcome::Complete);
                    }
                }
            }
            self.seen = writes.len();
            let report = scene.owner.volume_report();
            assert_eq!(report.writes_failed, 0, "every write completes");
            let counted = report.writes_submitted - report.writes_done;
            rec.report(
                ResourceKind::Command,
                ReportKind::Table,
                ReportState::Value(counted),
            );
            (writes, counted)
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Stop {
        Cancel,
        Close,
    }

    /// A remote PUT whose two fragments start their writes, then `stop`: the
    /// fill drains, each accepted write command stays in storage custody
    /// until its terminal, and the drained owner reaches a released
    /// checkpoint. The device then holds one write: until that write's
    /// terminal the stopped upload is the owner's one live request and the
    /// volume counts exactly the writes the device's event ring shows in
    /// flight, and after the release the owner holds no request and the
    /// volume counts none.
    fn stopped_writes(stop: Stop) -> (Vec<Row>, Vec<Write>) {
        let mut rec = Recorder::new(1);
        let mut device = Vec::new();
        scene(&PRINCIPALS, |mut scene| {
            let mut writes = Writes::default();
            let object = payload(2 * FRAGMENT_LEN as usize, 10);
            let (at, serial) = ready_upload(&mut scene, &object);
            for index in 0..2 {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.polls(2);
            let started = in_flight(&writes.observe(&scene, &mut rec).0);
            assert!(!started.is_empty(), "a write is in flight");
            assert_eq!(
                scene.live(),
                1,
                "the upload is the owner's one live request before the {stop:?}"
            );
            match stop {
                Stop::Cancel => {
                    let frame = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
                    scene.inject(1, &frame);
                    for token in started {
                        rec.cancel(command(token));
                    }
                }
                Stop::Close => {
                    scene.owner.close(scene.turn * 100);
                    rec.close(Outcome::Acknowledged);
                }
            }
            scene.polls(2);
            let (seen, counted) = writes.observe(&scene, &mut rec);
            let early = in_flight(&seen);
            assert!(
                early.len() > 1,
                "two writes outlive the {stop:?}: {early:?}"
            );
            assert_eq!(
                counted,
                early.len() as u64,
                "the volume counts each write in flight after the {stop:?}"
            );
            assert_eq!(scene.live(), 1, "the fill drains its writes");
            scene.control.hold(early[0]);
            scene.turns(4);
            let (seen, counted) = writes.observe(&scene, &mut rec);
            assert_eq!(
                in_flight(&seen),
                [early[0]],
                "{stop:?}: every later write completes before the held one"
            );
            assert_eq!(
                (scene.live(), counted),
                (1, 1),
                "{stop:?}: the stopped upload is live, and its held write counted, until that write's terminal"
            );
            scene.control.release(early[0]);
            scene.turns(40);
            let (seen, counted) = writes.observe(&scene, &mut rec);
            device = seen;
            assert_eq!(
                (scene.live(), counted),
                (0, 0),
                "{stop:?}: after the last terminal the owner holds no request and the volume no command"
            );
            assert!(in_flight(&device).is_empty());
            rec.checkpoint(Checkpoint::Released);
        });
        (rec.rows().to_vec(), device)
    }

    #[test]
    fn a_stopped_upload_keeps_each_write_command_until_its_terminal() {
        for stop in [Stop::Cancel, Stop::Close] {
            let (rows, _) = stopped_writes(stop);
            let verdict = check(&Recorder::rebuilt(rows));
            assert!(
                verdict.satisfies(&[Obligation::Custody, Obligation::Resources]),
                "{stop:?}: {verdict:?}"
            );
        }
    }

    /// Take rows follow device submission order, which maps each recorded
    /// command identity to its device token.
    #[test]
    fn each_write_terminal_names_the_command_the_device_delivered() {
        for stop in [Stop::Cancel, Stop::Close] {
            let (rows, device) = stopped_writes(stop);
            let tokens = |delivered: bool| -> Vec<CommandToken> {
                device
                    .iter()
                    .filter_map(|write| match (*write, delivered) {
                        (Write::Submitted(token), false) | (Write::Delivered(token), true) => {
                            Some(token)
                        }
                        _ => None,
                    })
                    .collect()
            };
            let (submitted, delivered) = (tokens(false), tokens(true));
            let named = |kind: ActionKind| -> Vec<_> {
                rows.iter()
                    .filter(|row| row.kind == kind)
                    .map(|row| (row.resource(), row.incarnation))
                    .collect()
            };
            let takes = named(ActionKind::Take);
            assert_eq!(takes.len(), submitted.len(), "{stop:?}");
            let terminals: Vec<CommandToken> = named(ActionKind::Terminal)
                .into_iter()
                .map(|identity| {
                    let at = takes
                        .iter()
                        .position(|take| *take == identity)
                        .expect("a terminal names a taken command");
                    submitted[at]
                })
                .collect();
            assert_eq!(terminals, delivered, "{stop:?}");
        }
    }

    #[test]
    fn a_dropped_write_terminal_fails_the_report_and_the_released_checkpoint() {
        for stop in [Stop::Cancel, Stop::Close] {
            let (mut rows, _) = stopped_writes(stop);
            let last = rows
                .iter()
                .rposition(|r| r.kind == ActionKind::Terminal)
                .expect("a terminal row");
            rows.remove(last);
            assert_eq!(
                check(&Recorder::rebuilt(rows.clone())).violated(),
                Some((
                    Obligation::Resources,
                    "a production report disagreed with the independent count"
                )),
                "{stop:?}"
            );
            let report = rows
                .iter()
                .rposition(|r| r.kind == ActionKind::Report)
                .expect("a report row");
            rows.remove(report);
            assert_eq!(
                check(&Recorder::rebuilt(rows)).violated(),
                Some((
                    Obligation::Resources,
                    "a released checkpoint kept capacity its obligations no longer justify"
                )),
                "{stop:?}"
            );
        }
    }

    crate::sim::round::generated_corpus!(generated_orders_keep_every_listed_outcome:
        a_dropped_write_terminal_fails_the_report_and_the_released_checkpoint,
        a_stopped_upload_keeps_each_write_command_until_its_terminal,
        each_write_terminal_names_the_command_the_device_delivered,
    );
}

crate::sim::round::generated_corpus!(generated_orders_keep_every_listed_outcome:
    a_begin_behind_the_prepare_that_lost_the_volume_is_refused_in_the_same_batch,
    a_begin_the_namespace_refuses_repeats_its_refusal,
    a_cancel_before_data_ends_the_attempt_and_retains_its_terminal,
    a_cancel_during_writes_keeps_the_fill_until_its_writes_end,
    a_changed_duplicate_ends_the_upload_with_conflicting_data,
    a_changed_prepare_conflicts_and_keeps_the_authority,
    a_configuration_over_the_put_caps_refuses_start,
    a_consumed_short_final_fragment_compares_by_its_retained_bytes,
    a_duplicate_prepare_keeps_the_sampled_expiry,
    a_failed_final_header_write_ends_the_upload_unpublished,
    a_forged_fragment_in_a_pair_is_refused_alone,
    a_fragment_above_the_grant_is_dropped,
    a_fragment_ahead_of_a_frame_a_replay_window_later_is_taken,
    a_fragment_ahead_of_a_frame_inside_its_replay_window_is_taken,
    a_fragment_ahead_of_a_get_three_replay_windows_later_is_taken,
    a_freed_command_goes_to_the_over_share_upload_while_no_peer_below_its_share_waits,
    a_freed_write_command_goes_to_the_peer_below_its_share,
    a_full_window_burst_acknowledges_only_the_window,
    a_get_progresses_while_an_upload_fills_its_window,
    a_lost_authority_or_ready_replays_the_same_attempt,
    a_peer_takes_the_write_commands_an_idle_peer_leaves,
    a_peer_whose_share_gets_hold_refuses_the_begin_and_leaves_the_key_free,
    a_publish_error_ends_the_upload_with_its_status,
    a_published_empty_object_replays_until_its_window_ends,
    a_put_in_a_slot_an_ended_put_freed_still_times_out,
    a_refused_final_segment_receive_counts_as_a_receive_wait,
    a_refused_priming_receive_counts_as_a_receive_wait,
    a_replaced_upload_drains_its_own_writes_while_a_successor_publishes_beside_it,
    a_session_slot_cap_below_the_namespace_width_refuses_the_begin,
    a_terminal_priming_receive_counts_as_a_failed_receive,
    a_volume_lost_to_a_put_write_refuses_later_begins,
    a_whole_upload_submits_every_segment_after_its_last_fragment,
    a_window_over_the_receive_data_cap_refuses_start,
    a_zero_ttl_prepare_drops_at_parse_and_keeps_the_attempt,
    an_ended_put_frees_its_key_for_a_later_begin,
    an_ended_upload_returns_its_ring_for_the_next,
    an_idle_authority_times_out_and_retains_the_timeout,
    an_invalidation_during_writes_keeps_the_upload_unpublished,
    an_old_write_terminal_after_revocation_leaves_the_live_successor_intact,
    an_owner_loss_after_an_accepted_submit_ends_unpublished_and_refuses_later_begins,
    an_owner_loss_before_the_last_write_terminal_publishes_nothing,
    an_unwound_publication_ends_unknown_and_refuses_new_uploads,
    an_unwound_stage_ends_the_put_on_its_next_frame,
    an_uploaded_object_publishes_once_and_serves_its_exact_bytes,
    begin_refusals_admit_nothing,
    close_drains_a_writing_upload_before_shutdown,
    empty_objects_prepared_together_both_publish,
    late_writes_after_a_cancel_drain_beside_a_healthy_get,
    prepare_refusals_end_the_attempt_with_their_status,
    puts_time_out_in_deadline_order_whatever_their_admission_order,
    reordered_duplicate_and_lost_fragments_reassemble_across_the_ring,
    session_replacement_retires_put_evidence,
    stale_frames_of_a_released_upload_reach_no_successor_on_the_same_wire_slot,
    the_progress_scan_visits_only_waiting_puts,
    the_storage_deadline_rounds_down_to_whole_seconds,
    typed_refusals_precede_admission_and_a_wrong_serial_conflicts,
);

/// The per-turn allowances of the turns a history checks: write commands, copy bytes and maintenance steps per owner turn, and bytes verified per tick.
#[derive(Debug, Clone, Copy)]
struct Allowances {
    commands: usize,
    copy_bytes: usize,
    maintain: usize,
    validate_bytes: usize,
    /// Parked entries one wake and detach pass visits.
    wake: usize,
}

/// For each allowance, the first turn it bound: a fill's writes spent every write command; the copies spent the whole copy budget; the allowance stopped a maintenance call in front of a stage it could not fund; the wake pass made every visit its allowance grants.
#[derive(Debug, Default)]
struct Bound {
    commands: Option<u64>,
    copy: Option<u64>,
    maintain: Option<u64>,
    wake: Option<u64>,
    /// `joined` records the first turn in which a write command carried multiple members.
    joined: Option<u64>,
}

/// The bytes that the last turn's fills copied: the larger of what the turn's copy budget debited and what the fills
/// copied out of lent pieces since `before`. The first piece of a lent upload counts in both.
pub(super) fn copied_in_turn(scene: &Scene<'_, '_>, before: usize) -> usize {
    let (lent, _) = LENT.get();
    scene.owner.put_turn_copy_bytes().max(lent - before)
}

/// One owner turn, then its per-turn spending against `limits`, recording in `bound` the first turn each allowance bound; a failure names the turn.
/// Write commands are checked twice: the PUT report's count the turn's budget charged, and the volume's submitted writes, which count each write command the table accepted. Maintenance steps are the steps the call's budget counted by kind, and one maintenance call at most runs per poll, counted from the owner's report. Copy bytes are the per-turn copy budget's own count, which the PUT core's payload copies and resend comparisons charge; the check is of that accounting, which caps each copy at the budget's remaining bytes before the copy and debits each comparison before it runs.
fn checked_turn(scene: &mut Scene<'_, '_>, limits: Allowances, bound: &mut Bound) {
    let writes = scene.owner.put_report().write_commands;
    let submitted = scene.owner.volume_report().writes_submitted;
    let members = scene.owner.volume_report().write_members;
    let verified = scene.owner.volume_report().validated_bytes;
    let maintain_calls = scene.owner.report().maintained + scene.owner.report().maintenance_refused;
    let parked = scene.owner.parked_count() as usize;
    let turn = scene.turn;
    let (copied_before, _) = LENT.get();
    scene.turns(1);
    let commands = (scene.owner.put_report().write_commands - writes) as usize;
    let submits = (scene.owner.volume_report().writes_submitted - submitted) as usize;
    let members = scene.owner.volume_report().write_members - members;
    let copied = copied_in_turn(scene, copied_before);
    let (maintained, stopped) = scene.owner.maintain_spent();
    let calls =
        scene.owner.report().maintained + scene.owner.report().maintenance_refused - maintain_calls;
    let validated = (scene.owner.volume_report().validated_bytes - verified) as usize;
    let woke = scene.owner.wake_visits() as usize;
    for (what, spent, limit) in [
        ("wake visits", woke, limits.wake),
        ("write commands", commands, limits.commands),
        ("submitted writes", submits, limits.commands),
        ("copy bytes", copied, limits.copy_bytes),
        ("maintenance steps", maintained, limits.maintain),
        ("verified bytes", validated, limits.validate_bytes),
        ("maintenance calls", calls as usize, 1),
    ] {
        assert!(spent <= limit, "turn {turn}: {spent} {what} above {limit}");
    }
    assert_eq!(
        members, commands as u64,
        "turn {turn}: {members} members submitted of {commands} charged"
    );
    let first = |seen: &mut Option<u64>, now: bool| {
        if now && seen.is_none() {
            *seen = Some(turn);
        }
    };
    first(&mut bound.commands, commands == limits.commands);
    first(&mut bound.copy, copied == limits.copy_bytes);
    first(&mut bound.maintain, stopped);
    first(&mut bound.joined, members > submits as u64);
    // The wake allowance binds in a turn that began with more GETs parked than it visits.
    first(&mut bound.wake, woke == limits.wake && parked > limits.wake);
}

/// The fixture injects PUT frames for eight six-fragment objects in sequence, one object per slot. Each granted DATA window arrives in one turn. Each turn allows `commands` writes and two datagrams' worth of copying; maintenance uses `storage.maintain_minimum()`.
/// A four-frame DATA window exceeds the two-datagram copy budget, so a partial copy consumes the remaining bytes. A fill's writes exhaust the command allowance.
/// Maintenance makes at most one call per poll, each spending at most its allowance, and the burst records the first call the allowance stops in front of a stage the remainder cannot fund: at the maintenance minimum, any call in which a stage spent steps before the stage with the largest minimum. The objects are retired at the end so the reclaims also run under the allowance, and the turns after the invalidations return every retired unit.
/// The verification allowance stays at or below its limit and is slack here, since the burst only writes; the volume tick tests show it and the tick bursts binding.
/// The loop caps guard against a hang; the bounds are the per-turn assertions.
/// `lower` maps the configured allowances to the thresholds each turn is checked against; the identity keeps them.
fn allowances_over_a_burst(
    storage: Storage<TestPlatform>,
    commands: usize,
    lower: impl FnOnce(Allowances) -> Allowances,
) -> Bound {
    let mut bound = Bound::default();
    let minimum = storage.maintain_minimum();
    let config = OwnerConfig {
        put: PutConfig {
            commands,
            copy_bytes: 2 * MAX_DATAGRAM,
            ..OWNER.put
        },
        maintain_work: minimum,
        follow: super::parked::FollowConfig {
            wake: 1,
            ..OWNER.follow
        },
        ..OWNER
    };
    let configured = Allowances {
        commands: config.put.commands,
        copy_bytes: config.put.copy_bytes,
        maintain: config.maintain_work,
        wake: config.follow.wake as usize,
        // The scene's volume attaches with the fixture's tick configuration.
        validate_bytes: crate::storage::owner_fixture::TICK.validate_bytes,
    };
    let limits = lower(configured);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        take_refused_walks();
        let bound = &mut bound;
        for name in 5..13u8 {
            let object = payload(6 * FRAGMENT_LEN as usize, u64::from(name));
            for _ in 0..16 {
                let free = scene
                    .storage
                    .pool_report()
                    .unwrap()
                    .ledger
                    .unwrap()
                    .slots
                    .free;
                let domain = scene.storage.domain_report().unwrap();
                if free > 0
                    && domain.retired_units == 0
                    && domain.placeable_units > domain.low_units
                {
                    break;
                }
                checked_turn(&mut scene, limits, bound);
            }
            let at = request(1, u64::from(name));
            let begin = scene.frame(1, Kind::PutBegin, at, name, |_| {});
            scene.inject(1, &begin);
            let mut serial = None;
            for _ in 0..8 {
                checked_turn(&mut scene, limits, bound);
                serial = scene
                    .replies(1)
                    .iter()
                    .find(|reply| reply.kind == Kind::PutAuthority)
                    .map(|reply| reply.allocation)
                    .or(serial);
                if serial.is_some() {
                    break;
                }
            }
            let serial = serial.expect("the owner granted authority");
            let ready = scene.frame(
                1,
                Kind::PutPrepare,
                at,
                name,
                prepare(serial, object.len() as u32, 60_000),
            );
            scene.inject(1, &ready);
            let count = FragmentGeometry::fragments(object.len() as u64) as u32;
            let (mut granted, mut sent, mut published) = (0, 0, false);
            for _ in 0..200 {
                checked_turn(&mut scene, limits, bound);
                for reply in scene.replies(1) {
                    match reply.kind {
                        Kind::PutReady | Kind::PutAck => granted = granted.max(reply.grant),
                        Kind::PutResult => published = true,
                        _ => {}
                    }
                }
                if published {
                    break;
                }
                if name == 5 && granted > 0 && sent == 0 {
                    // Two GETs of the first object join its granted upload and park ahead of its fragments, so the one-visit wake allowance binds while both wait.
                    for slot in 0..2 {
                        let get = scene.get(0, request(slot, 1), name);
                        scene.inject(0, &get);
                    }
                }
                // Every granted fragment arrives in the next turn's receive batch.
                while sent < granted.min(count) {
                    let (data, body) = scene.fragment_from(1, at, serial, name, &object, sent);
                    scene.inject_edited(1, &data, &body, |_| {});
                    sent += 1;
                }
            }
            assert!(published, "object {name} published");
            assert!(scene.visible(name));
            if name == 5 {
                // The joined GETs read the object; their cancels end them, so their rights return before the invalidations.
                for slot in 0..2 {
                    let get = scene.get(0, request(slot, 1), name);
                    let cancel = Header {
                        sequence: get.sequence,
                        status: Status::Cancelled as u16,
                        ..super::serve::header(Kind::Cancel, get.request, get.key)
                    };
                    let cancel = Header {
                        principal: get.principal,
                        key_epoch: get.key_epoch,
                        owner_nonce: get.owner_nonce,
                        client_nonce: get.client_nonce,
                        epoch: get.epoch,
                        ..cancel
                    };
                    scene.inject(0, &cancel);
                }
            }
        }
        // The invalidations retire every object together, so the last turns' maintenance reclaims under the allowance; the retired units drain to zero.
        for name in 5..13u8 {
            scene
                .owner
                .invalidate(&key(name), 2, &mut WorkBudget::new(1 << 12))
                .unwrap();
        }
        let retired = scene.storage.domain_report().unwrap().retired_units;
        assert!(retired > 0, "the invalidations retired the burst's units");
        for _ in 0..16 {
            checked_turn(&mut scene, limits, bound);
        }
        assert_eq!(
            scene.storage.domain_report().unwrap().retired_units,
            0,
            "the turns after the invalidations returned every retired unit"
        );
        assert!(
            bound.commands.is_some()
                && bound.copy.is_some()
                && bound.maintain.is_some()
                && bound.wake.is_some(),
            "each of the command, copy, maintenance and wake allowances binds in some turn: {bound:?}"
        );
        assert_eq!(
            take_refused_walks(),
            0,
            "no flush of the burst saved a refusal, so no turn walked the live PUTs for one"
        );
        pair_behind_the_burst(&mut scene, limits, bound);
    });
    bound
}

/// Queueing both peers' fragments before the same turn gives the owner an opportunity to join their writes in one command.
fn pair_behind_the_burst(scene: &mut Scene<'_, '_>, limits: Allowances, bound: &mut Bound) {
    const UPLOADS: [(usize, u8); 2] = [(0, 13), (1, 14)];
    // One of peer 0's joined GETs used generation 1 on wire slot 0.
    let at = request(0, 2);
    let objects = [41, 42].map(|seed| payload(1000, seed));
    for (peer, name) in UPLOADS {
        let begin = scene.frame(peer, Kind::PutBegin, at, name, |_| {});
        scene.inject(peer, &begin);
    }
    let mut serials = [None; 2];
    for _ in 0..8 {
        checked_turn(scene, limits, bound);
        for (peer, _) in UPLOADS {
            serials[peer] = (scene.replies(peer).iter())
                .find(|reply| reply.kind == Kind::PutAuthority)
                .map(|reply| reply.allocation)
                .or(serials[peer]);
        }
        if serials.iter().all(Option::is_some) {
            break;
        }
    }
    let serials = serials.map(|serial| serial.expect("the owner granted authority"));
    for (peer, name) in UPLOADS {
        let len = objects[peer].len() as u32;
        let ready = scene.frame(
            peer,
            Kind::PutPrepare,
            at,
            name,
            prepare(serials[peer], len, 60_000),
        );
        scene.inject(peer, &ready);
    }
    let mut granted = [false; 2];
    for _ in 0..8 {
        checked_turn(scene, limits, bound);
        for (peer, _) in UPLOADS {
            granted[peer] |= (scene.replies(peer).iter())
                .any(|reply| reply.kind == Kind::PutReady && reply.grant > 0);
        }
        if granted == [true; 2] {
            break;
        }
    }
    assert_eq!(granted, [true; 2], "each upload of the pair is granted");
    for (peer, name) in UPLOADS {
        let (data, body) = scene.fragment_from(peer, at, serials[peer], name, &objects[peer], 0);
        scene.inject_edited(peer, &data, &body, |_| {});
    }
    let mut published = [false; 2];
    for _ in 0..200 {
        checked_turn(scene, limits, bound);
        for (peer, _) in UPLOADS {
            published[peer] |=
                (scene.replies(peer).iter()).any(|reply| reply.kind == Kind::PutResult);
        }
        if published == [true; 2] {
            break;
        }
    }
    assert_eq!(published, [true; 2], "each upload of the pair published");
}

#[test]
fn owner_turns_stay_within_their_command_copy_verification_maintenance_and_wake_allowances() {
    allowances_over_a_burst(storage(8), 1, |configured| configured);
}

/// At `write_join = 2 * unit`, each object's last segment joins a run; at `write_join = 4 * unit`, every segment joins a run.
#[test]
fn owner_turns_stay_within_their_allowances_at_each_join_size_and_write_allowance() {
    let unit = crate::storage::IO_UNIT as u32;
    assert_eq!(
        crate::storage::volume_fixture::BUFFER,
        4 * unit,
        "premise: a segment of four units"
    );
    for join in [0, 2 * unit, 4 * unit] {
        for commands in [1, 2] {
            eprintln!("write_join {join}, {commands} write commands a turn");
            let storage = crate::storage::owner_fixture::storage_joining(join);
            let bound = allowances_over_a_burst(storage, commands, |configured| configured);
            assert_eq!(
                bound.joined.is_some(),
                join > 0 && commands > 1,
                "a turn submits two members in one command where the volume joins and the turn charges two: {bound:?}"
            );
        }
    }
}

/// The planted lower threshold: one write command below the configured allowance fails the same check in the first turn whose fill spends the whole budget.
#[test]
#[should_panic(expected = "turn 9: 1 write commands above 0")]
fn negative_control_a_lower_command_threshold_fails_in_the_binding_turn() {
    allowances_over_a_burst(storage(8), 1, |configured| Allowances {
        commands: configured.commands - 1,
        ..configured
    });
}

/// The planted lower threshold for wake visits: one visit below the configured allowance fails the same check in the first turn whose pass makes every visit it may.
#[test]
#[should_panic(expected = "turn 8: 1 wake visits above 0")]
fn negative_control_a_lower_wake_threshold_fails_in_the_binding_turn() {
    allowances_over_a_burst(storage(8), 1, |configured| Allowances {
        wake: configured.wake - 1,
        ..configured
    });
}

/// The planted lower threshold for copy bytes: one byte below the configured allowance fails the same check in the first turn whose copies spend the whole budget.
#[test]
#[should_panic(expected = "turn 8: 16800 copy bytes above 16799")]
fn negative_control_a_lower_copy_threshold_fails_in_the_binding_turn() {
    allowances_over_a_burst(storage(8), 1, |configured| Allowances {
        copy_bytes: configured.copy_bytes - 1,
        ..configured
    });
}

const RUN_WAIT_SHAPE: crate::storage::owner_fixture::Shape = crate::storage::owner_fixture::Shape {
    units: 512,
    slots: 32,
};

/// A sequence storage of 512 units and 32 slots that admits three-extent
/// objects, the scenes' fragmented volume.
pub(super) fn fragmentable_storage() -> Storage<TestPlatform> {
    crate::storage::owner_fixture::sequence_storage_shaped(
        THREE_EXTENT_LENGTHS.0 as usize,
        RUN_WAIT_SHAPE,
    )
}

/// A one-extent claim of `units` units on `storage`, its bytes carried as
/// metadata.
fn claim(
    storage: &Storage<TestPlatform>,
    units: usize,
) -> Result<crate::storage::ExtentReservation<'_, TestPlatform>, crate::storage::ReserveError> {
    storage.reserve(
        Some(units * crate::storage::IO_UNIT - 2048),
        Some(0),
        &mut WorkBudget::new(1 << 20),
    )
}

/// Fragments `storage`: `holes` free runs of 40 units, each followed by a
/// one-unit pin, then 40-unit fillers until at most 41 units stay free, so no
/// free run holds a full extent. Returns the pins in address order, then the
/// fillers.
pub(super) fn pin_holes(
    storage: &Storage<TestPlatform>,
    holes: usize,
) -> Vec<crate::storage::ExtentReservation<'_, TestPlatform>> {
    let direct = |units: usize| claim(storage, units).unwrap();
    let mut held = Vec::new();
    let mut cut = Vec::new();
    for _ in 0..holes {
        cut.push(direct(40));
        held.push(direct(1));
    }
    while storage.pool_report().unwrap().ledger.unwrap().raw.free / crate::storage::IO_UNIT > 41 {
        held.push(direct(40));
    }
    for hole in cut {
        hole.cancel().unwrap();
    }
    held
}

/// The placing PUTs whose fill waits for a free run, read from their stages, after checking that the PUT core's count agrees.
fn run_waiters(scene: &Scene<'_, '_>) -> u32 {
    let waiting = scene.owner.waiting_placements();
    assert_eq!(
        scene.owner.put_report().run_waiters,
        waiting,
        "the PUT core's count"
    );
    waiting
}

fn capped(run_waiters: u32) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            run_waiters,
            ..OWNER.put
        },
        ..OWNER
    }
}

/// [`scene_over`] whose audit checks, after each turn, that `owner.put_report().run_waiters` is at most `config.put.run_waiters` and equals the live PUTs whose placing fill waits for a free run. The audit reads owner state alone, so it runs while a scene holds the pool gate.
pub(super) fn run_wait_scene(
    storage: Storage<TestPlatform>,
    config: OwnerConfig,
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        scene.audit = Some(Box::new(move |owner| {
            let waiters = owner.put_report().run_waiters;
            assert!(waiters <= config.put.run_waiters, "{waiters} waiters");
            assert_eq!(waiters, owner.waiting_placements());
            if let Err(defect) = owner.check_marked_waiters() {
                panic!("{defect}");
            }
        }));
        body(scene);
    });
}

/// On a fragmented volume a three-extent PREPARE keeps its promise and waits:
/// one run wait per poll in `run_waits` and none in `place_waits`, the escrow
/// at the charge and one run waiter. A resent PREPARE draws the PUT AUTHORITY
/// and changes none of it; every other poll sends the client nothing. Once
/// three pins return, their holes join into
/// runs that hold the extents, and the PUT reaches READY with the escrow and
/// the waiter counter back to zero. No poll counts a refusal or a failure,
/// and the PUT is the one live request throughout.
#[test]
fn a_fragmented_prepare_waits_for_a_run_and_reaches_ready_once_runs_form() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert!(scene.replies(1).is_empty(), "the PREPARE waits");
        let report = scene.owner.put_report();
        assert_eq!(
            (report.reserve_refused, report.place_waits),
            (0, 0),
            "{report:?}"
        );
        assert_eq!(
            report.run_waits, 1,
            "the PREPARE's poll placed once: {report:?}"
        );
        let refusals = |report: &PutReport| {
            (
                report.reserve_refused,
                refusal_parts(report),
                report.run_wait_refused,
                report.failed_other,
            )
        };
        assert_eq!(refusals(&report), (0, [0; 4], 0, 0), "{report:?}");
        assert_eq!((run_waiters(&scene), scene.live()), (1, 1));
        let charge = escrow(&scene);
        assert!(charge > 0);
        for poll in 1..=10 {
            if poll == 5 {
                let resent = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
                scene.inject(1, &resent);
            }
            scene.polls(1);
            let replies = scene.replies(1);
            let drawn: Vec<_> = replies
                .iter()
                .map(|reply| (reply.kind, reply.allocation))
                .collect();
            let owed = if poll == 5 {
                vec![(Kind::PutAuthority, serial)]
            } else {
                vec![]
            };
            assert_eq!(
                drawn, owed,
                "{poll}: the placement's PREPARE that comes again draws the PUT's AUTHORITY, and a poll with no \
                 frame of its client draws nothing; the wrong form leaves that PREPARE unanswered"
            );
            let report = scene.owner.put_report();
            assert_eq!(
                (report.run_waits, report.place_waits),
                (1 + poll, 0),
                "one placement per poll"
            );
            assert_eq!(refusals(&report), (0, [0; 4], 0, 0), "{poll}: {report:?}");
            assert_eq!(escrow(&scene), charge);
            assert_eq!((run_waiters(&scene), scene.live()), (1, 1), "{poll}");
        }
        for pin in pins.drain(..3) {
            pin.cancel().unwrap();
        }
        scene.polls(10);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutReady]);
        assert_eq!(escrow(&scene), 0);
        assert_eq!(run_waiters(&scene), 0);
        let report = scene.owner.put_report();
        assert_eq!(refusals(&report), (0, [0; 4], 0, 0), "{report:?}");
        drop(pins);
    });
}

/// On the same volume with nothing pinned, the same BEGIN and PREPARE reach
/// READY over the same polls and no poll counts a run wait, a waiter, a
/// refusal or a failure.
#[test]
fn the_same_prepare_on_an_unfragmented_volume_reaches_ready_without_a_run_wait() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        let mut kinds = Vec::new();
        for _ in 0..21 {
            scene.polls(1);
            kinds.extend(scene.replies(1).iter().map(|reply| reply.kind));
            assert_eq!(run_waiters(&scene), 0);
        }
        assert_eq!(kinds, [Kind::PutReady]);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.run_waits,
                report.reserve_refused,
                refusal_parts(&report),
                report.run_wait_refused,
                report.failed_other
            ),
            (0, 0, [0; 4], 0, 0),
            "{report:?}"
        );
        assert_eq!(escrow(&scene), 0);
    });
}

/// A PREPARE that places its first extent in the one run that holds one and
/// then finds no run for the next waits on the following turns.
#[test]
fn a_prepare_that_placed_an_extent_and_then_finds_no_run_waits() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        pins.remove(0).cancel().unwrap();
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        let charge = escrow(&scene);
        for polls in 1..=4 {
            assert!(scene.replies(1).is_empty(), "the PUT waits");
            let report = scene.owner.put_report();
            assert_eq!(
                (report.place_waits, report.run_waits),
                (1, polls),
                "the PREPARE placed an extent, then one run wait per poll: {report:?}"
            );
            assert_eq!(report.reserve_refused, 0, "{report:?}");
            assert_eq!(escrow(&scene), charge);
            assert_eq!(run_waiters(&scene), 1);
            scene.polls(1);
        }
        drop(pins);
    });
}

/// The additional-key claims `P_index` the shards of `storage` report.
fn reserved_keys(storage: &Storage<TestPlatform>) -> usize {
    (0..1 << 10)
        .filter_map(|shard| storage.shard_report(crate::index::ShardIndex(shard)))
        .map(|report| report.reserved)
        .sum()
}

/// Begins a fill of key 2 on `storage` and promises its object of three
/// extents, with no extent placed.
fn promised(storage: &Storage<TestPlatform>) -> crate::storage::PlacingFill<'_, TestPlatform> {
    let (metadata_len, body_len) = THREE_EXTENT_LENGTHS;
    let lengths = (Some(metadata_len as usize), Some(body_len as usize));
    let crate::storage::Decision::Admit(admitted) = storage.decide_admission(lengths.0, lengths.1)
    else {
        panic!("the caps admit the object");
    };
    assert_eq!(admitted.extents(), 3);
    let placing = storage
        .begin_fill(
            &key(2),
            crate::storage::CacheVersion(0),
            3,
            &mut WorkBudget::new(1 << 10),
        )
        .unwrap()
        .promise_storage(
            admitted,
            lengths.0,
            lengths.1,
            &mut WorkBudget::new(1 << 20),
        )
        .unwrap();
    assert_eq!(placing.placed(), 0);
    placing
}

/// Where a placement promised before fill admission closed, by the owner's
/// close or by a withdrawal, was answered after it.
#[derive(Debug, PartialEq, Eq)]
enum Answered {
    /// The placement call refused, with no extent placed.
    Placement(crate::storage::FillReserveError),
    /// The placement call completed the placement and the shard hold
    /// answered; a granted fill is aborted.
    Hold(Result<(), crate::storage::FillReserveError>),
}

/// Runs `call`, a placement call, on `placing` with a funded budget; when it
/// completes the placement, takes the shard hold. Asserts that a refused call
/// leaves the escrowed charge as it stood, read before the abort refunds it,
/// and that the additional-key claims stand as they were before the call.
fn answered_after_close<'s>(
    storage: &'s Storage<TestPlatform>,
    mut placing: crate::storage::PlacingFill<'s, TestPlatform>,
    call: fn(
        &mut crate::storage::PlacingFill<'s, TestPlatform>,
        &mut WorkBudget,
    ) -> Result<bool, crate::storage::FillReserveError>,
) -> Answered {
    let claims = reserved_keys(storage);
    let escrowed = storage.pool_report().unwrap().escrow_units;
    let mut budget = WorkBudget::new(1 << 20);
    let answer = match call(&mut placing, &mut budget) {
        Ok(true) => Answered::Hold(
            placing
                .reserve_storage(3, &mut budget)
                .map(crate::storage::WritableFill::abort),
        ),
        Ok(false) => panic!("a funded call places every extent or refuses"),
        Err(refusal) => {
            assert_eq!(placing.placed(), 0, "a refused call places nothing");
            assert_eq!(
                storage.pool_report().unwrap().escrow_units,
                escrowed,
                "a refused call leaves the escrowed charge as it stood: {refusal:?}"
            );
            placing.abort();
            Answered::Placement(refusal)
        }
    };
    assert_eq!(
        reserved_keys(storage),
        claims,
        "the answer keeps no additional-key claim: {answer:?}"
    );
    answer
}

/// A placement promised before `Owner::close` places no extent after it: a
/// call short of one extent's steps refuses `BudgetExhausted` with nothing
/// placed, as on an open owner, and a funded `place` refuses `Closed` with
/// nothing placed and the additional-key claims and the escrowed charge as
/// they stood.
#[test]
fn a_placement_promised_before_the_owner_closes_is_refused_closed_by_place() {
    scene_over(fragmentable_storage(), OWNER, &PRINCIPALS, |mut scene| {
        let mut placing = promised(scene.storage);
        let charge = escrow(&scene);
        assert!(charge > 0);
        let _ = scene.owner.close(scene.turn * 100);
        let short = placing.place_steps() - 1;
        assert_eq!(
            placing.place(&mut WorkBudget::new(short)),
            Err(crate::storage::FillReserveError::BudgetExhausted)
        );
        assert_eq!(placing.placed(), 0);
        assert_eq!(escrow(&scene), charge);
        assert_eq!(
            answered_after_close(scene.storage, placing, crate::storage::PlacingFill::place),
            Answered::Placement(crate::storage::FillReserveError::Closed)
        );
    });
}

/// A placement that waits for a free run when `Owner::close` runs is refused
/// `Closed` by the `retry` that finds a run after it. While no run holds its
/// extent the retry still refuses `PayloadFull`, the proven no-run refusal
/// that precedes the gate; once three pins return and runs form, the retry
/// refuses `Closed` with nothing placed and the additional-key claims and the
/// escrowed charge as they stood.
#[test]
fn a_waiting_placement_is_refused_closed_by_retry_once_runs_form_after_the_owner_closes() {
    scene_over(fragmentable_storage(), OWNER, &PRINCIPALS, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        let mut placing = promised(scene.storage);
        assert_eq!(
            placing.place(&mut WorkBudget::new(1 << 20)),
            Err(crate::storage::FillReserveError::PayloadFull)
        );
        assert!(placing.waiting());
        let _ = scene.owner.close(scene.turn * 100);
        assert_eq!(
            placing.retry(&mut WorkBudget::new(1 << 20)),
            Err(crate::storage::FillReserveError::PayloadFull)
        );
        assert_eq!(placing.placed(), 0);
        for pin in pins.drain(..3) {
            pin.cancel().unwrap();
        }
        assert_eq!(
            answered_after_close(scene.storage, placing, crate::storage::PlacingFill::retry),
            Answered::Placement(crate::storage::FillReserveError::Closed)
        );
        drop(pins);
    });
}

/// A placement completed before `Owner::close` is refused its shard hold
/// after it: `reserve_storage` refuses `Closed` with the additional-key
/// claims as they stood.
#[test]
fn a_placement_completed_before_the_owner_closes_is_refused_closed_by_its_shard_hold() {
    scene_over(fragmentable_storage(), OWNER, &PRINCIPALS, |mut scene| {
        let mut placing = promised(scene.storage);
        assert_eq!(placing.place(&mut WorkBudget::new(1 << 20)), Ok(true));
        let _ = scene.owner.close(scene.turn * 100);
        assert_eq!(
            answered_after_close(scene.storage, placing, crate::storage::PlacingFill::place),
            Answered::Hold(Err(crate::storage::FillReserveError::Closed))
        );
    });
}

/// A placement completed before `Storage::withdraw` is refused its shard hold
/// after it: nothing closes the owner and the storage's cutoff stays unset, so
/// the readiness word at `Withheld` alone refuses, and `reserve_storage`
/// refuses `Closed` with the additional-key claims as they stood.
#[test]
fn a_placement_completed_before_a_withdrawal_is_refused_closed_by_its_shard_hold() {
    scene_over(fragmentable_storage(), OWNER, &PRINCIPALS, |scene| {
        let mut placing = promised(scene.storage);
        assert_eq!(placing.place(&mut WorkBudget::new(1 << 20)), Ok(true));
        assert_eq!(
            scene.storage.withdraw(),
            crate::storage::Readiness::Withheld
        );
        assert!(!scene.storage.is_closed());
        assert_eq!(
            answered_after_close(scene.storage, placing, crate::storage::PlacingFill::place),
            Answered::Hold(Err(crate::storage::FillReserveError::Closed))
        );
    });
}

/// Fragmentation held past the deadline ends the wait with storage pressure
/// on the first polls at the deadline, counted once in the total, the payload
/// part and `failed_other`, with the escrow refunded once and the waiter
/// counter back to zero, whether the PUT placed no extent or one. Up to the
/// last turn before the deadline the PUT holds its escrow, places nothing
/// more, draws no reply and still waits.
#[test]
fn a_run_wait_past_its_deadline_ends_with_storage_pressure_counted_once() {
    for returned in [0, 1] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let mut pins = pin_holes(scene.storage, 8);
            for pin in pins.drain(..returned) {
                pin.cancel().unwrap();
            }
            let at = request(1, 1);
            let begun = scene.turn * 100;
            let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| header.remaining_ms = 5);
            let serial = scene.one(1, &begin).allocation;
            let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            scene.inject(1, &header);
            while (scene.turn + 2) * 100 < begun + 5_000 {
                scene.polls(1);
                assert!(
                    scene.replies(1).is_empty(),
                    "{returned}: no reply before the deadline"
                );
            }
            assert_eq!(run_waiters(&scene), 1, "{returned}");
            assert!(escrow(&scene) > 0, "{returned}: the wait holds its escrow");
            scene.polls(2);
            assert!(
                scene.replies(1).is_empty(),
                "{returned}: no reply on the last turn before the deadline"
            );
            assert_eq!(run_waiters(&scene), 1, "{returned}: the PUT still waits");
            scene.polls(4);
            let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
            assert_eq!(errors, [Status::StoragePressure], "{returned}");
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    report.reserve_refused,
                    refusal_parts(&report),
                    report.failed_other
                ),
                (1, [0, 1, 0, 0], 1),
                "{returned}: {report:?}"
            );
            assert_eq!(report.failed_timed_out, 0, "{report:?}");
            assert_eq!(
                report.place_waits, returned as u64,
                "{returned}: extents placed before the wait"
            );
            assert_eq!(escrow(&scene), 0);
            assert_eq!(run_waiters(&scene), 0);
            assert_eq!(scene.live(), 0);
            let late = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            assert_eq!(
                error(&scene.one(1, &late)),
                Some(Status::StoragePressure),
                "{returned}: a late PREPARE replays the retained status"
            );
            drop(pins);
        });
    }
}

/// A placement that makes progress on the last turn before the deadline
/// clears the builder's waiting state, so the deadline ends the PUT
/// `TimedOut`, counted as a timeout alone, and the refusal counters stay at
/// zero. Before that turn the PUT waited for a run with its escrow held.
#[test]
fn a_placement_that_progressed_before_its_deadline_times_out() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        pins.remove(0).cancel().unwrap();
        let at = request(1, 1);
        let begun = scene.turn * 100;
        let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| header.remaining_ms = 5);
        let serial = scene.one(1, &begin).allocation;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        while (scene.turn + 2) * 100 < begun + 5_000 {
            scene.polls(1);
        }
        scene.polls(1);
        assert_eq!(run_waiters(&scene), 1);
        assert!(scene.owner.put_report().run_waits > 0);
        assert!(escrow(&scene) > 0, "the wait holds its escrow");
        // The pin separates two free holes whose combined capacity holds an extent.
        pins.remove(1).cancel().unwrap();
        let places = scene.owner.put_report().place_waits;
        scene.polls(1);
        assert_eq!(
            scene.owner.put_report().place_waits,
            places + 1,
            "the last turn placed"
        );
        assert_eq!(run_waiters(&scene), 0);
        assert!(scene.replies(1).is_empty(), "the PUT still places");
        scene.polls(4);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::TimedOut]);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.reserve_refused,
                refusal_parts(&report),
                report.failed_timed_out,
                report.failed_other
            ),
            (0, [0; 4], 1, 0),
            "{report:?}"
        );
        assert_eq!(escrow(&scene), 0);
        assert_eq!(run_waiters(&scene), 0);
        assert_eq!(scene.live(), 0);
        drop(pins);
    });
}

/// A second poll at the PREPARE's `now_us` is a later turn, so the waiter
/// retries its placement in that poll.
#[test]
fn a_run_waiter_retries_on_a_later_poll_at_the_same_time() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(scene.owner.put_report().run_waits, 1);
        let now = (scene.turn - 1) * 100;
        scene.owner.poll(now);
        scene.audited();
        assert_eq!(
            scene.owner.put_report().run_waits,
            2,
            "the repeat poll placed once"
        );
        drop(pins);
    });
}

#[test]
fn a_run_waiter_beyond_the_run_bound_waits_while_the_pool_gate_is_held() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(2);
        let before = scene.owner.put_report();
        let storage = scene.storage;
        crate::storage::owner_fixture::with_pool_held(storage, || scene.polls(1));
        let report = scene.owner.put_report();
        assert_eq!(
            (report.run_waits, report.place_waits),
            (before.run_waits + 1, before.place_waits),
            "{report:?}"
        );
        assert!(scene.replies(1).is_empty());
        assert_eq!(run_waiters(&scene), 1);
        drop(pins);
    });
}

/// A later BEGIN that lowers the deadline while the PUT waits ends the wait
/// at the lowered deadline, with storage pressure.
#[test]
fn a_later_begin_that_lowers_the_deadline_ends_the_run_wait_there() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| {
            header.remaining_ms = 20_000
        });
        let serial = scene.one(1, &begin).allocation;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(4);
        assert!(scene.replies(1).is_empty());
        let lowered = scene.turn * 100;
        let shorter = scene.frame(1, Kind::PutBegin, at, 10, |header| header.remaining_ms = 5);
        assert_eq!(scene.one(1, &shorter).kind, Kind::PutAuthority);
        while (scene.turn + 2) * 100 < lowered + 5_000 {
            scene.polls(1);
            assert!(
                scene.replies(1).is_empty(),
                "no reply before the lowered deadline"
            );
        }
        scene.polls(4);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::StoragePressure]);
        let report = scene.owner.put_report();
        assert_eq!(
            (report.reserve_refused, refusal_parts(&report)),
            (1, [0, 1, 0, 0]),
            "{report:?}"
        );
        assert_eq!(escrow(&scene), 0);
        assert_eq!(scene.live(), 0);
        assert_eq!(run_waiters(&scene), 0);
        drop(pins);
    });
}

/// A CANCEL during the wait ends the PUT with the client's status and no
/// refusal tally, the escrow and the waiter counter back to zero; an owner
/// close during a wait sends no reply and leaves both at zero with no tally.
#[test]
fn cancel_and_close_end_a_run_wait_without_a_tally() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(3);
        assert_eq!(run_waiters(&scene), 1);
        let cancel = scene.frame(1, Kind::PutCancel, at, 10, cancel(serial));
        scene.inject(1, &cancel);
        scene.polls(2);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Cancelled]);
        let report = scene.owner.put_report();
        assert_eq!(
            (report.reserve_refused, refusal_parts(&report)),
            (0, [0; 4]),
            "{report:?}"
        );
        assert_eq!(escrow(&scene), 0);
        assert_eq!(run_waiters(&scene), 0);
        let at = request(0, 1);
        let serial = scene.begin(1, at, 11);
        let header = scene.frame(1, Kind::PutPrepare, at, 11, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(3);
        assert_eq!(run_waiters(&scene), 1);
        scene.replies(1);
        let before = scene.owner.put_report();
        let now = scene.turn * 100;
        let _ = scene.owner.close(now);
        scene.polls(20);
        assert!(
            scene.replies(1).is_empty(),
            "close sends the waiter no reply"
        );
        assert_eq!(scene.live(), 0);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.reserve_refused,
                report.run_wait_refused,
                report.failed_other,
                report.failed_timed_out,
                report.cancelled
            ),
            (
                before.reserve_refused,
                before.run_wait_refused,
                before.failed_other,
                before.failed_timed_out,
                before.cancelled
            ),
            "close tallies no refusal: {report:?}"
        );
        assert_eq!(escrow(&scene), 0);
        assert_eq!(run_waiters(&scene), 0);
        drop(pins);
    });
}

/// A PREPARE of a one-extent object charging about `units` units, its
/// payload carried as metadata.
pub(super) fn one_extent(serial: u64, units: u32) -> impl FnOnce(&mut Header) {
    move |header| {
        prepare(serial, 1, 60_000)(header);
        header.metadata_len = units * crate::storage::IO_UNIT as u32 - 2048;
        header.total = u64::from(header.metadata_len + 1);
        header.count = FragmentGeometry::fragments(header.total) as u32;
    }
}

/// A storage for the rest scenes and an owner whose maintenance work covers
/// its minimum.
fn resting() -> (Storage<TestPlatform>, OwnerConfig) {
    let storage = fragmentable_storage();
    let config = OwnerConfig {
        maintain_work: storage.maintain_minimum().max(OWNER.maintain_work),
        ..OWNER
    };
    (storage, config)
}

/// Turns until the maintenance stage rests through the scene's next two turns.
pub(super) fn rested(scene: &mut Scene<'_, '_>) {
    for _ in 0..400 {
        if scene
            .owner
            .maintain_rest_until_us()
            .is_some_and(|until| until > (scene.turn + 1) * 100)
        {
            return;
        }
        scene.turns(1);
    }
    panic!(
        "maintenance never rested: {:?}",
        scene.storage.domain_report()
    );
}

/// With the maintenance stage resting, the poll whose PREPARE starts a run
/// wait runs maintenance; a repeated no-run refusal on a later poll leaves a
/// rest in place.
#[test]
fn the_first_run_wait_ends_the_maintenance_rest_and_a_repeat_does_not() {
    let (storage, config) = resting();
    run_wait_scene(storage, config, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        rested(&mut scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        rested(&mut scene);
        let before = scene.owner.report().maintained;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            scene.owner.report().maintained,
            before + 1,
            "the wake ran maintenance"
        );
        rested(&mut scene);
        let before = scene.owner.report().maintained;
        let waits = scene.owner.put_report().run_waits;
        scene.polls(1);
        assert_eq!(
            scene.owner.put_report().run_waits,
            waits + 1,
            "the repeat waited"
        );
        assert_eq!(
            scene.owner.report().maintained,
            before,
            "the repeat left the rest"
        );
        drop(pins);
    });
}

/// A PUT that places an extent at PREPARE and starts waiting on the same
/// poll's progress turn ends the maintenance rest in that poll.
#[test]
fn a_run_wait_that_starts_on_a_progress_turn_ends_the_maintenance_rest() {
    let (storage, config) = resting();
    run_wait_scene(storage, config, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        pins.remove(0).cancel().unwrap();
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        rested(&mut scene);
        let before = scene.owner.report().maintained;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!((report.place_waits, report.run_waits), (1, 1), "{report:?}");
        assert_eq!(
            scene.owner.report().maintained,
            before + 1,
            "the wake ran maintenance"
        );
        drop(pins);
    });
}

/// A waiter that places an extent stops waiting; its next no-run refusal is
/// a first registration again and ends a rest that outlasts that poll.
#[test]
fn a_waiter_that_placed_and_waits_again_ends_the_maintenance_rest_again() {
    let (storage, config) = resting();
    run_wait_scene(storage, config, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(run_waiters(&scene), 1);
        rested(&mut scene);
        pins.remove(0).cancel().unwrap();
        scene.polls(1);
        assert_eq!(run_waiters(&scene), 0, "the placement progressed");
        let rest = scene.owner.maintain_rest_until_us();
        assert!(
            rest.is_some_and(|until| until > scene.turn * 100),
            "the rest outlasts the next poll: {rest:?}"
        );
        let before = scene.owner.report().maintained;
        scene.polls(1);
        assert_eq!(run_waiters(&scene), 1, "the PUT waits again");
        assert_eq!(
            scene.owner.report().maintained,
            before + 1,
            "the second registration ran maintenance"
        );
        drop(pins);
    });
}

/// A PREPARE that starts a run wait ends the rest when an older waiter
/// repeats its no-run refusal later in the same poll.
#[test]
fn a_repeat_wait_in_the_same_poll_keeps_a_new_waiters_wake() {
    let (storage, config) = resting();
    run_wait_scene(storage, config, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let first = request(1, 1);
        let serial = scene.begin(0, first, 10);
        let header = scene.frame(0, Kind::PutPrepare, first, 10, three_extents(serial));
        scene.inject(0, &header);
        scene.polls(1);
        let second = request(1, 1);
        let serial = scene.begin(1, second, 11);
        rested(&mut scene);
        let (before, waits) = (
            scene.owner.report().maintained,
            scene.owner.put_report().run_waits,
        );
        let header = scene.frame(1, Kind::PutPrepare, second, 11, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(run_waiters(&scene), 2);
        assert_eq!(
            scene.owner.put_report().run_waits,
            waits + 2,
            "both PUTs waited in the poll"
        );
        assert_eq!(
            scene.owner.report().maintained,
            before + 1,
            "the new waiter's wake ran maintenance"
        );
        drop(pins);
    });
}

/// What a further BEGIN beside live PUTs showed: the live requests and the
/// run waiters before it, its reply's kind and status, how far
/// `refused_live`, `refused_global_cap`, `refused_peer_share`,
/// `refused_lane_guard` and `begun` rose over it, and the live requests and
/// the run waiters after four more polls.
type FurtherBegin = ((u32, u32), (Kind, Option<Status>), [u64; 5], (u32, u32));

/// Fragments the volume, begins one PUT for each peer below `holders`, sends
/// a three-extent PREPARE for each of them when `wait` is set, so that it
/// waits for a run, then sends a further BEGIN from `sender` on a fresh wire
/// slot.
fn further_begin(holders: usize, wait: bool, sender: usize) -> FurtherBegin {
    let mut seen = None;
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        for peer in 0..holders {
            let name = 10 + peer as u8;
            let at = request(1, 1);
            let serial = scene.begin(peer, at, name);
            if wait {
                let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
                scene.inject(peer, &header);
            }
            scene.polls(1);
        }
        let counts = |report: &PutReport| {
            [
                report.refused_live,
                report.refused_global_cap,
                report.refused_peer_share,
                report.refused_lane_guard,
                report.begun,
            ]
        };
        let before = (scene.live(), run_waiters(&scene));
        let from = counts(&scene.owner.put_report());
        let further = scene.frame(sender, Kind::PutBegin, request(0, 1), 12, |_| {});
        let reply = scene.one(sender, &further);
        let to = counts(&scene.owner.put_report());
        scene.polls(4);
        seen = Some((
            before,
            (reply.kind, error(&reply)),
            std::array::from_fn(|part| to[part] - from[part]),
            (scene.live(), run_waiters(&scene)),
        ));
        drop(pins);
    });
    seen.expect("the scene ran")
}

/// Run waiters hold their request slots: with the live-PUT cap at two and
/// both peers' PUTs waiting for a run, a third BEGIN from either peer refuses
/// `RequestPressure` at the `puts` cap, the check that precedes the peer's:
/// the peer's share and the lane guard count nothing, no attempt begins, and
/// both waiters are still live and waiting four polls later.
#[test]
fn run_waiters_hold_their_slots_so_a_begin_at_the_cap_refuses_request_pressure() {
    for sender in [1, 0] {
        assert_eq!(
            further_begin(2, true, sender),
            (
                (2, 2),
                (Kind::PutError, Some(Status::RequestPressure)),
                [1, 1, 0, 0, 0],
                (2, 2)
            ),
            "sender {sender}"
        );
    }
}

/// Two live PUTs that sent no PREPARE, so that none waits, refuse the third
/// BEGIN at the same check with the same counts: a run waiter counts as any
/// live PUT does.
#[test]
fn a_begin_beside_two_live_puts_that_do_not_wait_is_refused_at_the_puts_cap() {
    assert_eq!(
        further_begin(2, false, 1),
        (
            (2, 0),
            (Kind::PutError, Some(Status::RequestPressure)),
            [1, 1, 0, 0, 0],
            (2, 0)
        )
    );
}

/// One waiter holds one of the two `puts` slots, so the other peer's BEGIN
/// is admitted beside it and no refusal is counted.
#[test]
fn a_begin_beside_one_waiter_is_admitted_for_the_other_peer() {
    assert_eq!(
        further_begin(1, true, 1),
        ((1, 1), (Kind::PutAuthority, None), [0, 0, 0, 0, 1], (2, 1))
    );
}

/// With one waiter and a free `puts` slot, the waiting peer's own second
/// BEGIN is refused `RequestPressure` by the peer's share, and the `puts` cap
/// counts nothing: the report tells the two checks apart.
#[test]
fn a_second_begin_of_the_waiting_peer_below_the_puts_cap_is_refused_by_the_peers_share() {
    assert_eq!(
        further_begin(1, true, 0),
        (
            (1, 1),
            (Kind::PutError, Some(Status::RequestPressure)),
            [1, 0, 1, 0, 0],
            (1, 1)
        )
    );
}

#[test]
fn a_waiting_promise_makes_a_one_extent_prepare_wait_for_the_units_it_holds() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 3);
        let before = scene.storage.domain_report().unwrap().claimable_units;
        let first = request(1, 1);
        let waiting = scene.begin(1, first, 10);
        let header = scene.frame(1, Kind::PutPrepare, first, 10, three_extents(waiting));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(run_waiters(&scene), 1);
        let domain = scene.storage.domain_report().unwrap();
        assert!(domain.escrow_units > 0, "the waiter's promise is in escrow");
        assert_eq!(before - domain.claimable_units, domain.escrow_units);
        // Two units past the claimable ones, so the charge passes them whatever
        // its record header rounds to.
        let units = domain.claimable_units as u32 + 2;
        assert!(
            units <= 40 && u64::from(units) <= before,
            "{units} units fit a hole and the volume before the waiter"
        );
        let promised = escrow(&scene);
        assert_eq!(promised, domain.escrow_units);
        let at = request(1, 1);
        let serial = scene.begin(0, at, 12);
        let header = scene.frame(0, Kind::PutPrepare, at, 12, one_extent(serial, units));
        scene.inject(0, &header);
        scene.polls(3);
        let report = scene.owner.put_report();
        assert_eq!(
            (scene.replies(0).len(), run_waiters(&scene), scene.live()),
            (0, 2, 2),
            "the one-extent PUT waits behind the promise for the units it holds; the wrong form ends it \
             StoragePressure at its claim: {report:?}"
        );
        assert_eq!(
            (refusal_parts(&report), report.reserve_refused),
            ([0, 0, 0, 0], 0),
            "a wait counts no refusal: {report:?}"
        );
        assert_eq!(
            escrow(&scene),
            promised,
            "the waiting PUT keeps its promise in escrow beside the second waiter"
        );
        let cancel = scene.frame(1, Kind::PutCancel, first, 10, cancel(waiting));
        scene.inject(1, &cancel);
        scene.polls(3);
        let kinds: Vec<_> = scene.replies(0).iter().map(|reply| reply.kind).collect();
        assert_eq!(
            kinds,
            [Kind::PutReady],
            "the cancel returned the promise, and the one-extent PUT claims its units"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                run_waiters(&scene),
                escrow(&scene),
                refusal_parts(&report),
                report.reserve_refused
            ),
            (0, 0, [0, 0, 0, 0], 0),
            "{report:?}"
        );
        drop(pins);
    });
}

/// The control for the clean-reserve shift: on the same volume, once the
/// waiter is cancelled and its promise has left the escrow, the one-extent
/// PREPARE of the clean-reserve scene's size reaches READY and no
/// reservation refusal is counted.
#[test]
fn without_a_waiter_the_same_one_extent_prepare_reaches_ready() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 3);
        let resident = |scene: &Scene<'_, '_>| {
            let ledger = scene.storage.pool_report().unwrap().ledger.unwrap();
            ledger.raw.resident.div_ceil(crate::storage::IO_UNIT) as u64
        };
        let claimable = scene.storage.domain_report().unwrap().claimable_units;
        let before = claimable + resident(&scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        let domain = scene.storage.domain_report().unwrap();
        assert!(domain.escrow_units > 0, "the waiter's promise is in escrow");
        assert_eq!(claimable - domain.claimable_units, domain.escrow_units);
        let units = domain.claimable_units as u32 + 2;
        assert!(
            units <= 40 && u64::from(units) <= claimable,
            "{units} units fit a hole and the volume before the waiter"
        );
        let cancel = scene.frame(1, Kind::PutCancel, at, 10, cancel(serial));
        scene.inject(1, &cancel);
        scene.polls(2);
        scene.replies(1);
        assert_eq!(
            scene.storage.domain_report().unwrap().claimable_units + resident(&scene),
            before,
            "the cancel returns its claim; a resident the PREPARE evicted returns its units at once"
        );
        assert_eq!(
            (run_waiters(&scene), escrow(&scene)),
            (0, 0),
            "the cancel ended the waiter and returned its promise"
        );
        assert!(
            u64::from(units) <= scene.storage.domain_report().unwrap().claimable_units,
            "without the promise {units} units are claimable again"
        );
        let at = request(1, 1);
        let serial = scene.begin(0, at, 12);
        let header = scene.frame(0, Kind::PutPrepare, at, 12, one_extent(serial, units));
        scene.inject(0, &header);
        scene.polls(1);
        let kinds: Vec<_> = scene.replies(0).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutReady]);
        let report = scene.owner.put_report();
        assert_eq!(
            (refusal_parts(&report), report.reserve_refused),
            ([0; 4], 0),
            "without a waiting promise no reservation is refused: {report:?}"
        );
        drop(pins);
    });
}

/// Observational: a waiter races a stream of one-extent claims; every eighth
/// poll a pin returns and the stream claims a hole before the waiter's next
/// turn. The waiter ends by its deadline, ready or with storage pressure, and
/// the test prints which with its run waits.
#[test]
fn a_run_waiter_beside_a_one_extent_stream_ends_by_its_deadline() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| header.remaining_ms = 5);
        let serial = scene.one(1, &begin).allocation;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(scene.owner.put_report().run_waits, 1, "the PREPARE waits");
        let mut stream = Vec::new();
        for turn in 0..80 {
            if turn % 8 == 0 && !pins.is_empty() {
                pins.remove(0).cancel().unwrap();
                if let Ok(claim) = claim(scene.storage, 40) {
                    stream.push(claim);
                }
            }
            scene.polls(1);
        }
        let ended: Vec<_> = scene
            .replies(1)
            .iter()
            .map(|reply| (reply.kind, error(reply)))
            .collect();
        eprintln!(
            "the waiter's replies {ended:?} after {} run waits beside {} one-extent claims",
            scene.owner.put_report().run_waits,
            stream.len()
        );
        // A ready waiter that the client never feeds ends at its deadline too.
        assert!(
            matches!(
                ended.as_slice(),
                [(Kind::PutError, Some(Status::StoragePressure))]
                    | [
                        (Kind::PutReady, None),
                        (Kind::PutError, Some(Status::TimedOut))
                    ]
            ),
            "{ended:?}"
        );
        assert_eq!(scene.live(), 0);
        assert_eq!(escrow(&scene), 0);
        assert_eq!(run_waiters(&scene), 0);
        drop((stream, pins));
    });
}

/// The volume's free units plus the units evictions hold in flight. An eviction's return moves units from in flight to free, leaving the sum unchanged.
fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    let domain = storage.domain_report().unwrap();
    domain.free_units + domain.in_flight_units
}

/// [`pin_holes`] over eight holes, then polls until maintenance has evicted the published object, the one object the scene holds.
fn settled_holes<'s>(
    scene: &mut Scene<'s, '_>,
) -> Vec<crate::storage::ExtentReservation<'s, TestPlatform>> {
    let pins = pin_holes(scene.storage, 8);
    for _ in 0..100 {
        if scene.storage.maintain_totals().evicted == 1 {
            return pins;
        }
        scene.polls(1);
    }
    panic!(
        "maintenance never evicted: {:?}",
        scene.storage.domain_report()
    );
}

/// Start admits a run-waiter cap `W` in `1..=puts` when `puts` is positive
/// and any `W` when `puts` is zero; the cap refusal names both values,
/// follows the PUT shape check, precedes the fill-capacity check, and
/// returns the budget unchanged.
#[test]
fn start_admits_a_run_waiter_cap_from_one_to_puts_and_any_cap_without_puts() {
    let shaped = |puts: u32, peer_puts: u32, run_waiters: u32| OwnerConfig {
        put: PutConfig {
            puts,
            peer_puts,
            run_waiters,
            ..OWNER.put
        },
        ..OWNER
    };
    assert!(
        matches!(
            start_or_retry(&storage(8), shaped(3, 1, 3)),
            Err(OwnerError::FillCapacity { puts: 3, .. })
        ),
        "three PUTs exceed the fill capacity"
    );
    let refusal = |run_waiters, puts| Err(OwnerError::RunWaiters { run_waiters, puts });
    for (config, expected) in [
        (shaped(2, 1, 0), refusal(0, 2)),
        (shaped(2, 1, 3), refusal(3, 2)),
        (shaped(2, 1, 1), Ok(())),
        (shaped(2, 1, 2), Ok(())),
        (shaped(0, 0, 0), Ok(())),
        (shaped(0, 0, 5), Ok(())),
        (shaped(2, 2, 0), Err(OwnerError::Puts)),
        (shaped(3, 1, 4), refusal(4, 3)),
    ] {
        assert_eq!(start_or_retry(&storage(8), config), expected, "{config:?}");
    }
}

/// One three-extent PUT of peer 1 waits for a run under a run-waiter cap of
/// `cap`, and a second three-extent PUT of peer 0 then finds no run: at its
/// PREPARE with `placed` 0, or on the progress turn after one returned pin
/// let it place one extent with `placed` 1. Under a cap of one the second
/// PUT is refused in that poll, and with `placed` 0 a further PUT of peer 0
/// meets the same cap; under a cap of two it becomes the second waiter.
/// Once the waiters are cancelled, service returns every placed extent and
/// both fill records take new BEGINs.
fn placement_beside_a_waiter(cap: u32, placed: usize) {
    let refused = cap == 1;
    let tallies = |report: &PutReport| {
        (
            report.reserve_refused,
            refusal_parts(report),
            report.reserve_refused_bootstrapping,
        )
    };
    run_wait_scene(fragmentable_storage(), capped(cap), |mut scene| {
        let mut pins = settled_holes(&mut scene);
        let waiter = request(1, 1);
        let waiting = scene.begin(1, waiter, 10);
        let header = scene.frame(1, Kind::PutPrepare, waiter, 10, three_extents(waiting));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            (run_waiters(&scene), scene.live()),
            (1, 1),
            "{cap} {placed}: one PUT waits for a run"
        );
        assert!(
            scene.owner.run_wait_woke(),
            "{cap} {placed}: a first registration wakes"
        );
        assert!(
            scene.replies(1).is_empty(),
            "{cap} {placed}: the PREPARE waits"
        );
        let charge = escrow(&scene);
        assert!(
            charge > 0,
            "{cap} {placed}: the waiter's promise is in escrow"
        );
        let at = request(1, 1);
        let serial = scene.begin(0, at, 11);
        assert_eq!(
            (run_waiters(&scene), scene.live(), escrow(&scene)),
            (1, 2, charge),
            "{cap} {placed}: the second PUT began beside the waiter"
        );
        for pin in pins.drain(..placed) {
            pin.cancel().unwrap();
        }
        let free = free_units(scene.storage);
        let before = scene.owner.put_report();
        let header = scene.frame(0, Kind::PutPrepare, at, 11, three_extents(serial));
        scene.inject(0, &header);
        scene.polls(1);
        let replies: Vec<_> = scene
            .replies(0)
            .iter()
            .map(|reply| (reply.kind, error(reply)))
            .collect();
        let report = scene.owner.put_report();
        assert_eq!(
            tallies(&report),
            tallies(&before),
            "{cap} {placed}: no reservation refusal counts, bootstrapping included: {report:?}"
        );
        if refused {
            assert_eq!(
                replies,
                [(Kind::PutError, Some(Status::StoragePressure))],
                "{placed}: the refusal is the one frame the peer is sent"
            );
            assert_eq!(
                (report.run_wait_refused, report.failed_other),
                (before.run_wait_refused + 1, before.failed_other + 1),
                "{placed}: {report:?}"
            );
            assert_eq!(
                (report.reserve_refused, refusal_parts(&report)),
                (0, [0; 4]),
                "{placed}: {report:?}"
            );
            assert_eq!(
                (report.run_waits, report.place_waits),
                (before.run_waits + 1, before.place_waits + placed as u64),
                "{placed}: the waiter's retry is the poll's one run wait: {report:?}"
            );
            assert_eq!(run_waiters(&scene), 1, "{placed}");
            assert!(
                !scene.owner.run_wait_woke(),
                "{placed}: the refusal sets no wake"
            );
            assert_eq!((escrow(&scene), scene.live()), (charge, 1), "{placed}");
            assert!(
                scene.replies(1).is_empty(),
                "{placed}: the waiter draws no reply"
            );
        } else {
            assert_eq!(replies, [], "the admitted waiter gets no reply");
            assert_eq!(
                (report.run_wait_refused, report.failed_other),
                (before.run_wait_refused, before.failed_other),
                "nothing is refused: {report:?}"
            );
            assert!(scene.owner.run_wait_woke(), "the second registration wakes");
            assert_eq!(
                (run_waiters(&scene), scene.live()),
                (2, 2),
                "under a cap of two the second PUT is the second waiter"
            );
        }
        // A further placement that finds no run meets the same cap.
        let further = refused && placed == 0;
        if further {
            let again = request(0, 1);
            let serial = scene.begin(0, again, 12);
            let before = scene.owner.put_report();
            let header = scene.frame(0, Kind::PutPrepare, again, 12, three_extents(serial));
            scene.inject(0, &header);
            scene.polls(1);
            let errors: Vec<_> = scene.replies(0).iter().filter_map(error).collect();
            assert_eq!(
                errors,
                [Status::StoragePressure],
                "a further placement is refused at the cap"
            );
            let report = scene.owner.put_report();
            assert_eq!(
                (report.run_wait_refused, report.failed_other),
                (before.run_wait_refused + 1, before.failed_other + 1),
                "the further refusal counts once: {report:?}"
            );
            assert_eq!(
                (run_waiters(&scene), escrow(&scene), scene.live()),
                (1, charge, 1),
                "the waiter count, the escrow and the live PUTs are the waiter's"
            );
        }
        let cancelled = scene.frame(1, Kind::PutCancel, waiter, 10, cancel(waiting));
        scene.inject(1, &cancelled);
        if !refused {
            let cancelled = scene.frame(0, Kind::PutCancel, at, 11, cancel(serial));
            scene.inject(0, &cancelled);
        }
        scene.polls(20);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Cancelled], "{cap} {placed}");
        if !refused {
            let errors: Vec<_> = scene.replies(0).iter().filter_map(error).collect();
            assert_eq!(
                errors,
                [Status::Cancelled],
                "the second waiter ends Cancelled"
            );
        }
        assert_eq!(
            (scene.live(), escrow(&scene), run_waiters(&scene)),
            (0, 0, 0),
            "{cap} {placed}"
        );
        assert_eq!(
            free_units(scene.storage),
            free,
            "{cap} {placed}: every extent returned"
        );
        scene.begin(0, request(1, 2), 13);
        scene.begin(1, request(1, 2), 14);
        drop(pins);
    });
}

/// With the one waiter `W = 1` admits, a second three-extent PUT whose
/// placement finds no run is refused `StoragePressure` in that poll, at its
/// PREPARE when it placed nothing and on the progress turn after placing one
/// extent. The PUT ERROR is the one frame that poll sends its peer. The
/// refusal counts once in `run_wait_refused` and in `failed_other`, nowhere
/// in `reserve_refused`, its parts, `reserve_refused_bootstrapping` or
/// `run_waits`, sets no run-wait wake, and leaves the waiter count, the
/// waiter's escrow and one live PUT; the waiter draws no reply. A further
/// PUT whose PREPARE finds no run is refused the same way. Once the waiter
/// ends, service returns every placed extent and both fill records take new
/// BEGINs.
#[test]
fn a_placement_at_the_cap_ends_its_put_in_its_turn_holding_nothing() {
    for placed in [0, 1] {
        placement_beside_a_waiter(1, placed);
    }
}

/// The sibling without the cap's refusal: the same steps under `W = 2`
/// admit the second PUT as the second waiter. Its registration wakes, no
/// PUT ERROR leaves, and neither `run_wait_refused`, `failed_other` nor a
/// reservation refusal counts. Both waiters end `Cancelled` and return what
/// they held.
#[test]
fn under_a_cap_of_two_the_second_put_waits_and_nothing_is_refused() {
    placement_beside_a_waiter(2, 0);
}

/// Under `W = 1` the lone waiter's repeat no-run refusals leave the count at
/// one and never meet the cap. Its first progressing placement lowers the
/// count to zero, and its next no-run refusal raises it to one again as a
/// new registration.
#[test]
fn a_lone_waiter_at_the_cap_retries_and_registers_again_after_progress() {
    run_wait_scene(fragmentable_storage(), capped(1), |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        for poll in 1..=5 {
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    report.run_waiters,
                    report.run_waits,
                    report.run_wait_refused
                ),
                (1, 1 + poll, 0),
                "{report:?}"
            );
            assert!(!scene.owner.run_wait_woke(), "a repeat sets no wake");
        }
        pins.remove(0).cancel().unwrap();
        scene.polls(1);
        assert_eq!(
            scene.owner.put_report().run_waiters,
            0,
            "the placement progressed"
        );
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (report.run_waiters, report.run_wait_refused),
            (1, 0),
            "{report:?}"
        );
        assert!(scene.owner.run_wait_woke(), "the second registration wakes");
        assert!(scene.replies(1).is_empty());
        drop(pins);
    });
}

#[test]
fn a_waiter_counts_one_run_wait_per_poll_beside_other_progress_and_alone() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = settled_holes(&mut scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(2);
        let upload = request(1, 1);
        let serial = scene.begin(0, upload, 11);
        let header = scene.frame(0, Kind::PutPrepare, upload, 11, prepare(serial, 0, 60_000));
        scene.inject(0, &header);
        scene.polls(2);
        let kinds: Vec<_> = scene.replies(0).iter().map(|reply| reply.kind).collect();
        assert_eq!(
            kinds,
            [Kind::PutReady],
            "the PREPARE beside the waiter claims in its second poll, and the header write is outstanding"
        );
        let before = scene.owner.put_report().run_waits;
        take_progress_visits();
        take_proven_run_waits();
        scene.polls(5);
        assert_eq!(
            (
                take_progress_visits(),
                scene.owner.put_report().run_waits - before,
                take_proven_run_waits()
            ),
            (6, 5, 5),
            "the first poll visits both PUTs and each later one the waiter alone, and each counts its proven run wait"
        );
        for _ in 0..10 {
            scene.turns(1);
            if scene.live() == 1 {
                break;
            }
        }
        let kinds: Vec<_> = scene.replies(0).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutResult], "the other PUT published");
        assert_eq!(scene.live(), 1);
        let before = scene.owner.put_report().run_waits;
        take_progress_visits();
        take_proven_run_waits();
        scene.polls(5);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                take_progress_visits(),
                report.run_waits - before,
                take_proven_run_waits()
            ),
            (5, 5, 5),
            "the lone waiter is visited and counted once per poll"
        );
        assert_eq!((report.run_waiters, report.place_waits), (1, 0));
        assert!(scene.replies(1).is_empty());
        drop(pins);
    });
}

#[test]
fn a_run_that_holds_one_waiters_extent_ends_that_wait_and_leaves_the_longer_one() {
    for long_ends_first in [false, true] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            for pin in settled_holes(&mut scene) {
                pin.cancel().unwrap();
            }
            let direct = |units: usize| claim(scene.storage, units).unwrap();
            let first = direct(62);
            let mut held = vec![direct(1)];
            let gap = direct(50);
            held.push(direct(1));
            let mut cut = Vec::new();
            for _ in 0..6 {
                cut.push(direct(40));
                held.push(direct(1));
            }
            while scene
                .storage
                .pool_report()
                .unwrap()
                .ledger
                .unwrap()
                .raw
                .free
                / crate::storage::IO_UNIT
                > 41
            {
                held.push(direct(40));
            }
            first.cancel().unwrap();
            for hole in cut {
                hole.cancel().unwrap();
            }
            let short = request(1, 1);
            let serial = scene.begin(1, short, 10);
            let header = scene.frame(1, Kind::PutPrepare, short, 10, |header| {
                three_extents(serial)(header);
                header.metadata_len = 253_952 + 44 * crate::storage::IO_UNIT as u32;
                header.total = u64::from(header.metadata_len + header.body_len);
                header.count = FragmentGeometry::fragments(header.total) as u32;
            });
            scene.inject(1, &header);
            scene.polls(3);
            let long = request(1, 1);
            let long_serial = scene.begin(0, long, 11);
            let header = scene.frame(0, Kind::PutPrepare, long, 11, three_extents(long_serial));
            scene.inject(0, &header);
            scene.polls(3);
            let report = scene.owner.put_report();
            assert_eq!(
                (report.run_waiters, report.place_waits),
                (2, 1),
                "both wait, the shorter one after placing its first extent: {report:?}"
            );
            let proven = |scene: &mut Scene<'_, '_>, polls: u64| {
                let before = scene.owner.put_report().run_waits;
                take_progress_visits();
                take_proven_run_waits();
                scene.polls(polls);
                (
                    take_progress_visits(),
                    scene.owner.put_report().run_waits - before,
                    take_proven_run_waits(),
                )
            };
            assert_eq!(proven(&mut scene, 3), (6, 6, 6), "both waits are proven");
            if long_ends_first {
                let end = scene.frame(0, Kind::PutCancel, long, 11, cancel(long_serial));
                scene.inject(0, &end);
                scene.polls(1);
                let errors: Vec<_> = scene.replies(0).iter().filter_map(error).collect();
                assert_eq!(errors, [Status::Cancelled]);
                assert_eq!(
                    proven(&mut scene, 3),
                    (3, 3, 3),
                    "the shorter wait keeps the floor and stays proven"
                );
                drop(held);
                return;
            }
            gap.cancel().unwrap();
            scene.polls(1);
            assert_eq!(
                scene.owner.put_report().run_waiters,
                1,
                "the shorter extent placed"
            );
            scene.polls(2);
            let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
            assert_eq!(kinds, [Kind::PutReady]);
            assert!(scene.replies(0).is_empty(), "the longer extent still waits");
            assert_eq!(scene.owner.put_report().run_waiters, 1);
            let (_, waits, proofs) = proven(&mut scene, 3);
            assert_eq!(
                (waits, proofs),
                (3, 3),
                "the floor rose to the longer extent, whose waits are proven again"
            );
            for pin in held {
                pin.cancel().unwrap();
            }
            scene.polls(3);
            let kinds: Vec<_> = scene.replies(0).iter().map(|reply| reply.kind).collect();
            assert_eq!(kinds, [Kind::PutReady], "the longer extent placed");
            assert_eq!(scene.owner.put_report().run_waiters, 0);
        });
    }
}

/// Two placements wait for a run and nothing else waits. Each pass counts both waits from the run bound, and the admission order holds the same two slots in the same order after the passes.
#[test]
fn passes_over_marked_waiters_alone_count_each_waiter_and_keep_the_admission_order() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = settled_holes(&mut scene);
        for (peer, name) in [(1, 10), (0, 11)] {
            let at = request(1, 1);
            let serial = scene.begin(peer, at, name);
            let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
            scene.inject(peer, &header);
            scene.polls(1);
        }
        scene.polls(1);
        let order = scene.owner.put_admission_order();
        assert_eq!(order.len(), 2, "{order:?}");
        take_proven_run_waits();
        scene.polls(4);
        assert_eq!(take_proven_run_waits(), 8, "every pass is proven");
        assert_eq!(scene.owner.put_admission_order(), order);
        drop(pins);
    });
}

#[test]
fn a_run_an_earlier_put_returns_in_the_pass_ends_a_marked_wait_in_that_poll() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        for pin in settled_holes(&mut scene) {
            pin.cancel().unwrap();
        }
        let direct = |units: usize| claim(scene.storage, units).unwrap();
        let run = direct(62);
        let mut held = vec![direct(1)];
        let mut cut = Vec::new();
        for _ in 0..6 {
            cut.push(direct(40));
            held.push(direct(1));
        }
        while scene
            .storage
            .pool_report()
            .unwrap()
            .ledger
            .unwrap()
            .raw
            .free
            / crate::storage::IO_UNIT
            > 41
        {
            held.push(direct(40));
        }
        run.cancel().unwrap();
        for hole in cut {
            hole.cancel().unwrap();
        }
        let upload = request(1, 1);
        let begin = scene.frame(0, Kind::PutBegin, upload, 11, |header| {
            header.remaining_ms = 5
        });
        let serial = scene.one(0, &begin).allocation;
        let header = scene.frame(0, Kind::PutPrepare, upload, 11, |header| {
            prepare(serial, 1, 60_000)(header);
            header.metadata_len = 200_000;
            header.total = u64::from(header.metadata_len + header.body_len);
            header.count = FragmentGeometry::fragments(header.total) as u32;
        });
        assert_eq!(scene.one(0, &header).kind, Kind::PutReady);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(2);
        take_proven_run_waits();
        scene.polls(1);
        assert_eq!(
            (
                scene.owner.put_report().run_waiters,
                take_proven_run_waits()
            ),
            (1, 1),
            "the waiter is marked while the upload holds the long run"
        );
        for _ in 0..200 {
            scene.polls(1);
            if scene.replies(0).iter().any(|reply| error(reply).is_some()) {
                assert_eq!(
                    scene.owner.put_report().run_waiters,
                    0,
                    "the waiter placed in the poll the upload ended"
                );
                drop(held);
                return;
            }
        }
        panic!("the upload never reached its deadline");
    });
}

#[test]
fn a_cancelled_waiter_with_nothing_placed_holds_no_slot_or_escrow_after_its_poll() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let pins = settled_holes(&mut scene);
        let free_slots = |scene: &Scene<'_, '_>| scene.storage.domain_report().unwrap().free_slots;
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let idle = free_slots(&scene);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(2);
        assert_eq!(scene.owner.put_report().run_waiters, 1);
        assert_eq!(free_slots(&scene), idle - 1, "the promise holds a slot");
        let end = scene.frame(1, Kind::PutCancel, at, 10, cancel(serial));
        scene.inject(1, &end);
        scene.polls(1);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Cancelled]);
        assert_eq!((free_slots(&scene), escrow(&scene)), (idle, 0));
        drop(pins);
    });
}

/// How a waiting PUT leaves `Placing`.
#[derive(Debug, Clone, Copy)]
enum Exit {
    Deadline,
    Cancel,
    SessionEnd,
    Close,
}

/// A PUT that placed one extent and then waits leaves the waiter count once
/// at its deadline, a CANCEL, its session's end or the owner's close, and
/// service returns its placed extent and block: the free units come back to
/// their level before its PREPARE, with the escrow at zero.
#[test]
fn every_exit_of_a_waiter_that_placed_an_extent_returns_what_it_placed() {
    for exit in [Exit::Deadline, Exit::Cancel, Exit::SessionEnd, Exit::Close] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let mut pins = settled_holes(&mut scene);
            pins.remove(0).cancel().unwrap();
            let free = free_units(scene.storage);
            let at = request(1, 1);
            let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| header.remaining_ms = 5);
            let serial = scene.one(1, &begin).allocation;
            let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            scene.inject(1, &header);
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (report.place_waits, report.run_waiters),
                (1, 1),
                "{exit:?}: {report:?}"
            );
            assert!(
                free_units(scene.storage) < free,
                "{exit:?}: an extent is placed"
            );
            take_proven_run_waits();
            scene.polls(2);
            assert_eq!(
                take_proven_run_waits(),
                1,
                "{exit:?}: the waiter is marked before it ends"
            );
            match exit {
                Exit::Deadline => {
                    for _ in 0..100 {
                        if scene.live() == 0 {
                            break;
                        }
                        scene.polls(1);
                    }
                }
                Exit::Cancel => {
                    let cancel = scene.frame(1, Kind::PutCancel, at, 10, cancel(serial));
                    scene.inject(1, &cancel);
                    scene.polls(1);
                }
                Exit::SessionEnd => scene.reopen(1),
                Exit::Close => {
                    let _ = scene.owner.close(scene.turn * 100);
                    scene.polls(1);
                }
            }
            let report = scene.owner.put_report();
            let deadline = u64::from(matches!(exit, Exit::Deadline));
            assert_eq!(
                (
                    scene.live(),
                    report.run_waiters,
                    report.reserve_refused,
                    report.run_wait_refused,
                    report.failed_other,
                    report.failed_timed_out,
                    report.cancelled
                ),
                (
                    0,
                    0,
                    deadline,
                    0,
                    deadline,
                    0,
                    u64::from(matches!(exit, Exit::Cancel))
                ),
                "{exit:?}: only the deadline tallies a refusal: {report:?}"
            );
            scene.polls(20);
            assert_eq!(escrow(&scene), 0, "{exit:?}");
            assert_eq!(free_units(scene.storage), free, "{exit:?}");
            drop(pins);
        });
    }
}

#[test]
fn waiters_ending_in_one_turn_clear_their_marks_without_reading_marked_records() {
    for exit in [Exit::Deadline, Exit::Close] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let pins = pin_holes(scene.storage, 8);
            let at = request(1, 1);
            let waiters = [(0, 10), (1, 11)];
            for (peer, name) in waiters {
                let begin = scene.frame(peer, Kind::PutBegin, at, name, |header| {
                    header.remaining_ms = 5
                });
                scene.inject(peer, &begin);
            }
            scene.turns(4);
            for (peer, name) in waiters {
                let authority = scene.replies(peer);
                assert_eq!(authority.len(), 1, "{exit:?}: {authority:?}");
                let serial = authority[0].allocation;
                let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
                scene.inject(peer, &header);
            }
            scene.polls(2);
            take_proven_run_waits();
            scene.polls(1);
            assert_eq!(
                (
                    scene.owner.put_report().run_waiters,
                    take_proven_run_waits()
                ),
                (2, 2),
                "{exit:?}: both waiters are marked"
            );
            take_floor_reads();
            match exit {
                Exit::Deadline => {
                    for _ in 0..100 {
                        scene.polls(1);
                        if scene.live() < 2 {
                            break;
                        }
                    }
                    assert_eq!(scene.live(), 0, "{exit:?}: one tick ends both waiters");
                }
                Exit::Close => {
                    let _ = scene.owner.close(scene.turn * 100);
                    scene.polls(1);
                }
                Exit::Cancel | Exit::SessionEnd => unreachable!("the scene ends both at once"),
            }
            scene.polls(1);
            assert_eq!(
                (scene.live(), scene.owner.put_report().run_waiters),
                (0, 0),
                "{exit:?}"
            );
            assert_eq!(take_floor_reads(), 0, "{exit:?}: no mark is left to read");
            drop(pins);
        });
    }
}

/// A fill occupies its shard's only fill record, leaving the other shard's record available for a concurrent fill.
fn two_shard_storage() -> Storage<TestPlatform> {
    crate::storage::owner_fixture::two_shard_sequence_storage(
        THREE_EXTENT_LENGTHS.0 as usize,
        RUN_WAIT_SHAPE,
        (PUTS, 1),
    )
}

/// Key names from 10 on whose keys route to `shard` of `storage`.
fn names_in(storage: &Storage<TestPlatform>, shard: usize) -> impl Iterator<Item = u8> + '_ {
    (10..=u8::MAX).filter(move |&name| storage.route(&key(name)).unwrap().shard().0 == shard)
}

/// `body` takes a scene over [`two_shard_storage`] that holds one live fill
/// in each shard, both under one serial, after the owner validated fragment
/// 0 of each with its validation record on, and each fill's key name and
/// serial, in shard order.
pub(super) fn scene_with_one_serial_in_two_shards(
    body: impl FnOnce(Scene<'_, '_>, [(u8, u64); 2]),
) {
    scene_over(two_shard_storage(), OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT_LEN as usize, 21);
        let mut names = [0, 1].map(|shard| names_in(scene.storage, shard));
        let mut generation = 0;
        let mut ready = |scene: &mut Scene<'_, '_>, peer: usize| {
            generation += 1;
            let (at, name) = (request(1, generation), names[peer].next().unwrap());
            let serial = scene.begin(peer, at, name);
            let prepared = prepare(serial, object.len() as u32, 60_000);
            let header = scene.frame(peer, Kind::PutPrepare, at, name, prepared);
            assert_eq!(scene.one(peer, &header).kind, Kind::PutReady);
            (at, name, serial)
        };
        let send = |scene: &mut Scene<'_, '_>, peer: usize, (at, name, serial)| {
            let (header, body) = scene.fragment_from(peer, at, serial, name, &object, 0);
            scene.inject_edited(peer, &header, &body, |_| {});
        };
        let mut fills = [ready(&mut scene, 0), ready(&mut scene, 1)];
        for _ in 0..4 {
            if fills[0].2 == fills[1].2 {
                break;
            }
            let behind = usize::from(fills[1].2 < fills[0].2);
            send(&mut scene, behind, fills[behind]);
            scene.turns(OWNER.serve.linger_us / 100 + 8);
            let published = scene.replies(behind);
            assert_eq!(
                published.last().map(|reply| reply.kind),
                Some(Kind::PutResult)
            );
            fills[behind] = ready(&mut scene, behind);
        }
        assert_eq!(
            fills[0].2, fills[1].2,
            "the shard behind published fills until both issued one serial"
        );
        scene.owner.track_put_validation();
        for (peer, &fill) in fills.iter().enumerate() {
            send(&mut scene, peer, fill);
            scene.polls(1);
        }
        body(scene, fills.map(|(_, name, serial)| (name, serial)));
    });
}

/// Fill serials are shard-local; validation records distinguish fills with
/// equal serials by key.
#[test]
fn validations_under_one_serial_in_two_shards_name_their_own_keys() {
    scene_with_one_serial_in_two_shards(|scene, fills| {
        let (validations, overflow) = scene.owner.put_validated();
        assert!(!overflow);
        let named: Vec<_> = validations
            .iter()
            .map(|v| (v.key, v.serial, v.index, v.base))
            .collect();
        assert_eq!(named, fills.map(|(name, serial)| (key(name), serial, 0, 1)));
    });
}

/// On the two-shard fixture, with `request_slots` equal to `puts` plus
/// `get_reserve` and both PUT slots held by waiters, one in each shard, a
/// GET takes a reserved slot and receives its lookup's answer, `Missing`
/// once maintenance evicted the published object, and a third BEGIN refuses
/// `RequestPressure` at the `puts` cap.
#[test]
fn waiters_in_every_put_slot_leave_the_get_reserve_to_gets() {
    let config = OwnerConfig {
        get_reserve: 2,
        ..OWNER
    };
    assert_eq!(config.request_slots, config.put.puts + config.get_reserve);
    run_wait_scene(two_shard_storage(), config, |mut scene| {
        let pins = settled_holes(&mut scene);
        let names = [0, 1].map(|shard| names_in(scene.storage, shard).next().unwrap());
        for (peer, name) in [(0, names[0]), (1, names[1])] {
            let at = request(1, 1);
            let serial = scene.begin(peer, at, name);
            let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
            scene.inject(peer, &header);
            scene.polls(1);
        }
        assert_eq!(scene.owner.put_report().run_waiters, 2);
        assert_eq!(scene.live(), 2);
        let get = scene.get(0, request(0, 1), 1);
        scene.inject(0, &get);
        scene.polls(2);
        let replies: Vec<_> = scene
            .sent(0)
            .iter()
            .filter(|header| header.request == request(0, 1))
            .map(|header| (header.kind, Status::from_wire(header.status)))
            .collect();
        assert_eq!(
            replies,
            [(Kind::Error, Some(Status::Missing))],
            "the GET's lookup answers"
        );
        assert_eq!(scene.owner.serve_report().refused_pressure.table, 0);
        let name = names_in(scene.storage, 0).nth(1).unwrap();
        let third = scene.frame(1, Kind::PutBegin, request(0, 1), name, |_| {});
        assert_eq!(error(&scene.one(1, &third)), Some(Status::RequestPressure));
        let report = scene.owner.put_report();
        assert_eq!(
            (report.refused_global_cap, report.run_waiters),
            (1, 2),
            "{report:?}"
        );
        drop(pins);
    });
}

/// On the two-shard fixture, with the waiter holding its shard's one fill
/// record, a BEGIN whose key routes to that shard refuses `StoragePressure`
/// for `FillSlotsFull`, counted once in `refused_fill_slots`, while a BEGIN
/// whose key routes to the other shard takes that shard's free record.
#[test]
fn a_waiter_holding_its_shards_record_refuses_a_begin_there_and_not_in_the_other_shard() {
    run_wait_scene(two_shard_storage(), OWNER, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let mut held = names_in(scene.storage, 0);
        let (waiter, blocked) = (held.next().unwrap(), held.next().unwrap());
        let open = names_in(scene.storage, 1).next().unwrap();
        let at = request(1, 1);
        let serial = scene.begin(1, at, waiter);
        let header = scene.frame(1, Kind::PutPrepare, at, waiter, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(scene.owner.put_report().run_waiters, 1);
        let refused = scene.frame(0, Kind::PutBegin, request(1, 1), blocked, |_| {});
        assert_eq!(
            error(&scene.one(0, &refused)),
            Some(Status::StoragePressure)
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.refused_fill_slots,
                report.reserve_refused,
                scene.live()
            ),
            (1, 0, 1),
            "{report:?}"
        );
        scene.begin(0, request(0, 1), open);
        assert_eq!(scene.live(), 2);
        assert_eq!(scene.owner.put_report().refused_fill_slots, 1);
        drop(pins);
    });
}

/// Two PREPAREs that find no run in one poll under `W = 1` meet the count
/// as each one's placement leaves it: the first registers, and the second
/// is refused at the cap in that poll.
#[test]
fn two_placements_in_one_poll_admit_one_waiter_under_a_cap_of_one() {
    run_wait_scene(fragmentable_storage(), capped(1), |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serials =
            [(0, 10), (1, 11)].map(|(peer, name)| (peer, name, scene.begin(peer, at, name)));
        for (peer, name, serial) in serials {
            let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
            scene.inject(peer, &header);
        }
        scene.polls(1);
        let errors: Vec<_> = [0, 1]
            .into_iter()
            .flat_map(|peer| scene.replies(peer))
            .filter_map(|reply| error(&reply))
            .collect();
        assert_eq!(errors, [Status::StoragePressure]);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.run_waiters,
                report.run_wait_refused,
                report.run_waits
            ),
            (1, 1, 1),
            "{report:?}"
        );
        assert_eq!(scene.live(), 1);
        assert!(scene.owner.run_wait_woke());
        drop(pins);
    });
}

/// A builder promised outside the owner that waits for a run sets its own
/// waiting flag and leaves the PUT core's count at zero. Under `W = 1` the
/// owner then admits its own first waiter: the core counts one beside the
/// outside waiter, and no PUT is refused at the cap.
#[test]
fn the_put_cores_count_decides_the_cap_beside_a_waiter_outside_the_owner() {
    scene_over(
        fragmentable_storage(),
        capped(1),
        &PRINCIPALS,
        |mut scene| {
            let pins = pin_holes(scene.storage, 8);
            let (metadata_len, body_len) = THREE_EXTENT_LENGTHS;
            let mut outside = scene
                .storage
                .promise(
                    Some(metadata_len as usize),
                    Some(body_len as usize),
                    &mut WorkBudget::new(1 << 16),
                )
                .unwrap();
            assert_eq!(
                outside.place(&mut WorkBudget::new(1 << 16)).err(),
                Some(crate::storage::PromiseError::Reserve(
                    crate::storage::ReserveError::PayloadFull
                ))
            );
            assert!(outside.waiting());
            assert_eq!(
                run_waiters(&scene),
                0,
                "the outside builder is not the core's"
            );
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
            let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            scene.inject(1, &header);
            scene.polls(1);
            assert!(scene.replies(1).is_empty(), "the PREPARE waits");
            let report = scene.owner.put_report();
            assert_eq!(
                (report.run_waiters, report.run_wait_refused),
                (1, 0),
                "{report:?}"
            );
            assert_eq!(run_waiters(&scene), 1);
            assert!(outside.waiting(), "the outside builder still waits");
            outside.cancel();
            drop(pins);
        },
    );
}

/// Under `W = 2` two waiters count two. A CANCEL of one lowers the count to
/// one and leaves the other counted; a returned pin instead lets one waiter
/// place an extent, and that progressing placement lowers the count from
/// two to one in its poll while the other waiter stays counted. An owner
/// close ends both waiters in one turn, the count reaching zero with no
/// refusal or failure tallied.
#[test]
fn waiters_leaving_the_wait_lower_the_count_once_each() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Leave {
        Cancel,
        Progress,
        Close,
    }
    for leave in [Leave::Cancel, Leave::Progress, Leave::Close] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let mut pins = pin_holes(scene.storage, 8);
            let at = request(1, 1);
            let serials =
                [(0, 10), (1, 11)].map(|(peer, name)| (peer, name, scene.begin(peer, at, name)));
            for (peer, name, serial) in serials {
                let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
                scene.inject(peer, &header);
            }
            scene.polls(1);
            assert_eq!(scene.owner.put_report().run_waiters, 2, "{leave:?}");
            let before = scene.owner.put_report();
            match leave {
                Leave::Cancel => {
                    let (peer, name, serial) = serials[0];
                    let cancel = scene.frame(peer, Kind::PutCancel, at, name, cancel(serial));
                    scene.inject(peer, &cancel);
                }
                Leave::Progress => pins.remove(0).cancel().unwrap(),
                Leave::Close => {
                    let _ = scene.owner.close(scene.turn * 100);
                }
            }
            scene.polls(1);
            let report = scene.owner.put_report();
            let (waiters, live) = match leave {
                Leave::Cancel => (1, 1),
                Leave::Progress => (1, 2),
                Leave::Close => (0, 0),
            };
            assert_eq!(
                (report.run_waiters, scene.live()),
                (waiters, live),
                "{leave:?}: {report:?}"
            );
            assert_eq!(
                (
                    report.run_wait_refused,
                    report.reserve_refused,
                    report.failed_other,
                    report.failed_timed_out
                ),
                (
                    0,
                    before.reserve_refused,
                    before.failed_other,
                    before.failed_timed_out
                ),
                "{leave:?}: {report:?}"
            );
            drop(pins);
        });
    }
}

/// A returned pin raises the run bound over a waiter's next extent, so its
/// retry tries the pool gate. With the gate held the retry counts one place
/// wait, the builder keeps waiting, and both waiter counts, the escrow,
/// the refusal tallies and the replies stay unchanged. Once the gate is
/// free, the next retry places an extent and both counts fall to zero.
#[test]
fn a_waiters_retry_at_a_busy_pool_gate_keeps_it_counted() {
    run_wait_scene(fragmentable_storage(), capped(1), |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(scene.owner.put_report().run_waiters, 1);
        let charge = escrow(&scene);
        pins.remove(0).cancel().unwrap();
        let before = scene.owner.put_report();
        let storage = scene.storage;
        crate::storage::owner_fixture::with_pool_held(storage, || scene.polls(1));
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.run_waiters,
                report.run_waits,
                report.place_waits,
                report.run_wait_refused,
                report.failed_other
            ),
            (
                1,
                before.run_waits,
                before.place_waits + 1,
                0,
                before.failed_other
            ),
            "{report:?}"
        );
        assert_eq!(
            (report.reserve_refused, refusal_parts(&report)),
            (before.reserve_refused, refusal_parts(&before)),
            "{report:?}"
        );
        assert_eq!(run_waiters(&scene), 1);
        assert_eq!(escrow(&scene), charge);
        assert!(scene.replies(1).is_empty());
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                scene.live(),
                report.run_waiters,
                report.place_waits,
                report.run_wait_refused,
                report.failed_other
            ),
            (1, 0, before.place_waits + 2, 0, before.failed_other),
            "the free gate lets the retry place an extent: {report:?}"
        );
        assert_eq!(run_waiters(&scene), 0);
        drop(pins);
    });
}

/// A fencing of tenure 0 of the store-test shard with every page fenced over `store`.
pub(crate) fn fenced_coverage(
    store: &crate::storage::store::sim::Shared,
    session: &crate::storage::Session,
) -> (
    crate::storage::page_coverage::Fencing,
    crate::storage::store::Client<
        crate::storage::store::sim::Shared,
        crate::storage::store::sim::MemLog,
    >,
) {
    use crate::storage::page_coverage::{Fencing, Progress};
    use crate::storage::store_tests::{client, record_under};
    let mut client = client(store);
    let record = record_under(session);
    let mut fencing = Fencing::new(&record, session, 4).unwrap();
    for at in 0..record.pages.get() {
        assert!(
            (0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done)),
            "page {} fences",
            at
        );
    }
    (fencing, client)
}

/// Version 0 alone, the version a PUT BEGIN with a zero offset names.
fn version_zero() -> crate::storage::page_coverage::Interval {
    use crate::storage::CacheVersion;
    crate::storage::page_coverage::Interval::new(CacheVersion(0), CacheVersion(0)).unwrap()
}

/// A one-fragment upload of key `name` brought to `Ready`: the BEGIN, then the PREPARE whose header write is the
/// payload's first write.
pub(super) fn ready_named(scene: &mut Scene<'_, '_>, at: u64, name: u8, object: &[u8]) -> u64 {
    let begin = scene.frame(1, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = 10_000
    });
    let authority = scene.one(1, &begin);
    assert_eq!(
        (authority.kind, error(&authority)),
        (Kind::PutAuthority, None),
        "key {name}"
    );
    let serial = authority.allocation;
    let header = scene.frame(
        1,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, object.len() as u32, 60_000),
    );
    assert_eq!(scene.one(1, &header).kind, Kind::PutReady);
    serial
}

/// The publication outcome of key `name`'s ready upload once its one fragment arrives.
pub(super) fn finish_named(
    scene: &mut Scene<'_, '_>,
    at: u64,
    serial: u64,
    name: u8,
    object: &[u8],
) -> Option<Status> {
    let (header, body) = scene.fragment_from(1, at, serial, name, object, 0);
    let replies = scene.put_data(&header, &body);
    let last = replies.last().expect("the publication's reply");
    match last.kind {
        Kind::PutResult => None,
        _ => Some(error(last).expect("a PUT ERROR")),
    }
}

/// FILL admission checks `(k, v)` against the tenure's coverage twice. An acknowledged INVALIDATE and one whose
/// page write timed out each refuse the BEGIN before any payload write. Coverage that arrives between the payload
/// write and the index insert, with the attempt unrevoked, refuses the publication, and the key stays unmapped. A
/// FILL acknowledged at its insert keeps its result after a later INVALIDATE. The control plants a publication
/// that skips the insert recheck: the covered FILL is published and served.
#[test]
fn fill_coverage_checked_twice() {
    use crate::storage::store::sim::Arm;
    let zero = version_zero();
    for skip in [false, true] {
        scene(&PRINCIPALS, |mut scene| {
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            let mut budget = WorkBudget::new(1 << 12);
            let mut acknowledged = Vec::new();
            scene
                .owner
                .invalidate_interval(&key(5), zero, 4, &mut budget)
                .unwrap();
            scene
                .owner
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
            assert_eq!(acknowledged, [(key(5), zero)]);
            store.schedule(Arm::Timeout { commit: false });
            scene
                .owner
                .invalidate_interval(&key(6), zero, 4, &mut budget)
                .unwrap();
            scene
                .owner
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
            assert_eq!(
                acknowledged.len(),
                1,
                "the timed-out write acknowledges nothing"
            );
            let writes = scene.owner.volume_report().writes_submitted;
            for (slot, name) in [(1, 5), (0, 6)] {
                let begin = scene.frame(1, Kind::PutBegin, request(slot, 1), name, |header| {
                    header.remaining_ms = 10_000
                });
                assert_eq!(
                    error(&scene.one(1, &begin)),
                    Some(Status::Covered),
                    "key {name}"
                );
            }
            assert_eq!(
                scene.owner.volume_report().writes_submitted,
                writes,
                "no payload write"
            );
            let object = payload(100, 3);
            // Each refused BEGIN settled generation 1 of its wire slot, so the uploads take generation 2.
            let serial = ready_named(&mut scene, request(1, 2), 7, &object);
            scene.owner.coverage_mut().unwrap().hold((key(7), zero));
            super::put::SKIP_INSERT_RECHECK.with(|cell| cell.set(skip));
            let outcome = finish_named(&mut scene, request(1, 2), serial, 7, &object);
            super::put::SKIP_INSERT_RECHECK.with(|cell| cell.set(false));
            if skip {
                assert_eq!(
                    (outcome, scene.visible(7)),
                    (None, true),
                    "the control admits the covered FILL"
                );
                return;
            }
            assert_eq!((outcome, scene.visible(7)), (Some(Status::Covered), false));
            let serial = ready_named(&mut scene, request(0, 2), 8, &object);
            assert_eq!(
                finish_named(&mut scene, request(0, 2), serial, 8, &object),
                None
            );
            scene
                .owner
                .invalidate_interval(&key(8), zero, 4, &mut budget)
                .unwrap();
            let resent = scene.frame(
                1,
                Kind::PutPrepare,
                request(0, 2),
                8,
                prepare(serial, 100, 60_000),
            );
            assert_eq!(
                scene.one(1, &resent).kind,
                Kind::PutResult,
                "the acknowledged FILL stands"
            );
        });
    }
}

/// A store double that counts every request and, while `down` is set, answers each read unavailable and each write
/// with an unknown outcome that does not apply, as a partition from the store would.
#[derive(Clone)]
struct Partition {
    store: crate::storage::store::sim::Shared,
    down: Rc<std::cell::Cell<bool>>,
    calls: Rc<std::cell::Cell<usize>>,
}

impl crate::storage::store::Store for Partition {
    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }

    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.calls.set(self.calls.get() + 1);
        if self.down.get() {
            return Err(crate::storage::store::Unavailable);
        }
        self.store.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.calls.set(self.calls.get() + 1);
        if self.down.get() {
            return crate::storage::store::Outcome::Unknown;
        }
        self.store.write(key, write)
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// With the store double partitioned, an owner turn keeps serving: a hit returns the published bytes and a FILL
/// is acknowledged with its PUT RESULT while the double records no request, and an INVALIDATE's acknowledgment
/// waits until the partition heals and its page write commits.
#[test]
fn store_partition_hits_and_fills_continue() {
    use crate::storage::page_coverage::{Fencing, Progress};
    use crate::storage::store::sim::MemLog;
    use crate::storage::store_tests::{record_under, seeded_under};
    scene(&PRINCIPALS, |mut scene| {
        let partition = Partition {
            store: seeded_under(scene.owner.tenure()),
            down: Rc::new(std::cell::Cell::new(false)),
            calls: Rc::new(std::cell::Cell::new(0)),
        };
        let mut client =
            crate::storage::store::Client::open(partition.clone(), MemLog::default()).unwrap();
        let record = record_under(scene.owner.tenure());
        let mut fencing = Fencing::new(&record, scene.owner.tenure(), 4).unwrap();
        for at in 0..record.pages.get() {
            assert!(
                (0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done)),
                "page {} fences",
                at
            );
        }
        scene.owner.install_coverage(fencing).unwrap();
        let object = payload(100, 7);
        let serial = ready_named(&mut scene, request(1, 1), 5, &object);
        assert_eq!(
            finish_named(&mut scene, request(1, 1), serial, 5, &object),
            None
        );
        partition.down.set(true);
        let calls = partition.calls.get();
        assert_eq!(scene.fetch(5), object, "the hit serves the published bytes");
        let serial = ready_named(&mut scene, request(0, 1), 6, &object);
        assert_eq!(
            finish_named(&mut scene, request(0, 1), serial, 6, &object),
            None,
            "the FILL is acknowledged"
        );
        assert_eq!(scene.fetch(6), object);
        assert_eq!(
            partition.calls.get(),
            calls,
            "no hit or FILL acknowledgment called the store"
        );
        let mut budget = WorkBudget::new(1 << 12);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .invalidate_interval(&key(5), version_zero(), 4, &mut budget)
            .unwrap();
        for _ in 0..4 {
            scene
                .owner
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
        }
        assert!(
            acknowledged.is_empty(),
            "the INVALIDATE's acknowledgment waits for the store"
        );
        assert!(!scene.visible(5), "the INVALIDATE removed the key at once");
        partition.down.set(false);
        while acknowledged.is_empty() {
            scene
                .owner
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
        }
        assert_eq!(acknowledged, [(key(5), version_zero())]);
    });
}

/// The GET serving path, the PUT path and the storage's fill and lookup modules name no store module, store type,
/// store client or watermark log outside comments, and the owner
/// and the fencing hold no store client among their fields: the store reaches an INVALIDATE's page write only
/// through the client a caller lends `Owner::cover_pending`.
#[test]
fn serving_and_fill_paths_hold_no_store_client() {
    for (name, source) in [
        ("serve.rs", include_str!("serve.rs")),
        ("put.rs", include_str!("put.rs")),
        ("fill.rs", include_str!("../storage/fill.rs")),
        ("lookup.rs", include_str!("../storage/lookup.rs")),
    ] {
        let code: String = (source.lines())
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        for token in [
            "store::",
            "store,",
            "store}",
            "Store",
            "Client<",
            "WatermarkLog",
        ] {
            let named = code.match_indices(token).any(|(at, _)| {
                !code[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|before| before.is_alphanumeric() || before == '_')
            });
            assert!(!named, "{name} names `{token}`");
        }
    }
    for (name, source, opening) in [
        ("owner.rs", include_str!("owner.rs"), "pub struct Owner<"),
        (
            "coverage.rs",
            include_str!("../storage/cache/coverage.rs"),
            "pub struct Fencing {",
        ),
    ] {
        let at = source.find(opening).unwrap();
        let fields: String = (source[at..at + source[at..].find("\n}\n").unwrap()].lines())
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !fields.contains("Client") && !fields.contains("Store"),
            "{name}'s fields hold a store client"
        );
    }
}

impl Scene<'_, '_> {
    /// The frames of `kind` the owner sent toward `peer`, taken off the link undelivered.
    pub(super) fn sent_of(&mut self, peer: usize, kind: Kind) -> Vec<Header> {
        let crc = Crc32c::detect();
        let mut sent = Vec::new();
        self.nets[peer]
            .borrow_mut()
            .retain(0, |bytes| match parse(crc, bytes, false) {
                Ok(frame) if frame.header().kind == kind => {
                    sent.push(frame.header());
                    false
                }
                _ => true,
            });
        sent
    }
}

pub(super) fn versions(low: u64, high: u64) -> crate::storage::page_coverage::Interval {
    use crate::storage::CacheVersion;
    crate::storage::page_coverage::Interval::new(CacheVersion(low), CacheVersion(high)).unwrap()
}

/// Installs a fenced coverage over a fresh store and acknowledges INVALIDATE(`name`, `[low, high]`) on it.
fn covering(
    scene: &mut Scene<'_, '_>,
    name: u8,
    (low, high): (u64, u64),
) -> (
    crate::storage::store::sim::Shared,
    crate::storage::store::Client<
        crate::storage::store::sim::Shared,
        crate::storage::store::sim::MemLog,
    >,
) {
    let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
    let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
    scene.owner.install_coverage(fencing).unwrap();
    let mut budget = WorkBudget::new(1 << 12);
    scene
        .owner
        .invalidate_interval(&key(name), versions(low, high), 4, &mut budget)
        .unwrap();
    let mut acknowledged = Vec::new();
    scene
        .owner
        .cover_pending(&mut client, &mut acknowledged, 0)
        .unwrap();
    assert_eq!(acknowledged, [(key(name), versions(low, high))]);
    (store, client)
}

/// The owner's live requests, the BEGINs that acquired fill authority and the payload writes submitted.
pub(super) fn attempts(scene: &Scene<'_, '_>) -> (u32, u64, u64) {
    (
        scene.live(),
        scene.owner.put_report().begun,
        scene.owner.volume_report().writes_submitted,
    )
}

/// A BEGIN of key `name` that names `version` in its offset word.
pub(super) fn named_begin(scene: &mut Scene<'_, '_>, at: u64, name: u8, version: u64) -> Header {
    scene.frame(1, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = 10_000;
        header.offset = version;
    })
}

/// Under INVALIDATE(k, [5, 9]), whose interval excludes version 0: a BEGIN at version 0, which is judged by its key,
/// is refused for k and admitted for a key the coverage leaves untouched; a BEGIN of k is refused at version 6 and
/// admitted, published and served at version 4, and a BEGIN at version 6 of a key the coverage does not hold is
/// admitted; and a version 0 FILL of a key covered after its payload write is refused at the insert. An entry the
/// coverage holds with no page write refuses and admits the named version as the acknowledged one does. Each
/// refused BEGIN draws one PUT ERROR `Contended` and starts no attempt: the live requests, the BEGINs begun and the
/// payload writes submitted stay as they were.
#[test]
fn version_zero_and_named_version_fills_meet_coverage() {
    scene(&PRINCIPALS, |mut scene| {
        let _store = covering(&mut scene, 5, (5, 9));
        let before = attempts(&scene);
        let zero = scene.frame(1, Kind::PutBegin, request(0, 1), 5, |header| {
            header.remaining_ms = 10_000
        });
        assert_eq!(error(&scene.one(1, &zero)), Some(Status::Covered));
        assert_eq!(attempts(&scene), before, "version 0 starts no attempt");
        let object = payload(100, 9);
        let serial = ready_named(&mut scene, request(1, 1), 8, &object);
        scene
            .owner
            .coverage_mut()
            .unwrap()
            .hold((key(8), versions(5, 9)));
        let outcome = finish_named(&mut scene, request(1, 1), serial, 8, &object);
        assert_eq!((outcome, scene.visible(8)), (Some(Status::Covered), false));
    });
    for acknowledged in [true, false] {
        scene(&PRINCIPALS, |mut scene| {
            let _store = if acknowledged {
                covering(&mut scene, 5, (5, 9))
            } else {
                let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
                let (fencing, client) = fenced_coverage(&store, scene.owner.tenure());
                scene.owner.install_coverage(fencing).unwrap();
                (scene.owner.coverage_mut().unwrap()).hold((key(5), versions(5, 9)));
                (store, client)
            };
            let fencing = scene.owner.coverage_mut().unwrap();
            let admits = [(5, 6), (8, 6), (5, 0), (5, 4)].map(|(name, version)| {
                fencing.admits(&key(name), crate::storage::CacheVersion(version))
            });
            assert_eq!(
                admits,
                [false, true, false, true],
                "acknowledged {acknowledged}"
            );
            let before = attempts(&scene);
            let six = named_begin(&mut scene, request(0, 2), 5, 6);
            let refused = scene.send(1, &six);
            assert_eq!(
                refused.iter().map(error).collect::<Vec<_>>(),
                [Some(Status::Covered)],
                "acknowledged {acknowledged}"
            );
            assert_eq!(
                attempts(&scene),
                before,
                "acknowledged {acknowledged}: version 6 starts no attempt"
            );
            let other = named_begin(&mut scene, request(1, 1), 8, 6);
            let authority = scene.send(1, &other);
            assert_eq!(
                authority.iter().map(|reply| reply.kind).collect::<Vec<_>>(),
                [Kind::PutAuthority],
                "acknowledged {acknowledged}: a key the coverage does not hold"
            );
            assert_eq!(
                attempts(&scene),
                (before.0 + 1, before.1 + 1, before.2),
                "acknowledged {acknowledged}: the admitted BEGIN is one attempt"
            );
        });
    }
    scene(&PRINCIPALS, |mut scene| {
        let _store = covering(&mut scene, 5, (5, 9));
        let six = named_begin(&mut scene, request(0, 2), 5, 6);
        let refused = scene.send(1, &six);
        assert_eq!(
            refused.iter().map(error).collect::<Vec<_>>(),
            [Some(Status::Covered)]
        );
        let before = attempts(&scene);
        let four = named_begin(&mut scene, request(1, 1), 5, 4);
        let authority = scene.send(1, &four);
        assert_eq!(
            authority.iter().map(|reply| reply.kind).collect::<Vec<_>>(),
            [Kind::PutAuthority]
        );
        assert_eq!(
            attempts(&scene),
            (before.0 + 1, before.1 + 1, before.2),
            "version 4 of the covered key is one attempt"
        );
        let object = payload(100, 9);
        let serial = authority[0].allocation;
        let prepared = scene.frame(
            1,
            Kind::PutPrepare,
            request(1, 1),
            5,
            prepare(serial, 100, 60_000),
        );
        assert_eq!(scene.one(1, &prepared).kind, Kind::PutReady);
        assert_eq!(
            finish_named(&mut scene, request(1, 1), serial, 5, &object),
            None
        );
        assert_eq!(
            scene.fetch(5),
            object,
            "version 4 of the covered key serves"
        );
        let mut reader = scene.storage.register().unwrap();
        let lease = reader
            .lookup(&key(5), 4, &mut WorkBudget::new(1 << 16))
            .unwrap();
        let mut facts = Vec::new();
        scene.storage.slot_facts_into(&mut facts).unwrap();
        assert_eq!(
            facts[lease.id().slot_index()].version,
            4,
            "the stored version is the BEGIN's"
        );
        drop(lease);
        drop(reader);
        let begin = scene.frame(1, Kind::PutBegin, request(1, 2), 9, |header| {
            header.remaining_ms = 10_000;
            header.offset = 4;
        });
        let authority = scene.one(1, &begin);
        assert_eq!(authority.kind, Kind::PutAuthority);
        let prepared = scene.frame(
            1,
            Kind::PutPrepare,
            request(1, 2),
            9,
            prepare(authority.allocation, 100, 60_000),
        );
        assert_eq!(scene.one(1, &prepared).kind, Kind::PutReady);
        (scene.owner.coverage_mut().unwrap()).hold((key(9), versions(3, 5)));
        let outcome = finish_named(&mut scene, request(1, 2), authority.allocation, 9, &object);
        assert_eq!(
            (outcome, scene.visible(9)),
            (Some(Status::Covered), false),
            "a versioned FILL covered after its payload write is refused at the insert"
        );
    });
}

/// One client holds its two PUT places: one upload has the client's one large place and the other waits for it. A
/// third BEGIN that is refused leaves the upload that waits in its place: behind the end of the first it is granted
/// and published. The causes are a version that an INVALIDATE covers, the client's live GET under a backlog of one,
/// the wire slot of the first upload, a wire slot at its last generation, and a key that the first or the waiting
/// upload fills. On the wire slot of the upload that waits they are a generation that the slot refused already and the
/// last one. With none of them the BEGIN takes that place and draws its authority, also where the client's GET fills
/// its share of requests, on the wire slot of the upload that waits, and where the two uploads of another client leave
/// the shard no free fill record. Behind the end of the first it is granted, published and read.
///
/// One refusal ends the upload that waits: the shard of the BEGIN's key has no free fill record, and that upload holds
/// its own in the other shard, so its end frees none there. The first is published all the same.
#[test]
fn a_begin_that_is_refused_ends_no_upload_that_waits_and_an_admitted_one_draws_its_authority() {
    use super::put_turn_tests::{THREE, Upload, piece, ready};
    use crate::storage::{BeginError, CacheVersion};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Ahead {
        Nothing,
        /// The client's GET holds its last request under a backlog of this many.
        Get(u32),
        /// The third BEGIN's request was refused once, at a version that the INVALIDATE covers.
        Refused,
        /// Two uploads of the other client hold the last fill records.
        Crowd,
        /// No record is free in the shard of the third key, and the upload that waits has its own in the other shard.
        Elsewhere,
    }
    use Ahead::{Crowd, Elsewhere, Get, Nothing, Refused};
    let last = |slot| request(slot, crate::net::GENERATION_LIMIT);
    for (third, (third_key, version), ahead, refused) in [
        (request(2, 1), (8, 9), Nothing, Some(Status::Covered)),
        (
            request(2, 1),
            (8, 10),
            Get(1),
            Some(Status::RequestPressure),
        ),
        (
            request(0, 2),
            (8, 10),
            Nothing,
            Some(Status::RequestPressure),
        ),
        (last(2), (8, 10), Nothing, Some(Status::CounterExhausted)),
        (request(2, 1), (5, 10), Nothing, Some(Status::InProgress)),
        (request(2, 1), (6, 10), Nothing, Some(Status::InProgress)),
        (
            request(1, 2),
            (8, 10),
            Refused,
            Some(Status::RequestPressure),
        ),
        (last(1), (8, 10), Nothing, Some(Status::CounterExhausted)),
        (request(2, 1), (8, 10), Nothing, None),
        (request(2, 1), (8, 10), Get(2), None),
        (request(1, 2), (8, 10), Nothing, None),
        (request(2, 1), (8, 10), Crowd, None),
        (
            request(2, 1),
            (8, 10),
            Elsewhere,
            Some(Status::StoragePressure),
        ),
    ] {
        let case = format!("{third:#x}, {third_key} at {version}, {ahead:?}");
        let backlog = match ahead {
            Get(backlog) => Some(backlog),
            Nothing | Refused | Crowd | Elsewhere => None,
        };
        let config = OwnerConfig {
            caps: CAPS,
            put: PutConfig {
                small_puts: 2,
                peer_small_puts: 1,
                run_wait_us: 1_000_000,
                get_backlog: backlog.unwrap_or(1),
                ..THREE.put
            },
            ..THREE
        };
        let storage = match ahead {
            Elsewhere => {
                let (slots, records) = (RUN_WAIT_SHAPE, (config.put.puts, 2));
                crate::storage::owner_fixture::two_shard_sequence_storage(64, slots, records)
            }
            _ => lending_storage(6, 4, 4),
        };
        scene_roomy_over(storage, config, &PRINCIPALS, |mut scene| {
            let _store = covering(&mut scene, 8, (0, 9));
            let stored = scene.storage;
            let shard = stored.route(&key(third_key)).unwrap().shard().0;
            let name = match ahead {
                Elsewhere => names_in(stored, 1 - shard).next().unwrap(),
                _ => 6,
            };
            let at = request(1, 1);
            let objects = [51, 52].map(|seed| payload(45_000, seed));
            let (held, count) = ready(&mut scene, 1, request(0, 1), 5, &objects[0]);
            let begin = named_begin(&mut scene, at, name, 0);
            let serial = scene.one(1, &begin).allocation;
            let asks = |scene: &mut Scene<'_, '_>, (at, serial, name)| {
                let lengths = prepare(serial, objects[1].len() as u32, 60_000);
                let asks = scene.frame(1, Kind::PutPrepare, at, name, lengths);
                let answers = scene.send(1, &asks);
                answers.iter().map(|it| it.kind).collect::<Vec<_>>()
            };
            let waiting = (at, serial, name);
            assert_eq!(asks(&mut scene, waiting), [], "premise: the PREPARE waits");
            if backlog.is_some() {
                let get = scene.get(1, request(3, 1), 1);
                scene.inject(1, &get);
                scene.polls(1);
                let share = scene.owner.peer_census(PeerId(1)).active;
                assert_eq!(share, config.peer_requests, "premise: a full share");
            }
            if ahead == Refused {
                let covered = named_begin(&mut scene, third, third_key, 9);
                assert_eq!(error(&scene.one(1, &covered)), Some(Status::Covered));
            }
            if ahead == Crowd {
                scene.begin(0, request(2, 1), 1);
                scene.begin(0, request(3, 1), 2);
                let mut budget = WorkBudget::new(1 << 12);
                let full = stored.begin_fill(&key(9), CacheVersion(0), 1, &mut budget);
                assert_eq!(full.err(), Some(BeginError::FillSlotsFull), "premise");
            }
            let mut fills = Vec::new();
            if ahead == Elsewhere {
                let full = names_in(stored, shard).find_map(|name| {
                    let mut budget = WorkBudget::new(1 << 12);
                    let begun = stored.begin_fill(&key(name), CacheVersion(0), 1, &mut budget);
                    begun.map(|fill| fills.push(fill)).err()
                });
                assert_eq!(full, Some(BeginError::FillSlotsFull), "premise");
            }
            let begin = named_begin(&mut scene, third, third_key, version);
            scene.inject(1, &begin);
            scene.polls(2);
            let answers = scene.replies(1);
            let drawn: Vec<_> = (answers.iter())
                .map(|answer| (answer.kind, answer.request, error(answer)))
                .collect();
            let kind = refused.map_or(Kind::PutAuthority, |_| Kind::PutError);
            assert_eq!(drawn, [(kind, third, refused)], "{case}: {answers:?}");
            let next = match refused {
                None => Some((third, answers[0].allocation, third_key)),
                Some(_) => (ahead != Elsewhere).then_some(waiting),
            };
            let waits = scene.owner.put_report().class_waiters;
            assert_eq!(waits, u32::from(next == Some(waiting)), "{case}");
            let store = |scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8]| {
                for index in 0..count {
                    let (header, body) = piece(scene, upload, object, index);
                    scene.inject_edited(1, &header, &body, |_| {});
                    scene.turns(4);
                }
                scene.turns(8);
                scene.replies(1);
                [5, name].map(|name| scene.visible(name))
            };
            let seen = store(&mut scene, held, &objects[0]);
            assert_eq!(seen, [true, false], "{case}: the first publishes");
            if let Some((at, serial, name)) = next {
                assert_eq!(
                    asks(&mut scene, (at, serial, name)),
                    [Kind::PutReady],
                    "{case}"
                );
                let upload = Upload {
                    at,
                    serial,
                    name,
                    ..held
                };
                let seen = store(&mut scene, upload, &objects[1]);
                assert_eq!(seen, [true, waits == 1], "{case}: the one that waited");
                assert_eq!(scene.fetch(name), objects[1], "{case}: the next one");
            }
        });
    }
}

/// The PUT's fingerprint includes its version, so a BEGIN resent under the same request with a different version,
/// version 0 included, is refused as a conflicting request both while the PUT is live and from its retained outcome.
/// A BEGIN matching a current retained PUT outcome's fingerprint replays that outcome.
#[test]
fn a_put_begin_resent_with_another_version_conflicts() {
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let begin = |scene: &mut Scene<'_, '_>, version: u64| {
            scene.frame(1, Kind::PutBegin, at, 5, |header| {
                header.remaining_ms = 10_000;
                header.offset = version;
            })
        };
        let first = begin(&mut scene, 6);
        let serial = scene.send(1, &first)[0].allocation;
        for other in [7, 0] {
            let resent = begin(&mut scene, other);
            let replies = scene.send(1, &resent);
            assert_eq!(
                replies.iter().map(error).collect::<Vec<_>>(),
                [Some(Status::ConflictingRequest)],
                "version {other}"
            );
        }
        let same = begin(&mut scene, 6);
        assert_eq!(scene.send(1, &same)[0].kind, Kind::PutAuthority);
        let prepared = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 100, 60_000));
        assert_eq!(scene.one(1, &prepared).kind, Kind::PutReady);
        assert_eq!(
            finish_named(&mut scene, at, serial, 5, &payload(100, 4)),
            None
        );
        let changed = begin(&mut scene, 7);
        assert_eq!(
            scene
                .send(1, &changed)
                .iter()
                .map(error)
                .collect::<Vec<_>>(),
            [Some(Status::ConflictingRequest)],
            "the retained outcome refuses another version"
        );
        let repeated = begin(&mut scene, 6);
        assert_eq!(scene.send(1, &repeated)[0].kind, Kind::PutResult);
        let mut reader = scene.storage.register().unwrap();
        let lease = reader
            .lookup(&key(5), 4, &mut WorkBudget::new(1 << 16))
            .unwrap();
        let mut facts = Vec::new();
        scene.storage.slot_facts_into(&mut facts).unwrap();
        assert_eq!(facts[lease.id().slot_index()].version, 6);
    });
}

/// Held INVALIDATEs on two pages, interleaved: each page takes one write for its entries, and an entry is
/// acknowledged only by its own page's acknowledged write, so a timed-out page write acknowledges nothing until
/// the next call commits it. Over the wire, a resend of a pending INVALIDATE is held once and answered by one
/// INVALIDATED, and a timed-out page's entries receive INVALIDATED only after the page write commits.
#[test]
fn held_invalidates_commit_per_page() {
    use crate::storage::page_coverage::{decode_entries, page_of};
    use crate::storage::store::Key;
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::{page, record, shard};
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let on = |at: u16| (1..=u8::MAX).filter(move |&n| page_of(&key(n), pages) == at);
        let (zero, one): (Vec<u8>, Vec<u8>) = (on(0).take(2).collect(), on(1).take(1).collect());
        let mut budget = WorkBudget::new(1 << 12);
        for n in [zero[0], one[0], zero[1]] {
            scene
                .owner
                .invalidate_interval(&key(n), versions(1, 2), 4, &mut budget)
                .unwrap();
        }
        let commits = |at: u16| store.0.borrow().commit_count(&Key::Page(shard(), at));
        let before = (commits(0), commits(1));
        store.schedule(Arm::Pass);
        store.schedule(Arm::Timeout { commit: false });
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        acknowledged.sort_unstable();
        let mut first = vec![
            (key(zero[0]), versions(1, 2)),
            (key(zero[1]), versions(1, 2)),
        ];
        first.sort_unstable();
        assert_eq!(
            acknowledged, first,
            "page 0's write acknowledges page 0's entries"
        );
        assert_eq!((commits(0), commits(1)), (before.0 + 1, before.1));
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged[2..], [(key(one[0]), versions(1, 2))]);
        assert_eq!(commits(1), before.1 + 1);
        acknowledged.clear();
        let wire = |scene: &mut Scene<'_, '_>, at: u64, n: u8, version: u64| {
            let header = scene.frame(1, Kind::Invalidate, at, n, |header| {
                header.allocation = version;
                header.offset = version;
            });
            scene.inject(1, &header);
        };
        wire(&mut scene, request(1, 1), zero[0], 4);
        wire(&mut scene, request(1, 1), zero[0], 4);
        wire(&mut scene, request(2, 1), one[0], 6);
        scene.turns(4);
        store.schedule(Arm::Pass);
        store.schedule(Arm::Timeout { commit: false });
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(
            acknowledged,
            [(key(zero[0]), versions(4, 4))],
            "the resend is held once"
        );
        assert_eq!(commits(0), before.0 + 2);
        scene.turns(4);
        let sent = scene.sent_of(1, Kind::Invalidated);
        let answered: Vec<_> = sent
            .iter()
            .map(|reply| (reply.request, reply.key))
            .collect();
        assert_eq!(
            answered,
            [(request(1, 1), key(zero[0]))],
            "page 1's write timed out"
        );
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        let sent = scene.sent_of(1, Kind::Invalidated);
        let answered: Vec<_> = sent
            .iter()
            .map(|reply| (reply.request, reply.key))
            .collect();
        assert_eq!(answered, [(request(2, 1), key(one[0]))]);
        let held = decode_entries(&page(&store, 0).entries).unwrap();
        assert_eq!(
            held.iter()
                .filter(|entry| **entry == (key(zero[0]), versions(4, 4)))
                .count(),
            1
        );
    });
}

/// An owner holds at most `INVALIDATIONS` INVALIDATEs. At capacity, the owner returns `Contended` and preserves
/// coverage. Resending a held pair returns `Ok(None)`, with the removal run only for the first. A newer fence drops
/// every held INVALIDATE unacknowledged and withdraws serving authority. An unfenced owner refuses INVALIDATE
/// `Withdrawn`.
#[test]
fn held_invalidates_cap_and_clear_on_withdrawal() {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Fencing, Progress, Withdraw};
    use crate::storage::store_tests::client;
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(409_600));
    scene(&PRINCIPALS, |mut scene| {
        let mut budget = WorkBudget::new(1 << 12);
        assert_eq!(
            scene
                .owner
                .invalidate_interval(&key(1), versions(1, 1), 4, &mut budget)
                .err(),
            Some(crate::storage::InvalidateError::Withdrawn)
        );
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut tenure) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        for n in 0..super::owner::INVALIDATIONS as u16 {
            let mut budget = WorkBudget::new(1 << 12);
            scene
                .owner
                .invalidate_interval(&wide_key(n), versions(1, 1), 4, &mut budget)
                .unwrap();
        }
        let over = scene
            .owner
            .invalidate_interval(&key(200), versions(3, 3), 4, &mut budget);
        assert_eq!(over.err(), Some(crate::storage::InvalidateError::Contended));
        let report = scene.owner.report();
        assert_eq!(
            (report.invalidations_full, report.invalidations_unrecorded),
            (1, 0),
            "the owner counts the INVALIDATE refused at the full held list, apart from one its suffix refuses"
        );
        assert_eq!(
            scene
                .owner
                .invalidate_interval(&key(0), versions(1, 1), 4, &mut budget),
            Ok(None),
            "a resend of a held pair runs no removal"
        );
        let held = scene.owner.coverage_mut().unwrap();
        assert!(
            held.admits(&key(200), CacheVersion(3)),
            "the refused INVALIDATE leaves the coverage as it was"
        );
        let next = crate::storage::next_session();
        let record = crate::storage::store_tests::record_under(&next);
        let mut successor = Fencing::new(&record, &next, 4).unwrap();
        let mut other = client(&store);
        for at in 0..record.pages.get() {
            assert!(
                (0..8).any(|_| successor.fence(&mut other, at) == Ok(Progress::Done)),
                "page {} fences",
                at
            );
        }
        let mut acknowledged = Vec::new();
        let withdrawn = scene.owner.cover_pending(&mut tenure, &mut acknowledged, 0);
        assert!(
            matches!(withdrawn, Err(Withdraw::NewerFence { .. })),
            "{withdrawn:?}"
        );
        assert!(
            matches!(
                scene.owner.authority_report().withdrawal,
                Some(crate::failover::serving::Cause::NewerFence { .. })
            ),
            "{:?}",
            scene.owner.authority_report()
        );
        assert!(acknowledged.is_empty());
        assert_eq!(
            scene.owner.cover_pending(&mut tenure, &mut acknowledged, 0),
            Ok(()),
            "the queue is empty"
        );
        assert!(acknowledged.is_empty());
    });
}

/// A client PUT sends a BEGIN naming its cache version in the offset field, version 0 as well as a nonzero version.
#[test]
fn a_client_put_names_its_version_in_its_begin() {
    for version in [0, 4] {
        scene(&PRINCIPALS, |mut scene| {
            let now = scene.turn * 100;
            scene.clients[0]
                .put(
                    key(6),
                    crate::storage::CacheVersion(version),
                    now,
                    30_000_000,
                )
                .unwrap();
            scene.clients[0].poll(now);
            let bytes = scene.nets[0]
                .borrow()
                .peek(1)
                .expect("the BEGIN toward the owner");
            let sent = parse(Crc32c::detect(), &bytes, false).unwrap().header();
            assert_eq!((sent.kind, sent.offset), (Kind::PutBegin, version));
        });
    }
}

#[test]
fn invalidate_needs_the_put_grant_and_an_open_owner() {
    use crate::storage::CacheVersion;
    scene(&PRINCIPALS[1..], |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let object = payload(100, 2);
        let serial = ready_named(&mut scene, request(1, 1), 5, &object);
        assert_eq!(
            finish_named(&mut scene, request(1, 1), serial, 5, &object),
            None
        );
        let denied = scene.frame(0, Kind::Invalidate, request(2, 1), 5, |header| {
            header.allocation = 0;
            header.offset = 0;
        });
        scene.inject(0, &denied);
        scene.turns(4);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert!(
            acknowledged.is_empty() && scene.visible(5),
            "a peer outside the PUT grant removes nothing"
        );
        assert!(
            (scene.owner.coverage_mut().unwrap()).admits(&key(5), CacheVersion(0)),
            "and adds no coverage"
        );
        let granted = scene.frame(1, Kind::Invalidate, request(3, 1), 5, |header| {
            header.allocation = 0;
            header.offset = 0;
        });
        scene.inject(1, &granted);
        scene.turns(4);
        assert!(
            !scene.visible(5),
            "a granted peer's INVALIDATE removes the key"
        );
        scene.owner.close(scene.turn * 100);
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert!(
            acknowledged.is_empty(),
            "a closed owner acknowledges no held INVALIDATE"
        );
        assert_eq!(
            (scene.owner)
                .invalidate_interval(&key(6), versions(0, 0), 4, &mut WorkBudget::new(1 << 12))
                .err(),
            Some(crate::storage::InvalidateError::Closed),
            "a closed owner refuses a local INVALIDATE"
        );
    });
}

#[test]
fn a_failed_removal_holds_nothing() {
    use crate::storage::CacheVersion;
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let object = payload(100, 2);
        let serial = ready_named(&mut scene, request(1, 1), 5, &object);
        assert_eq!(
            finish_named(&mut scene, request(1, 1), serial, 5, &object),
            None
        );
        let refused =
            (scene.owner).invalidate_interval(&key(5), versions(3, 5), 4, &mut WorkBudget::new(0));
        assert_eq!(
            refused.err(),
            Some(crate::storage::InvalidateError::BudgetExhausted)
        );
        assert!(scene.visible(5), "the removal did not run");
        assert!(
            (scene.owner.coverage_mut().unwrap()).admits(&key(5), CacheVersion(4)),
            "the refused INVALIDATE adds no coverage"
        );
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert!(acknowledged.is_empty(), "nothing was queued");
        assert!(
            (scene.owner)
                .invalidate_interval(&key(5), versions(3, 5), 4, &mut WorkBudget::new(1 << 12))
                .unwrap()
                .is_some()
        );
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, [(key(5), versions(3, 5))]);
    });
}

#[test]
fn a_withdrawn_owner_writes_and_acknowledges_no_held_invalidate() {
    use crate::failover::serving::{Cause, Event};
    use crate::storage::page_coverage::page_of;
    use crate::storage::store::Key;
    use crate::storage::store_tests::{record, shard};
    for event in [Event::Withdraw(Cause::Planned), Event::Close] {
        scene(&PRINCIPALS, |mut scene| {
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            (scene.owner)
                .invalidate_interval(&key(5), versions(3, 5), 4, &mut WorkBudget::new(1 << 12))
                .unwrap();
            let page = Key::Page(shard(), page_of(&key(5), record().pages));
            let before = store.0.borrow().commit_count(&page);
            (scene.owner).authority_event(event, scene.turn * 100);
            let mut acknowledged = Vec::new();
            scene
                .owner
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
            assert_eq!(acknowledged, [], "{event:?}");
            assert_eq!(store.0.borrow().commit_count(&page), before, "{event:?}");
        });
    }
}

#[test]
fn a_recovering_owner_writes_and_acknowledges_no_held_invalidate() {
    use crate::failover::serving::State;
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::page_of;
    use crate::storage::store::Key;
    use crate::storage::store_tests::{record, shard};
    scene_unformatted(|mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        for turn in 1..16 {
            scene.owner.poll(turn * 100);
        }
        assert_eq!(scene.owner.authority_report().state, State::Recovering);
        (scene.owner)
            .invalidate_interval(&key(5), versions(3, 5), 4, &mut WorkBudget::new(1 << 12))
            .unwrap();
        let page = Key::Page(shard(), page_of(&key(5), record().pages));
        let before = store.0.borrow().commit_count(&page);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 1_600)
            .unwrap();
        assert_eq!(acknowledged, []);
        assert!(scene.owner.cover_begin(None, 1_600).unwrap().is_none());
        assert_eq!(store.0.borrow().commit_count(&page), before);
        assert_eq!(scene.owner.held_invalidations(), 1);
        let fencing = scene.owner.coverage_mut().unwrap();
        assert!(!fencing.admits(&key(5), CacheVersion(4)));
    });
}

#[test]
fn a_withdrawn_or_closed_authority_refuses_invalidates() {
    use crate::failover::serving::{Cause, Event};
    for event in [Event::Withdraw(Cause::Planned), Event::Close] {
        scene(&PRINCIPALS, |mut scene| {
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner)
                .invalidate_interval(&key(5), versions(3, 5), 4, &mut budget)
                .unwrap();
            (scene.owner).authority_event(event, scene.turn * 100);
            assert_eq!(
                (scene.owner)
                    .invalidate_interval(&key(5), versions(3, 5), 4, &mut budget)
                    .err(),
                Some(crate::storage::InvalidateError::Withdrawn),
                "{event:?}: a held entry"
            );
            assert_eq!(
                (scene.owner)
                    .invalidate_interval(&key(6), versions(1, 1), 4, &mut budget)
                    .err(),
                Some(crate::storage::InvalidateError::Withdrawn),
                "{event:?}: a new entry"
            );
        });
    }
}

#[test]
fn a_local_invalidate_joins_a_wire_held_entry_at_capacity() {
    use crate::storage::page_coverage::page_of;
    use crate::storage::store_tests::record;
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(409_600));
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let mut budget = WorkBudget::new(1 << 12);
        // The wire entry's page takes 2,047 local pairs and the other page 2,048.
        let pages = record().pages;
        let on = |at: u16| (1..=u16::MAX).filter(move |n| page_of(&wide_key(*n), pages) == at);
        let wire_page = page_of(&key(100), pages);
        let local = on(wire_page)
            .take(2_047)
            .chain(on(1 - wire_page).take(2_048));
        for n in local {
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner)
                .invalidate_interval(&wide_key(n), versions(1, 1), 4, &mut budget)
                .unwrap();
        }
        let wire = scene.frame(1, Kind::Invalidate, request(1, 1), 100, |header| {
            header.allocation = 3;
            header.offset = 5;
        });
        scene.inject(1, &wire);
        scene.turns(4);
        assert_eq!(
            (scene.owner).invalidate_interval(&key(100), versions(3, 5), 4, &mut budget),
            Ok(None),
            "the local INVALIDATE joins the held wire entry"
        );
        assert_eq!(
            scene.owner.held_invalidations(),
            super::owner::INVALIDATIONS,
            "premise: the queue is full"
        );
        let mut acknowledged = Vec::new();
        for _ in 0..32 {
            scene
                .owner
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
        }
        assert!(
            !scene.owner.cover_waits(),
            "32 calls write the 2,048 pairs of each of the two pages, 64 a call"
        );
        assert_eq!(
            acknowledged
                .iter()
                .filter(|entry| **entry == (key(100), versions(3, 5)))
                .count(),
            1
        );
        scene.turns(4);
        assert_eq!(scene.sent_of(1, Kind::Invalidated).len(), 1);
    });
}

#[test]
fn a_page_write_acknowledges_the_entries_it_carried_and_leaves_the_rest_of_its_page_held() {
    use crate::storage::page_coverage::{Cover, decode_entries, page_of};
    use crate::storage::store_tests::{page, record};
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let on_page_0 = (0..=u16::MAX).filter(|n| page_of(&wide_key(*n), record().pages) == 0);
        let entries: Vec<_> = on_page_0
            .take(70)
            .map(|n| (wide_key(n), versions(1, 1)))
            .collect();
        let hold = |scene: &mut Scene<'_, '_>, entries: &[(_, _)]| {
            for (key, interval) in entries {
                let mut budget = WorkBudget::new(1 << 12);
                (scene.owner)
                    .invalidate_interval(key, *interval, 4, &mut budget)
                    .unwrap();
            }
        };
        let stored = || {
            let page = page(&store, 0);
            assert!(!page.saturated);
            let mut stored = decode_entries(&page.entries).expect("the stored entries decode");
            stored.sort_unstable();
            stored
        };
        let sorted = |entries: &[_]| {
            let mut sorted = entries.to_vec();
            sorted.sort_unstable();
            sorted
        };
        let mut acknowledged = Vec::new();
        hold(&mut scene, &entries[..64]);
        let write = scene.owner.cover_begin(None, 0).unwrap().expect("a write");
        hold(&mut scene, &entries[64..]);
        let reply = write.run(&mut client);
        let ended = scene.owner.cover_end(reply, &mut acknowledged, 0);
        assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
        assert_eq!(acknowledged, entries[..64], "the 64 held first, in order");
        assert_eq!(scene.owner.held_invalidations(), 6);
        assert_eq!(
            stored(),
            sorted(&entries[..64]),
            "the stored page holds the acknowledged entries and none of the six still held"
        );
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, entries);
        assert_eq!(scene.owner.held_invalidations(), 0);
        assert_eq!(stored(), sorted(&entries));
    });
}

fn pairs_of_one_page_behind_its_saturated_write() -> (usize, usize, [usize; 2], usize) {
    use crate::storage::page_coverage::{Cover, page_of};
    use crate::storage::store::Key;
    use crate::storage::store_tests::{PAGE_CAP, page, record, shard};
    let bound = super::owner::INVALIDATIONS;
    PAGE_CAP.with(|cap| cap.set(2_048));
    let mut read = None;
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let mut on_page_0 = (2..=u16::MAX).filter(|n| page_of(&wide_key(*n), pages) == 0);
        let shared = on_page_0.next().expect("half of the names are on page 0");
        let shared = u8::try_from(shared).expect("the first name on page 0 is below 256");
        let mut hold = |scene: &mut Scene<'_, '_>, count: usize| {
            for name in on_page_0.by_ref().take(count) {
                let mut budget = WorkBudget::new(1 << 12);
                (scene.owner)
                    .invalidate_interval(&wide_key(name), versions(1, 1), 4, &mut budget)
                    .unwrap();
            }
        };
        hold(&mut scene, bound - 10);
        let write = scene.owner.cover_begin(None, 0).unwrap().expect("a write");
        hold(&mut scene, 8);
        for peer in [0, 1] {
            let frame = scene.frame(peer, Kind::Invalidate, request(1, 1), shared, |header| {
                header.allocation = 3;
                header.offset = 5;
            });
            scene.inject(peer, &frame);
        }
        scene.turns(4);
        assert_eq!(scene.owner.held_invalidations(), bound);
        let commits = || store.0.borrow().commit_count(&Key::Page(shard(), 0));
        let fenced = commits();
        let mut acknowledged = Vec::new();
        let reply = write.run(&mut client);
        let ended = scene.owner.cover_end(reply, &mut acknowledged, 0);
        assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
        assert_eq!(acknowledged.len(), 256, "one turn's answers");
        for _ in 1..bound / 256 {
            scene.owner.cover_answers(&mut acknowledged);
        }
        assert!(page(&store, 0).saturated, "the first write passes the cap");
        let first = (acknowledged.len(), scene.owner.held_invalidations());
        scene.turns(4);
        let sent = [0, 1].map(|peer| scene.sent_of(peer, Kind::Invalidated).len());
        while scene.owner.cover_waits() {
            (scene.owner)
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
        }
        assert_eq!(acknowledged.len(), bound - 1, "the two peers' entry once");
        read = Some((first.0, first.1, sent, commits() - fenced));
    });
    read.expect("the scene ran")
}

#[test]
fn a_page_written_saturated_answers_every_pair_held_on_it_with_that_one_write() {
    assert_eq!(
        pairs_of_one_page_behind_its_saturated_write(),
        (4095, 0, [1, 1], 1),
        "a saturated page blocks every key on it, so the committed page covers each pair acknowledged: \
         entries acknowledged and pairs held behind the first write, INVALIDATED sent to each peer, page commits"
    );
}

#[test]
fn control_an_owner_that_holds_the_rows_of_a_saturated_page_writes_the_page_twice() {
    use super::owner_drain_tests::{Plant, with_plant};
    assert_eq!(
        with_plant(
            Plant::SaturatedRowsHeld,
            pairs_of_one_page_behind_its_saturated_write
        ),
        (4086, 10, [0, 0], 2),
        "entries acknowledged and pairs held behind the first write, INVALIDATED sent to each peer, page commits"
    );
}

#[test]
fn invalidates_of_one_entry_from_two_peers_acknowledge_it_once() {
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        for peer in [0, 1] {
            let frame = scene.frame(peer, Kind::Invalidate, request(1, 1), 5, |header| {
                header.allocation = 3;
                header.offset = 5;
            });
            scene.inject(peer, &frame);
        }
        scene.turns(4);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, [(key(5), versions(3, 5))]);
        scene.turns(4);
        assert_eq!(scene.sent_of(0, Kind::Invalidated).len(), 1);
        assert_eq!(scene.sent_of(1, Kind::Invalidated).len(), 1);
        (scene.owner)
            .invalidate_interval(&key(5), versions(3, 5), 4, &mut WorkBudget::new(1 << 12))
            .unwrap();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(
            acknowledged,
            [(key(5), versions(3, 5)), (key(5), versions(3, 5))],
            "a later acknowledgment of the entry is appended"
        );
    });
}

#[test]
fn a_page_write_acknowledges_each_carried_entry_once_in_held_order() {
    use crate::storage::page_coverage::page_of;
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::record;
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        // Key 1 is the object the fixture published; the held entries name other keys.
        let on = |at: u16| (2..=u8::MAX).filter(move |&n| page_of(&key(n), pages) == at);
        let (zero, one): (Vec<u8>, Vec<u8>) = (on(0).take(58).collect(), on(1).take(2).collect());
        assert_eq!(
            (zero.len(), one.len()),
            (58, 2),
            "premise: the keys of each page"
        );
        for peer in [0, 1] {
            let frame = scene.frame(peer, Kind::Invalidate, request(1, 1), zero[7], |header| {
                header.allocation = 3;
                header.offset = 5;
            });
            scene.inject(peer, &frame);
        }
        scene.turns(4);
        let shared = (key(zero[7]), versions(3, 5));
        let mut budget = WorkBudget::new(1 << 14);
        let mut held = vec![shared];
        let order = (zero[..29].iter())
            .chain(&one)
            .chain(&zero[29..])
            .filter(|&&n| n != zero[7]);
        for &n in order {
            let entry = (key(n), versions(1, 2));
            (scene.owner)
                .invalidate_interval(&entry.0, entry.1, 4, &mut budget)
                .unwrap();
            held.push(entry);
        }
        assert_eq!(scene.owner.held_invalidations(), 61);
        let on_one = |entry: &crate::storage::page_coverage::Entry| page_of(&entry.0, pages) == 1;
        let first: Vec<_> = held
            .iter()
            .filter(|entry| !on_one(entry))
            .copied()
            .collect();
        let second: Vec<_> = held.iter().filter(|entry| on_one(entry)).copied().collect();
        store.schedule(Arm::Pass);
        store.schedule(Arm::Timeout { commit: false });
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, first, "page 0's entries, once each, as held");
        assert_eq!(scene.owner.held_invalidations(), 2);
        scene.turns(4);
        assert_eq!(scene.sent_of(0, Kind::Invalidated).len(), 1);
        assert_eq!(scene.sent_of(1, Kind::Invalidated).len(), 1);
        acknowledged.clear();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, second);
        assert_eq!(scene.owner.held_invalidations(), 0);
    });
}

#[test]
fn a_session_that_holds_a_carried_entry_in_flight_is_acknowledged_by_its_write() {
    use crate::storage::page_coverage::{Cover, page_of};
    use crate::storage::store_tests::record;
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let mut names = (1..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
        let [first, second, third] = [(); 3].map(|()| names.next().unwrap());
        let invalidate = |scene: &mut Scene<'_, '_>, peer: usize, slot: u16, name: u8, high| {
            let frame = scene.frame(peer, Kind::Invalidate, request(slot, 1), name, |header| {
                header.allocation = 3;
                header.offset = high;
            });
            scene.inject(peer, &frame);
            scene.turns(4);
        };
        invalidate(&mut scene, 0, 1, first, 5);
        invalidate(&mut scene, 0, 2, second, 5);
        let write = scene.owner.cover_begin(None, 0).unwrap().expect("a write");
        invalidate(&mut scene, 0, 3, third, 5);
        invalidate(&mut scene, 1, 1, first, 5);
        invalidate(&mut scene, 0, 4, first, 9);
        assert_eq!(scene.owner.held_invalidations(), 5);
        let mut acknowledged = Vec::new();
        let ended = (scene.owner).cover_end(write.run(&mut client), &mut acknowledged, 0);
        assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
        let carried = [(key(first), versions(3, 5)), (key(second), versions(3, 5))];
        assert_eq!(acknowledged, carried);
        assert_eq!(scene.owner.held_invalidations(), 2);
        scene.turns(4);
        let answered = |scene: &mut Scene<'_, '_>, peer: usize| -> Vec<u64> {
            let sent = scene.sent_of(peer, Kind::Invalidated);
            sent.iter().map(|header| header.request).collect()
        };
        assert_eq!(answered(&mut scene, 0), [request(1, 1), request(2, 1)]);
        assert_eq!(answered(&mut scene, 1), [request(1, 1)]);
        acknowledged.clear();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        let behind = [(key(third), versions(3, 5)), (key(first), versions(3, 9))];
        assert_eq!(acknowledged, behind);
        scene.turns(4);
        assert_eq!(answered(&mut scene, 0), [request(3, 1), request(4, 1)]);
    });
}

#[test]
fn committed_pairs_hold_their_places_until_their_turn_and_outlive_a_drain() {
    use super::owner::DrainStage;
    use crate::storage::InvalidateError;
    use crate::storage::page_coverage::{Cover, page_of};
    use crate::storage::store_tests::{PAGE_CAP, record};
    let bound = super::owner::INVALIDATIONS;
    PAGE_CAP.with(|cap| cap.set(409_600));
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let mut on_page_0 = (2..=u16::MAX).filter(|n| page_of(&wide_key(*n), pages) == 0);
        let mut hold = |scene: &mut Scene<'_, '_>| {
            let name = on_page_0.next().expect("half of the names are on page 0");
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner)
                .invalidate_interval(&wide_key(name), versions(1, 1), 4, &mut budget)
                .map(|_| (wide_key(name), versions(1, 1)))
        };
        let committed: Vec<_> = (0..bound).map(|_| hold(&mut scene).unwrap()).collect();
        let write = scene.owner.cover_begin(None, 0).unwrap().expect("a write");
        let mut acknowledged = Vec::new();
        let ended = (scene.owner).cover_end(write.run(&mut client), &mut acknowledged, 0);
        assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
        assert_eq!(acknowledged, committed[..256]);
        for _ in 0..256 {
            hold(&mut scene).expect("a place an answered pair left");
        }
        assert_eq!(hold(&mut scene), Err(InvalidateError::Contended));
        assert_eq!(scene.owner.held_invalidations(), 256);
        scene.owner.drain(DrainStage::Mutations, 0);
        assert_eq!(scene.owner.held_invalidations(), 0);
        for _ in 0..15 {
            scene.owner.cover_answers(&mut acknowledged);
        }
        assert_eq!(
            acknowledged, committed,
            "each committed pair, once, in order"
        );
    });
}

#[test]
fn a_write_carries_at_most_64_pairs_whose_key_it_already_carries() {
    use crate::storage::page_coverage::{Cover, ENTRIES_READ, page_of};
    use crate::storage::store_tests::{PAGE_CAP, record};
    let bound = super::owner::INVALIDATIONS;
    PAGE_CAP.with(|cap| cap.set(409_600));
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let on_page_0 = (0..=u16::MAX).filter(|n| page_of(&wide_key(*n), pages) == 0);
        let names: Vec<u16> = on_page_0.take(bound / 2).collect();
        let mut held = Vec::new();
        for version in [1, 9] {
            for name in &names {
                let entry = (wide_key(*name), versions(version, version));
                let mut budget = WorkBudget::new(1 << 12);
                (scene.owner)
                    .invalidate_interval(&entry.0, entry.1, 4, &mut budget)
                    .unwrap();
                held.push(entry);
            }
        }
        let mut acknowledged = Vec::new();
        for ends in [bound / 2 + 64, bound] {
            let before = ENTRIES_READ.get();
            let write = scene.owner.cover_begin(None, 0).unwrap().expect("a write");
            let read = ENTRIES_READ.get() - before;
            assert!(read <= 64 * bound, "the merge read {read} entries");
            let ended = (scene.owner).cover_end(write.run(&mut client), &mut acknowledged, 0);
            assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
            for _ in 1..bound / 256 {
                scene.owner.cover_answers(&mut acknowledged);
            }
            assert_eq!(acknowledged, held[..ends], "in held order");
        }
    });
}

/// The store of a scene's fenced coverage and the coverage's store client.
pub(super) type Covered = (
    crate::storage::store::sim::Shared,
    crate::storage::store::Client<
        crate::storage::store::sim::Shared,
        crate::storage::store::sim::MemLog,
    >,
);

/// In `scene`, installs a fenced coverage and has peer 1 send `count` INVALIDATEs of `[3, 5]`, each of its own key of page 0, under the requests of slots 1 to `count`. The keys leave out key 1, the object the fixture published, so it stays resident. One page write then acknowledges them with no poll behind it, so each INVALIDATED stands in peer 1's reply ring or, behind a full ring, with the owner. Returns the coverage's store and client, and each INVALIDATE's key name and frame in send order.
pub(super) fn acknowledged_answers(
    scene: &mut Scene<'_, '_>,
    count: u16,
) -> (Covered, Vec<(u8, Header)>) {
    use super::owner_drain_tests::wire_invalidate;
    use crate::storage::page_coverage::page_of;
    use crate::storage::store_tests::record;
    let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
    let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
    scene.owner.install_coverage(fencing).unwrap();
    let pages = record().pages;
    let names = (2..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
    let asked: Vec<(u8, Header)> = (1..=count)
        .zip(names)
        .map(|(slot, name)| (name, wire_invalidate(scene, slot, name)))
        .collect();
    let mut acknowledged = Vec::new();
    scene
        .owner
        .cover_pending(&mut client, &mut acknowledged, 0)
        .unwrap();
    assert_eq!(
        acknowledged.len(),
        asked.len(),
        "one page write covers each"
    );
    ((store, client), asked)
}

/// [`acknowledged_answers`] in a `scene` whose reply rings hold one reply: the ring holds the first INVALIDATED and the owner keeps the others.
pub(super) fn keep_answers(scene: &mut Scene<'_, '_>, count: u16) -> (Covered, Vec<(u8, Header)>) {
    let (covered, asked) = acknowledged_answers(scene, count);
    let kept = scene.owner.kept_invalidated().len();
    assert_eq!(
        kept,
        asked.len() - 1,
        "the ring of one took the first answer"
    );
    (covered, asked)
}

/// At a reply ring of one, one page write ends two INVALIDATEs of one peer: the ring takes the first INVALIDATED and the owner keeps the second, so both are sent, the kept one behind the first, each whole under its own request, key and interval, and no reply is counted dropped. The owner answers a resend of an acknowledged entry on receipt, under the resend's request and interval, and the page's commit count stays.
#[test]
fn an_invalidated_a_full_reply_ring_refuses_is_sent_behind_it_and_a_resend_is_acknowledged() {
    use crate::storage::page_coverage::page_of;
    use crate::storage::store::Key;
    use crate::storage::store_tests::{record, shard};
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let mut same = (1..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
        let (a, b) = (same.next().unwrap(), same.next().unwrap());
        // The two inputs carry distinct intervals, so an acknowledgment under the other input's interval shows.
        let inputs = [(request(1, 1), a, 3, 5), (request(2, 1), b, 6, 9)];
        let interval = |low: u64, high: u64| {
            move |header: &mut Header| {
                header.allocation = low;
                header.offset = high;
            }
        };
        for (at, name, low, high) in inputs {
            let frame = scene.frame(1, Kind::Invalidate, at, name, interval(low, high));
            scene.inject(1, &frame);
        }
        scene.turns(4);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged.len(), 2, "one page write covers both");
        scene.turns(4);
        let whole = |sent: Vec<Header>| -> Vec<_> {
            sent.iter()
                .map(|header| (header.request, header.key, header.allocation, header.offset))
                .collect()
        };
        let submitted = inputs.map(|(at, name, low, high)| (at, key(name), low, high));
        assert_eq!(
            whole(scene.sent_of(1, Kind::Invalidated)),
            submitted,
            "a ring of one carries both INVALIDATED, each whole, the kept one behind the first"
        );
        assert_eq!(scene.owner.serve_report().dropped_replies, 0);
        let commits = || store.0.borrow().commit_count(&Key::Page(shard(), 0));
        let before = commits();
        let (_, again, low, high) = inputs[1];
        let resend = scene.frame(
            1,
            Kind::Invalidate,
            request(3, 1),
            again,
            interval(low, high),
        );
        scene.inject(1, &resend);
        scene.turns(4);
        assert_eq!(
            scene.owner.held_invalidations(),
            0,
            "the resend is a repeat"
        );
        assert_eq!(
            whole(scene.sent_of(1, Kind::Invalidated)),
            [(request(3, 1), key(again), low, high)],
            "the resend is acknowledged under its own request and interval"
        );
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(
            (acknowledged, commits()),
            (Vec::new(), before),
            "the resend takes no page write"
        );
    });
}

/// The admission's bound counts held and kept pairs together, and the report's gauge reads their sum. At a reply ring of one the owner keeps two INVALIDATED of peer 1 beside 4,094 held local pairs: the gauge reads 4,096 of 4,096, and a new pair is declined `Contended` and changes neither list nor the coverage. One poll sends the ring's INVALIDATED and the ring takes a kept one: the gauge reads 4,095 of 4,096 and the pair is admitted. The declined pair names the fixture's resident key, so the refusal shows what it removed: the key stays visible behind the refusal and is gone once the pair is admitted. The sum is one for every asker: with sends toward peer 1 blocked, a wire INVALIDATE of peer 0, which has no answer kept, changes neither list, the gauge nor the coverage and draws no answer, and peer 0's next INVALIDATE is held once a place is free.
#[test]
fn held_and_kept_pairs_share_the_bound_and_fill_the_gauge() {
    use super::link::Faults;
    use super::owner_entry_tests::{active, entry, viewed};
    use crate::failover::report::{Gauge, Observed};
    use crate::storage::{CacheVersion, InvalidateError};
    let bound = super::owner::INVALIDATIONS;
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(409_600));
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        viewed(&mut scene, active());
        scene.reopen(0);
        scene.reopen(1);
        let (_, asked) = keep_answers(&mut scene, 3);
        // Key 1 is the object the fixture published; no pair of the fill names it, so it is resident at the refusal.
        let next = 1;
        let wire = (2..=u8::MAX)
            .find(|name| asked.iter().all(|(asked, _)| asked != name))
            .unwrap();
        let mut local = (0..=u16::MAX).filter(|name| {
            ![next, wire].map(u16::from).contains(name)
                && asked.iter().all(|(asked, _)| u16::from(*asked) != *name)
        });
        let hold = |scene: &mut Scene<'_, '_>, name: u16| {
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner).invalidate_interval(&wide_key(name), versions(1, 1), 4, &mut budget)
        };
        let next_hold = u16::from(next);
        for name in local.by_ref().take(bound - 2) {
            hold(&mut scene, name).unwrap();
        }
        let read = |scene: &Scene<'_, '_>| {
            let entry = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
            let held = scene.owner.held_invalidations();
            (
                held,
                scene.owner.kept_invalidated().len(),
                entry.invalidations,
            )
        };
        let gauge = |used: usize| Gauge::known(used as u64, bound as u64);
        assert_eq!(read(&scene), (bound - 2, 2, gauge(bound)));
        assert!(scene.visible(next), "the declined pair's key is resident");
        let declined = hold(&mut scene, next_hold);
        assert_eq!(declined.err(), Some(InvalidateError::Contended));
        assert_eq!(
            read(&scene),
            (bound - 2, 2, gauge(bound)),
            "nothing changed"
        );
        assert!(scene.visible(next), "the refusal removed nothing");
        let coverage = scene.owner.coverage_mut().unwrap();
        assert!(
            coverage.admits(&key(next), CacheVersion(1)),
            "nor the coverage"
        );
        // Peer 0 has no answer kept and asks for a pair no row names. Sends toward peer 1 stay blocked while its frame is taken, so no ring takes a kept answer and the sum stands at the bound.
        let blocked = Faults {
            would_block: 100,
            ..Faults::default()
        };
        scene.nets[1].borrow_mut().set_faults(0, blocked);
        let one = |header: &mut Header| {
            header.allocation = 1;
            header.offset = 1;
        };
        let asked_at_the_bound = scene.frame(0, Kind::Invalidate, request(1, 1), wire, one);
        scene.inject(0, &asked_at_the_bound);
        scene.turns(4);
        assert_eq!(
            read(&scene),
            (bound - 2, 2, gauge(bound)),
            "another peer's INVALIDATE changed nothing"
        );
        let coverage = scene.owner.coverage_mut().unwrap();
        assert!(
            coverage.admits(&key(wire), CacheVersion(1)),
            "nor the coverage"
        );
        assert_eq!(
            scene.sent_of(0, Kind::Invalidated).len(),
            0,
            "a declined INVALIDATE draws nothing"
        );
        let full = scene.owner.report().invalidations_full;
        let (acknowledged, _) = asked[0];
        let repeat = scene.frame(1, Kind::Invalidate, request(9, 1), acknowledged, |header| {
            header.allocation = 3;
            header.offset = 5;
        });
        scene.inject(1, &repeat);
        scene.turns(4);
        assert_eq!(
            (read(&scene), scene.owner.report().invalidations_full),
            ((bound - 2, 2, gauge(bound)), full + 1),
            "a repeat of an acknowledged entry whose asker's ring is full is declined at the bound"
        );
        scene.nets[1].borrow_mut().set_faults(0, Faults::default());
        scene.turns(1);
        assert_eq!(
            read(&scene),
            (bound - 2, 1, gauge(bound - 1)),
            "a ring took one"
        );
        assert!(
            matches!(hold(&mut scene, next_hold), Ok(Some(_))),
            "a pair is admitted"
        );
        assert!(!scene.visible(next), "the admitted pair's removal ran");
        assert_eq!(read(&scene), (bound - 1, 1, gauge(bound)));
        // One more poll frees the last kept answer's place; peer 0's next INVALIDATE of the same pair is then held, so the refusal above was the bound's and no fault of its session.
        scene.turns(1);
        assert_eq!(read(&scene), (bound - 1, 0, gauge(bound - 1)));
        let asked_with_room = scene.frame(0, Kind::Invalidate, request(2, 1), wire, one);
        scene.inject(0, &asked_with_room);
        scene.turns(4);
        assert_eq!(
            read(&scene),
            (bound, 0, gauge(bound)),
            "peer 0's pair is held once a place is free"
        );
    });
}

/// Nine INVALIDATEs of peer 1 on one page are held when one page write begins, and the fixture's reply ring holds 8. The write's end acknowledges the nine, the owner sends nine INVALIDATED, one for each request, and counts no reply dropped: the ring takes eight answers, and the ninth waits with the owner until a send made room for it.
fn nine_invalidates_one_page_write_ends_are_each_answered_at_a_ring_of_eight() {
    use crate::storage::page_coverage::page_of;
    use crate::storage::store_tests::record;
    assert_eq!(OWNER.serve.replies, 8, "the fixture's reply ring");
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let names = (1..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
        let mut asked = Vec::new();
        for (slot, name) in (1..=9).zip(names) {
            let frame = scene.frame(1, Kind::Invalidate, request(slot, 1), name, |header| {
                header.allocation = 3;
                header.offset = 5;
            });
            scene.inject(1, &frame);
            asked.push((frame.request, frame.key));
        }
        scene.turns(4);
        assert_eq!(
            scene.owner.held_invalidations(),
            9,
            "held ahead of the write"
        );
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged.len(), 9, "one page write covers the nine");
        scene.turns(4);
        let sent = scene.sent_of(1, Kind::Invalidated);
        assert_eq!(
            (sent.len(), scene.owner.serve_report().dropped_replies),
            (9, 0),
            "nine INVALIDATED are sent and no reply is dropped"
        );
        let mut answered: Vec<_> = sent.iter().map(|sent| (sent.request, sent.key)).collect();
        answered.sort_unstable();
        asked.sort_unstable();
        assert_eq!(answered, asked, "each request is answered once");
    });
}

#[test]
fn an_owner_answers_each_of_nine_invalidates_one_page_write_ends_at_a_ring_of_eight() {
    nine_invalidates_one_page_write_ends_are_each_answered_at_a_ring_of_eight();
}

/// The control of the case above: an owner that keeps no INVALIDATED its asker's full ring refuses (`Plant::RefusedAnswerDropped`) sends eight of the nine and counts no drop, and the case's assertion on the sent and dropped counts fails.
#[test]
#[should_panic(
    expected = "nine INVALIDATED are sent and no reply is dropped\n  left: (8, 0)\n right: (9, 0)"
)]
fn control_an_owner_that_keeps_no_refused_invalidated_answers_eight_of_the_nine() {
    use super::owner_drain_tests::{Plant, with_plant};
    with_plant(
        Plant::RefusedAnswerDropped,
        nine_invalidates_one_page_write_ends_are_each_answered_at_a_ring_of_eight,
    );
}

/// One poll moves a kept answer into each slot of a reply ring that its send freed. Seventeen INVALIDATEs of peer 1 on one page are held when one page write begins, at the fixture's reply ring of 8: the ring takes eight answers and the owner keeps nine. The next poll sends the eight and leaves one answer kept: each of the eight slots its send freed took a kept answer. The seventeen INVALIDATED then leave in the order the owner offered them, and no reply is counted dropped.
#[test]
fn one_poll_moves_a_kept_invalidated_into_each_slot_its_send_freed() {
    use super::owner_drain_tests::{invalidated, wire_invalidate};
    use crate::storage::page_coverage::page_of;
    use crate::storage::store_tests::record;
    assert_eq!(OWNER.serve.replies, 8, "the fixture's reply ring");
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let names = (1..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
        let asked: Vec<u64> = (1..=17)
            .zip(names)
            .map(|(slot, name)| wire_invalidate(&mut scene, slot, name).request)
            .collect();
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged.len(), 17, "one page write covers each");
        let kept = |scene: &Scene<'_, '_>| scene.owner.kept_invalidated().len();
        assert_eq!(kept(&scene), 9, "the ring of 8 took eight answers");
        scene.turns(1);
        let mut sent = invalidated(&mut scene);
        assert_eq!(
            (sent.len(), kept(&scene)),
            (8, 1),
            "one poll sends the ring's eight, and each slot it freed took a kept answer"
        );
        scene.turns(20);
        sent.extend(invalidated(&mut scene));
        assert_eq!(sent, asked, "the seventeen leave in the order offered");
        assert_eq!(scene.owner.serve_report().dropped_replies, 0);
    });
}

/// What the kept answers cost their peer's other replies, at reply rings of one. One page write leaves one INVALIDATED of peer 1 in the ring and two kept. One poll sends the ring's INVALIDATED, and the slot its send freed takes a kept answer. Peer 1 then sends a PUT CANCEL of no upload, which draws a PUT ERROR: the poll that takes the frame finds the ring full of the kept answer, so the ring drops the PUT ERROR and counts it, and the slot that poll's send frees goes to the last kept answer. Each INVALIDATED still leaves, in the order offered. Once no answer is kept, the same CANCEL under a new request draws its PUT ERROR and no further reply is counted dropped.
#[test]
fn a_peer_s_other_reply_is_dropped_and_counted_while_its_kept_answers_refill_the_ring() {
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let (_, asked) = keep_answers(&mut scene, 3);
        let read = |scene: &Scene<'_, '_>| {
            let dropped = scene.owner.serve_report().dropped_replies;
            (dropped, scene.owner.kept_invalidated().len())
        };
        let errors = |sent: &[Header], at: u64| {
            let of = sent.iter().filter(|frame| frame.request == at);
            of.filter(|frame| frame.kind == Kind::PutError).count()
        };
        let (before, _) = read(&scene);
        scene.turns(1);
        assert_eq!(
            read(&scene),
            (before, 1),
            "the slot the first send freed took a kept answer"
        );
        let refused = scene.frame(1, Kind::PutCancel, request(4, 1), 200, cancel(7));
        scene.inject(1, &refused);
        scene.turns(1);
        assert_eq!(
            read(&scene),
            (before + 1, 0),
            "the refilled ring dropped the PUT ERROR, and the slot this send freed took the last kept answer"
        );
        scene.turns(4);
        let sent = scene.sent(1);
        assert_eq!(errors(&sent, request(4, 1)), 0, "{sent:?}");
        let answered = sent.iter().filter(|frame| frame.kind == Kind::Invalidated);
        let answered: Vec<u64> = answered.map(|frame| frame.request).collect();
        let asked: Vec<u64> = asked.iter().map(|(_, frame)| frame.request).collect();
        assert_eq!(answered, asked, "each INVALIDATED leaves in order");
        let answered = scene.frame(1, Kind::PutCancel, request(5, 1), 200, cancel(7));
        scene.inject(1, &answered);
        scene.turns(4);
        let sent = scene.sent(1);
        assert_eq!(
            (errors(&sent, request(5, 1)), read(&scene)),
            (1, (before + 1, 0)),
            "with no answer kept the same CANCEL draws its PUT ERROR: {sent:?}"
        );
    });
}

/// When the owner keeps an INVALIDATED answer for the same entry and session, a repeat INVALIDATE still runs its own removal. The owner keeps both answers in arrival order, each with its frame's epoch, request, and sequence.
#[test]
fn an_invalidate_beside_a_kept_answer_of_its_entry_and_session_has_its_answer_kept_behind_it() {
    use super::link::Faults;
    use super::owner_drain_tests::wire_invalidate;
    use super::serve::Asker;
    use crate::storage::store::Key;
    use crate::storage::store_tests::shard;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let ((store, mut client), asked) = keep_answers(&mut scene, 2);
        let (name, first) = asked[1];
        let entry = (key(name), versions(3, 5));
        let blocked = Faults {
            would_block: 100,
            ..Faults::default()
        };
        scene.nets[1].borrow_mut().set_faults(0, blocked);
        let probe = |scene: &mut Scene<'_, '_>| {
            let mut budget = WorkBudget::new(1 << 12);
            let removal = scene.owner.invalidate(&key(name), 4, &mut budget);
            removal.unwrap().sequence
        };
        let (zero, one) = (probe(&mut scene), probe(&mut scene));
        assert!(one > zero, "a removal steps the shard's sequence");
        let later = wire_invalidate(&mut scene, 3, name);
        let two = probe(&mut scene);
        assert_eq!(two - one, 2 * (one - zero), "the repeat's own removal");
        assert_eq!(scene.owner.held_invalidations(), 0, "a repeat");
        let asker = |frame: &Header| Asker {
            peer: PeerId(1),
            epoch: frame.epoch,
            request: frame.request,
            sequence: frame.sequence,
        };
        assert_eq!(
            scene.owner.kept_invalidated(),
            [(asker(&first), entry), (asker(&later), entry)],
            "the repeat's answer is kept behind the earlier INVALIDATE's"
        );
        let commits = || store.0.borrow().commit_count(&Key::Page(shard(), 0));
        let before = commits();
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!((acknowledged, commits()), (Vec::new(), before));
        scene.nets[1].borrow_mut().set_faults(0, Faults::default());
        scene.turns(6);
        let sent = scene.sent_of(1, Kind::Invalidated);
        assert_eq!(
            sent.iter()
                .map(|header| (header.request, header.key))
                .collect::<Vec<_>>(),
            [asked[0].1, first, later].map(|asked| (asked.request, asked.key)),
            "each answer leaves under the request of its own INVALIDATE"
        );
    });
}

/// What a kept INVALIDATED outlives and what ends it, by cause, at a reply ring of one that holds one INVALIDATED of peer 1 while the owner keeps seven, beside one held local entry. A drain to stage two, that drain with a cover call behind it, which the gate the drain shut refuses, a coverage withdrawal that leaves the authority serving, and the latch of a spent tenure, behind which the owner refuses every later INVALIDATE, each leave no held entry and drop no kept answer: a kept answer is the answer of a page write acknowledged ahead of the cause, and every one of the eight INVALIDATED is then sent in order. Behind a withdrawn or a closed authority, peer 1's replaced session, and `close`, no kept answer holds a place one poll later and no INVALIDATED is sent from then on. A cause that takes no poll sends none of the eight; the replacement's handshake takes polls, each of which sends one INVALIDATED at the most, and fewer polls than would empty the kept list.
#[test]
fn a_kept_invalidated_outlives_each_drop_of_the_held_entries_and_leaves_with_its_retired_peer() {
    use super::owner::DrainStage;
    use super::owner_drain_tests::invalidated;
    use crate::failover::records::CoveragePage;
    use crate::failover::serving::{Cause, Event};
    use crate::storage::page_coverage::Withdraw;
    use crate::storage::store::Key;
    use crate::storage::store_tests::shard;
    type Apply = fn(&mut Scene<'_, '_>, &mut Covered);
    let drain: Apply = |scene, _| scene.owner.drain(DrainStage::Mutations, scene.turn * 100);
    let refused_cover: Apply = |scene, (_, client)| {
        scene.owner.drain(DrainStage::Mutations, scene.turn * 100);
        let mut acknowledged = Vec::new();
        let covered = scene.owner.cover_pending(client, &mut acknowledged, 0);
        assert_eq!((covered, acknowledged), (Ok(()), vec![]));
    };
    let withdrawn_coverage: Apply = |scene, (store, client)| {
        let undecodable = CoveragePage {
            entries: vec![0; 3],
            ..crate::storage::store_tests::page(store, 0)
        };
        crate::storage::store_tests::plant_page(store, Key::Page(shard(), 0), &undecodable);
        let covered = scene.owner.cover_pending(client, &mut Vec::new(), 0);
        assert_eq!(covered, Err(Withdraw::Malformed { page: 0 }));
        assert_eq!(scene.owner.authority_report().withdrawal, None);
    };
    let latched: Apply = |scene, _| scene.owner.refuse_mutations();
    let withdrawn: Apply = |scene, _| {
        let withdraw = Event::Withdraw(Cause::Planned);
        scene.owner.authority_event(withdraw, scene.turn * 100);
    };
    let closed: Apply = |scene, _| {
        scene.owner.authority_event(Event::Close, scene.turn * 100);
    };
    let replaced: Apply = |scene, _| scene.reopen(1);
    let close: Apply = |scene, _| {
        scene.owner.close(scene.turn * 100);
    };
    let causes = [
        ("a drain to stage two", true, drain),
        ("a cover call the gate refuses", true, refused_cover),
        ("a coverage withdrawal", true, withdrawn_coverage),
        ("a spent tenure's latch", true, latched),
        ("a withdrawn authority", false, withdrawn),
        ("a closed authority", false, closed),
        ("a replaced session", false, replaced),
        ("close", false, close),
    ];
    for (cause, offered, apply) in causes {
        scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
            let (mut covered, asked) = keep_answers(&mut scene, 8);
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner)
                .invalidate_interval(&asked[0].1.key, versions(7, 7), 4, &mut budget)
                .unwrap();
            let start = scene.turn;
            apply(&mut scene, &mut covered);
            if offered {
                let lists = (
                    scene.owner.held_invalidations(),
                    scene.owner.kept_invalidated().len(),
                );
                assert_eq!(lists, (0, 7), "{cause}: the held entry alone is dropped");
                scene.turns(12);
                let asked: Vec<u64> = asked.iter().map(|(_, frame)| frame.request).collect();
                assert_eq!(invalidated(&mut scene), asked, "{cause}: each is sent");
            } else {
                let polls = scene.turn - start;
                let early = invalidated(&mut scene).len() as u64;
                assert!(
                    early <= polls,
                    "{cause}: one INVALIDATED a poll at the most"
                );
                // Seven answers are kept, and each poll takes one at the most, the poll below among them.
                assert!(polls + 1 < 7, "{cause}: answers were still kept");
                scene.turns(1);
                assert_eq!(scene.owner.kept_invalidated(), [], "{cause}");
                scene.turns(3);
                let sent = invalidated(&mut scene);
                assert_eq!(sent, Vec::<u64>::new(), "{cause}: none is sent");
            }
        });
    }
}

/// Kept answers of two peers at reply rings of one. One page write ends twelve INVALIDATEs of peer 0 and then twelve of peer 1: each ring takes its peer's first INVALIDATED, and the owner keeps eleven for peer 0 ahead of eleven for peer 1. The offer goes on behind an answer a ring still refuses: two polls send peer 1's first two INVALIDATED, though each stood behind refused answers of peer 0. Peer 1's session is then replaced while answers of both peers are kept, which retires peer 1 alone: its kept answers leave with its ring, the kept list holds peer 0's answers alone, in their order, and each of peer 0's twelve INVALIDATED is sent.
#[test]
fn a_kept_invalidated_waits_on_its_own_peer_s_ring_and_leaves_with_its_own_peer_alone() {
    use super::owner_drain_tests::invalidated;
    use crate::storage::page_coverage::page_of;
    use crate::storage::store_tests::record;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let mut names = (1..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
        let mut asked = [Vec::new(), Vec::new()];
        for (peer, slots) in [(0, 1..=12), (1, 13..=24)] {
            for (slot, name) in slots.zip(names.by_ref()) {
                let at = request(slot, 1);
                let frame = scene.frame(peer, Kind::Invalidate, at, name, |header| {
                    header.allocation = 3;
                    header.offset = 5;
                });
                scene.inject(peer, &frame);
                asked[peer].push(at);
            }
            scene.turns(4);
        }
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged.len(), 24, "one page write covers each");
        let kept_of = |scene: &Scene<'_, '_>, peer: u16| {
            let kept = scene.owner.kept_invalidated().into_iter();
            kept.filter(|(asker, _)| asker.peer == PeerId(peer)).count()
        };
        assert_eq!((kept_of(&scene, 0), kept_of(&scene, 1)), (11, 11));
        scene.turns(2);
        assert_eq!(
            invalidated(&mut scene),
            asked[1][..2],
            "offered behind a refusal"
        );
        assert_eq!((kept_of(&scene, 0), kept_of(&scene, 1)), (9, 9));
        let start = scene.turn;
        scene.reopen(1);
        // Nine answers of peer 1 are kept and each poll takes one at the most, so some were still kept when the replacement retired the peer.
        assert!(
            scene.turn - start + 1 < 9,
            "answers of peer 1 were still kept at its retirement"
        );
        let kept = scene.owner.kept_invalidated().into_iter();
        let kept: Vec<u64> = kept.map(|(asker, _)| asker.request).collect();
        assert!(!kept.is_empty(), "peer 0's answers outlast the replacement");
        assert_eq!(
            kept,
            asked[0][asked[0].len() - kept.len()..],
            "the kept list holds peer 0's answers alone, in their order"
        );
        scene.turns(12);
        let sent = scene.sent_of(0, Kind::Invalidated);
        let sent: Vec<u64> = sent.iter().map(|header| header.request).collect();
        assert_eq!(sent, asked[0], "another peer's retirement drops none");
    });
}

/// Two peers that ask for one coverage entry each keep their own refused answer, at reply rings of one. Each peer first sends an INVALIDATE of a key of its own, and both then send an INVALIDATE of one shared key and interval under one request number. One page write acknowledges the shared entry once. Each ring takes its peer's first INVALIDATED, so the ring of each peer refuses the shared entry's answer, and the owner keeps one for each peer. Each peer then receives its two INVALIDATED whole, the shared entry's behind its own.
#[test]
fn two_peers_that_ask_for_one_entry_each_keep_their_own_refused_invalidated() {
    use crate::storage::page_coverage::page_of;
    use crate::storage::store_tests::record;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let mut names = (1..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
        let own = [names.next().unwrap(), names.next().unwrap()];
        let shared = names.next().unwrap();
        let interval = |header: &mut Header| {
            header.allocation = 3;
            header.offset = 5;
        };
        // Each peer's own key stands first, so its ring is full when the shared entry's answer is offered.
        let mut asked = [Vec::new(), Vec::new()];
        for slot in [1, 2] {
            for peer in [0, 1] {
                let name = if slot == 1 { own[peer] } else { shared };
                let frame = scene.frame(peer, Kind::Invalidate, request(slot, 1), name, interval);
                scene.inject(peer, &frame);
                scene.turns(4);
                asked[peer].push((request(slot, 1), key(name), 3, 5));
            }
        }
        assert_eq!(
            scene.owner.held_invalidations(),
            4,
            "each session holds the shared entry"
        );
        let entry = (key(shared), versions(3, 5));
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        let of_shared = acknowledged.iter().filter(|held| **held == entry).count();
        assert_eq!(
            (acknowledged.len(), of_shared),
            (3, 1),
            "the shared entry is acknowledged once"
        );
        let kept = scene.owner.kept_invalidated().into_iter();
        let kept: Vec<_> = kept
            .map(|(asker, entry)| (asker.peer, asker.request, entry))
            .collect();
        assert_eq!(
            kept,
            [
                (PeerId(0), request(2, 1), entry),
                (PeerId(1), request(2, 1), entry)
            ],
            "one kept answer of the shared entry for each peer"
        );
        scene.turns(4);
        for peer in [0, 1] {
            let sent = scene.sent_of(peer, Kind::Invalidated);
            let sent: Vec<_> = sent
                .iter()
                .map(|header| (header.request, header.key, header.allocation, header.offset))
                .collect();
            assert_eq!(
                sent, asked[peer],
                "peer {peer} receives its two answers whole"
            );
        }
    });
}

/// A pair still held when its asker's session ends leaves no kept answer, at reply rings of one. Two INVALIDATEs of each peer stand held, peer 0's first, while peer 1's session is replaced, or while every session ends with no successor; where it was replaced ahead of the write, peer 1's new session then sends a fifth INVALIDATE. One page write acknowledges them all and no pair stays held. In a third row the write is begun first and peer 1's session is replaced while it is in flight, as a write that runs across polls meets it, and the write's reply is applied behind the replacement. A ring takes the first INVALIDATED of each active session, each read by its own asker as the reply is applied, and the owner keeps the answers a ring refuses: peer 0's second in the two rows where peer 1 was replaced, and none where every session ended. The new session's answer finds peer 1's ring free. No answer of an ended session holds a place or reaches peer 1, which receives the INVALIDATED of its new session's request where it has one. The write and the polls behind it count no dropped reply: the answer of an ended session is dropped uncounted.
#[test]
fn an_invalidated_of_a_session_that_ended_while_its_pair_was_held_is_not_kept() {
    use super::owner_drain_tests::invalidated;
    use crate::storage::page_coverage::{Cover, page_of};
    use crate::storage::store_tests::record;
    for row in ["replaced", "no successor", "replaced in flight"] {
        scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            let pages = record().pages;
            let mut names = (1..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
            let mut ask = |scene: &mut Scene<'_, '_>, peer: usize, slot: u16| {
                let name = names.next().unwrap();
                let at = request(slot, 1);
                let frame = scene.frame(peer, Kind::Invalidate, at, name, |header| {
                    header.allocation = 3;
                    header.offset = 5;
                });
                scene.inject(peer, &frame);
                scene.turns(4);
            };
            for (peer, slot) in [(0, 1), (0, 2), (1, 3), (1, 4)] {
                ask(&mut scene, peer, slot);
            }
            // In the third row the write carries the four pairs before the session changes.
            let begun = (row == "replaced in flight")
                .then(|| scene.owner.cover_begin(None, 0).unwrap().expect("a write"));
            let (live, reached) = match row {
                "replaced" => {
                    scene.reopen(1);
                    ask(&mut scene, 1, 5);
                    let kept = vec![(PeerId(0), request(2, 1))];
                    (kept, vec![request(5, 1)])
                }
                "replaced in flight" => {
                    scene.reopen(1);
                    (vec![(PeerId(0), request(2, 1))], Vec::new())
                }
                _ => {
                    scene.owner.end_sessions();
                    (Vec::new(), Vec::new())
                }
            };
            let dropped = scene.owner.serve_report().dropped_replies;
            let mut acknowledged = Vec::new();
            match begun {
                Some(write) => {
                    let reply = write.run(&mut client);
                    let ended = scene.owner.cover_end(reply, &mut acknowledged, 0);
                    assert!(matches!(ended, Ok(Cover::Done)), "{row}: {ended:?}");
                }
                None => scene
                    .owner
                    .cover_pending(&mut client, &mut acknowledged, 0)
                    .unwrap(),
            }
            assert_eq!(
                acknowledged.len(),
                4 + reached.len(),
                "{row}: one write covers each"
            );
            assert_eq!(scene.owner.held_invalidations(), 0, "{row}");
            let kept = scene.owner.kept_invalidated().into_iter();
            let kept: Vec<_> = kept.map(|(asker, _)| (asker.peer, asker.request)).collect();
            assert_eq!(kept, live, "{row}");
            scene.turns(4);
            assert_eq!(invalidated(&mut scene), reached, "{row}");
            assert_eq!(
                scene.owner.serve_report().dropped_replies,
                dropped,
                "{row}: no refused INVALIDATED counts as dropped, an ended session's among them"
            );
        });
    }
}

/// The planned exit's limit on an acknowledged INVALIDATE's answer. Sends toward peer 1 are blocked while the owner drains both stages, so its ring of one holds one INVALIDATED and the owner keeps two. A deadline's resume clears none of the three, and each is sent once sends resume. A planned withdrawal retires every peer: the kept answers leave with the one the ring took and had not sent, and none of the three is sent.
#[test]
fn a_deadline_s_resume_keeps_each_kept_invalidated_and_a_planned_withdrawal_sends_none() {
    use super::link::Faults;
    use super::owner::DrainStage;
    use super::owner_drain_tests::invalidated;
    use crate::failover::report::Resume;
    use crate::failover::serving::{Cause, Event};
    for withdrawn in [false, true] {
        scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
            let (_, asked) = keep_answers(&mut scene, 3);
            let blocked = Faults {
                would_block: 100,
                ..Faults::default()
            };
            scene.nets[1].borrow_mut().set_faults(0, blocked);
            for stage in [DrainStage::Fills, DrainStage::Mutations] {
                scene.owner.drain(stage, scene.turn * 100);
                scene.turns(2);
            }
            let mut sent: Vec<u64> = asked.iter().map(|(_, frame)| frame.request).collect();
            let kept = |scene: &Scene<'_, '_>| scene.owner.kept_invalidated().len();
            assert_eq!(kept(&scene), 2, "the drain drops no kept answer");
            if withdrawn {
                let withdraw = Event::Withdraw(Cause::Planned);
                scene.owner.authority_event(withdraw, scene.turn * 100);
                sent.clear();
            } else {
                assert!(scene.owner.resume(Resume::Deadline), "the tenure resumes");
                assert_eq!(kept(&scene), 2, "the resume clears no kept answer");
            }
            scene.nets[1].borrow_mut().set_faults(0, Faults::default());
            scene.turns(8);
            assert_eq!(invalidated(&mut scene), sent, "withdrawn: {withdrawn}");
            assert_eq!(scene.owner.kept_invalidated(), [], "withdrawn: {withdrawn}");
        });
    }
}

#[test]
fn a_second_fencing_install_is_refused() {
    use crate::storage::CacheVersion;
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        (scene.owner)
            .invalidate_interval(&key(5), versions(3, 5), 4, &mut WorkBudget::new(1 << 12))
            .unwrap();
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, [(key(5), versions(3, 5))]);
        let (spare, _) = fenced_coverage(&store, scene.owner.tenure());
        assert!(
            scene.owner.install_coverage(spare).is_err(),
            "a second install is refused"
        );
        assert!(
            !(scene.owner.coverage_mut().unwrap()).admits(&key(5), CacheVersion(4)),
            "the acknowledged interval stays covered"
        );
    });
}

#[test]
fn an_unfenced_fencing_is_refused() {
    scene(&PRINCIPALS, |mut scene| {
        let tenure = scene.owner.tenure();
        let unfenced = crate::storage::page_coverage::Fencing::new(
            &crate::storage::store_tests::record_under(tenure),
            tenure,
            4,
        )
        .unwrap();
        assert!(unfenced.coverage().is_none());
        assert!(
            scene.owner.install_coverage(unfenced).is_err(),
            "a fencing with an unfenced page is refused"
        );
    });
}

/// `Owner::install_coverage` rejects a fencing after this owner published a wire PUT and leaves the owner unfenced, because the coverage could include a version already resident and served.
#[test]
fn an_install_after_a_published_put_is_refused() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(100, 2);
        let serial = ready_named(&mut scene, request(1, 1), 5, &object);
        assert_eq!(
            finish_named(&mut scene, request(1, 1), serial, 5, &object),
            None
        );
        assert!(scene.visible(5));
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
        assert!(
            scene.owner.install_coverage(fencing).is_err(),
            "an install after a published PUT is refused"
        );
        assert!(scene.owner.coverage_mut().is_none());
    });
}

#[test]
fn a_fencing_of_another_tenure_is_refused() {
    use crate::storage::page_coverage::{Fencing, Progress};
    use crate::storage::store_tests::{client, record_under, seeded_under};
    scene(&PRINCIPALS, |mut scene| {
        let other = crate::storage::next_session();
        assert_ne!(other.get(), scene.owner.tenure().get());
        let store = seeded_under(&other);
        let mut client = client(&store);
        let record = record_under(&other);
        let mut fencing = Fencing::new(&record, &other, 4).unwrap();
        for at in 0..record.pages.get() {
            assert!((0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done)));
        }
        assert!(fencing.coverage().is_some(), "the fencing is complete");
        assert!(
            scene.owner.install_coverage(fencing).is_err(),
            "a fencing of another session of the shard is refused"
        );
        assert!(scene.owner.coverage_mut().is_none());
    });
}

#[test]
fn a_fencing_of_another_shard_is_refused() {
    use crate::net::ownership::Shard;
    use crate::storage::Session;
    use crate::storage::page_coverage::{Fencing, Progress};
    use crate::storage::store_tests::{client, record};
    scene(&PRINCIPALS, |mut scene| {
        let tenure = scene.owner.tenure();
        let other = crate::failover::records::ShardRecord {
            shard: Shard::new(8).unwrap(),
            generation: tenure.generation(),
            attempts: tenure.target().attempts - 1,
            ..record()
        };
        let store = crate::storage::store::sim::Shared::new();
        let mut client = client(&store);
        let read = client.create_shard(other).unwrap();
        let session = Session::activate(client.bump(&read).unwrap()).unwrap();
        assert_eq!(session.get(), tenure.get(), "only the shard differs");
        let mut fencing = Fencing::new(&other, &session, 4).unwrap();
        for at in 0..other.pages.get() {
            assert!((0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done)));
        }
        assert!(fencing.coverage().is_some(), "the fencing is complete");
        assert!(
            scene.owner.install_coverage(fencing).is_err(),
            "a fencing of shard 8 is refused by a shard 7 owner"
        );
        assert!(scene.owner.coverage_mut().is_none());
    });
}

/// `Owner::install_coverage` rejects a fencing after this owner published a local fill and leaves the owner unfenced, because the coverage could include a version already resident and served.
#[test]
fn an_install_after_a_published_local_fill_is_refused() {
    scene(&PRINCIPALS, |mut scene| {
        let body = payload(100, 6);
        let mut fill = crate::storage::owner_fixture::reserve_at(
            scene.storage,
            &key(5),
            crate::storage::CacheVersion(4),
            0,
            body.len(),
        )
        .unwrap();
        let mut taken = 0;
        while !scene.owner.fill_progress(&fill).is_ready() {
            if taken < body.len() {
                let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                taken += scene
                    .owner
                    .receive_fill(&mut fill, &body[taken..], &mut budget)
                    .unwrap_or(0);
            }
            scene.turns(1);
            assert!(scene.turn < 10_000, "the fill finished its writes");
        }
        drop(
            (scene.owner)
                .publish_fill(fill, u64::MAX, 2, &mut WorkBudget::new(1024))
                .unwrap(),
        );
        assert!(scene.visible(5));
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
        assert!(
            scene.owner.install_coverage(fencing).is_err(),
            "an install after a published local fill is refused"
        );
        assert!(scene.owner.coverage_mut().is_none());
    });
}

/// The repository client sends an INVALIDATE of k and the owner takes it, removing k at
/// once; the owner sends one INVALIDATED only after the page write that covers the interval is acknowledged, and
/// the client records it. An INVALIDATE whose interval is inverted refuses at parse and changes nothing, and the client
/// refuses to send one. Both clients' sessions activate through their handshakes; client 0 sends, since
/// the test injects client 1's other frames under its own sequence.
#[test]
fn invalidate_frames_reach_the_owner_and_invalidated_reaches_the_client() {
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let object = payload(100, 2);
        let serial = ready_named(&mut scene, request(1, 1), 5, &object);
        assert_eq!(
            finish_named(&mut scene, request(1, 1), serial, 5, &object),
            None
        );
        let inverted = scene.frame(1, Kind::Invalidate, request(2, 1), 5, |header| {
            header.allocation = 0
        });
        scene.inject_edited(1, &inverted, &[], |bytes| {
            bytes[72..80].copy_from_slice(&3u64.to_be_bytes());
            bytes[104..112].copy_from_slice(&2u64.to_be_bytes());
            reseal(bytes);
        });
        scene.turns(4);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert!(
            acknowledged.is_empty() && scene.visible(5),
            "an inverted interval changes nothing"
        );
        assert_eq!(
            scene.clients[0].invalidate(key(5), 3, 2),
            Err(super::client::PutRefused::Interval)
        );
        let request = scene.clients[0].invalidate(key(5), 3, 5).unwrap();
        let bytes = scene.nets[0]
            .borrow()
            .peek(1)
            .expect("the INVALIDATE toward the owner");
        let sent = parse(Crc32c::detect(), &bytes, false).unwrap().header();
        assert_eq!(
            (
                sent.kind,
                sent.request,
                sent.key,
                sent.allocation,
                sent.offset
            ),
            (Kind::Invalidate, request, key(5), 3, 5)
        );
        scene.turns(4);
        assert!(!scene.visible(5), "the INVALIDATE removes the key at once");
        let resent = scene.clients[0].invalidate(key(5), 3, 5).unwrap();
        assert_ne!(resent, request, "a resend carries a fresh request field");
        scene.turns(4);
        scene.clients[0].poll(scene.turn * 100);
        assert_eq!(
            scene.clients[0].take_invalidated(),
            None,
            "nothing acknowledges before the write"
        );
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(
            acknowledged,
            [(key(5), versions(3, 5))],
            "the resend coalesces with the held INVALIDATE"
        );
        scene.turns(4);
        scene.clients[0].poll(scene.turn * 100);
        assert_eq!(
            scene.clients[0].take_invalidated(),
            Some(super::client::Invalidated {
                request: resent,
                key: key(5),
                low: 3,
                high: 5,
                epoch: scene.clients[0].session_epoch().expect("an active session"),
            })
        );
        assert_eq!(scene.clients[0].take_invalidated(), None);
    });
}

/// For same-session INVALIDATEs of one entry delivered in reverse send order, the owner retains the asker with the higher authenticated sequence and acknowledges that request.
#[test]
fn a_reordered_resend_acknowledges_the_later_sent_request() {
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let interval = |header: &mut Header| {
            header.allocation = 3;
            header.offset = 5;
        };
        let first = scene.frame(1, Kind::Invalidate, request(1, 1), 5, interval);
        let second = scene.frame(1, Kind::Invalidate, request(2, 1), 5, interval);
        assert!(first.sequence < second.sequence);
        scene.inject(1, &second);
        scene.inject(1, &first);
        scene.turns(4);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, [(key(5), versions(3, 5))]);
        scene.turns(4);
        let sent = scene.sent_of(1, Kind::Invalidated);
        assert_eq!(
            sent.iter().map(|header| header.request).collect::<Vec<_>>(),
            [second.request],
            "the later-sent request is acknowledged"
        );
    });
}

/// Tenure 0 acknowledges INVALIDATE(k, [3, 5]) and crashes, with its INVALIDATED queued and unsent when
/// `emitted` is false, and sent and lost on the link when it is true. The acknowledged INVALIDATE is in the coverage
/// tenure 1 fences, which refuses a FILL of version 4.
fn crash_after_acknowledgment(emitted: bool) {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Fencing, Progress};
    use crate::storage::store_tests::client;
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut tenure) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let header = scene.frame(1, Kind::Invalidate, request(1, 1), 5, |header| {
            header.allocation = 3;
            header.offset = 5;
        });
        scene.inject(1, &header);
        scene.turns(4);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut tenure, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, [(key(5), versions(3, 5))]);
        if emitted {
            scene.turns(4);
            let sent = scene.sent_of(1, Kind::Invalidated);
            assert_eq!(
                sent.iter()
                    .map(|header| (header.allocation, header.offset))
                    .collect::<Vec<_>>(),
                [(3, 5)],
                "emitted, then lost"
            );
        } else {
            assert!(
                scene.sent_of(1, Kind::Invalidated).is_empty(),
                "acknowledged, not emitted"
            );
        }
        let next = crate::storage::next_session();
        let record = crate::storage::store_tests::record_under(&next);
        let mut later = Fencing::new(&record, &next, 4).unwrap();
        let mut successor = client(&store);
        for at in 0..record.pages.get() {
            assert!(
                (0..8).any(|_| later.fence(&mut successor, at) == Ok(Progress::Done)),
                "page {} fences",
                at
            );
        }
        for version in 3..=5 {
            assert!(
                later
                    .coverage()
                    .unwrap()
                    .covers(&key(5), CacheVersion(version))
            );
        }
        assert!(!later.admits(&key(5), CacheVersion(4)));
    });
}

#[test]
fn invalidate_ack_boundary_acknowledged_before_emission() {
    crash_after_acknowledgment(false);
}

#[test]
fn invalidate_ack_boundary_emitted_before_delivery() {
    crash_after_acknowledgment(true);
}

/// `Owner::publish_fill` aborts a version 4 local fill with `Superseded` and leaves it unmapped when the coverage
/// holds `[3, 5]` for its key after its writes finish; coverage of `[5, 9]` allows publication.
#[test]
fn a_covered_local_fill_is_refused_at_its_insert() {
    for ((low, high), covered) in [((3, 5), true), ((5, 9), false)] {
        scene(&PRINCIPALS, |mut scene| {
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            let body = payload(100, 6);
            let version = crate::storage::CacheVersion(4);
            let mut fill = crate::storage::owner_fixture::reserve_at(
                scene.storage,
                &key(5),
                version,
                0,
                body.len(),
            )
            .unwrap();
            let mut taken = 0;
            while !scene.owner.fill_progress(&fill).is_ready() {
                if taken < body.len() {
                    let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                    taken += scene
                        .owner
                        .receive_fill(&mut fill, &body[taken..], &mut budget)
                        .unwrap_or(0);
                }
                scene.turns(1);
                assert!(scene.turn < 10_000, "the fill finished its writes");
            }
            scene
                .owner
                .coverage_mut()
                .unwrap()
                .hold((key(5), versions(low, high)));
            let published = scene
                .owner
                .publish_fill(fill, u64::MAX, 2, &mut WorkBudget::new(1024));
            assert_eq!(published.is_err(), covered);
            if covered {
                assert_eq!(
                    published.err(),
                    Some(crate::storage::FillPublishError::Superseded)
                );
            }
            assert_eq!(scene.visible(5), !covered);
        });
    }
}

#[test]
fn a_covered_local_fill_takes_no_payload() {
    scene(&PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let body = payload(100, 6);
        let fill = crate::storage::owner_fixture::reserve_at(
            scene.storage,
            &key(5),
            crate::storage::CacheVersion(4),
            0,
            body.len(),
        );
        let mut fill = fill.unwrap();
        (scene.owner.coverage_mut().unwrap()).hold((key(5), versions(3, 5)));
        let volume = scene.owner.volume_report();
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        assert_eq!(
            scene.owner.receive_fill(&mut fill, &body, &mut budget),
            Err(crate::storage::ReceiveError::Revoked)
        );
        scene.turns(4);
        assert_eq!(scene.owner.volume_report(), volume);
        assert_eq!(
            (scene.owner)
                .publish_fill(fill, u64::MAX, 2, &mut WorkBudget::new(1024))
                .err(),
            Some(crate::storage::FillPublishError::Superseded)
        );
        assert!(!scene.visible(5));
    });
}

fn fenced_at_detached(
    scene: &mut Scene<'_, '_>,
) -> std::sync::Arc<crate::storage::page_coverage::Coverage> {
    assert_eq!(scene.owner.readiness(), crate::storage::Readiness::Detached);
    let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
    let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
    let coverage = std::sync::Arc::clone(fencing.shared().expect("every page is fenced"));
    scene.owner.install_coverage(fencing).unwrap();
    coverage
}

fn refuses_contended_while_initializing(scene: &mut Scene<'_, '_>) {
    for state in [
        crate::storage::Readiness::Detached,
        crate::storage::Readiness::Loading,
    ] {
        if state == crate::storage::Readiness::Loading {
            let loading = crate::storage::store_tests::start_loading(scene.storage);
            assert_eq!(loading, Ok(state));
        }
        let mut budget = WorkBudget::new(1 << 12);
        assert_eq!(
            (scene.owner)
                .invalidate_interval(&key(5), versions(3, 5), 4, &mut budget)
                .err(),
            Some(crate::storage::InvalidateError::Contended),
            "{state:?}: an INVALIDATE while the owner initializes a warm volume refuses Contended"
        );
        assert_eq!(
            budget.remaining(),
            1 << 12,
            "{state:?}: the refusal precedes the removal's hash pass and gate try"
        );
        assert!(
            (scene.owner.coverage_mut().unwrap()).admits(&key(5), crate::storage::CacheVersion(4)),
            "{state:?}: the refused INVALIDATE adds no coverage"
        );
        assert_eq!(
            scene.owner.held_invalidations(),
            0,
            "{state:?}: no pair queued"
        );
    }
}

#[test]
fn an_invalidate_while_a_warm_bootstrap_loads_refuses_contended_and_holds_nothing() {
    invalidates_while_initializing(true);
}

fn invalidates_while_initializing(warm: bool) {
    scene_unformatted(|mut scene| {
        let coverage = fenced_at_detached(&mut scene);
        if warm {
            let load = crate::storage::SlotLoad::handed(Vec::new());
            scene.owner.assume_warm(load, coverage).unwrap();
        }
        refuses_contended_while_initializing(&mut scene);
    });
}

/// Cold initialization makes the `Contended` assertion fail at `Readiness::Detached`.
#[test]
#[should_panic(expected = "Detached: an INVALIDATE while the owner initializes a warm volume")]
fn negative_control_an_invalidate_on_a_cold_owner_fails_the_contended_refusal() {
    invalidates_while_initializing(false);
}

#[test]
fn an_invalidate_while_a_cold_bootstrap_loads_holds_its_entry_and_queues_its_pair() {
    use crate::storage::Readiness::{Detached, Loading};
    scene_unformatted(|mut scene| {
        assert_eq!(scene.owner.readiness(), Detached);
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        for (held, (name, state)) in [(5, Detached), (6, Loading)].into_iter().enumerate() {
            if state == Loading {
                let loading = crate::storage::store_tests::start_loading(scene.storage);
                assert_eq!(loading, Ok(state));
            }
            let mut budget = WorkBudget::new(1 << 12);
            let removal =
                (scene.owner).invalidate_interval(&key(name), versions(3, 5), 4, &mut budget);
            assert!(matches!(removal, Ok(Some(_))), "{state:?}: {removal:?}");
            assert!(
                !(scene.owner.coverage_mut().unwrap())
                    .admits(&key(name), crate::storage::CacheVersion(4)),
                "{state:?}: the coverage holds the entry"
            );
            assert_eq!(
                scene.owner.held_invalidations(),
                held + 1,
                "{state:?}: the pair is queued"
            );
        }
    });
}

/// The write commands upload `serial` has submitted, in device order.
pub(super) fn written_by(
    scene: &Scene<'_, '_>,
    serial: u64,
) -> Vec<crate::oracle::CommandEvidence> {
    super::adapters::written_commands(scene.owner.volume_bound(), &scene.control.capture(), serial)
}

/// The turn's command bytes fund one full segment and its commands eight.
/// Peer 1's upload, admitted first, has four segments to write and peer 0's
/// upload one. No write ends. In the first turn peer 1's first segment
/// spends the bytes, and peer 0's upload, holding no command of its share of
/// two, has its segment staged and finds the turn's budget spent. The module
/// documentation's write-command rule makes the following turns lend
/// nothing, so peer 0's upload writes before peer 1 takes a command beyond
/// its share.
#[test]
fn a_spent_command_byte_budget_gives_the_next_command_to_the_peer_below_its_share() {
    let at = request(1, 1);
    let ordinals = |scene: &Scene<'_, '_>, serial: u64| -> Vec<u64> {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .iter()
        .map(|command| command.ordinal)
        .collect()
    };
    let config = OwnerConfig {
        put: PutConfig {
            command_bytes: 16384,
            ..OWNER.put
        },
        ..OWNER
    };
    // Four read records leave two write slots per peer, and three fill records provide six receive-write buffers.
    let storage = crate::storage::owner_fixture::storage_filling(4, 3);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let small = payload(FRAGMENT_LEN as usize, 25);
        let large = payload(6 * FRAGMENT_LEN as usize, 26);
        let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
        let waiter = ready_upload_from(&mut scene, 0, at, 6, &small);
        let (header, body) = scene.fragment_from(0, at, waiter, 6, &small, 0);
        scene.inject_edited(0, &header, &body, |_| {});
        let mut trace = Vec::new();
        for turn in 0..6 {
            for index in 0..6 {
                let (header, body) = scene.fragment_from(1, at, borrower, 5, &large, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            let waits = scene.owner.put_report().receive_waits;
            scene.polls(1);
            trace.push((
                ordinals(&scene, borrower).len(),
                ordinals(&scene, waiter).len(),
                scene.owner.put_lends(),
                scene.owner.put_report().receive_waits - waits,
            ));
            if turn == 0 {
                assert_eq!(
                    (trace[0].0, trace[0].1),
                    (1, 0),
                    "premise: peer 1's first segment spent the turn's command bytes before peer 0's upload wrote"
                );
            }
        }
        let (borrowed, waited) = (ordinals(&scene, borrower), ordinals(&scene, waiter));
        assert!(
            borrowed.len() >= 3 && !waited.is_empty(),
            "premise: both uploads wrote: {trace:?}"
        );
        assert!(
            waited[0] < borrowed[2],
            "peer 1 took a command beyond its share of two before peer 0's upload wrote; (peer 1's commands, peer 0's commands, the turn lent, receive waits) by turn: {trace:?}"
        );
    });
}

/// The turn's commands are eight. Peer 1's upload, admitted first, has four
/// segments to write, and its fragments arrive in the first two turns.
/// Peer 0's upload of five fragments copies its first four in the third
/// turn; the fourth fills the upload's second segment, which the volume
/// submits once full, and the receive returns the bytes it took before that
/// submit. With command bytes for many segments peer 0 writes that segment
/// in the third turn. With command bytes for one segment, peer 1 holds its
/// share of two commands before the third turn, the third turn's bytes go to
/// peer 1's third command, and peer 0's submit finds them spent. The module
/// documentation's write-command rule makes the following turns lend
/// nothing, so peer 0's upload writes before peer 1 takes a fourth command.
#[test]
fn a_submit_refused_inside_a_receive_gives_the_next_command_to_the_peer_below_its_share() {
    let at = request(1, 1);
    let ordinals = |scene: &Scene<'_, '_>, serial: u64| -> Vec<u64> {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .iter()
        .map(|command| command.ordinal)
        .collect()
    };
    for command_bytes in [1 << 20, 16384] {
        let config = OwnerConfig {
            put: PutConfig {
                command_bytes,
                ..OWNER.put
            },
            ..OWNER
        };
        let storage = crate::storage::owner_fixture::storage_filling(4, 3);
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let waiting = payload(5 * FRAGMENT_LEN as usize, 27);
            let large = payload(6 * FRAGMENT_LEN as usize, 28);
            let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
            let waiter = ready_upload_from(&mut scene, 0, at, 6, &waiting);
            let mut trace = Vec::new();
            for turn in 0..8 {
                for index in (0..6).filter(|_| turn < 2) {
                    let (header, body) = scene.fragment_from(1, at, borrower, 5, &large, index);
                    scene.inject_edited(1, &header, &body, |_| {});
                }
                for index in (0..5).filter(|_| turn >= 2) {
                    let (header, body) = scene.fragment_from(0, at, waiter, 6, &waiting, index);
                    scene.inject_edited(0, &header, &body, |_| {});
                }
                let waits = scene.owner.put_report().receive_waits;
                scene.polls(1);
                trace.push((
                    ordinals(&scene, borrower).len(),
                    ordinals(&scene, waiter).len(),
                    scene.owner.put_lends(),
                    scene.owner.put_report().receive_waits - waits,
                ));
            }
            if command_bytes > 16384 {
                assert_eq!(
                    trace[2].1, 1,
                    "premise: with bytes to spare peer 0's second segment submits in the third turn; (peer 1's commands, peer 0's commands, the turn lent, receive waits) by turn: {trace:?}"
                );
                return;
            }
            // Once peer 0 holds a command, its receive waits for a free buffer and lending stalls. `scene.turns(1)` completes writes and frees buffers so both uploads can progress.
            for _ in 0..40 {
                if ordinals(&scene, borrower).len() >= 4 {
                    break;
                }
                scene.turns(1);
            }
            assert_eq!(
                (trace[1].0, trace[2].0, trace[2].1),
                (2, 3, 0),
                "premise: peer 1 held its share of two before the third turn, whose bytes went to peer 1's third command; (peer 1's commands, peer 0's commands, the turn lent, receive waits) by turn: {trace:?}"
            );
            let (borrowed, waited) = (ordinals(&scene, borrower), ordinals(&scene, waiter));
            assert!(
                borrowed.len() >= 4 && !waited.is_empty(),
                "premise: both uploads wrote: {trace:?}"
            );
            assert!(
                waited[0] < borrowed[3],
                "peer 1 took a fourth command before peer 0's upload wrote; (peer 1's commands, peer 0's commands, the turn lent, receive waits) by turn: {trace:?}"
            );
        });
    }
}

/// What one poll of [`refused_lending`] showed: peer 1's write commands,
/// peer 0's, whether the turn lent, the device refusals and the refused
/// receives counted in it, and whether its copies ended inside a fragment.
type Lent = (usize, usize, bool, usize, u64, bool);

/// Two uploads under a budget of `commands` write commands a turn over four
/// write slots, two a peer, and six receive-write buffers: peer 1's of six
/// fragments, admitted first and holding one command, and peer 0's of
/// `waiter` fragments. The first poll sends peer 1's last two fragments,
/// poll `sent` sends peer 0's, and the device refuses one submit for each
/// `(poll, reason)` of `refused`, in that order. The disk is never ticked,
/// so no command ends. Returns what each of `polls` polls showed and the
/// receives that ended a PUT over the run.
fn refused_lending(
    commands: usize,
    waiter: u32,
    sent: usize,
    refused: &[(usize, RefusalReason)],
    polls: usize,
) -> (Vec<Lent>, u64) {
    let at = request(1, 1);
    let config = OwnerConfig {
        put: PutConfig {
            commands,
            ..OWNER.put
        },
        ..OWNER
    };
    let held = |scene: &Scene<'_, '_>, serial: u64| {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .len()
    };
    let (mut trace, mut ended) = (Vec::new(), 0);
    // Four read records leave two write slots per peer, and three fill records provide six receive-write buffers.
    let storage = crate::storage::owner_fixture::storage_filling(4, 3);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let large = payload(6 * FRAGMENT_LEN as usize, 41);
        let small = payload((waiter * FRAGMENT_LEN) as usize, 42);
        let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
        let waiting = ready_upload_from(&mut scene, 0, at, 6, &small);
        for index in 0..4 {
            let (header, body) = scene.fragment_from(1, at, borrower, 5, &large, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(1);
        assert_eq!(
            (held(&scene, borrower), held(&scene, waiting)),
            (1, 0),
            "premise: peer 1's first four fragments filled one segment"
        );
        let script = crate::storage::device::sim::Origin::Script;
        for poll in 0..polls {
            let batches = [(poll == 0, 1, 4..6), (poll == sent, 0, 0..waiter)];
            for (_, peer, fragments) in batches.into_iter().filter(|batch| batch.0) {
                let (serial, name, object) = if peer == 1 {
                    (borrower, 5, &large)
                } else {
                    (waiting, 6, &small)
                };
                for index in fragments {
                    let (header, body) = scene.fragment_from(peer, at, serial, name, object, index);
                    scene.inject_edited(peer, &header, &body, |_| {});
                }
            }
            for &(_, reason) in refused.iter().filter(|refusal| refusal.0 == poll) {
                scene
                    .control
                    .refuse_next(SubmitRefusal { reason, code: None });
            }
            let (refusals, waits) = (
                scene.control.refused(script),
                scene.owner.put_report().receive_waits,
            );
            scene.polls(1);
            trace.push((
                held(&scene, borrower),
                held(&scene, waiting),
                scene.owner.put_lends(),
                scene.control.refused(script) - refusals,
                scene.owner.put_report().receive_waits - waits,
                !scene
                    .owner
                    .put_turn_copy_bytes()
                    .is_multiple_of(FRAGMENT_LEN as usize),
            ));
        }
        ended = scene.owner.put_report().failed_receive;
    });
    (trace, ended)
}

/// The write-command rule of the PUT core's module documentation, for a
/// submit the device refuses: a turn in which a PUT of a peer below its
/// share has a write to submit and finds no command it may take, because
/// the device refused the submit, is followed by a turn that lends nothing.
/// [`refused_lending`], at one write command a turn, sets peer 1 at its
/// share of two after the first poll and at three after the second, which
/// lends, while peer 0's upload finds the turn's one command spent. In the
/// third poll, which lends nothing, the device refuses peer 0's submit.
/// With one fragment, the refusal lands
/// inside the receive that takes it, and the same pass finds the budget
/// spent; the device refuses again in the fourth poll, on the retry of the
/// staged segment, a refused receive. With four fragments sent in the second
/// poll, the third poll's receive copies up to the end of peer 0's second
/// segment, inside its last fragment, and returns the bytes it took after
/// the refusal. Either way the poll after the last refusal lends nothing,
/// and peer 0 writes before peer 1 takes a fourth command.
#[test]
fn a_submit_the_device_refuses_for_the_peer_below_its_share_ends_the_lending() {
    const FULL: RefusalReason = RefusalReason::QueueFull;
    // (fragments of peer 0's upload, the poll that sends them, the submits the device refuses, each by its poll)
    for (waiter, sent, refused) in [(1, 1, &[(2, FULL), (3, FULL)][..]), (4, 1, &[(2, FULL)])] {
        let (trace, _) = refused_lending(1, waiter, sent, refused, 6);
        let last = refused[refused.len() - 1].0;
        let premise: &[Lent] = if waiter == 1 {
            &[
                (2, 0, true, 0, 0, false),
                (3, 0, true, 0, 1, false),
                (3, 0, false, 1, 0, false),
                (3, 0, false, 1, 1, false),
            ]
        } else {
            &[
                (2, 0, true, 0, 0, false),
                (3, 0, true, 0, 1, false),
                (3, 0, false, 1, 0, true),
            ]
        };
        assert_eq!(
            &trace[..=last],
            premise,
            "premise: peer 1 held three commands and peer 0 none when the device refused peer 0's submit in a turn that lent nothing; (peer 1's commands, peer 0's commands, the turn lent, device refusals, refused receives, copies inside a fragment) by poll"
        );
        let fourth = trace.iter().position(|lent| lent.0 > 3);
        let wrote = trace.iter().position(|lent| lent.1 > 0);
        assert!(
            !trace[last + 1].2
                && wrote.is_some_and(|wrote| fourth.is_none_or(|fourth| wrote < fourth)),
            "the turn after the refusal lends nothing and peer 0 writes before peer 1 takes a fourth command; {waiter} fragments; (peer 1's commands, peer 0's commands, the turn lent, device refusals, refused receives, copies inside a fragment) by poll: {trace:?}"
        );
    }
}

/// The write-command rule of the PUT core's module documentation, for a
/// wait that ends in the turn that noted it: under a budget of two write
/// commands a turn, the device refuses a submit of the peer below its share
/// and the same turn retries it. [`refused_lending`] leaves peer 1 at four
/// commands, beyond its share of two, with every unit submitted after the
/// second poll, and peer 0 at none. The third poll, which lends, takes peer
/// 0's one fragment whole, the device refuses the submit of its segment
/// `QueueFull`, and the upload's next pass retries the staged segment on
/// the turn's second command. In one arm the device accepts the retry; in
/// the other it refuses the retry `InvalidRange`, which ends the upload.
/// Either way the fourth poll lends nothing and the fifth lends.
#[test]
fn a_refused_submit_retried_in_its_own_turn_ends_the_lending_for_one_turn() {
    const FULL: RefusalReason = RefusalReason::QueueFull;
    // (the third poll's refusals, what the third poll showed, the receives that ended a PUT)
    for (refused, third, ended) in [
        (&[(2, FULL)][..], (4, 1, true, 1, 0, false), 0),
        (
            &[(2, FULL), (2, RefusalReason::InvalidRange)],
            (4, 0, true, 2, 0, false),
            1,
        ),
    ] {
        let (trace, failed) = refused_lending(2, 1, 2, refused, 5);
        assert_eq!(
            (&trace[..3], failed),
            (
                &[(2, 0, true, 0, 1, false), (4, 0, true, 0, 0, false), third][..],
                ended,
            ),
            "premise: in a turn that lent, with peer 0 below its share, the device refused peer 0's submit and the same turn retried it with no refused receive, so that peer 0 took a command or a receive ended its upload; ((peer 1's commands, peer 0's commands, the turn lent, device refusals, refused receives, copies inside a fragment) by poll, the receives that ended a PUT)"
        );
        assert!(
            !trace[3].2,
            "the turn after the refusal lends nothing, though the refusal's turn accepted the retry or ended the upload; refusals {refused:?}; (peer 1's commands, peer 0's commands, the turn lent, device refusals, refused receives, copies inside a fragment) by poll: {trace:?}"
        );
        assert!(
            trace[4].2,
            "the second turn after the refusal lends: the upload keeps one turn from lending; refusals {refused:?}; (peer 1's commands, peer 0's commands, the turn lent, device refusals, refused receives, copies inside a fragment) by poll: {trace:?}"
        );
    }
}

/// The write-command rule of the PUT core's module documentation, for an
/// empty buffer pool: a turn in which a PUT of a peer below its share has a
/// write to submit and finds no buffer for it is followed by a turn that
/// lends nothing. [`refused_lending`], at one write command a turn, sends
/// peer 0's four fragments with peer 1's last two.
/// Peer 1 holds its share of two after the first poll.
/// In the second poll, which lends nothing, peer 0 writes its second
/// segment and its receive stops inside its last fragment for want of a
/// third buffer. Peer 1 takes a third command in the third poll, which
/// lends, and peer 0's receive finds the turn's command spent. Peer
/// 1 then holds four of the six buffers and peer 0 the other two, so in the
/// fourth poll, which lends nothing and has its command to spare, peer 0's
/// receive of its last fragment's tail is refused for an empty pool. While
/// peer 0 waits below its share for that buffer no turn lends, and peer 1
/// takes no fourth command.
#[test]
fn a_receive_refused_for_an_empty_pool_for_the_peer_below_its_share_ends_the_lending() {
    let (trace, _) = refused_lending(1, 4, 0, &[], 6);
    assert_eq!(
        trace[..4],
        [
            (2, 0, true, 0, 0, false),
            (2, 1, false, 0, 0, true),
            (3, 1, true, 0, 1, false),
            (3, 1, false, 0, 1, false),
        ],
        "premise: in a turn that lent nothing peer 0's receive was refused with no device refusal, peer 1 holding three commands and peer 0 one of the four write slots; (peer 1's commands, peer 0's commands, the turn lent, device refusals, refused receives, copies inside a fragment) by poll"
    );
    assert!(
        trace[4..]
            .iter()
            .all(|&(borrowed, waited, lent, ..)| (borrowed, waited, lent) == (3, 1, false)),
        "while peer 0 waits below its share for a buffer, no turn lends and peer 1 takes no fourth command; (peer 1's commands, peer 0's commands, the turn lent, device refusals, refused receives, copies inside a fragment) by poll: {trace:?}"
    );
}

/// The write-command rule of the PUT core's module documentation, for a
/// buffer wait at the end of an extent's first segment: a receive that
/// copies to that end, which submits nothing until the extent's payload is
/// complete, and finds no buffer for the next segment returns the bytes it
/// took with no write command, and the next turn lends nothing. Two fill
/// records give the scene four receive-write buffers. Peer 1's first four
/// fragments leave its first segment staged, its second submitted and its
/// third receiving, three buffers. Peer 0's upload of two fragments primes
/// with the fourth and, in the second poll, copies to the end of its first
/// segment inside its second fragment.
///
/// Peer 0 goes on waiting, so the third poll asks for a further turn that
/// lends nothing. The fourth poll's reclaim recovers the owner's port, and
/// that turn ends ahead of its stages and runs no PUT: the turn that lends
/// nothing is the fifth, the next one that runs the stages.
#[test]
fn a_receive_that_stops_for_a_buffer_at_the_end_of_a_first_segment_ends_the_lending() {
    let at = request(1, 1);
    let storage = crate::storage::owner_fixture::storage_filling(4, 2);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let large = payload(6 * FRAGMENT_LEN as usize, 43);
        let small = payload(2 * FRAGMENT_LEN as usize, 44);
        let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
        let waiter = ready_upload_from(&mut scene, 0, at, 6, &small);
        for index in 0..4 {
            let (header, body) = scene.fragment_from(1, at, borrower, 5, &large, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(1);
        assert_eq!(
            (written_by(&scene, borrower).len(), scene.owner.put_lends()),
            (1, true),
            "premise: peer 1's first four fragments submitted one segment in a turn that lent"
        );
        for index in 0..2 {
            let (header, body) = scene.fragment_from(0, at, waiter, 6, &small, index);
            scene.inject_edited(0, &header, &body, |_| {});
        }
        let waits = scene.owner.put_report().receive_waits;
        scene.polls(1);
        assert_eq!(
            (
                written_by(&scene, waiter).len(),
                scene.owner.put_report().receive_waits - waits,
                scene
                    .owner
                    .put_turn_copy_bytes()
                    .is_multiple_of(FRAGMENT_LEN as usize),
            ),
            (0, 0, false),
            "premise: peer 0's receive stopped inside its second fragment with no write command and no refused receive"
        );
        scene.polls(1);
        assert!(
            !scene.owner.put_lends(),
            "the turn after peer 0's receive stopped for a buffer below its share lends nothing"
        );
        RECLAIM_RECOVERS.set(true);
        scene.polls(1);
        assert_eq!(
            scene.owner.turn_stages(),
            (0, 0),
            "premise: the fourth poll ended behind a recovery, ahead of its stages"
        );
        scene.polls(1);
        assert!(
            !scene.owner.put_lends(),
            "the turn behind one that ended behind a recovery lends nothing"
        );
    });
}

/// The write-command rule of the PUT core's module documentation: a turn in
/// which a PUT with a write to submit, of a peer holding fewer commands than
/// its share, finds no command it may take is followed by a turn that lends
/// nothing. Peer 0 has two uploads and a share of half the write share. Its second upload
/// holds the peer's share with every unit submitted, peer 1's upload
/// holds the rest of the idle volume's write room with segments waiting,
/// and peer 0's first upload waits with a write to submit. One of the second
/// upload's commands ends. In the turn that sees the terminal, peer 1's
/// upload, admitted first, takes the freed command, and peer 0's waiting
/// upload finds none while its peer holds fewer commands than its share. The next turn lends
/// nothing, and the waiting upload writes before peer 1 takes a further
/// command, whichever of peer 0's uploads the progress pass visits first.
#[test]
fn a_command_ended_on_a_peers_other_upload_leaves_the_peer_below_its_share_in_that_turn() {
    let commands = |scene: &Scene<'_, '_>, serial: u64| written_by(scene, serial).len();
    let config = OwnerConfig {
        request_slots: 6,
        peer_requests: 3,
        serve: ServeConfig {
            slots: 6,
            ..OWNER.serve
        },
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            ..OWNER.put
        },
        ..OWNER
    };
    // The progress pass visits uploads in admission order, so the two orders of peer 0's uploads cover the waiting upload visited before and after the upload whose command ended.
    for holder_first in [true, false] {
        let storage = lending_storage(6, 4, 6);
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let (at, second) = (request(1, 1), request(0, 1));
            let (room, share) = (
                scene.owner.volume_write_room(),
                scene.owner.put_peer_share(),
            );
            let large = payload(LENDING_FRAGMENTS * FRAGMENT_LEN as usize, 31);
            let small = payload(FRAGMENT_LEN as usize, 32);
            // With `2 * share - 1` fragments, the holder's object fills its peer's share.
            let shared = payload((2 * share - 1) * FRAGMENT_LEN as usize, 34);
            let lender = ready_upload_from(&mut scene, 1, at, 5, &large);
            let (waiter, holder) = if holder_first {
                let holder = ready_upload_from(&mut scene, 0, second, 7, &shared);
                (ready_upload_from(&mut scene, 0, at, 6, &small), holder)
            } else {
                let waiter = ready_upload_from(&mut scene, 0, at, 6, &small);
                (waiter, ready_upload_from(&mut scene, 0, second, 7, &shared))
            };
            Feeding::new(0, second, (holder, 7), &shared).fill_to(&mut scene, share);
            let own = written_by(&scene, holder);
            assert_eq!(own.len(), share, "premise: peer 0 holds its share");
            for command in &own {
                scene
                    .control
                    .hold(crate::storage::CommandToken::from_raw(command.token));
            }
            let mut lending = Feeding::new(1, at, (lender, 5), &large);
            lending.fill_to(&mut scene, room - share);
            lending.feed(&mut scene, 4);
            let lent = written_by(&scene, lender);
            assert_eq!(
                lent.len(),
                room - share,
                "premise: peer 1 holds the rest of the idle volume's write room, with segments waiting"
            );
            for command in &lent {
                scene
                    .control
                    .hold(crate::storage::CommandToken::from_raw(command.token));
            }
            let (header, body) = scene.fragment_from(0, at, waiter, 6, &small, 0);
            scene.inject_edited(0, &header, &body, |_| {});
            scene.polls(2);
            assert_eq!(commands(&scene, waiter), 0, "premise: no command is free");
            assert!(
                scene.owner.put_lends(),
                "premise: peer 0 holds its share, so its waiting upload stops no lending"
            );
            scene
                .control
                .release(crate::storage::CommandToken::from_raw(own[0].token));
            scene.turns(1);
            let taken = room - share + 1;
            assert_eq!(
                (commands(&scene, lender), commands(&scene, waiter)),
                (taken, 0),
                "premise: peer 1's upload, admitted first, takes the freed command in a turn that lends"
            );
            let mut trace = Vec::new();
            for _ in 0..4 {
                scene.turns(1);
                trace.push((
                    commands(&scene, lender),
                    commands(&scene, waiter),
                    scene.owner.put_lends(),
                ));
                if commands(&scene, waiter) == 1 {
                    break;
                }
            }
            assert_eq!(
                trace,
                [(taken, 1, false)],
                "holder first {holder_first}: the turn after peer 0's upload found no command lends nothing, and that upload writes before peer 1 takes a further command"
            );
        });
    }
}

/// An upload of 33 fragments spans two extents, the first carrying the first
/// 31 fragments' payload. Its client sends each fragment the grant admits up
/// to the 31st and then nothing until the 30th turn. The disk completes every
/// write. With command bytes to spare, the upload submits all 16 of the first
/// extent's segments while the client is still sending. With command bytes
/// for one segment a turn, a turn's copy fills more segments than its bytes
/// fund, so a submit is refused and its segment stays staged. The storage
/// contract is that the next receive retries it, with or without bytes. The
/// module documentation's write-command rule bounds the wait of a peer below
/// its share by the terminals of commands held beyond the other peers' shares
/// and the budget earlier admissions take. No other upload holds a command or
/// takes budget, so the upload submits the first extent's last segments
/// before its client sends again.
#[test]
fn a_segment_staged_at_an_extent_end_is_submitted_before_the_client_sends_again() {
    let at = request(1, 1);
    let written = |scene: &Scene<'_, '_>, serial: u64| {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .len()
    };
    for command_bytes in [1 << 20, 16384] {
        let config = OwnerConfig {
            put: PutConfig {
                command_bytes,
                ..OWNER.put
            },
            ..OWNER
        };
        let storage = crate::storage::owner_fixture::sequence_storage_with_body(
            33 * FRAGMENT_LEN as usize,
            crate::storage::owner_fixture::Shape {
                units: 512,
                slots: 8,
            },
        );
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let object = payload(33 * FRAGMENT_LEN as usize, 31);
            let serial = ready_upload_from(&mut scene, 0, at, 6, &object);
            let (mut next, mut grant) = (0, 4);
            // (turn, the upload's written commands, the turn lent, the grant)
            let mut trace = Vec::new();
            for turn in 0..30 {
                for ack in acks(&scene.replies(0)) {
                    grant = grant.max(ack.2);
                }
                while next < grant.min(31) {
                    let (header, body) = scene.fragment_from(0, at, serial, 6, &object, next);
                    scene.inject_edited(0, &header, &body, |_| {});
                    next += 1;
                }
                scene.turns(1);
                trace.push((
                    turn,
                    written(&scene, serial),
                    scene.owner.put_lends(),
                    grant,
                ));
            }
            assert_eq!(
                next, 31,
                "premise: the client sent the first 31 fragments: {trace:?}"
            );
            assert_eq!(
                written(&scene, serial),
                16,
                "the upload submitted every segment of its first extent before its client sent again; command bytes {command_bytes}; (turn, written commands, the turn lent, grant): {trace:?}"
            );
        });
    }
}

/// The upload of the test above, now with another peer's upload admitted
/// first. Command bytes fund one segment a turn. From the turn the first
/// upload's extent ends, the other upload's client sends two fragments a turn,
/// so each turn's bytes go to the earlier admission and the first upload's
/// retries of its staged segments are refused. The module documentation's write-command rule bounds its wait by the budget
/// the earlier admission takes, so once that upload's fragments end, the first
/// upload submits the last segments of its first extent before its client
/// sends again.
#[test]
fn a_staged_segment_whose_retry_is_refused_is_submitted_once_the_budget_frees() {
    let at = request(1, 1);
    let written = |scene: &Scene<'_, '_>, serial: u64| {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .len()
    };
    let config = OwnerConfig {
        put: PutConfig {
            command_bytes: 16384,
            ..OWNER.put
        },
        ..OWNER
    };
    let storage = crate::storage::owner_fixture::sequence_storage_with_body(
        33 * FRAGMENT_LEN as usize,
        crate::storage::owner_fixture::Shape {
            units: 512,
            slots: 8,
        },
    );
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let other = payload(20 * FRAGMENT_LEN as usize, 32);
        let object = payload(33 * FRAGMENT_LEN as usize, 31);
        let earlier = ready_upload_from(&mut scene, 1, at, 5, &other);
        let serial = ready_upload_from(&mut scene, 0, at, 6, &object);
        let (mut next, mut grant) = (0, 4);
        let (mut sent, mut granted) = (0, 4);
        // (turn, the upload's written commands, the earlier upload's written commands)
        let mut trace = Vec::new();
        for turn in 0..40 {
            for ack in acks(&scene.replies(0)) {
                grant = grant.max(ack.2);
            }
            for ack in acks(&scene.replies(1)) {
                granted = granted.max(ack.2);
            }
            while next < grant.min(31) {
                let (header, body) = scene.fragment_from(0, at, serial, 6, &object, next);
                scene.inject_edited(0, &header, &body, |_| {});
                next += 1;
            }
            if next == 31 {
                for _ in 0..2 {
                    if sent < granted.min(20) {
                        let (header, body) = scene.fragment_from(1, at, earlier, 5, &other, sent);
                        scene.inject_edited(1, &header, &body, |_| {});
                        sent += 1;
                    }
                }
            }
            scene.turns(1);
            trace.push((turn, written(&scene, serial), written(&scene, earlier)));
        }
        assert_eq!(
            (next, sent),
            (31, 20),
            "premise: the clients sent the first 31 fragments and the other object: {trace:?}"
        );
        assert_eq!(
            written(&scene, serial),
            16,
            "the upload submitted every segment of its first extent before its client sent again; (turn, written commands, the earlier upload's written commands): {trace:?}"
        );
    });
}

/// The write-command rule of the PUT core's module documentation: a turn in
/// which a PUT with a write to submit, of a peer holding fewer commands than
/// its share, finds no command it may take, because the turn's budget is
/// spent, is followed by a turn that lends nothing. Here the PUT finds none
/// inside a receive: the turn's command bytes cover one segment, peer 1's
/// upload, admitted first, takes them, and peer 0's upload fills a segment
/// whose submit the budget refuses. Peer 0 has a share of one and a second
/// upload that holds one command. When that command ended before the turn,
/// peer 0 holds none, so the next turn lends nothing and peer 0's segment
/// is written before peer 1 takes a second command, whichever of peer 0's
/// uploads the progress pass visits first. In the sibling runs the command
/// has not ended, peer 0 holds its share, and the next turn lends.
#[test]
fn a_submit_refused_inside_a_receive_after_a_command_ended_on_the_peers_other_upload_stops_the_lending()
 {
    let commands = |scene: &Scene<'_, '_>, serial: u64| written_by(scene, serial).len();
    let config = OwnerConfig {
        request_slots: 6,
        peer_requests: 3,
        serve: ServeConfig {
            slots: 6,
            ..OWNER.serve
        },
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            command_bytes: 16384,
            ..OWNER.put
        },
        ..OWNER
    };
    // The progress pass visits uploads in admission order, so the two orders of peer 0's uploads cover the upload whose submit is refused visited before and after the upload whose command ended.
    for (holder_first, ended) in [(true, false), (false, false), (true, true), (false, true)] {
        let storage = crate::storage::owner_fixture::storage_for_puts(6, 4);
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let (at, second) = (request(1, 1), request(0, 1));
            let large = payload(6 * FRAGMENT_LEN as usize, 31);
            let waiting = payload(5 * FRAGMENT_LEN as usize, 32);
            let small = payload(FRAGMENT_LEN as usize, 33);
            let lender = ready_upload_from(&mut scene, 1, at, 5, &large);
            let (waiter, holder) = if holder_first {
                let holder = ready_upload_from(&mut scene, 0, second, 7, &small);
                (ready_upload_from(&mut scene, 0, at, 6, &waiting), holder)
            } else {
                let waiter = ready_upload_from(&mut scene, 0, at, 6, &waiting);
                (waiter, ready_upload_from(&mut scene, 0, second, 7, &small))
            };
            let (header, body) = scene.fragment_from(0, second, holder, 7, &small, 0);
            scene.inject_edited(0, &header, &body, |_| {});
            scene.polls(3);
            let own = written_by(&scene, holder);
            assert_eq!(own.len(), 1, "premise: peer 0 holds its share of one");
            let own = crate::storage::CommandToken::from_raw(own[0].token);
            scene.control.hold(own);
            for index in 0..6 {
                let (header, body) = scene.fragment_from(1, at, lender, 5, &large, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            for index in 0..4 {
                let (header, body) = scene.fragment_from(0, at, waiter, 6, &waiting, index);
                scene.inject_edited(0, &header, &body, |_| {});
            }
            if ended {
                scene.control.release(own);
            }
            let waits = scene.owner.put_report().command_waits;
            scene.turns(1);
            for command in written_by(&scene, lender) {
                scene
                    .control
                    .hold(crate::storage::CommandToken::from_raw(command.token));
            }
            assert_eq!(
                (
                    commands(&scene, lender),
                    commands(&scene, waiter),
                    scene.owner.put_report().command_waits - waits,
                    scene.owner.put_lends(),
                ),
                (1, 0, 0, true),
                "premise, holder first {holder_first}, ended {ended}: in a turn that lends, peer 1's upload takes the turn's command bytes and peer 0's upload writes nothing, with no fragment left held for a command"
            );
            scene.turns(1);
            let next = (
                commands(&scene, lender),
                commands(&scene, waiter),
                scene.owner.put_lends(),
            );
            if ended {
                assert_eq!(
                    next,
                    (1, 1, false),
                    "holder first {holder_first}: peer 0 held no command when its upload's submit was refused, so the next turn lends nothing and that upload writes before peer 1 takes a second command"
                );
            } else {
                assert_eq!(
                    next,
                    (2, 0, true),
                    "premise, holder first {holder_first}: peer 0 holds its share, so its refused submit stops no lending"
                );
            }
        });
    }
}

fn beside_a_borrower_s_pair(
    borrower_first: bool,
    freed: &[usize],
) -> (usize, Vec<(bool, [usize; 2])>) {
    let at = request(1, 1);
    let (mut room, mut shown) = (0, Vec::new());
    let storage = lending_storage(4, crate::storage::owner_fixture::PUTS, 5);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        room = scene.owner.volume_write_room();
        let share = scene.owner.put_peer_share();
        assert!(
            share == 2 && room >= 6,
            "premise: a share of {share} in a room of {room}"
        );
        let large = payload((2 * room + 1) * FRAGMENT_LEN as usize, 41);
        let small = payload(4 * FRAGMENT_LEN as usize, 42);
        let (borrower, waiter) = match borrower_first {
            true => {
                let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
                (borrower, ready_upload_from(&mut scene, 0, at, 6, &small))
            }
            false => {
                let waiter = ready_upload_from(&mut scene, 0, at, 6, &small);
                (ready_upload_from(&mut scene, 1, at, 5, &large), waiter)
            }
        };
        let mut feeding = Feeding::new(1, at, (borrower, 5), &large);
        feeding.fill_to(&mut scene, room - 1);
        feeding.feed(&mut scene, 6);
        let mut held: Vec<u64> = written_by(&scene, borrower)
            .iter()
            .map(|sent| sent.token)
            .collect();
        assert_eq!(
            (held.len(), scene.owner.volume_write_room()),
            (room - 1, 1),
            "premise: the borrower's last two commands wait beside one free place"
        );
        for &token in &held {
            scene.control.hold(CommandToken::from_raw(token));
        }
        for index in 0..4 {
            let (header, body) = scene.fragment_from(0, at, waiter, 6, &small, index);
            scene.inject_edited(0, &header, &body, |_| {});
        }
        for &free in freed {
            for token in held.drain(..free) {
                scene.control.release(CommandToken::from_raw(token));
            }
            let before = written_by(&scene, waiter).len();
            scene.turns(1);
            for sent in written_by(&scene, waiter).iter().skip(before) {
                scene.control.hold(CommandToken::from_raw(sent.token));
            }
            let sent = [borrower, waiter].map(|serial| written_by(&scene, serial).len());
            shown.push((scene.owner.put_lends(), sent));
        }
    });
    (room, shown)
}

#[test]
fn a_peer_below_its_share_takes_the_free_place_while_a_borrower_s_last_two_commands_wait() {
    for borrower_first in [true, false] {
        let (room, shown) = beside_a_borrower_s_pair(borrower_first, &[0, 0, 1, 1]);
        let own = room - 1;
        assert_eq!(
            shown,
            [
                (true, [own, 0]),
                (false, [own, 1]),
                (false, [own, 1]),
                (false, [own, 3]),
            ],
            "borrower first {borrower_first}: the turn behind the waiter's first wait lends nothing and gives it the free place, and the next two ends are its last two commands'"
        );
    }
}

#[test]
fn a_borrower_s_last_two_commands_leave_beside_a_peer_that_sends_without_a_pause() {
    let at = request(1, 1);
    let storage = lending_storage(4, crate::storage::owner_fixture::PUTS, 5);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.bound_open_writes(3);
        let (room, share) = (
            scene.owner.volume_write_room(),
            scene.owner.put_peer_share(),
        );
        assert_eq!(
            (room, share),
            (3, 2),
            "premise: the two shares pass the room, so the peer that sends can take each place as it comes free"
        );
        let large = payload((2 * room + 1) * FRAGMENT_LEN as usize, 41);
        let stream = payload(LENDING_FRAGMENTS * FRAGMENT_LEN as usize, 42);
        let sender = ready_upload_from(&mut scene, 0, at, 6, &stream);
        let borrower = ready_upload_from(&mut scene, 1, at, 5, &large);
        let mut feeding = Feeding::new(1, at, (borrower, 5), &large);
        feeding.fill_to(&mut scene, room - 1);
        feeding.feed(&mut scene, 6);
        let own = written_by(&scene, borrower).len();
        assert_eq!((own, scene.owner.volume_write_room()), (room - 1, 1));
        let sent = |scene: &Scene<'_, '_>, serial: u64| -> Vec<u64> {
            written_by(scene, serial)
                .iter()
                .map(|sent| sent.token)
                .collect()
        };
        for token in sent(&scene, borrower) {
            scene.control.hold(CommandToken::from_raw(token));
        }
        let mut sending = Feeding::new(0, at, (sender, 6), &stream);
        sending.feed(&mut scene, 8);
        assert_eq!(
            (sent(&scene, sender).len(), scene.owner.volume_write_room()),
            (1, 0),
            "premise: the other peer took the free place and waits for its second"
        );
        for token in sent(&scene, sender) {
            scene.control.hold(CommandToken::from_raw(token));
        }
        let below = own - share + 1;
        let mut ended = [0, 0];
        let mut left = None;
        for turn in 0..2 * below + 2 {
            for _ in 0..2 {
                sending.feed(&mut scene, 1);
                for token in sent(&scene, sender).into_iter().skip(ended[1]) {
                    scene.control.hold(CommandToken::from_raw(token));
                }
            }
            let of = turn % 2;
            let token = sent(&scene, [borrower, sender][of])[ended[of]];
            scene.control.release(CommandToken::from_raw(token));
            ended[of] += 1;
            scene.turns(1);
            if sent(&scene, borrower).len() == own + 2 {
                left = Some(turn + 1);
                break;
            }
        }
        assert!(
            left.is_some(),
            "one write ends a turn, by turns the borrower's and the other peer's: {below} ends of its own bring the borrower below its share of {share}, and its last two leave within two more; the other peer sent {} commands meanwhile",
            sent(&scene, sender).len()
        );
        assert!(
            ended[1] > 0,
            "premise: the other peer's commands end and it sends on"
        );
    });
}

#[test]
fn a_turn_that_lends_nothing_gives_both_commands_of_a_record_to_a_peer_whose_share_is_one() {
    let storage = lending_storage(6, 2, 6);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let room = scene.owner.volume_write_room();
        assert_eq!(
            scene.owner.put_peer_share(),
            1,
            "premise: a share of one write"
        );
        assert!(room >= 2, "premise: two writes may stand out at once");
        let large = payload((2 * room - 1) * FRAGMENT_LEN as usize, 41);
        let pair = payload(3 * FRAGMENT_LEN as usize, 42);
        let holder = ready_upload_from(&mut scene, 1, at, 5, &large);
        let waiter = ready_upload_from(&mut scene, 0, at, 6, &pair);
        Feeding::new(1, at, (holder, 5), &large).fill_to(&mut scene, room);
        let own = written_by(&scene, holder);
        assert_eq!(
            own.len(),
            room,
            "premise: the other peer holds every write command"
        );
        for command in &own {
            (scene.control).hold(crate::storage::CommandToken::from_raw(command.token));
        }
        for index in 0..3 {
            let (header, body) = scene.fragment_from(0, at, waiter, 6, &pair, index);
            scene.inject_edited(0, &header, &body, |_| {});
        }
        scene.polls(2);
        assert_eq!(
            written_by(&scene, waiter).len(),
            0,
            "premise: no command is free"
        );
        for command in &own {
            (scene.control).release(crate::storage::CommandToken::from_raw(command.token));
        }
        scene.turns(1);
        assert_eq!(
            (scene.owner.put_lends(), written_by(&scene, waiter).len()),
            (false, 2),
            "the turn that sees the ends lends nothing, and the record's two commands leave in it"
        );
    });
}

/// The write-command rule of the PUT core's module documentation: in a turn
/// that lends nothing a PUT takes a command while its peer holds fewer than
/// its share, and such a peer waits for at most the terminals of the commands
/// held beyond the other peers' shares and for the budget earlier admissions
/// take. The idle volume admits `room` write commands and each peer's share is
/// half the write share. Peer 0's holder upload has submitted every unit and holds all `room` commands,
/// so peer 1's upload, holding none, finds none and the next turn lends
/// nothing. The holder's commands end. In the turn that sees the terminals
/// peer 0 holds no command and `room` commands are free, so peer 0's waiting upload
/// takes one, whichever of peer 0's uploads the progress pass visits first.
#[test]
fn a_turn_that_lends_nothing_gives_a_command_to_a_peer_whose_other_uploads_commands_ended() {
    let commands = |scene: &Scene<'_, '_>, serial: u64| written_by(scene, serial).len();
    let config = OwnerConfig {
        request_slots: 6,
        peer_requests: 3,
        serve: ServeConfig {
            slots: 6,
            ..OWNER.serve
        },
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            ..OWNER.put
        },
        ..OWNER
    };
    // The progress pass visits uploads in admission order, so the two orders of peer 0's uploads cover the waiting upload visited before and after the upload whose commands ended.
    for holder_first in [true, false] {
        let storage = lending_storage(6, 4, 6);
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let (at, second) = (request(1, 1), request(0, 1));
            let room = scene.owner.volume_write_room();
            let share = scene.owner.put_peer_share();
            // With `2 * room - 1` fragments, the holder occupies every write command the idle volume admits.
            let large = payload((2 * room - 1) * FRAGMENT_LEN as usize, 41);
            let waiting = payload((2 * share + 2) * FRAGMENT_LEN as usize, 42);
            let small = payload(FRAGMENT_LEN as usize, 43);
            let (waiter, holder) = if holder_first {
                let holder = ready_upload_from(&mut scene, 0, second, 7, &large);
                (ready_upload_from(&mut scene, 0, at, 6, &waiting), holder)
            } else {
                let waiter = ready_upload_from(&mut scene, 0, at, 6, &waiting);
                (waiter, ready_upload_from(&mut scene, 0, second, 7, &large))
            };
            let other = ready_upload_from(&mut scene, 1, at, 5, &small);
            Feeding::new(0, second, (holder, 7), &large).fill_to(&mut scene, room);
            let own = written_by(&scene, holder);
            assert_eq!(
                own.len(),
                room,
                "premise: peer 0's holder upload holds every write command the idle volume admits"
            );
            for command in &own {
                scene
                    .control
                    .hold(crate::storage::CommandToken::from_raw(command.token));
            }
            for index in 0..2 * share as u32 + 2 {
                let (header, body) = scene.fragment_from(0, at, waiter, 6, &waiting, index);
                scene.inject_edited(0, &header, &body, |_| {});
            }
            let (header, body) = scene.fragment_from(1, at, other, 5, &small, 0);
            scene.inject_edited(1, &header, &body, |_| {});
            scene.polls(2);
            assert_eq!(
                (commands(&scene, waiter), commands(&scene, other)),
                (0, 0),
                "premise: no command is free"
            );
            for command in &own {
                scene
                    .control
                    .release(crate::storage::CommandToken::from_raw(command.token));
            }
            scene.turns(1);
            assert_eq!(
                (
                    scene.owner.put_lends(),
                    commands(&scene, holder),
                    commands(&scene, other)
                ),
                (false, room, 1),
                "premise: the turn that sees the terminals lends nothing, the holder asks for no command, and peer 1 takes its share"
            );
            let taken = (commands(&scene, waiter), scene.owner.volume_write_room());
            scene.turns(1);
            let after = (commands(&scene, waiter), scene.owner.put_lends());
            assert!(
                taken.0 == share && taken.1 > 0,
                "holder first {holder_first}: peer 0 holds no command in a turn that lends nothing, so its waiting upload takes its share and no more while lent slots stay free: {taken:?}"
            );
            assert_eq!(
                after,
                (share + 2, true),
                "holder first {holder_first}: the next turn lends, and the waiting upload's last two commands leave in it"
            );
        });
    }
}

/// Two peers share four write commands, two each, and the idle volume admits
/// `room` commands in total. Peer 1's upload, admitted
/// first, holds commands beyond its share on a disk that completes nothing,
/// and its client keeps two fragments a turn arriving. Peer 0's upload of two
/// extents holds none and has consumed all but the last fragment of its first
/// extent.
#[test]
fn a_staged_segment_that_finds_no_command_makes_the_next_turn_lend_nothing() {
    let at = request(1, 1);
    // (written commands, commands outstanding)
    let commands = |scene: &Scene<'_, '_>, serial: u64| {
        let written = super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        );
        let outstanding = (written.iter())
            .filter(|command| command.delivered.is_none())
            .count();
        (written.len(), outstanding)
    };
    for staged in [false, true] {
        // The six fill records provide staging buffers for both uploads while peer 1 holds `room` commands in the held arm or `room - 1` in the staged arm.
        let storage = lending_storage(4, crate::storage::owner_fixture::PUTS, 6);
        scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
            let (room, share) = (
                scene.owner.volume_write_room(),
                scene.owner.put_peer_share(),
            );
            let other = payload(31 * FRAGMENT_LEN as usize, 32);
            let object = payload(33 * FRAGMENT_LEN as usize, 31);
            let earlier = ready_upload_from(&mut scene, 1, at, 5, &other);
            let serial = ready_upload_from(&mut scene, 0, at, 6, &object);
            let (mut next, mut grant) = (0, 4);
            for _ in 0..30 {
                for ack in acks(&scene.replies(0)) {
                    grant = grant.max(ack.2);
                }
                while next < grant.min(30) {
                    let (header, body) = scene.fragment_from(0, at, serial, 6, &object, next);
                    scene.inject_edited(0, &header, &body, |_| {});
                    next += 1;
                }
                scene.turns(1);
            }
            assert_eq!(
                (next, commands(&scene, serial)),
                (30, (14, 0)),
                "premise: peer 0's upload wrote the fourteen segments its first thirty fragments fill, and the disk completed them"
            );
            // (peer 0's written and outstanding commands, peer 1's, the turn lent)
            let mut trace = Vec::new();
            let (mut sent, mut granted) = (0, 4);
            let mut feed = |scene: &mut Scene<'_, '_>, limit: u32| {
                for ack in acks(&scene.replies(1)) {
                    granted = granted.max(ack.2);
                }
                for _ in 0..2 {
                    if sent < granted.min(limit) {
                        let (header, body) = scene.fragment_from(1, at, earlier, 5, &other, sent);
                        scene.inject_edited(1, &header, &body, |_| {});
                        sent += 1;
                    }
                }
            };
            let mut poll = |scene: &mut Scene<'_, '_>| {
                scene.polls(1);
                trace.push((
                    commands(scene, serial),
                    commands(scene, earlier),
                    scene.owner.put_lends(),
                ));
            };
            let borrowed = if staged { room - 1 } else { room };
            for _ in 0..12 {
                feed(&mut scene, (2 + 2 * borrowed) as u32);
                poll(&mut scene);
            }
            assert_eq!(
                commands(&scene, earlier),
                (borrowed, borrowed),
                "premise: peer 1's upload holds {borrowed} commands, beyond its share of {share}: {trace:?}"
            );
            let (header, body) = scene.fragment_from(0, at, serial, 6, &object, 30);
            scene.inject_edited(0, &header, &body, |_| {});
            poll(&mut scene);
            if staged {
                assert_eq!(
                    commands(&scene, serial),
                    (14, 0),
                    "premise: one command is free and peer 0's upload has two to send: {trace:?}"
                );
                feed(&mut scene, 31);
                poll(&mut scene);
            }
            let before = (commands(&scene, serial), commands(&scene, earlier));
            assert_eq!(
                (before.0.1 < share, before.0.1 + before.1.1),
                (true, borrowed),
                "premise: peer 0's upload, below its share of {share}, ended the turn with two segments to submit and fewer commands free, which peer 1's took none of: {trace:?}"
            );
            scene.control.tick(if staged { 1 } else { 2 });
            feed(&mut scene, 31);
            poll(&mut scene);
            let after = (commands(&scene, serial), commands(&scene, earlier));
            assert_eq!(
                (after.0.0 - before.0.0, after.1.0 - before.1.0),
                (2, 0),
                "both commands go to peer 0's upload, below its share, and none to peer 1's, beyond its own; staged {staged}; (peer 0's written and outstanding commands, peer 1's, the turn lent) by poll: {trace:?}"
            );
        });
    }
}

/// An upload of 33 fragments spans two extents, the first carrying the first
/// 31 fragments' payload. Its client sends the first 31 fragments and then
/// nothing. No other upload holds a command or takes budget, and the turn's
/// command bytes fund every segment. In the refused arm the device refuses
/// one submit `QueueFull` in the turn that consumes the 31st fragment, so a
/// segment of the first extent stays staged inside a receive that returns
/// `Ok`; the disk has room again from the next submit on.
///
/// The storage contract is that "the next `receive`, with or without new
/// bytes, retries" a staged segment first. `PutCore::idle` settles an upload
/// only with "no segment staged by a refused submit", and the retry in
/// `PutCore::consume` exists "so the PUT does not wait on its client for a
/// write it holds". So the upload submits all 16 segments of its first
/// extent in the turns after the refusal, before its client sends again, as
/// it does in the arm with no refusal.
#[test]
fn a_segment_a_device_refusal_staged_at_an_extent_end_is_submitted_before_the_client_sends_again() {
    let at = request(1, 1);
    let written = |scene: &Scene<'_, '_>, serial: u64| {
        super::adapters::written_commands(
            scene.owner.volume_bound(),
            &scene.control.capture(),
            serial,
        )
        .len()
    };
    for refused in [false, true] {
        let storage = crate::storage::owner_fixture::sequence_storage_with_body(
            33 * FRAGMENT_LEN as usize,
            crate::storage::owner_fixture::Shape {
                units: 512,
                slots: 8,
            },
        );
        scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
            let object = payload(33 * FRAGMENT_LEN as usize, 31);
            let serial = ready_upload_from(&mut scene, 0, at, 6, &object);
            let (mut next, mut grant) = (0, 4);
            for _ in 0..30 {
                for ack in acks(&scene.replies(0)) {
                    grant = grant.max(ack.2);
                }
                while next < grant.min(30) {
                    let (header, body) = scene.fragment_from(0, at, serial, 6, &object, next);
                    scene.inject_edited(0, &header, &body, |_| {});
                    next += 1;
                }
                scene.turns(1);
            }
            assert_eq!(
                (next, written(&scene, serial)),
                (30, 14),
                "premise: the upload wrote the fourteen segments its first thirty fragments fill"
            );
            let device_refusals = scene
                .control
                .refused(crate::storage::device::sim::Origin::Script);
            if refused {
                scene.control.refuse_next(SubmitRefusal {
                    reason: RefusalReason::QueueFull,
                    code: None,
                });
            }
            let (header, body) = scene.fragment_from(0, at, serial, 6, &object, 30);
            scene.inject_edited(0, &header, &body, |_| {});
            // (the upload's written commands, the turn lent)
            let mut trace = Vec::new();
            scene.turns(1);
            trace.push((written(&scene, serial), scene.owner.put_lends()));
            assert_eq!(
                scene
                    .control
                    .refused(crate::storage::device::sim::Origin::Script)
                    - device_refusals,
                usize::from(refused),
                "premise: the device refused one submit of the turn that consumed the extent's last fragment, exactly in the refused arm: {trace:?}"
            );
            for _ in 0..20 {
                scene.turns(1);
                trace.push((written(&scene, serial), scene.owner.put_lends()));
            }
            let waited = written(&scene, serial);
            let (header, body) = scene.fragment_from(0, at, serial, 6, &object, 31);
            scene.inject_edited(0, &header, &body, |_| {});
            scene.turns(2);
            let resumed = written(&scene, serial);
            assert_eq!(
                waited, 16,
                "the upload submitted every segment of its first extent before its client sent again; refused {refused}; written commands two turns after the client's next fragment: {resumed}; (written commands, the turn lent) by turn: {trace:?}"
            );
        });
    }
}

/// What a three-extent upload showed once every fragment was sent: the
/// replies other than ACKs before its deadline and after it, and the
/// owner's and the storage's counts at each point.
#[derive(Debug)]
struct BoundaryUpload {
    /// Replies other than ACKs up to ten turns before the deadline.
    early: Vec<(Kind, Option<Status>)>,
    /// Live PUTs ten turns before the deadline.
    live_early: u32,
    /// Receive waits counted up to ten turns before the deadline.
    waits_early: u64,
    /// Replies other than ACKs from then to thirty turns past the deadline.
    late: Vec<(Kind, Option<Status>)>,
    live: u32,
    /// `published` and `failed_timed_out` of the PUT report at the end.
    tallies: (u64, u64),
    /// Lease credits reserved at the end, less those reserved before the BEGIN.
    credits: i64,
    visible: bool,
}

/// Uploads a three-extent object whose BEGIN allows 100 ms, which is 1000
/// turns. With `poisoned`, the pool gate is poisoned after READY, when the
/// first extent's locator is already read, so the fill's lookup of the
/// second extent's locator is its first to meet the poison.
fn boundary_upload(poisoned: bool) -> BoundaryUpload {
    const DEADLINE_TURNS: u64 = 1_000;
    let (storage, _, _) = three_extent_storage();
    let mut shown = None;
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let (metadata_len, body_len) = THREE_EXTENT_LENGTHS;
        let total = u64::from(metadata_len + body_len);
        let count = FragmentGeometry::fragments(total) as u32;
        let object = payload(total as usize, 77);
        let credits = scene.storage.lease_report().unwrap().reserved as i64;
        let at = request(1, 1);
        let begun = scene.turn;
        let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| {
            header.remaining_ms = 100
        });
        let serial = scene.one(1, &begin).allocation;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.turns(8);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(kinds, [Kind::PutReady], "premise: the PREPARE is ready");
        if poisoned {
            crate::storage::owner_fixture::poison_pool(scene.storage);
        }
        let mut early = Vec::new();
        let collect = |scene: &mut Scene<'_, '_>, into: &mut Vec<_>| {
            let replies = scene.replies(1);
            into.extend(
                (replies.iter())
                    .filter(|reply| reply.kind != Kind::PutAck)
                    .map(|reply| (reply.kind, error(reply))),
            );
        };
        for index in 0..count {
            let start = index as usize * FRAGMENT_LEN as usize;
            let end = (start + FRAGMENT_LEN as usize).min(object.len());
            let data = scene.frame(1, Kind::PutData, at, 10, |header| {
                header.allocation = serial;
                header.metadata_len = metadata_len;
                header.body_len = body_len;
                header.total = total;
                header.count = count;
                header.index = index;
                header.offset = start as u64;
                header.datagram_len = (end - start) as u32;
            });
            scene.inject_edited(1, &data, &object[start..end], |_| {});
            scene.turns(3);
            collect(&mut scene, &mut early);
        }
        assert!(
            scene.owner.volume_report().writes_submitted > 0,
            "premise: the first extent's writes were submitted"
        );
        let near = begun + DEADLINE_TURNS - 10;
        assert!(scene.turn < near, "premise: every fragment was sent early");
        scene.turns(near - scene.turn);
        collect(&mut scene, &mut early);
        let (live_early, waits_early) = (scene.live(), scene.owner.put_report().receive_waits);
        scene.turns(40);
        let mut late = Vec::new();
        collect(&mut scene, &mut late);
        let report = scene.owner.put_report();
        shown = Some(BoundaryUpload {
            early,
            live_early,
            waits_early,
            late,
            live: scene.live(),
            tallies: (report.published, report.failed_timed_out),
            credits: scene.storage.lease_report().unwrap().reserved as i64 - credits,
            visible: scene.visible(10),
        });
    });
    shown.expect("the scene ran")
}

/// The judgment of an upload held at an extent boundary by a poisoned pool
/// gate: it waits unanswered and live until its deadline, then ends with one
/// `TimedOut` error, publishes nothing, and returns its credits.
fn held_until_its_deadline(upload: &BoundaryUpload) -> Result<(), String> {
    let waited = upload.early.is_empty() && upload.live_early == 1 && upload.waits_early > 0;
    let ended = upload.late == [(Kind::PutError, Some(Status::TimedOut))]
        && upload.live == 0
        && upload.tallies == (0, 1)
        && upload.credits == 0
        && !upload.visible;
    if waited && ended {
        Ok(())
    } else {
        Err(format!(
            "the upload did not wait until its deadline and end there: {upload:?}"
        ))
    }
}

/// A fill whose pool gate is poisoned at an extent boundary waits as on
/// `TableFull` until its deadline. A three-extent network upload whose pool
/// gate is poisoned after READY draws no reply but ACKs and stays live until
/// ten turns before its deadline, counting receive waits; within thirty
/// turns after the deadline it has ended with one `TimedOut` error, nothing
/// published, the key unmapped and both fill credits returned. The sibling,
/// the same upload at a sound gate, ends before the deadline with its RESULT.
#[test]
fn an_upload_at_a_poisoned_pool_gate_waits_until_its_deadline_and_times_out() {
    let poisoned = boundary_upload(true);
    assert_eq!(held_until_its_deadline(&poisoned), Ok(()));
    let sound = boundary_upload(false);
    assert_eq!(
        (&sound.early[..], &sound.late[..], sound.live_early),
        (&[(Kind::PutResult, None)][..], &[][..], 0),
        "the sibling published before the deadline: {sound:?}"
    );
    assert_eq!((sound.tallies, sound.credits), ((1, 0), 0), "{sound:?}");
}

/// The control of
/// `an_upload_at_a_poisoned_pool_gate_waits_until_its_deadline_and_times_out`:
/// an upload that passes the extent boundary, here at a sound gate, fails
/// the judgment.
#[test]
fn negative_control_an_upload_that_passes_the_boundary_fails_the_deadline_judgment() {
    let refusal = held_until_its_deadline(&boundary_upload(false)).unwrap_err();
    assert!(
        refusal.starts_with("the upload did not wait until its deadline and end there"),
        "{refusal}"
    );
}

/// An upload whose every write the device accepted before another upload's
/// refused submit lost the volume: its writes then end in success, and the
/// lost owner publishes nothing, so the upload ends without a RESULT and its
/// key stays missing.
#[test]
fn an_owner_loss_before_the_last_write_terminal_publishes_nothing() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 45);
        let (at, serial) = ready_upload(&mut scene, &object);
        let accepted = send_all(&mut scene, at, serial, &object, 0..2);
        assert_eq!(
            accepted.len(),
            2,
            "one payload write, then the header write"
        );
        for &token in &accepted {
            scene.control.hold(token);
        }
        let other = payload(FRAGMENT_LEN as usize, 46);
        let later = request(1, 1);
        let second = ready_upload_from(&mut scene, 0, later, 6, &other);
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        let (header, body) = scene.fragment_from(0, later, second, 6, &other, 0);
        scene.inject_edited(0, &header, &body, |_| {});
        scene.polls(8);
        let errors: Vec<_> = scene.replies(0).iter().filter_map(error).collect();
        assert_eq!(
            errors,
            [Status::OwnerUnavailable],
            "the other upload's refused submit lost the volume"
        );
        assert!(
            scene.replies(1).iter().all(|r| r.kind != Kind::PutResult),
            "premise: nothing published while the writes are held"
        );
        for &token in &accepted {
            scene.control.release(token);
        }
        scene.turns(20);
        let replies = scene.replies(1);
        assert!(
            replies.iter().all(|reply| reply.kind != Kind::PutResult),
            "a lost owner sent a RESULT: {replies:?}"
        );
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(
            errors,
            [Status::OwnerUnavailable],
            "the upload ends as the lost owner's other uploads do"
        );
        assert!(!scene.visible(5), "a lost owner published the key");
    });
}

/// A scene's owner attaches over a storage whose fill records reach its
/// lease limit, and serves the published object. Attach asks for one
/// receive-write buffer more than the storage's fill records, and twice the
/// fill capacity, which the lease limit caps, is one short of that here.
#[test]
fn a_scene_attaches_over_fill_records_at_the_lease_limit() {
    let storage = crate::storage::owner_fixture::storage_filling(4, 16);
    let records: usize = storage.index_geometry().unwrap().fills().iter().sum();
    assert_eq!(
        2 * storage.fill_capacity(),
        records,
        "the lease limit caps the fill capacity at half the fill records"
    );
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let receive = scene
            .buffers
            .unwrap()
            .report(crate::storage::PoolKind::ReceiveWrite)
            .count;
        assert_eq!(receive as usize, records + 1);
        assert_eq!(scene.fetch(1), payload(1000, 1));
    });
}

/// A scene whose client 0 and its spare hold no source slot builds, and
/// client 0 reads the published object: a client with no source slot still
/// has a source arena, whose read-response pool holds one buffer, since a
/// pool of no buffers is refused.
#[test]
fn a_scene_builds_for_a_client_0_with_no_source_slot() {
    scene_with_client(OWNER, client_config(0), 0, &PRINCIPALS, |mut scene| {
        assert!(scene.clients[0].sources().is_empty());
        assert!(scene.spare.as_ref().unwrap().sources().is_empty());
        assert_eq!(scene.fetch(1), payload(1000, 1));
    });
}

/// Leaves `scene` with both writes of an upload accepted by its device,
/// unexecuted and free to run, and returns the device's control with the
/// count of events the device has logged by then. A tick skips held
/// commands, so the writes stay unheld: [`dropped_unrun`] then detects a
/// builder that ticks the device at the scene's end.
pub(super) fn pending_at_the_scenes_end(scene: &mut Scene<'_, '_>) -> (SimControl, u64) {
    let object = payload(2 * FRAGMENT_LEN as usize, 47);
    let (at, serial) = ready_upload(scene, &object);
    let writes = send_all(scene, at, serial, &object, 0..2);
    let ready = scene
        .control
        .ready(crate::storage::device::sim::Stage::Execute);
    assert!(
        writes.iter().all(|write| ready.contains(write)),
        "the scene ends with each write pending at its device and free to run"
    );
    (scene.control.clone(), scene.control.logged())
}

/// Asserts that the builder of `kept`'s scene dropped the device's commands
/// as it ended and ran none: the device holds no pending command and no
/// posted completion, it is gone, and it has logged no event since the
/// scene's body kept the control. An executed or posted command, a written
/// back cache and a stop each log one.
pub(super) fn dropped_unrun((kept, logged): &(SimControl, u64)) {
    assert_eq!(kept.pending(), 0);
    assert_eq!(kept.outstanding(), 0);
    assert!(kept.gone());
    assert_eq!(kept.logged(), *logged);
}

/// A device control kept past its scene's builder holds no pending command.
/// A pending command names memory of the scene's arenas, which the builder
/// unmaps as it returns, so the builder drops the device's pending commands
/// first, without running them, and the kept control has none to run.
#[test]
fn a_control_kept_past_its_scene_holds_no_pending_command() {
    let mut kept = None;
    scene(&PRINCIPALS, |mut scene| {
        kept = Some(pending_at_the_scenes_end(&mut scene));
    });
    dropped_unrun(&kept.unwrap());
}

/// A control kept past a builder whose body unwound holds no pending
/// command either: the builder drops the device's pending commands as its
/// frame unwinds, ahead of the arenas.
#[test]
fn a_control_kept_past_an_unwound_builder_holds_no_pending_command() {
    let mut kept = None;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scene(&PRINCIPALS, |mut scene| {
            kept = Some(pending_at_the_scenes_end(&mut scene));
            panic!("a body that unwinds with a command pending at its device");
        });
    }));
    assert!(unwound.is_err(), "the body unwound through its builder");
    dropped_unrun(&kept.unwrap());
}

/// Two cells for [`scenes_drawn`] over the link actors 5 to 8, with fixed
/// nonces. Their links are clean and draw at no site of `draws`.
fn two_cells(
    draws: &super::link::Draws,
) -> Vec<(Storage<TestPlatform>, Option<AttachShape>, Drawn<'_>)> {
    [([5, 6], 16), ([7, 8], 32)]
        .map(|(links, cell)| {
            let drawn = Drawn {
                nonces: [1, 2, 3].map(|actor| [cell + actor; 16]),
                draws,
                links,
            };
            (storage(8), None, drawn)
        })
        .into()
}

/// The controls of two scenes of one [`scenes_drawn`] call, kept past the
/// call, hold no pending command either: the call drops the pending
/// commands of every scene's device before it unmaps the scenes' arenas.
#[test]
fn controls_kept_past_scenes_drawn_hold_no_pending_command() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut kept = Vec::new();
    scenes_drawn(two_cells(&draws), OWNER, &PRINCIPALS, |scenes| {
        let mut scenes: Vec<_> = scenes.collect();
        kept.extend(scenes.iter_mut().map(pending_at_the_scenes_end));
    });
    assert_eq!(kept.len(), 2);
    kept.iter().for_each(dropped_unrun);
}

/// The control of a scene of a [`scenes_drawn`] call whose body unwound
/// with the next scene untaken holds no pending command either: the call
/// drops the pending commands of every scene the body took as its frame
/// unwinds, ahead of the arenas.
#[test]
fn a_control_kept_past_an_unwound_scenes_drawn_holds_no_pending_command() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut kept = None;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scenes_drawn(two_cells(&draws), OWNER, &PRINCIPALS, |scenes| {
            let mut scene = scenes.next().unwrap();
            kept = Some(pending_at_the_scenes_end(&mut scene));
            panic!("a body that unwinds with a scene untaken and a command pending");
        });
    }));
    assert!(unwound.is_err(), "the body unwound through its builder");
    dropped_unrun(&kept.unwrap());
}

/// A cell that names an attach shape over a storage that departs from it
/// is refused as its scene is built: the shape's admission, asked ahead of
/// the attach, names the fixture storage's four read operations against
/// the shape's eight.
#[test]
#[should_panic(expected = "Departs { member: ReadOps, held: 4, shape: 8 }")]
fn a_scene_whose_storage_departs_from_its_attach_shape_is_refused_ahead_of_its_attach() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut cells = two_cells(&draws);
    cells.truncate(1);
    cells[0].1 = Some(AttachShape::EBS);
    scenes_drawn(cells, OWNER, &PRINCIPALS, |scenes| drop(scenes.next()));
}

/// A cell that names an attach shape over a storage on it builds, its
/// scene passing the shape's admission, and its client 0 and spare each
/// hold a source slot for each fragment of the shape's buffer; the cell
/// beside it, on the fixture's geometry, holds [`SOURCES`].
#[test]
fn a_scene_on_an_attach_shape_holds_a_source_slot_for_each_fragment_of_its_buffer() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut cells = two_cells(&draws);
    let shape = AttachShape {
        write_join: 262_144,
        ..AttachShape::EBS
    };
    cells[0].0 = crate::storage::owner_fixture::storage_of_extents(shape);
    cells[0].1 = Some(shape);
    scenes_drawn(cells, OWNER, &PRINCIPALS, |scenes| {
        let slots: Vec<_> = scenes
            .map(|scene| {
                let spare = scene.spare.as_ref().unwrap().sources().len();
                (scene.clients[0].sources().len(), spare)
            })
            .collect();
        assert_eq!(slots, [(32, 32), (SOURCES as usize, SOURCES as usize)]);
    });
}

/// Two cells for [`stands_drawn`] over the link actors 5 to 8, under the
/// shards 7 and 8 and with fixed nonces. Their links are clean and draw at
/// no site of `draws`.
pub(super) fn two_declared_cells(draws: &super::link::Draws) -> Vec<CellDrawn<'_>> {
    [([5, 6], 16, 7), ([7, 8], 32, 8)]
        .map(|(links, cell, shard)| {
            let drawn = Drawn {
                nonces: [1, 2, 3].map(|actor| [cell + actor; 16]),
                draws,
                links,
            };
            (storage(8), None, [Shard::new(shard).unwrap(); 2], drawn)
        })
        .into()
}

/// The routing two cells' drivers are built from: the cluster profiles' key
/// function, a table of eight operations, the caps of a get of one
/// fragment and the fixtures' session policy.
pub(super) const TWO_CELLS: Routing = Routing {
    key_function: super::driver::key_number,
    entries: 8,
    limits: Limits {
        metadata_cap: 0,
        body_cap: FRAGMENT_LEN,
    },
    policy: SessionPolicy {
        backoff_ceiling_us: 100_000,
        silence_floor_us: 3_000,
    },
};

/// Leaves a command pending at the device of stand `cell` of `stands`:
/// driver 0 puts one fragment under a key of slot `cell`, and the driver
/// and that stand's owner take turns from `turn` on, the device ticking
/// behind each of the owner's, until a poll of the owner under the
/// driver's active session leaves a command of its volume there,
/// unexecuted. No other stand's owner or device takes a turn, so a command
/// an earlier call left pending at another stand stays pending. Returns
/// the device's control and the count of events the device has logged by
/// then, as [`pending_at_the_scenes_end`] does, and leaves `turn` at the
/// next turn.
fn pending_at_the_stands_end<'m>(
    stands: &mut [Stand<'_, 'm>],
    drivers: &mut [Driver<'m, Mux<'m>>; 2],
    cell: u8,
    turn: &mut u64,
) -> (SimControl, u64) {
    use super::driver::{KEY_NUMBER_BASE, Request, Submit};
    let object = payload(FRAGMENT_LEN as usize, 47);
    let put = |now| Submit {
        key: key(KEY_NUMBER_BASE + cell),
        request: Request::Put {
            version: crate::storage::CacheVersion(0),
            metadata_len: 0,
            body_len: FRAGMENT_LEN,
            ttl_ms: 60_000,
        },
        intended_us: now,
        attempted_us: now,
        deadline_us: now + 10_000_000,
        buffer: object.clone().into(),
    };
    let stand = &mut stands[usize::from(cell)];
    let mut submitted = false;
    for _ in 0..10_000 {
        let now = *turn * 100;
        stand.nets[0].borrow_mut().advance(*turn);
        drivers[0].turn(now);
        stand.owner.poll(now);
        *turn += 1;
        let row = drivers[0].peers().nth(usize::from(cell));
        let serving = row.is_some_and(|row| row.session.active.is_some());
        // A put ahead of the slot's session ends with no owner to take it.
        if serving && !submitted {
            let taken = drivers[0].submit(put(now), now);
            assert!(taken.is_ok(), "the table takes the put");
            submitted = true;
        }
        if submitted && stand.control.pending() > 0 {
            return (stand.control.clone(), stand.control.logged());
        }
        stand.control.tick(64);
    }
    panic!("the put left no command pending at the device of stand {cell}");
}

/// The controls of two stands of one [`stands_drawn`] call, kept past the
/// call, hold no pending command: the call drops the pending commands of
/// every stand's device before it unmaps the stands' arenas. Each stand's
/// device holds a pending command as the body ends, so each kept control
/// has one to lose.
#[test]
fn controls_kept_past_stands_drawn_hold_no_pending_command() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut kept = Vec::new();
    let cells = two_declared_cells(&draws);
    stands_drawn(
        cells,
        (OWNER, &PRINCIPALS),
        TWO_CELLS,
        |mut stands, mut drivers| {
            let mut turn = 0;
            for cell in [0, 1] {
                let pending = pending_at_the_stands_end(&mut stands, &mut drivers, cell, &mut turn);
                kept.push(pending);
            }
            assert!(
                kept.iter().all(|(control, _)| {
                    let ready = control.ready(crate::storage::device::sim::Stage::Execute);
                    control.pending() > 0 && !ready.is_empty()
                }),
                "the premise: each stand's device holds a pending command, free to run, at the body's end"
            );
        },
    );
    assert_eq!(kept.len(), 2);
    kept.iter().for_each(dropped_unrun);
}

/// The control of a stand of a [`stands_drawn`] call whose body unwound
/// holds no pending command either: the call drops the pending commands of
/// every stand's device as its frame unwinds, ahead of the arenas.
#[test]
fn a_control_kept_past_an_unwound_stands_drawn_holds_no_pending_command() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut kept = None;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let cells = two_declared_cells(&draws);
        stands_drawn(
            cells,
            (OWNER, &PRINCIPALS),
            TWO_CELLS,
            |mut stands, mut drivers| {
                kept = Some(pending_at_the_stands_end(
                    &mut stands,
                    &mut drivers,
                    0,
                    &mut 0,
                ));
                panic!("a body that unwinds with a command pending at a stand's device");
            },
        );
    }));
    assert!(unwound.is_err(), "the body unwound through its builder");
    dropped_unrun(&kept.unwrap());
}

/// A cell that names an attach shape over a storage that departs from it
/// is refused as its stand is built: the shape's admission, asked ahead of
/// the attach, names the fixture storage's four read operations against
/// the shape's eight.
#[test]
#[should_panic(expected = "Departs { member: ReadOps, held: 4, shape: 8 }")]
fn a_stand_whose_storage_departs_from_its_attach_shape_is_refused_ahead_of_its_attach() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut cells = two_declared_cells(&draws);
    cells.truncate(1);
    cells[0].1 = Some(AttachShape::EBS);
    stands_drawn(cells, (OWNER, &PRINCIPALS), TWO_CELLS, |_, _| {});
}

/// A cell that names an attach shape over a storage on it builds, its
/// stand passing the shape's admission, and driver 0 holds at that
/// endpoint a source slot for each fragment of the shape's buffer; at the
/// endpoint of the cell beside it, on the fixture's geometry, it holds
/// [`SOURCES`], and driver 1 holds none at either.
#[test]
fn a_driver_holds_a_source_slot_for_each_fragment_of_its_cells_attach_shape() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut cells = two_declared_cells(&draws);
    let shape = AttachShape {
        write_join: 262_144,
        ..AttachShape::EBS
    };
    cells[0].0 = crate::storage::owner_fixture::storage_of_extents(shape);
    cells[0].1 = Some(shape);
    stands_drawn(cells, (OWNER, &PRINCIPALS), TWO_CELLS, |_, drivers| {
        let slots = drivers
            .each_ref()
            .map(|driver| [0, 1].map(|endpoint| driver.client_of(endpoint).sources().len()));
        assert_eq!(slots, [[32, SOURCES as usize], [0, 0]]);
    });
}

/// One round of every stand and both drivers at turn `turn`: each link's
/// advance, each driver's turn, then each owner's device tick and poll.
/// Returns whether a datagram that asks something of an owner, a GET, a
/// PUT BEGIN or an INVALIDATE, stood on a link toward one behind the
/// drivers' turns.
fn round_of_stands<'m>(
    stands: &mut [Stand<'_, 'm>],
    drivers: &mut [Driver<'m, Mux<'m>>; 2],
    turn: u64,
) -> bool {
    let now = turn * 100;
    let nets = || stands.iter().flat_map(|stand| &stand.nets);
    nets().for_each(|net| net.borrow_mut().advance(turn));
    for driver in drivers.iter_mut() {
        driver.turn(now);
    }
    let mut asked = false;
    for net in nets() {
        net.borrow_mut().retain(1, |bytes| {
            let kind = super::rules::Message::decode(0, 1, 0, bytes).header;
            let asks = |kind| matches!(kind, Kind::Get | Kind::PutBegin | Kind::Invalidate);
            asked |= kind.is_some_and(|header| asks(header.kind));
            true
        });
    }
    for stand in stands.iter_mut() {
        stand.control.tick(64);
        stand.owner.poll(now);
    }
    asked
}

/// Driver 0's row of endpoint 1, the endpoint of slot 1.
fn faulted_row<'m>(drivers: &[Driver<'m, Mux<'m>>; 2]) -> super::driver::PeerRow {
    drivers[0].peers().nth(1).expect("two endpoints")
}

/// A slot whose owner announces another shard than the slot declares is a
/// fault named by its slot, and its requests leave for no owner: with the
/// owner of cell 1 announcing a shard no slot declares, and then the shard
/// of slot 0, driver 0's row of endpoint 1 holds the announced shard as
/// slot 1's fault, a get and a put of a key of slot 1 end
/// `OwnerUnavailable` with no deciding endpoint, and no datagram that asks
/// something of an owner stands on a link toward either owner, the owner
/// of slot 0 among them. A router that offered a faulted slot's request to
/// its own endpoint, or to the next slot's, would put such a datagram on a
/// link.
#[test]
fn a_slot_whose_owner_announces_another_shard_is_sent_nothing() {
    use super::driver::{KEY_NUMBER_BASE, Outcome, Request, Submit, Taken};
    for announced in [9, 7] {
        let announced = Shard::new(announced).unwrap();
        let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
        let mut cells = two_declared_cells(&draws);
        cells[1].2[1] = announced;
        let mut ended = Vec::new();
        stands_drawn(
            cells,
            (OWNER, &PRINCIPALS),
            TWO_CELLS,
            |mut stands, mut drivers| {
                let (mut turn, mut asked) = (0, false);
                while faulted_row(&drivers).fault.is_none() {
                    assert!(turn < 5_000, "the owner of cell 1 announced its shard");
                    asked |= round_of_stands(&mut stands, &mut drivers, turn);
                    turn += 1;
                }
                let faulted = faulted_row(&drivers);
                assert_eq!(
                    (faulted.slot, faulted.admitted, faulted.fault),
                    (1, false, Some(announced))
                );
                let now = turn * 100;
                let asks = |request, buffer: Vec<u8>| Submit {
                    key: key(KEY_NUMBER_BASE + 1),
                    request,
                    intended_us: now,
                    attempted_us: now,
                    deadline_us: now + 200_000,
                    buffer: buffer.into(),
                };
                let put = Request::Put {
                    version: crate::storage::CacheVersion(0),
                    metadata_len: 0,
                    body_len: FRAGMENT_LEN,
                    ttl_ms: 60_000,
                };
                let fragment = FRAGMENT_LEN as usize;
                let ids = [
                    asks(Request::Get, vec![0; fragment]),
                    asks(put, payload(fragment, 47)),
                ]
                .map(|submit| drivers[0].submit(submit, now).expect("a free entry"));
                for id in ids {
                    let terminal = loop {
                        assert!(turn < 10_000, "the operation ended");
                        asked |= round_of_stands(&mut stands, &mut drivers, turn);
                        turn += 1;
                        if let Taken::Done(terminal) = drivers[0].take(id) {
                            break terminal;
                        }
                    };
                    ended.push((terminal.outcome, terminal.endpoint));
                }
                assert!(!asked, "no request left for an owner");
            },
        );
        assert_eq!(
            ended,
            [(Outcome::OwnerUnavailable, None); 2],
            "{announced:?}"
        );
    }
}

/// Two slots cannot declare one shard: the drivers' build refuses the
/// slot list ahead of any turn.
#[test]
#[should_panic(expected = "the driver builds: Slots")]
fn two_cells_that_declare_one_shard_are_refused_at_the_drivers_build() {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let mut cells = two_declared_cells(&draws);
    cells[1].2[0] = cells[0].2[0];
    stands_drawn(cells, (OWNER, &PRINCIPALS), TWO_CELLS, |_, _| {});
}

/// Runs `body` over the resources of one successor over `later`, built
/// beside a first scene whose owner runs under `config` over `first` and
/// whose client 0 runs under `client` and holds `sources` source slots.
fn successor_beside(
    (first, later): (Storage<TestPlatform>, Storage<TestPlatform>),
    config: OwnerConfig,
    (client, sources): (ClientConfig, u32),
    body: impl for<'s, 'm> FnOnce(super::restart::Fresh<'s, 'm>),
) {
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let drawn = Drawn {
        nonces: [1, 2, 3].map(|actor| [16 + actor; 16]),
        draws: &draws,
        links: [5, 6],
    };
    let successor = Successor {
        storage: later,
        nonces: [1, 2, 3].map(|actor| [32 + actor; 16]),
        links: [7, 8],
        relaunched: false,
    };
    scene_incarnations(
        first,
        (config, true),
        (client, [sources, 0], &PRINCIPALS),
        Some(drawn),
        vec![successor],
        |_, mut fresh| body(fresh.pop().expect("the successor's resources")),
    );
}

/// A successor's read-response buffers are provisioned for the first
/// scene's request slots where those ask for more than the floor of
/// sixteen: nine request slots are given eighteen, two a slot, which the
/// count below holds. The owner's start needs fourteen of them, two for
/// each of the seven slots past its PUT cap of two, so it starts over the
/// eighteen and would start over the floor as well.
#[test]
fn a_successor_starts_under_the_first_scenes_request_slots() {
    use crate::storage::owner_fixture::storage_filling;

    let config = OwnerConfig {
        request_slots: 9,
        ..OWNER
    };
    let storages = (storage_filling(9, 2), storage_filling(9, 2));
    successor_beside(storages, config, (client_config(0), SOURCES), |fresh| {
        let buffers = fresh.buffers;
        let device = buffers.device(fresh.storage);
        let ((owner, _), ..) = super::restart::incarnate(device, fresh, (config, SOURCES));
        assert_eq!(
            owner.readiness(),
            crate::storage::Readiness::Live,
            "the successor's owner serves"
        );
        let reads = buffers.report(crate::storage::PoolKind::ReadResponse).count;
        assert_eq!(reads, super::BUFFERS_PER_READ * config.request_slots);
    });
}

/// A successor's read-response buffers are counted for a volume that reads
/// no command ahead, as the doc of [`scene_relaunching`] states. [`OWNER`]'s
/// four request slots leave two past its PUT cap of two, each of which needs
/// a read's buffers: the floor of sixteen still serves a successor whose
/// storage reads six commands ahead, which needs sixteen, and a successor
/// whose storage reads seven ahead needs eighteen, which its owner refuses
/// to start over.
#[test]
fn a_successor_reading_ahead_starts_only_within_its_read_response_buffers() {
    use crate::storage::owner_fixture::storage_reading_ahead_by;

    let starts = |ahead: u8| {
        std::panic::catch_unwind(|| {
            let storages = (storage(8), storage_reading_ahead_by(8, ahead));
            successor_beside(storages, OWNER, (client_config(0), SOURCES), |fresh| {
                let buffers = fresh.buffers;
                let reads = buffers.report(crate::storage::PoolKind::ReadResponse);
                assert_eq!(
                    reads.count, 16,
                    "the floor of sixteen read-response buffers"
                );
                let device = buffers.device(fresh.storage);
                let ((owner, _), ..) = super::restart::incarnate(device, fresh, (OWNER, SOURCES));
                assert_eq!(owner.readiness(), crate::storage::Readiness::Live);
            });
        })
    };
    let backed = OWNER.request_slots - OWNER.put.puts;
    assert_eq!(backed * (super::BUFFERS_PER_READ + 6), 16);
    assert!(
        starts(6).is_ok(),
        "a need of sixteen read-response buffers fits the floor"
    );
    let refused = starts(7).expect_err("a need of eighteen read-response buffers passes the floor");
    assert_eq!(
        refused.downcast_ref::<&str>(),
        Some(&"an incarnation's owner starts"),
        "the successor's owner refused to start"
    );
}

/// A successor's client 0 runs under its own configuration and holds its
/// [`SOURCES`] source slots beside a first scene whose client 0 runs under
/// fewer request slots and holds fewer source slots, or none: the
/// successor's source arena and its client 0's release set are sized for
/// the successor's client, which the first scene's client does not shape.
#[test]
fn a_successor_holds_its_source_slots_beside_a_client_0_with_fewer() {
    let narrow = ClientConfig {
        caps: super::session::Caps {
            slots: 2,
            ..client_config(0).caps
        },
        ..client_config(0)
    };
    for sources in [0, SOURCES - 1] {
        successor_beside(
            (storage(8), storage(8)),
            OWNER,
            (narrow, sources),
            |fresh| {
                let slots = client_config(0).caps.slots;
                assert!(
                    fresh.links.releases[0].check(slots).is_ok(),
                    "client 0's release set holds a slot for each of its request slots"
                );
                let device = fresh.buffers.device(fresh.storage);
                let (_, _, clients) = super::restart::incarnate(device, fresh, (OWNER, SOURCES));
                assert_eq!(clients[0].sources().len(), SOURCES as usize);
            },
        );
    }
}

/// A successor's device attaches over a storage whose fill records reach
/// its lease limit: the successor's arena holds the receive-write buffers
/// attach asks for, one more than the fill records, where the four of a
/// plain arena fall short.
#[test]
fn a_successor_attaches_over_fill_records_at_the_lease_limit() {
    let later = crate::storage::owner_fixture::storage_filling(4, 16);
    let records: usize = later.index_geometry().unwrap().fills().iter().sum();
    successor_beside(
        (storage(8), later),
        OWNER,
        (client_config(0), SOURCES),
        |fresh| {
            let buffers = fresh.buffers;
            let device = buffers.device(fresh.storage);
            let ((owner, _), ..) = super::restart::incarnate(device, fresh, (OWNER, SOURCES));
            assert_eq!(
                owner.readiness(),
                crate::storage::Readiness::Live,
                "the successor's owner serves"
            );
            let receive = buffers.report(crate::storage::PoolKind::ReceiveWrite).count;
            assert_eq!(receive as usize, records + 1);
        },
    );
}

/// The scene of a successor started over `fresh` as a peer owner starts:
/// its device made over the successor's arena and fresh media, with the
/// object of key 1 published, and its clients' sessions opened from turn 0.
fn successor_scene<'s, 'm>(fresh: super::restart::Fresh<'s, 'm>) -> Scene<'s, 'm> {
    let (storage, sourcing) = (fresh.storage, fresh.sourcing);
    let device = published(storage, fresh.buffers.device(storage));
    let (owner, nets, clients) = super::restart::incarnate(device, fresh, (OWNER, SOURCES));
    assemble(owner, nets, storage, clients, sourcing, 0)
}

/// The control of a successor's device, kept past the builder of the
/// successor's resources, holds no pending command. The body makes the
/// device over the successor's arena and starts the successor's owner over
/// it, as a relaunch and a peer owner do. The arena registers the device's
/// control with the builder, which drops the device's pending commands,
/// running none, before it unmaps the successor's arena.
#[test]
fn a_successors_control_kept_past_its_builder_holds_no_pending_command() {
    let mut kept = None;
    successor_beside(
        (storage(8), storage(8)),
        OWNER,
        (client_config(0), SOURCES),
        |fresh| {
            let mut successor = successor_scene(fresh);
            kept = Some(pending_at_the_scenes_end(&mut successor));
        },
    );
    dropped_unrun(&kept.unwrap());
}

/// A successor's control kept past a builder whose body unwound holds no
/// pending command either: the builder drops the successor device's
/// pending commands as its frame unwinds, ahead of the successor's arena.
#[test]
fn a_successors_control_kept_past_an_unwound_builder_holds_no_pending_command() {
    let mut kept = None;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        successor_beside(
            (storage(8), storage(8)),
            OWNER,
            (client_config(0), SOURCES),
            |fresh| {
                let mut successor = successor_scene(fresh);
                kept = Some(pending_at_the_scenes_end(&mut successor));
                panic!("a body that unwinds with a command pending at its successor's device");
            },
        );
    }));
    assert!(unwound.is_err(), "the body unwound through its builder");
    dropped_unrun(&kept.unwrap());
}

/// The control of a second device a body makes over a scene's arena, kept
/// past the scene's builder, holds no pending command either. The scene
/// gives out its arena scoped, so the second device registers with the
/// builder's controls as the scene's own device did, and the builder drops
/// its pending write, without running it, before it unmaps the arena.
#[test]
fn a_second_devices_control_kept_past_its_scene_holds_no_pending_command() {
    use crate::storage::device::sim::Stage;
    use crate::storage::owner_fixture::reserve;
    use crate::storage::volume_fixture::receive_all;

    let other = storage(8);
    let mut kept = None;
    scene(&PRINCIPALS, |scene| {
        let buffers = scene.buffers.expect("the scene holds its owner's arena");
        let mut second = buffers.device(&other);
        let before = write_tokens(&second.control).len();
        let object = payload(1000, 7);
        let mut fill = reserve(&other, &key(7), 0, object.len()).expect("a fill");
        receive_all(
            &mut fill,
            &mut second.volume,
            &second.control,
            &object,
            4096,
        );
        let writes = write_tokens(&second.control).split_off(before);
        let ready = second.control.ready(Stage::Execute);
        assert!(
            !writes.is_empty() && writes.iter().all(|write| ready.contains(write)),
            "the fill's writes are pending at the second device and free to run"
        );
        kept = Some((second.control.clone(), second.control.logged()));
    });
    dropped_unrun(&kept.unwrap());
}

/// The controls of two devices over one arena of a scene, kept past the
/// scene's builder, hold no pending command: the builder's controls keep
/// the registration of the scene's own device beside that of a device the
/// body makes over the same arena later. The body drops its scene, idle,
/// before it makes the second device, so one volume at a time draws on the
/// arena's pools, and leaves the second device a write pending and free to
/// run.
#[test]
fn both_controls_over_one_arena_kept_past_its_scene_hold_no_pending_command() {
    use crate::storage::device::sim::Stage;
    use crate::storage::owner_fixture::{reserve, writes_logged_from};
    use crate::storage::volume_fixture::receive_all;

    let other = storage(8);
    let mut kept = None;
    scene(&PRINCIPALS, |scene| {
        let buffers = scene.buffers.expect("the scene holds its owner's arena");
        let first = scene.control.clone();
        assert_eq!(first.outstanding(), 0, "the scene's own device is idle");
        drop(scene);
        assert!(!first.gone(), "the scene's device outlives its scene");
        let first = (first.clone(), first.logged());
        let mut second = buffers.device(&other);
        let from = second.control.logged();
        let object = payload(1000, 7);
        let mut fill = reserve(&other, &key(7), 0, object.len()).expect("a fill");
        receive_all(
            &mut fill,
            &mut second.volume,
            &second.control,
            &object,
            4096,
        );
        let writes = writes_logged_from(&second.control, from);
        let ready = second.control.ready(Stage::Execute);
        assert!(
            !writes.is_empty() && writes.iter().all(|write| ready.contains(write)),
            "the fill's writes are pending at the second device and free to run"
        );
        kept = Some([first, (second.control.clone(), second.control.logged())]);
    });
    kept.unwrap().iter().for_each(dropped_unrun);
}

/// The control of an unformatted scene's device, kept past the scene's
/// builder, is gone and holds no command: the device of an unformatted
/// volume registers with its builder's controls as a formatted one's does.
#[test]
fn an_unformatted_scenes_control_kept_past_its_builder_is_gone() {
    let mut kept = None;
    scene_unformatted(|scene| {
        assert!(!scene.control.gone(), "the device lives inside its scene");
        kept = Some((scene.control.clone(), scene.control.logged()));
    });
    dropped_unrun(&kept.unwrap());
}

/// A control kept past its builder holds no posted completion either. At
/// the scene's end one write of an upload stands pending and free to run,
/// and the completion of the other stands posted, which the owner has not
/// picked: the body polls nothing behind the post. The builder drops the
/// posted completion with the pending command and runs none.
#[test]
fn a_control_kept_with_a_posted_completion_holds_no_command() {
    use crate::storage::device::sim::Stage;

    let mut kept = None;
    scene(&PRINCIPALS, |mut scene| {
        let (control, _) = pending_at_the_scenes_end(&mut scene);
        let writes = control.ready(Stage::Execute);
        control.post(writes[0]);
        assert!(
            control.outstanding() > control.pending(),
            "a posted completion stands unpicked"
        );
        assert!(
            control.ready(Stage::Execute).contains(&writes[1]),
            "a write stands pending and free to run"
        );
        kept = Some((control.clone(), control.logged()));
    });
    dropped_unrun(&kept.unwrap());
}

/// A table that a body bound to a released driver, kept past the builder,
/// proves the device's stop. The body makes a second device over the
/// scene's arena, releases its idle driver, binds the driver to a command
/// table over an arena of its own that outlives the builder, and submits two
/// writes there, of which it posts one: its completion stands at the
/// device, unpicked, beside the other write, pending. The builder's end
/// drops both with the device's other commands and sets the device's
/// quiesce mode to `Reset`: the table's quiesce then ends `Quiesced` with
/// both writes' buffers back, and the arena releases whole. Under the mode
/// `AllReturned`, which the device starts with, the quiesce would report
/// `Draining` on every call.
#[test]
fn a_table_bound_to_a_released_driver_proves_the_stop_past_its_builder() {
    use crate::storage::owner_fixture::BUFFER;
    use crate::storage::{
        CommandTable, DeviceRange, PoolKind, QuiesceProgress, Quiesced, Released,
    };

    let other = storage(8);
    let outer = arena(4);
    {
        let mut kept = None;
        scene(&PRINCIPALS, |scene| {
            let buffers = scene.buffers.expect("the scene holds its owner's arena");
            let second = buffers.device(&other);
            let Ok((proof, driver)) = second.volume.release_driver() else {
                panic!("an idle volume releases its driver");
            };
            assert_eq!(proof, Quiesced::AllReturned);
            let mut table = CommandTable::new(driver, &outer, 2, &mut EngineBudget::new(1 << 20))
                .map_err(|(error, _)| error)
                .expect("a table over the body's own arena");
            let mut write = |block: u64| {
                let buffer = outer.acquire(PoolKind::ReceiveWrite).expect("a buffer");
                let range = DeviceRange::new(block * u64::from(BUFFER), BUFFER);
                let submitted = table.submit_write(buffer, range.expect("a range of one buffer"));
                let Ok(token) = submitted else {
                    panic!("the table accepts a write");
                };
                token
            };
            let (posted, _pending) = (write(0), write(1));
            second.control.post(posted);
            assert_eq!(
                (second.control.pending(), second.control.outstanding()),
                (1, 2),
                "one write stands pending and the other's completion posted, unpicked"
            );
            kept = Some(table);
        });
        let mut table = kept.expect("the body kept its table");
        let mut out = Vec::with_capacity(4);
        let progress = table.quiesce(&mut out);
        assert_eq!(
            progress,
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
            "the table proves the device's stop"
        );
        assert_eq!(out.len(), 2, "both writes' buffers came back with the stop");
    }
    assert_eq!(outer.release().map_err(|_| ()), Ok(Released::Complete));
}

/// The handoff of
/// `a_table_bound_to_a_released_driver_proves_the_stop_past_its_builder` as
/// its body ends: a second device over a scene's arena, its idle driver
/// released and bound to a command table over `outer`, two writes submitted
/// there, one of them posted and unpicked. Behind the last submit and the
/// post the body scripts `left` at the device: a driver call that unwinds,
/// or none. It keeps the table and the device's control past the builder,
/// and the call returns both.
fn bound_to_a_released_driver(
    outer: &BufferArena<TestPlatform>,
    left: Option<Unwind>,
) -> (crate::storage::CommandTable<'_, SimDisk>, SimControl) {
    use crate::storage::owner_fixture::BUFFER;
    use crate::storage::{CommandTable, DeviceRange, PoolKind, Quiesced};

    let other = storage(8);
    let mut kept = None;
    scene(&PRINCIPALS, |scene| {
        let buffers = scene.buffers.expect("the scene holds its owner's arena");
        let second = buffers.device(&other);
        let Ok((proof, driver)) = second.volume.release_driver() else {
            panic!("an idle volume releases its driver");
        };
        assert_eq!(proof, Quiesced::AllReturned);
        let mut table = CommandTable::new(driver, outer, 2, &mut EngineBudget::new(1 << 20))
            .map_err(|(error, _)| error)
            .expect("a table over the body's own arena");
        let mut write = |block: u64| {
            let buffer = outer.acquire(PoolKind::ReceiveWrite).expect("a buffer");
            let range = DeviceRange::new(block * u64::from(BUFFER), BUFFER);
            let submitted = table.submit_write(buffer, range.expect("a range of one buffer"));
            let Ok(token) = submitted else {
                panic!("the table accepts a write");
            };
            token
        };
        let (posted, _pending) = (write(0), write(1));
        second.control.post(posted);
        assert_eq!(
            (second.control.pending(), second.control.outstanding()),
            (1, 2),
            "one write stands pending and the other's completion posted, unpicked"
        );
        second.control.unwind_next(left);
        kept = Some((table, second.control.clone()));
    });
    kept.expect("the body kept its table and its control")
}

/// Asserts that a table bound to a released driver, whose body left the
/// driver call `left` scripted to unwind, gets its stop proof from its
/// first quiesce behind the builder, which has room in its output for every
/// buffer: the quiesce does not unwind, it ends `Quiesced(DeviceStopped)`
/// with both writes' buffers, and the arena releases whole. The script is
/// single-use, so a quiesce that unwound there would leave the next one to
/// pass: the first one's result is the one read.
fn proves_the_stop_at_its_first_quiesce_past(left: Unwind) {
    use crate::storage::{QuiesceProgress, Quiesced, Released, Terminal};

    let outer = arena(4);
    {
        let (mut table, _control) = bound_to_a_released_driver(&outer, Some(left));
        let mut out = Vec::with_capacity(4);
        let first =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.quiesce(&mut out)));
        assert_eq!(
            first.map_err(|_| "the quiesce unwound"),
            Ok(QuiesceProgress::Quiesced(Quiesced::DeviceStopped)),
            "{left:?}: the table's first quiesce behind the builder proves the device's stop"
        );
        assert!(
            matches!(
                out.as_slice(),
                [Terminal::Quiesced { .. }, Terminal::Quiesced { .. }]
            ),
            "{left:?}: both writes' buffers came back with the stop: {out:?}"
        );
    }
    assert_eq!(outer.release().map_err(|_| ()), Ok(Released::Complete));
}

/// A table bound to a released driver proves the stop at its first quiesce
/// behind the builder also where its body left the driver's next pick
/// scripted to unwind: the builder's end disarms the script with the
/// commands it drops. The table's quiesce picks ahead of its stop request,
/// so a pick left scripted would unwind the quiesce with no stop proof and
/// no buffer.
#[test]
fn a_table_bound_to_a_released_driver_proves_the_stop_past_a_pick_left_scripted_to_unwind() {
    proves_the_stop_at_its_first_quiesce_past(Unwind::Pick);
}

/// A table bound to a released driver proves the stop at its first quiesce
/// behind the builder also where its body left the driver's next loss
/// query scripted to unwind: the builder's end disarms the script. The
/// table's quiesce asks the driver for its loss behind its pick and ahead
/// of its stop request, so a query left scripted would unwind the quiesce
/// with no stop proof and no buffer.
#[test]
fn a_table_bound_to_a_released_driver_proves_the_stop_past_a_loss_query_left_scripted_to_unwind() {
    proves_the_stop_at_its_first_quiesce_past(Unwind::LossQuery);
}

/// A control that a body keeps past its builder still scripts a driver-call
/// unwind. The builder's end disarms what its body left scripted and
/// disables nothing: behind it the kept control scripts the driver's next
/// pick, or its next loss query, to unwind, and the table's quiesce unwinds
/// at that call with no buffer delivered. The script is then spent, and the
/// quiesce behind it proves the stop with both writes' buffers.
#[test]
fn a_control_kept_past_its_builder_still_scripts_a_driver_call_unwind() {
    use crate::storage::{QuiesceProgress, Quiesced, Released};

    for late in [Unwind::Pick, Unwind::LossQuery] {
        let outer = arena(4);
        {
            let (mut table, control) = bound_to_a_released_driver(&outer, None);
            control.unwind_next(Some(late));
            let mut out = Vec::with_capacity(4);
            let unwound =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.quiesce(&mut out)));
            let payload = unwound.err();
            assert_eq!(
                payload.as_ref().and_then(|payload| payload.downcast_ref()),
                Some(&"the driver unwound"),
                "{late:?}: the quiesce unwinds at the driver call the kept control scripted"
            );
            assert!(
                out.is_empty(),
                "{late:?}: the unwound quiesce delivered nothing"
            );
            assert_eq!(
                table.quiesce(&mut out),
                QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
                "{late:?}: the script is spent, and the next quiesce proves the device's stop"
            );
            assert_eq!(out.len(), 2, "{late:?}: both writes' buffers came back");
        }
        assert_eq!(outer.release().map_err(|_| ()), Ok(Released::Complete));
    }
}

/// At a two-unit join a fully received upload's one segment waits in a run, and the turn's flush ends the run unwritten: refused `Closed` behind a storage withdrawal, or failed by the device loss that the run's refused submit records.
/// The PUT ERROR names the cause the flush saved, as a refused receive names it: `Closed` for the withdrawal and `OwnerUnavailable` for the loss.
#[test]
fn an_upload_whose_run_the_flush_ends_unwritten_answers_the_cause_the_flush_saved() {
    for lost in [false, true] {
        let storage =
            crate::storage::owner_fixture::storage_joining(2 * crate::storage::IO_UNIT as u32);
        scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
            let at = request(1, 1);
            let object = payload(1000, 41);
            let serial = ready_upload_from(&mut scene, 1, at, 7, &object);
            let before = scene.owner.volume_report();
            if lost {
                scene.control.refuse_next(SubmitRefusal {
                    reason: RefusalReason::DeviceGone,
                    code: None,
                });
            } else {
                let _ = scene.storage.withdraw();
            }
            let (header, body) = scene.fragment_from(1, at, serial, 7, &object, 0);
            scene.inject_edited(1, &header, &body, |_| {});
            scene.turns(4);
            let report = scene.owner.volume_report();
            assert_eq!(
                (
                    report.write_members - before.write_members,
                    report.writes_submitted - before.writes_submitted,
                    report.writes_refused - before.writes_refused
                ),
                (0, 0, u64::from(lost)),
                "premise: the upload's segment joined a run that the flush ended unwritten, lost {lost}"
            );
            let errors: Vec<_> = (scene.replies(1).iter())
                .filter(|reply| reply.request == at)
                .filter_map(error)
                .collect();
            assert_eq!(
                errors,
                [if lost {
                    Status::OwnerUnavailable
                } else {
                    Status::Closed
                }],
                "lost {lost}"
            );
        });
    }
}

/// At `put.commands` 1 and a join of the segment's size, a caller offers a local fill's next segment before every poll, and each segment it stages opens a run that reserves the next turn's one command. A remote PUT whose fragment arrives meanwhile is a peer below its share that finds no command, so the owner refuses the local fill `TableFull` until the PUT took one: the PUT's write command is counted within two turns of its fragment, while the local fill still has segments to stage.
#[test]
fn a_remote_put_takes_its_command_within_two_turns_beside_a_local_fill_that_stages_a_run_every_poll()
 {
    let unit = crate::storage::IO_UNIT as u32;
    assert_eq!(
        crate::storage::volume_fixture::BUFFER,
        4 * unit,
        "premise: a segment of four units"
    );
    let storage = crate::storage::owner_fixture::storage_joining(4 * unit);
    let config = OwnerConfig {
        put: PutConfig {
            commands: 1,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let object = payload(1000, 41);
        let serial = ready_upload_from(&mut scene, 1, at, 7, &object);
        let body = payload(44_000, 43);
        let mut local = crate::storage::owner_fixture::reserve_at(
            scene.storage,
            &key(5),
            crate::storage::CacheVersion(4),
            0,
            body.len(),
        )
        .unwrap();
        let (mut taken, mut refused) = (0, 0);
        // One command a call: each admitted call stages at most one segment, which fills a run of its own.
        macro_rules! offer {
            () => {{
                let mut one = WorkBudget::with_io(0, 1, usize::MAX);
                match (scene.owner).receive_fill(&mut local, &body[taken..], &mut one) {
                    Ok(count) => taken += count,
                    Err(crate::storage::ReceiveError::TableFull) => refused += 1,
                    Err(crate::storage::ReceiveError::Budget(_)) => {}
                    Err(error) => panic!("the local fill: {error:?}"),
                }
            }};
        }
        let before = scene.owner.put_report().write_commands;
        let (header, fragment) = scene.fragment_from(1, at, serial, 7, &object, 0);
        scene.inject_edited(1, &header, &fragment, |_| {});
        let mut served = None;
        for turn in 1..=6u32 {
            offer!();
            scene.turns(1);
            if served.is_none() && scene.owner.put_report().write_commands > before {
                served = Some((turn, scene.owner.fill_progress(&local)));
            }
        }
        let (turn, staged) = served.expect("the PUT took its command");
        assert!(
            turn <= 2,
            "the PUT's command is counted in the turn behind the one its fragment arrives in: turn {turn}, the local fill {staged:?}, refused {refused}"
        );
        assert!(
            staged.submitted_units > 0 && staged.submitted_units < staged.len_units,
            "premise: the local fill staged a run ahead of the PUT and has segments left to stage: {staged:?}"
        );
        assert!(
            refused > 0,
            "the owner held the local fill back while the PUT waited"
        );
        scene.turns(20);
        let errors: Vec<_> = (scene.replies(1).iter())
            .filter(|reply| reply.request == at)
            .filter_map(error)
            .collect();
        assert_eq!(errors, [], "the upload meets no error");
        assert!(scene.visible(7), "the PUT's object publishes");
        local.abort();
    });
}

/// `answers` consumes all PUT replies on `peer`'s link, including replies for requests other than `at`.
fn answers(scene: &mut Scene<'_, '_>, peer: usize, at: u64) -> Vec<Answer> {
    (scene.replies(peer).into_iter())
        .filter(|reply| reply.request == at)
        .map(|reply| (reply.kind, error(&reply), reply.key, reply.allocation))
        .collect()
}

type Answer = (Kind, Option<Status>, [u8; 32], u64);

/// With a two-unit join, the upload's one-unit segment stays buffered until `flush_writes` submits the run after PUT progress. The device refuses that submission with `DeviceGone`.
#[test]
fn a_loss_read_by_the_flush_behind_put_progress_answers_the_upload_in_that_poll() {
    let storage =
        crate::storage::owner_fixture::storage_joining(2 * crate::storage::IO_UNIT as u32);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let object = payload(1000, 41);
        let serial = ready_upload_from(&mut scene, 1, at, 7, &object);
        let before = scene.owner.volume_report();
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        let (header, body) = scene.fragment_from(1, at, serial, 7, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(1);
        let report = scene.owner.volume_report();
        assert_eq!(
            (
                report.writes_submitted - before.writes_submitted,
                report.writes_refused - before.writes_refused
            ),
            (0, 1),
            "premise: the DATA poll's flush made the run's one submit attempt, which the device refused"
        );
        assert!(
            scene.owner.lost(),
            "premise: the flush read the device's loss behind the refused submit"
        );
        assert_eq!(
            answers(&mut scene, 1, at),
            [(
                Kind::PutError,
                Some(Status::OwnerUnavailable),
                key(7),
                serial
            )],
            "the poll whose flush read the loss sent the upload's PUT ERROR, with the saved cause's status, the upload's key and its allocation, and no PUT ACK"
        );
        assert!(!scene.visible(7), "nothing published");
    });
}

/// At a two-unit join, the five-unit record's one-unit tail joins a run. During PUT progress, the four-unit header segment triggers a flush before its own command can submit, and the device refuses the tail's run at that flush.
#[test]
fn a_tail_s_run_refused_at_the_header_segment_s_flush_answers_the_upload_in_that_poll() {
    let unit = crate::storage::IO_UNIT;
    for lost in [false, true] {
        let storage = crate::storage::owner_fixture::storage_joining(2 * unit as u32);
        scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
            let at = request(1, 1);
            let object = payload(2 * FRAGMENT_LEN as usize, 41);
            let serial = ready_upload_from(&mut scene, 1, at, 7, &object);
            let before = scene.owner.volume_report();
            let charged = scene.owner.put_report().write_commands;
            scene.control.refuse_next(SubmitRefusal {
                reason: if lost {
                    RefusalReason::DeviceGone
                } else {
                    RefusalReason::InvalidRange
                },
                code: None,
            });
            for index in 0..2 {
                let (header, body) = scene.fragment_from(1, at, serial, 7, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
            }
            scene.turns(1);
            let report = scene.owner.volume_report();
            assert_eq!(
                (
                    report.writes_submitted - before.writes_submitted,
                    report.writes_refused - before.writes_refused,
                    scene.owner.put_report().write_commands - charged
                ),
                (0, 1, 2),
                "premise: the pass charged the tail's member and the header segment's command, the tail's run made its one refused submit attempt and no command was submitted, lost {lost}"
            );
            assert_eq!(scene.owner.lost(), lost, "lost {lost}");
            let status = if lost {
                Status::OwnerUnavailable
            } else {
                Status::DeviceError
            };
            assert_eq!(
                answers(&mut scene, 1, at),
                [(Kind::PutError, Some(status), key(7), serial)],
                "the poll that read the refusal sent the upload's PUT ERROR and no PUT ACK, lost {lost}"
            );
            assert!(!scene.visible(7), "nothing published, lost {lost}");
        });
    }
}

/// At a four-unit join, the upload's first full segment joins a run while two of its six fragments are still to come. A full device queue keeps that run past the poll that opened it, and the device refuses the run for its range at the next poll's first flush, before PUT progress.
#[test]
fn a_run_refused_at_a_poll_s_first_flush_answers_an_upload_with_fragments_to_come_in_that_poll() {
    a_waiting_run_ended_ahead_of_put_progress_answers_an_upload_with_fragments_to_come(
        Ended::AtTheFirstFlush,
    );
}

/// A full device queue returns the run for retry; refusal at the storage tick's flush ends the run.
#[test]
fn a_run_refused_at_the_storage_tick_s_flush_answers_an_upload_with_fragments_to_come_in_that_poll()
{
    a_waiting_run_ended_ahead_of_put_progress_answers_an_upload_with_fragments_to_come(
        Ended::AtTheTick,
    );
}

#[test]
fn a_run_ended_ahead_of_its_submit_answers_an_upload_with_fragments_to_come_in_that_poll() {
    a_waiting_run_ended_ahead_of_put_progress_answers_an_upload_with_fragments_to_come(
        Ended::AheadOfItsSubmit,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    AtTheFirstFlush,
    AtTheTick,
    AheadOfItsSubmit,
}

fn a_waiting_run_ended_ahead_of_put_progress_answers_an_upload_with_fragments_to_come(
    ended: Ended,
) {
    let unit = crate::storage::IO_UNIT;
    let storage = crate::storage::owner_fixture::storage_joining(4 * unit as u32);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let (serial, before) = four_of_six_fragments_behind_a_full_queue(&mut scene, at);
        let full = SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        };
        let range = SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        };
        let (attempts, status) = match ended {
            Ended::AtTheFirstFlush => {
                scene.control.refuse_next(range);
                (1, Status::DeviceError)
            }
            Ended::AtTheTick => {
                scene.control.refuse_next(full);
                scene.control.refuse_next(range);
                (2, Status::DeviceError)
            }
            Ended::AheadOfItsSubmit => {
                let _ = scene.storage.withdraw();
                (0, Status::Closed)
            }
        };
        scene.turns(1);
        let report = scene.owner.volume_report();
        assert_eq!(
            (
                report.writes_submitted - before.writes_submitted,
                report.writes_refused - before.writes_refused
            ),
            (0, attempts),
            "premise: {ended:?}: the submit attempts that the next poll's flushes made for the run, each refused"
        );
        assert!(
            !scene.owner.lost(),
            "premise: {ended:?}: the device stays live"
        );
        assert_eq!(
            answers(&mut scene, 1, at),
            [(Kind::PutError, Some(status), key(7), serial)],
            "{ended:?}: the poll whose flush ended the run unwritten sent the upload's PUT ERROR"
        );
        assert_eq!(
            take_refused_walks(),
            1,
            "{ended:?}: that poll walked the live uploads once"
        );
        scene.turns(1);
        assert_eq!(
            (take_refused_walks(), answers(&mut scene, 1, at)),
            (0, vec![]),
            "{ended:?}: the take cleared the mark, so the poll behind walks no upload and sends the ended one nothing"
        );
        assert!(!scene.visible(7), "{ended:?}: nothing published");
    });
}

fn four_of_six_fragments_behind_a_full_queue(
    scene: &mut Scene<'_, '_>,
    at: u64,
) -> (u64, crate::storage::VolumeReport) {
    let object = payload(6 * FRAGMENT_LEN as usize, 41);
    let serial = ready_upload_from(scene, 1, at, 7, &object);
    let before = scene.owner.volume_report();
    scene.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    for index in 0..4 {
        let (header, body) = scene.fragment_from(1, at, serial, 7, &object, index);
        scene.inject_edited(1, &header, &body, |_| {});
    }
    take_refused_walks();
    scene.turns(1);
    let report = scene.owner.volume_report();
    assert_eq!(
        (
            report.writes_submitted - before.writes_submitted,
            report.writes_refused - before.writes_refused,
            take_refused_walks()
        ),
        (0, 1, 0),
        "premise: a full queue sent back the run the DATA poll opened, so the run waits and no refusal is saved"
    );
    assert_eq!(
        (answers(scene, 1, at).iter())
            .map(|answer| (answer.0, answer.1))
            .collect::<Vec<_>>(),
        [(Kind::PutAck, None)],
        "premise: the DATA poll acknowledged the four fragments and the upload stays ready"
    );
    (serial, report)
}

#[test]
fn a_walk_that_unwinds_at_its_loss_query_runs_again_in_the_next_poll_and_answers_the_upload() {
    let unit = crate::storage::IO_UNIT;
    let storage = crate::storage::owner_fixture::storage_joining(4 * unit as u32);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let (serial, before) = four_of_six_fragments_behind_a_full_queue(&mut scene, at);
        let failed = scene.owner.put_report().failed_other;
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        });
        let queries = scene.control.loss_queries();
        // The poll makes its first loss query behind the refused submit and its fourth inside the walk.
        unwound_poll(&mut scene, 3, Unwind::LossQuery);
        let report = scene.owner.volume_report();
        assert_eq!(
            (
                report.writes_submitted - before.writes_submitted,
                report.writes_refused - before.writes_refused,
                scene.control.loss_queries() - queries,
                take_refused_walks(),
                scene.owner.put_report().failed_other - failed,
                answers(&mut scene, 1, at)
            ),
            (0, 1, 4, 1, 0, vec![]),
            "premise: the poll's first flush made the run's one refused submit attempt and saved the refusal, so the walk began, and the poll's fourth loss query unwound inside the walk, ahead of the upload's failure and of the send round"
        );
        scene.turns(1);
        assert_eq!(
            answers(&mut scene, 1, at),
            [(
                Kind::PutError,
                Some(Status::OwnerUnavailable),
                key(7),
                serial
            )],
            "the poll behind the unwound walk takes no frame and sends the upload's PUT ERROR, with the saved cause's status on a lost volume, the upload's key and its allocation"
        );
        assert_eq!(
            (
                take_refused_walks(),
                scene.owner.put_report().failed_other - failed
            ),
            (1, 1),
            "the mark stood behind the walk that unwound, so that poll walked the live uploads once and the upload failed once"
        );
        scene.turns(1);
        assert_eq!(
            (
                take_refused_walks(),
                answers(&mut scene, 1, at),
                scene.owner.put_report().failed_other - failed
            ),
            (0, vec![], 1),
            "the walk that returned cleared the mark, so the poll behind it walks no upload and sends the ended one nothing"
        );
        assert!(!scene.visible(7), "nothing published");
    });
}

#[test]
fn a_refusal_a_local_fill_s_flush_saves_between_two_polls_is_walked_by_the_next_poll_and_answered_once()
 {
    let unit = crate::storage::IO_UNIT;
    let storage = crate::storage::owner_fixture::storage_joining(2 * unit as u32);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let object = payload(1000, 41);
        let serial = ready_upload_from(&mut scene, 1, at, 7, &object);
        let body = payload(10_000, 43);
        assert!(
            body.len() > 2 * unit,
            "premise: the local fill's record is longer than the join"
        );
        let mut local = crate::storage::owner_fixture::reserve_at(
            scene.storage,
            &key(5),
            crate::storage::CacheVersion(4),
            0,
            body.len(),
        )
        .unwrap();
        let mut before = scene.owner.volume_report();
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        });
        let (header, fragment) = scene.fragment_from(1, at, serial, 7, &object, 0);
        scene.inject_edited(1, &header, &fragment, |_| {});
        take_refused_walks();
        scene.turns(1);
        let mut report = scene.owner.volume_report();
        assert_eq!(
            (
                report.writes_submitted - before.writes_submitted,
                report.writes_refused - before.writes_refused,
                take_refused_walks()
            ),
            (0, 1, 0),
            "premise: a full queue sent back the run the DATA poll opened, so the run waits and no refusal is saved"
        );
        assert_eq!(
            (answers(&mut scene, 1, at).iter())
                .map(|answer| answer.0)
                .collect::<Vec<_>>(),
            [Kind::PutAck],
            "premise: the DATA poll acknowledged the upload's one fragment"
        );
        before = report;
        let failed = scene.owner.put_report().failed_other;
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        });
        let mut ample = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        assert_eq!(
            (scene.owner).receive_fill(&mut local, &body, &mut ample),
            Ok(body.len()),
            "premise: the owner takes the local fill's bytes between the two polls"
        );
        report = scene.owner.volume_report();
        assert_eq!(
            (
                report.writes_submitted - before.writes_submitted,
                report.writes_refused - before.writes_refused,
                scene.owner.put_report().failed_other - failed
            ),
            (1, 1, 0),
            "premise: between the polls the flush ahead of the local fill's segment made the run's refused submit attempt, the segment went out as its own command, and no upload has ended"
        );
        scene.turns(1);
        assert_eq!(
            take_refused_walks(),
            1,
            "the mark that the flush between the polls set stands behind the next turn's start, so that poll walks the live uploads"
        );
        assert_eq!(
            answers(&mut scene, 1, at),
            [(Kind::PutError, Some(Status::DeviceError), key(7), serial)],
            "the poll behind the refusal sends the upload one PUT ERROR, with the saved cause's status, its key and its allocation"
        );
        assert_eq!(
            scene.owner.put_report().failed_other - failed,
            1,
            "the walk passes over the upload that the progress pass ended, so the upload fails once"
        );
        assert!(!scene.owner.lost(), "premise: the device stays live");
        scene.turns(1);
        assert_eq!(
            (
                take_refused_walks(),
                answers(&mut scene, 1, at),
                scene.owner.put_report().failed_other - failed
            ),
            (0, vec![], 1),
            "the take cleared the mark, so the poll behind walks no upload and sends the ended one nothing"
        );
        scene.turns(20);
        assert!(!scene.visible(7), "the refused upload publishes nothing");
        local.abort();
    });
}

/// With a two-unit join, the peers' one-unit segments share a run; each two-unit segment fills its own run.
#[test]
fn a_refused_run_ends_each_peer_s_upload_that_rode_it_and_no_upload_of_an_accepted_run() {
    let unit = crate::storage::IO_UNIT;
    for shared in [true, false] {
        let storage = crate::storage::owner_fixture::storage_joining(2 * unit as u32);
        scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
            let at = request(1, 1);
            let objects = [41, 42].map(|seed| payload(if shared { 1000 } else { 5000 }, seed));
            let uploads = [(7, 0), (8, 1)].map(|(name, peer)| {
                (
                    name,
                    ready_upload_from(&mut scene, peer, at, name, &objects[peer]),
                )
            });
            let before = scene.owner.volume_report();
            scene.control.refuse_next(SubmitRefusal {
                reason: RefusalReason::InvalidRange,
                code: None,
            });
            for (peer, (name, serial)) in uploads.into_iter().enumerate() {
                let (header, body) = scene.fragment_from(peer, at, serial, name, &objects[peer], 0);
                scene.inject_edited(peer, &header, &body, |_| {});
            }
            take_refused_walks();
            scene.turns(1);
            let report = scene.owner.volume_report();
            assert_eq!(
                (
                    report.writes_submitted - before.writes_submitted,
                    report.writes_refused - before.writes_refused,
                    take_refused_walks()
                ),
                (u64::from(!shared), 1, 1),
                "premise: the device refused the first run and took each run behind it, and the poll walked the live PUTs once, shared {shared}"
            );
            assert!(!scene.owner.lost(), "premise: the device stays live");
            let answers = [0, 1].map(|peer| answers(&mut scene, peer, at));
            let refused = |peer: usize| {
                let (name, serial) = uploads[peer];
                vec![(Kind::PutError, Some(Status::DeviceError), key(name), serial)]
            };
            assert_eq!(
                answers[0],
                refused(0),
                "the upload of the refused run takes its PUT ERROR in that poll, shared {shared}"
            );
            if shared {
                assert_eq!(
                    answers[1],
                    refused(1),
                    "the other peer's upload rode the same run and takes its own PUT ERROR"
                );
            } else {
                assert_eq!(
                    answers[1].iter().map(|answer| answer.0).collect::<Vec<_>>(),
                    [Kind::PutAck],
                    "the upload whose run the device took is acknowledged"
                );
            }
            scene.turns(20);
            assert_eq!(
                [7, 8].map(|name| scene.visible(name)),
                [false, !shared],
                "only an upload whose run was written publishes, shared {shared}"
            );
        });
    }
}

/// Flushing a pending run and submitting a PUT segment consume the same per-turn write allowance.
#[test]
fn a_put_s_segment_longer_than_the_join_goes_out_the_turn_after_a_run_that_waited_at_its_turn_s_start()
 {
    a_run_waits_ahead_of_a_put_s_longer_segment(0);
}

#[test]
fn a_run_a_full_queue_keeps_past_the_turn_s_first_flushes_holds_a_put_s_longer_segment_back() {
    a_run_waits_ahead_of_a_put_s_longer_segment(2);
}

fn a_run_waits_ahead_of_a_put_s_longer_segment(refusals: u64) {
    let unit = crate::storage::IO_UNIT;
    let storage = crate::storage::owner_fixture::storage_joining(2 * unit as u32);
    let config = OwnerConfig {
        put: PutConfig {
            commands: 1,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let object = payload(FRAGMENT_LEN as usize, 41);
        assert!(
            object.len() >= 2 * unit,
            "premise: the upload's record, its header and payload, is longer than the join"
        );
        let serial = ready_upload_from(&mut scene, 1, at, 7, &object);
        let body = payload(5_000, 43);
        let mut local = crate::storage::owner_fixture::reserve_at(
            scene.storage,
            &key(5),
            crate::storage::CacheVersion(4),
            0,
            body.len(),
        )
        .unwrap();
        let mut ample = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        assert_eq!(
            (scene.owner).receive_fill(&mut local, &body, &mut ample),
            Ok(body.len())
        );
        let staged = scene.owner.fill_progress(&local);
        assert_eq!(
            (staged.len_units, staged.outstanding_commands),
            (2, 1),
            "premise: the local fill's segment of the join's size waits in a run"
        );
        let (header, fragment) = scene.fragment_from(1, at, serial, 7, &object, 0);
        scene.inject_edited(1, &header, &fragment, |_| {});
        for _ in 0..refusals {
            scene.control.refuse_next(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: None,
            });
        }
        let mut submits = Vec::new();
        let waits = scene.owner.put_report().command_waits;
        for turn in 0..4 {
            let before = scene.owner.volume_report();
            let charged = scene.owner.put_report().write_commands;
            scene.turns(1);
            let after = scene.owner.volume_report();
            submits.push((
                after.writes_submitted - before.writes_submitted,
                scene.owner.put_report().write_commands - charged,
            ));
            if turn == 0 {
                assert_eq!(
                    after.writes_refused - before.writes_refused,
                    refusals,
                    "premise: a full queue refused the run at the turn's first {refusals} flushes"
                );
                assert!(
                    scene.owner.put_report().command_waits > waits,
                    "premise: the first turn held the PUT's fragment for want of a command"
                );
            }
        }
        assert_eq!(
            submits,
            [(1, 0), (1, 1), (0, 0), (0, 0)],
            "each turn's submitted writes and the write commands its PUTs were charged: the run alone in the first turn, the PUT's segment alone in the second"
        );
        assert!(
            scene.owner.fill_progress(&local).is_ready(),
            "the local fill is written"
        );
        scene.turns(20);
        let errors: Vec<_> = (scene.replies(1).iter())
            .filter(|reply| reply.request == at)
            .filter_map(error)
            .collect();
        assert_eq!(errors, [], "the upload meets no error");
        assert!(scene.visible(7), "the PUT's object publishes");
        local.abort();
    });
}

#[test]
fn a_put_behind_a_standing_read_on_an_hdd_disk_takes_its_ready_counts_order_waits_and_publishes() {
    let _stated = crate::storage::device::identify_fixture::StatedHdd::hold();
    scene(&PRINCIPALS, |mut scene| {
        set_clock(scene.storage, &[Some(5_000_000_000)]);
        let reads = scene.owner.volume_report().reads_submitted;
        let get = scene.get(0, request(1, 1), 1);
        scene.inject(0, &get);
        scene.polls(1);
        assert_eq!(scene.owner.volume_report().reads_submitted, reads + 1);
        let read = crate::storage::owner_fixture::last_read(&scene.control).expect("a read");
        scene.control.hold(read);
        let object = payload(100, 25);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (zero, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &zero, &body, |_| {});
        let before = (scene.owner.put_report(), scene.owner.volume_report());
        scene.turns(4);
        let (put, volume) = (scene.owner.put_report(), scene.owner.volume_report());
        assert_eq!(
            (
                put.order_waits - before.0.order_waits,
                put.receive_waits - before.0.receive_waits,
                put.write_commands - before.0.write_commands,
                volume.writes_kept_back - before.1.writes_kept_back,
                volume.writes_submitted - before.1.writes_submitted,
            ),
            (5, 0, 0, 5, 0),
            "the turn that takes the fragment holds its segment at that receive and at the retry behind it, and each later turn retries once"
        );
        assert!(!scene.visible(5));
        scene.control.release(read);
        scene.turns(20);
        let errors: Vec<_> = (scene.replies(1).iter())
            .filter(|reply| reply.request == at)
            .filter_map(error)
            .collect();
        assert_eq!(errors, [], "the upload meets no error");
        assert!(scene.visible(5), "the PUT's object publishes");
        let after = scene.owner.put_report();
        assert_eq!(after.receive_waits, before.0.receive_waits);
    });
}

#[test]
fn a_put_of_an_empty_object_behind_a_standing_read_on_an_hdd_disk_that_joins_sends_its_write_in_that_turn()
 {
    let _stated = crate::storage::device::identify_fixture::StatedHdd::hold();
    let join = crate::storage::volume_fixture::BUFFER;
    let storage = crate::storage::owner_fixture::storage_joining(join);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        set_clock(scene.storage, &[Some(5_000_000_000)]);
        let reads = scene.owner.volume_report().reads_submitted;
        let get = scene.get(0, request(1, 1), 1);
        scene.inject(0, &get);
        scene.polls(1);
        assert_eq!(scene.owner.volume_report().reads_submitted, reads + 1);
        let read = crate::storage::owner_fixture::last_read(&scene.control).expect("a read");
        scene.control.hold(read);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let before = scene.owner.volume_report();
        let header = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        let replies = scene.send(1, &header);
        let kinds: Vec<_> = replies.iter().map(|reply| reply.kind).collect();
        assert_eq!(
            kinds,
            [Kind::PutReady, Kind::PutResult],
            "the PREPARE draws its READY and its result while the read command stands"
        );
        let volume = scene.owner.volume_report();
        assert_eq!(
            (
                volume.reads_done - before.reads_done,
                volume.writes_submitted - before.writes_submitted,
                volume.write_members - before.write_members,
                volume.writes_kept_back - before.writes_kept_back,
            ),
            (0, 1, 1, 0),
            "the header's one write is its own command beside the standing read"
        );
        assert!(scene.visible(5), "the empty object publishes");
        scene.control.release(read);
        scene.turns(20);
    });
}

#[test]
fn a_put_of_an_empty_object_behind_a_standing_read_on_an_hdd_disk_takes_its_ready_and_publishes() {
    let _stated = crate::storage::device::identify_fixture::StatedHdd::hold();
    scene(&PRINCIPALS, |mut scene| {
        set_clock(scene.storage, &[Some(5_000_000_000)]);
        let reads = scene.owner.volume_report().reads_submitted;
        let get = scene.get(0, request(1, 1), 1);
        scene.inject(0, &get);
        scene.polls(1);
        assert_eq!(scene.owner.volume_report().reads_submitted, reads + 1);
        let read = crate::storage::owner_fixture::last_read(&scene.control).expect("a read");
        scene.control.hold(read);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 5);
        let before = scene.owner.volume_report();
        let header = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 0, 60_000));
        let replies = scene.send(1, &header);
        let kinds: Vec<_> = replies.iter().map(|reply| reply.kind).collect();
        assert_eq!(
            kinds,
            [Kind::PutReady, Kind::PutResult],
            "the PREPARE draws its READY and its result while the read command stands"
        );
        let volume = scene.owner.volume_report();
        assert_eq!(
            (
                volume.reads_done - before.reads_done,
                volume.writes_submitted - before.writes_submitted,
                volume.writes_kept_back - before.writes_kept_back,
            ),
            (0, 1, 0),
            "the header's one write goes beside the standing read"
        );
        assert!(scene.visible(5), "the empty object publishes");
        scene.control.release(read);
        scene.turns(20);
    });
}

#[derive(Debug, Clone, Copy)]
enum Way {
    Published,
    Refused,
    Cancelled,
    Expired,
    Refuted,
}

fn recorded_and_ended(scene: &mut Scene<'_, '_>, end: Way) -> [(Header, Vec<u8>); 3] {
    let at = request(1, 1);
    let object = payload(1_000, 9);
    let other = matches!(end, Way::Refused).then(|| scene.begin(1, request(0, 1), 5));
    let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| header.remaining_ms = 10);
    let answer = scene.one(1, &begin);
    let serial = match (end, answer.kind) {
        (Way::Refused, Kind::PutError) => 77,
        (_, Kind::PutAuthority) => answer.allocation,
        found => panic!("{found:?}: {answer:?}"),
    };
    if let Some(other) = other {
        let header = scene.frame(1, Kind::PutCancel, request(0, 1), 5, cancel(other));
        assert_eq!(error(&scene.one(1, &header)), Some(Status::Cancelled));
    }
    let prepare = scene.frame(1, Kind::PutPrepare, at, 5, prepare(serial, 1_000, 60_000));
    let (data, body) = scene.fragment(at, serial, &object, 0);
    let sent = |scene: &mut Scene<'_, '_>, header: &Header, body: &[u8]| {
        scene.inject_edited(1, header, body, |_| {});
        scene.turns(8);
        scene.replies(1)
    };
    let kinds = |replies: Vec<Header>| replies.iter().map(|reply| reply.kind).collect::<Vec<_>>();
    if !matches!(end, Way::Refused) {
        assert_eq!(kinds(sent(scene, &prepare, &[])), [Kind::PutReady]);
    }
    match end {
        Way::Published => {
            let replies = kinds(sent(scene, &data, &body));
            assert_eq!(replies.last(), Some(&Kind::PutResult), "{replies:?}");
            assert!(scene.visible(5), "the upload published");
        }
        Way::Refused => {}
        Way::Cancelled => {
            let header = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
            assert_eq!(error(&scene.one(1, &header)), Some(Status::Cancelled));
        }
        Way::Expired => {
            scene.turns(120);
            let replies = scene.replies(1);
            assert_eq!(
                replies.last().and_then(error),
                Some(Status::TimedOut),
                "{replies:?}"
            );
        }
        Way::Refuted => {
            let mut other = body.clone();
            other[0] ^= 1;
            let (changed, _) = scene.fragment(at, serial, &object, 0);
            let crc = Crc32c::detect();
            let datagram = scene.sealed(1, &changed, &body, |encoded| {
                let mut summed = [0u8; HEADER_LEN];
                encode(crc, &changed, [&other[..], &[]], &mut summed).unwrap();
                encoded.copy_from_slice(&summed);
            });
            scene.nets[1].borrow_mut().inject(1, &datagram);
            scene.turns(8);
            let replies = scene.replies(1);
            assert!(
                replies.last().and_then(error).is_some(),
                "a body that fails its check ends the upload: {replies:?}"
            );
        }
    }
    assert_eq!(scene.live(), 0, "{end:?} ended the upload");
    [(begin, Vec::new()), (prepare, Vec::new()), (data, body)]
}

#[test]
fn a_recorded_upload_replayed_in_every_order_behind_each_end_begins_nothing_and_lists_nothing() {
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let ends = [
        Way::Published,
        Way::Refused,
        Way::Cancelled,
        Way::Expired,
        Way::Refuted,
    ];
    for end in ends {
        for order in ORDERS {
            for resealed in [false, true] {
                scene(&PRINCIPALS, |mut scene| {
                    let recorded = recorded_and_ended(&mut scene, end);
                    let datagrams = recorded
                        .each_ref()
                        .map(|(header, body)| scene.sealed(1, header, body, |_| {}));
                    scene.turns((OWNER.serve.linger_us + 10_000) / 100 + 1);
                    let mut budget = WorkBudget::new(1 << 12);
                    let _ = scene.owner.invalidate(&key(5), 4, &mut budget);
                    assert!(!scene.visible(5), "{end:?}: the key is invalidated");
                    let begun = scene.owner.put_report().begun;
                    for at in order {
                        if resealed {
                            scene.sequences[1] += 1;
                            let header = Header {
                                sequence: scene.sequences[1],
                                ..recorded[at].0
                            };
                            scene.inject_edited(1, &header, &recorded[at].1, |_| {});
                        } else {
                            scene.nets[1].borrow_mut().inject(1, &datagrams[at]);
                        }
                    }
                    scene.turns(40);
                    let told = (end, order, resealed);
                    assert_eq!(
                        (scene.owner.put_report().begun, scene.live()),
                        (begun, 0),
                        "{told:?}: the replay begins no upload"
                    );
                    assert!(!scene.visible(5), "{told:?}: nothing is listed");
                    assert_eq!(
                        scene.read(0, 5, 0).0,
                        Some(super::fetch::Outcome::Missing),
                        "{told:?}: a GET misses"
                    );
                });
            }
        }
    }
}

/// Fragments `storage` into four free runs of 20 units, each behind a one-unit pin, and holds every other unit
/// that a claim of 40 units or fewer takes. Returns the pins and the fillers.
fn holes_of_twenty(
    storage: &Storage<TestPlatform>,
) -> Vec<crate::storage::ExtentReservation<'_, TestPlatform>> {
    let (mut held, mut cut) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        cut.push(claim(storage, 20).unwrap());
        held.push(claim(storage, 1).unwrap());
    }
    for units in (1..=40).rev() {
        while let Ok(filler) = claim(storage, units) {
            held.push(filler);
        }
    }
    for hole in cut {
        hole.cancel().unwrap();
    }
    held
}

#[test]
fn a_body_under_half_of_the_kept_run_that_waits_for_units_is_no_upload_waiting_for_a_run() {
    run_wait_scene(fragmentable_storage(), capped(2), |mut scene| {
        let held = holes_of_twenty(scene.storage);
        let large = request(1, 1);
        let serial = scene.begin(1, large, 10);
        let header = scene.frame(1, Kind::PutPrepare, large, 10, one_extent(serial, 50));
        scene.inject(1, &header);
        scene.polls(2);
        assert_eq!(
            (
                run_waiters(&scene),
                scene.owner.waits_for_runs(),
                scene.storage.domain_report().unwrap().kept_run,
            ),
            (1, 1, 50),
            "premise: the body of 50 units finds no run among the holes of 20 and the volume keeps a run of 50"
        );
        let small = request(1, 1);
        let serial = scene.begin(0, small, 12);
        let header = scene.frame(0, Kind::PutPrepare, small, 12, one_extent(serial, 24));
        scene.inject(0, &header);
        scene.polls(3);
        assert!(
            scene.replies(0).is_empty() && scene.replies(1).is_empty(),
            "premise: both PREPAREs wait"
        );
        assert_eq!(
            run_waiters(&scene),
            2,
            "premise: the body of 24 units finds no run either"
        );
        assert_eq!(
            scene.owner.waits_for_runs(),
            1,
            "a kept run of 50 units holds two bodies of 24, so the second waiter waits for units"
        );
        drop(held);
    });
}

const FIRST_SEGMENT_PUBLISH_TURNS: u64 = 2;

struct FirstSegmentTurn {
    lent: bool,
    command_waits: u64,
    submitted: [usize; 2],
}

struct FirstSegmentRun {
    room: usize,
    idle_command_waits: u64,
    turns: Vec<FirstSegmentTurn>,
    borrower: Vec<crate::oracle::CommandEvidence>,
    published_within: Option<u64>,
    read_back_exact: bool,
}

fn waiting_first_segment(borrower_first: bool, freed: fn(usize) -> Vec<usize>) -> FirstSegmentRun {
    let at = request(1, 1);
    let mut shown = None;
    let storage = lending_storage(4, PUTS, 5);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let (room, share) = (
            scene.owner.volume_write_room(),
            scene.owner.put_peer_share(),
        );
        assert!(
            share == 2 && room >= 7,
            "the scene needs a share of two write commands a peer inside a room of seven or more: share {share}, room {room}"
        );
        let lent = payload((2 * room + 1) * FRAGMENT_LEN as usize, 41);
        let waiting = payload(4 * FRAGMENT_LEN as usize, 42);
        let (borrower, waiter) = if borrower_first {
            let borrower = ready_upload_from(&mut scene, 1, at, 5, &lent);
            (borrower, ready_upload_from(&mut scene, 0, at, 6, &waiting))
        } else {
            let waiter = ready_upload_from(&mut scene, 0, at, 6, &waiting);
            (ready_upload_from(&mut scene, 1, at, 5, &lent), waiter)
        };
        let mut feeding = Feeding::new(1, at, (borrower, 5), &lent);
        feeding.fill_to(&mut scene, room - 1);
        feeding.feed(&mut scene, 6);
        let held = written_by(&scene, borrower);
        let carried: usize = held.iter().map(|command| command.len as usize).sum();
        assert_eq!(
            (held.len(), carried, scene.owner.volume_write_room()),
            (room - 1, 4 * (room - 1) * crate::storage::IO_UNIT, 1),
            "peer 1 holds all but one of the write commands the idle volume admits, beyond its share of {share}, and its record's last two commands wait for a second place"
        );
        let idle = scene.owner.put_report().command_waits;
        scene.polls(1);
        let idle_command_waits = scene.owner.put_report().command_waits - idle;
        let hold = |scene: &Scene<'_, '_>, ending: &[u64]| {
            for serial in [borrower, waiter] {
                for command in written_by(scene, serial) {
                    if command.delivered.is_none() && !ending.contains(&command.token) {
                        scene.control.hold(CommandToken::from_raw(command.token));
                    }
                }
            }
        };
        let mut ending = Vec::new();
        hold(&scene, &ending);
        for index in 0..4 {
            let (header, body) = scene.fragment_from(0, at, waiter, 6, &waiting, index);
            scene.inject_edited(0, &header, &body, |_| {});
        }
        let mut turns = Vec::new();
        for free in freed(room) {
            let next: Vec<u64> = written_by(&scene, borrower)
                .iter()
                .filter(|command| command.delivered.is_none() && !ending.contains(&command.token))
                .take(free)
                .map(|command| command.token)
                .collect();
            assert_eq!(
                next.len(),
                free,
                "peer 1 holds the {free} commands this turn ends"
            );
            for &token in &next {
                scene.control.release(CommandToken::from_raw(token));
            }
            ending.extend(next);
            let waits = scene.owner.put_report().command_waits;
            scene.turns(1);
            hold(&scene, &ending);
            turns.push(FirstSegmentTurn {
                lent: scene.owner.put_lends(),
                command_waits: scene.owner.put_report().command_waits - waits,
                submitted: [borrower, waiter].map(|serial| written_by(&scene, serial).len()),
            });
        }
        for serial in [borrower, waiter] {
            for command in written_by(&scene, serial) {
                scene.control.release(CommandToken::from_raw(command.token));
            }
        }
        let mut results = [0; 2];
        let mut published_within = None;
        for turn in 1..=FIRST_SEGMENT_PUBLISH_TURNS {
            scene.turns(1);
            for (peer, seen) in [1, 0].into_iter().zip(&mut results) {
                *seen += scene
                    .replies(peer)
                    .iter()
                    .filter(|reply| reply.kind == Kind::PutResult)
                    .count();
            }
            if results == [1, 1] {
                published_within = Some(turn);
                break;
            }
        }
        let read_back_exact = published_within.is_some() && {
            scene.reopen(0);
            scene.fetch(5) == lent && scene.fetch(6) == waiting
        };
        shown = Some(FirstSegmentRun {
            room,
            idle_command_waits,
            turns,
            borrower: written_by(&scene, borrower),
            published_within,
            read_back_exact,
        });
    });
    shown.expect("the scene ran its body")
}

fn assert_the_first_segment_went_last_and_both_uploads_published(
    run: &FirstSegmentRun,
    borrower_first: bool,
) {
    let segment = 4 * crate::storage::IO_UNIT as u64;
    let (first, last) = (
        run.borrower.first().expect("peer 1's upload wrote"),
        run.borrower.last().expect("peer 1's upload wrote"),
    );
    assert_eq!(
        (
            run.borrower.len(),
            u64::from(last.len),
            last.start + segment
        ),
        (run.room + 1, segment, first.start),
        "borrower first {borrower_first}: the last command of peer 1's upload is the four units below its first command, the segment that carries its record's header"
    );
    assert!(
        run.borrower.iter().all(|command| command.succeeded()),
        "borrower first {borrower_first}: every command of peer 1's upload ended in success"
    );
    assert!(
        run.published_within.is_some(),
        "borrower first {borrower_first}: both uploads publish within {FIRST_SEGMENT_PUBLISH_TURNS} turns of the device ending every command"
    );
    assert!(
        run.read_back_exact,
        "borrower first {borrower_first}: a read of each published key returns the bytes its upload sent"
    );
}

#[test]
fn a_freed_write_command_goes_to_the_peer_below_its_share_while_a_borrower_s_first_segment_waits() {
    for borrower_first in [true, false] {
        let run = waiting_first_segment(borrower_first, |_| vec![0, 1, 1, 1, 1, 1]);
        let room = run.room;
        assert_eq!(
            run.idle_command_waits, 0,
            "borrower first {borrower_first}: peer 1's upload, with every fragment taken, holds no fragment that waits for a command"
        );
        let shown: Vec<(bool, [usize; 2])> = run
            .turns
            .iter()
            .map(|turn| (turn.lent, turn.submitted))
            .collect();
        let own = room - 1;
        assert_eq!(
            shown,
            [
                (true, [own, 0]),
                (false, [own, 1]),
                (false, [own, 3]),
                (true, [own, 3]),
                (true, [own + 2, 3]),
                (true, [own + 2, 3]),
            ],
            "borrower first {borrower_first}: peer 0's upload, below its share, takes one command and then its last two in the turns that lend nothing, while the last two of peer 1's upload wait; these leave at the second end behind them"
        );
        assert_the_first_segment_went_last_and_both_uploads_published(&run, borrower_first);
    }
}

#[test]
fn a_borrower_below_its_share_submits_its_first_segment_in_a_turn_that_lends_nothing() {
    for borrower_first in [true, false] {
        let run = waiting_first_segment(borrower_first, |room| vec![0, room - 2, 0]);
        let own = run.room - 1;
        let shown: Vec<(bool, [usize; 2])> = run
            .turns
            .iter()
            .map(|turn| (turn.lent, turn.submitted))
            .collect();
        assert_eq!(
            shown,
            [
                (true, [own, 0]),
                (false, [own + 2, 3]),
                (false, [own + 2, 3])
            ],
            "borrower first {borrower_first}: in the turn that lends nothing, peer 1's upload, left with one command of its share of two, sends its last two, and peer 0's upload all three of its own; the last two of these waited inside that turn, so the next one lends nothing as well"
        );
        assert_the_first_segment_went_last_and_both_uploads_published(&run, borrower_first);
    }
}
