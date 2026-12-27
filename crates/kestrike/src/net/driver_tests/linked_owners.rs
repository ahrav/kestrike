//! Several owners beside a driver that its caller builds: one simulated link for each endpoint behind one [`Mux`], an arena of the caller's pools with its receive view, a release board for each endpoint, and the owners' side, which the caller turns.
//!
//! The scene is [`linked`](super::linked)'s for more than one endpoint. No owner stands until the caller launches one, under the shard and the tenure it names, so a standby announces its slot's shard at a higher tenure than the owner it takes over from. The caller owns the order of a round: it turns its driver, then calls [`OwnersSide::turn`], which advances each link and polls each owner that stands.

use std::cell::RefCell;
use std::rc::Rc;

use crate::net::fetch::Releases;
use crate::net::link::{LinkEnd, Net, network};
use crate::net::owner_tests::{Mux, TestOwner, pool};
use crate::net::packet::PacketPool;
use crate::net::put_tests::{Controls, Scoped};
use crate::storage::owner_fixture::{SimControl, TestPlatform};
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{BufferArena, EngineBudget, PoolKind, PoolSpec, Storage};

use super::{SHAPE, heap_arena, home, owners};

/// What a caller that builds its own driver gets over one link for each endpoint: the driver's transport, a receive view and one release board an endpoint over an arena of the caller's pools, and the owners' side.
pub(crate) struct LinkedOwners<'m> {
    /// The driver's transport: its peer `i` is the link to endpoint `i`.
    pub(crate) end: Mux<'m>,
    /// The arena of the caller's pools, whose `ReadResponse` buffers serve the puts' source slots.
    pub(crate) arena: &'m BufferArena<TestPlatform>,
    pub(crate) view: &'m PacketPool<'m>,
    /// One release board for each endpoint, in endpoint order.
    pub(crate) releases: &'m [Releases],
    pub(crate) owners: OwnersSide<'m>,
}

/// One endpoint's address and the owner that stands there.
struct Station<'m> {
    /// The owner; `None` until a launch, while what the driver sends to the address vanishes.
    owner: Option<TestOwner<'m, 'm, 'm>>,
    control: Option<SimControl>,
    coverage: Option<StoreClient<Shared, MemLog>>,
    net: Rc<RefCell<Net<'m>>>,
    /// The owner's address, which every owner launched at the endpoint joins.
    address: LinkEnd<'m>,
    receive: &'m PacketPool<'m>,
    /// The owner's host went dark: the owner takes no turn, and what the driver sends to the address vanishes.
    dark: bool,
}

/// The owners' side of a [`LinkedOwners`] scene, turned by the scene's caller.
pub(crate) struct OwnersSide<'m> {
    stations: Vec<Station<'m>>,
    /// What each launched owner starts over, the last first: a storage of its own and the arena of its volume, as the builder's controls scope it.
    homes: Vec<(&'m Storage<TestPlatform>, Scoped<'m>)>,
    /// Owners launched so far, which gives each its boot nonce.
    launched: u8,
    turn: u64,
}

impl OwnersSide<'_> {
    /// Starts an owner at `endpoint` under a session of `tenured`'s shard number, shard generation and count of attempts, over a spare storage and from a boot nonce of its own, as [`owners::launched`] starts one.
    pub(crate) fn launch(&mut self, endpoint: usize, tenured: (u32, u64, u32)) {
        let home = self.homes.pop().expect("a spare storage");
        let nonce = 0xA0 + self.launched;
        self.launched += 1;
        let station = &mut self.stations[endpoint];
        let (owner, control, coverage) =
            owners::launched(home, tenured, station.receive, &station.address, nonce);
        station.coverage = Some(coverage);
        (station.owner, station.control) = (Some(owner), Some(control));
    }

    /// Takes the host of `endpoint`'s owner dark, as a host that lost its power: the owner takes no further turn, sends nothing more, and what the driver sends to its address vanishes.
    pub(crate) fn darken(&mut self, endpoint: usize) {
        self.stations[endpoint].dark = true;
    }

    /// One turn of the owners' side at `now_us`: each link's advance, and for each owner that stands on a lit host its device's tick and its poll with its coverage of the INVALIDATEs it holds. What the driver sent before the call reaches its owner in it, and what an owner sends is on its link for the driver's next receive behind the next call's advance.
    pub(crate) fn turn(&mut self, now_us: u64) {
        for station in &mut self.stations {
            station.net.borrow_mut().advance(self.turn);
            let Some(owner) = station.owner.as_mut().filter(|_| !station.dark) else {
                station.net.borrow_mut().clear(1);
                continue;
            };
            if let Some(control) = &station.control {
                control.tick(64);
            }
            owner.poll(now_us);
            if let Some(coverage) = station.coverage.as_mut() {
                let covered = owner.cover_pending(coverage, &mut Vec::new(), now_us);
                assert!(covered.is_ok(), "the owner keeps its fencing");
            }
        }
        self.turn += 1;
    }
}

/// Links of seed `seed` to `endpoints` endpoints, with a spare storage for one owner at each, for a driver that `body` builds: the driver's side is an arena of `pools`, its receive view with `reserve` control buffers and a release board of the fixtures' request slots for each endpoint. Each direction of each link carries 64 datagrams. An owner a launch starts grants the fixtures' first principal PUT and holds a fenced coverage.
pub(crate) fn linked_owners(
    seed: u64,
    pools: &[PoolSpec],
    reserve: u32,
    endpoints: usize,
    body: impl FnOnce(LinkedOwners<'_>),
) {
    let _sessions = crate::storage::restart_sessions();
    let homes: Vec<_> = (0..endpoints).map(|at| home(seed + at as u64)).collect();
    // Declared behind every arena a device of the scene stands over, so each device's pending commands are dropped ahead of its arena.
    let controls = Controls::default();
    let owner_pools: Vec<_> = (0..endpoints).map(|_| pool()).collect();
    let mut budget = EngineBudget::new(1 << 24);
    let arena = heap_arena(pools, &mut budget);
    let receive = PacketPool::new(&arena, PoolKind::PacketReceive, reserve)
        .expect("the arena's receive view");
    let boards: Vec<_> = (0..endpoints)
        .map(|_| Releases::new(SHAPE.request_slots, &mut budget).expect("a release board"))
        .collect();
    let mut ends = Vec::new();
    let mut stations = Vec::new();
    for (at, receive) in owner_pools.iter().enumerate() {
        let link = seed.rotate_left(at as u32 + 1);
        let (end, address, net) = network(64, 8384, link, Default::default());
        ends.push(end);
        stations.push(Station {
            owner: None,
            control: None,
            coverage: None,
            net,
            address,
            receive,
            dark: false,
        });
    }
    body(LinkedOwners {
        end: Mux::new(ends),
        arena: &arena,
        view: &receive,
        releases: &boards,
        owners: OwnersSide {
            stations,
            homes: (homes.iter().rev())
                .map(|(storage, buffers)| (storage, controls.scope(buffers)))
                .collect(),
            launched: 0,
            turn: 0,
        },
    });
}
