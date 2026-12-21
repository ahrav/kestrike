//! The router: the configured slots, and what the driver holds of each endpoint to choose where a request goes and when its session is opened again.
//!
//! Invariants owned by this module:
//!
//! - A KEY'S SLOT IS ITS ONLY SLOT: the key function gives an operation its slot at the submit, and [`Router::route`] reads that slot's list alone, so the offer loop walks no other slot's endpoints and no frame of a request reaches an endpoint of another slot, whatever those endpoints answer.
//! - READY IS A CHECK, ON EVERY ACTIVATING READY: the configuration declares each slot's shard number. [`Router::check`] compares the shard an endpoint's activating READY named with its slot's declared number whenever the engine's count of activating READYs moved, the first READY included, and a reconnect on a new session and a takeover among them. The comparison is read from the engine client's observer behind each poll, ahead of the turn's offers, and the earlier verdict is discarded with the READY that replaced its session. An endpoint whose READY named another shard holds its slot's fault from that READY to its next activating one and is offered no request meanwhile. The declared number never places a key.
//! - OFFERED ONCE A PEER: a waiting operation is offered to the endpoints of its slot in the configured order, to the next one only past an endpoint that refused it with nothing sent or that holds its slot's fault, and never again to an endpoint it has passed; one the engine has no room for is offered to the same endpoint in the next turn. An operation the engine admitted stays with its endpoint: a sent put is never offered to another. Nothing sent is the transport's word: where a transport reports no datagram taken for a post it may have placed, an INVALIDATE that waited for the engine's room at one endpoint may have reached that endpoint's owner, and it is offered to the slot's next endpoint all the same once the first refuses it.
//! - A FAULT IS PASSED OVER AS AN UNROUTED REFUSAL: an endpoint under its slot's fault is offered no request, and each operation that passes it over shows its session policy what a refusal for a route that stands elsewhere shows. The offer that passes the endpoint over is the trigger, and the policy's due tick is what opens the session, one opening time later, also where no further offer follows. So the fault ends at the READY of an owner of the declared shard and stands at the READY of any other. While the endpoint answers each opening with a READY of another shard, the cost is at most one handshake each opening time while requests arrive for the slot, and nothing opens while none arrives; an opening it leaves unanswered is followed on the policy's backoff, as at any endpoint that reads down. No request frame goes to the endpoint.
//! - ONE RECORD A PEER: the session policy keeps one record for each endpoint and decides each by that endpoint's own signals. RESET BY THE SLOT: when the record of an endpoint that holds no fault leaves up, each other endpoint of its slot, and no endpoint of another slot, has its record hastened, as [`Record::hastened`] states, so a standby whose openings failed while the owner served is opened within one opening time of the owner's leaving. One of them that reads up, holds no fault and does not hold its slot's route is first shown what an unrouted refusal shows, which takes its record down for one opening time. The walk stops at an endpoint that admits, so a standby listed behind the serving owner is offered nothing: its record reads up over a session the route has left, or one the engine ended, and holds no opening time, and the owner's leaving is the one event that shows its slot needs it. An endpoint that holds the route keeps its record as it stands, and one under its slot's fault is left to the offers that pass it over. A faulted endpoint served nothing, so its record's leaving up at a passed-over offer hastens no one and the slot's other endpoints keep their backoff.
//! - A CLIENT RESTS UNTIL A TURN HAS WORK FOR IT: a turn polls an endpoint's client where the client is owed a poll or the deadline it last named has come, and passes every other client by. The driver reads that deadline from the client at the end of each turn that polled it or owes it a poll, behind every engine call of the turn, so it stands while the client rests. A client is owed a poll by a datagram the hub filed for its endpoint, by a failed receive, which each client's poll reports, by a send its last poll left blocked or failed, which the next turn's poll offers again, and by an engine call outside a poll: the offer of an operation, the step or the settling of an operation whose engine request stands, and a session this module opens or abandons. The engine client names the earliest time it has timer work, and none where only an arriving datagram can give it work, and it changes in its own calls alone, so the poll of a resting client would take no datagram, pass no timer and stage no frame. Two steps of that poll stand apart. The transport's reclaim is called by the driver in a turn that polls no client. The shard-route check ends the requests of a session its route has left, and a resting client holds no request: each operation whose engine request stands keeps its client owed in every turn. A resting client's session state is the one its last poll read, whose signal the policy was given in that turn, and [`Signal::Tick`] is given to an endpoint once the time has reached its record's wake time, before which it changes nothing. A turn's passes over the endpoints read the owed and polled bits, the kept deadlines and the records' wake times from arrays of their own.
//!
//! The READY check rests on the engine client's own merge: an activating READY has reached the shared shard routes under the shard it named before this module reads it, and a route keeps its place for the table's life. The driver's build therefore holds a place of the table for each slot's declared shard as its last refusal, ahead of its first turn, and refuses a table that cannot give each of them one. No frame of another shard takes a held place, whatever brings it and however many shards an endpoint announces over the table's life: the shards no slot declares share the spare places, one for each endpoint in a table of slots plus endpoints, and the table refuses the frames of each further one. The router itself reads the table and never changes it.

use std::sync::Arc;

use crate::net::client::route::ShardRoutes;
use crate::net::client::{Client, SessionObserved};
use crate::net::datagram::Datagrams;
use crate::net::ownership::Shard;

use super::config::Slot;
use super::operation::Turn;
use super::policy::{self, Action, Bounds, Record, Signal};
#[cfg(test)]
use crate::net::driver_tests::{Plant, planted};

/// One endpoint's row of the driver's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerRow {
    /// The slot the configuration lists the endpoint under.
    pub slot: u32,
    /// Whether the endpoint's last activating READY named its slot's declared shard: the router offers the slot's requests to such an endpoint. It says nothing of whether that session still stands, which `session.active` shows.
    pub admitted: bool,
    /// The slot's fault at this endpoint: the shard its last activating READY named in place of the slot's declared one. The endpoint is offered no request while it stands, which is until its next activating READY; the driver opens that session one opening time behind a request of the slot that passed the endpoint over.
    pub fault: Option<Shard>,
    /// The engine client's session as its observer reads it at this call; its `active` is `None` while no session is active.
    pub session: SessionObserved,
}

/// What the driver holds of one endpoint.
pub(super) struct Peer {
    slot: u32,
    bounds: Bounds,
    pub(super) record: Record,
    /// The count of the endpoint's datagrams so far: the datagrams its client's polls accepted, `PollReport::accepted` summed. The hub hands a client only what the transport attributed to its endpoint, and a datagram the client dropped is not among them.
    accepted: u64,
    /// The engine's count of activating READYs at the last READY check.
    activations: u64,
    admitted: bool,
    fault: Option<Shard>,
    /// Whether this turn's poll took an activating READY.
    pub(super) activated: bool,
}

/// The slots in configuration order and each endpoint's state.
pub(super) struct Router {
    slots: Box<[(Shard, Box<[u32]>)]>,
    peers: Box<[Peer]>,
    /// The shard routes every endpoint's client shares, which the router reads and never changes.
    routes: Arc<ShardRoutes>,
    /// One bit for each endpoint. The next turn polls an owed client regardless of `due_us`. Each client starts owed. A datagram filed for its endpoint, a failed receive, a send its poll left blocked or failed, and an engine call outside a poll set the bit, and the client's poll clears it.
    owed: Box<[u64]>,
    /// One bit for each endpoint: whether this turn polled the endpoint's client.
    polled: Box<[u64]>,
    /// One bit for each endpoint: whether its record has a wake time.
    waking: Box<[u64]>,
    /// Each client's next deadline in microseconds as of its last turn-end read; `u64::MAX` represents an unset deadline.
    due_us: Box<[u64]>,
    /// Each record's wake time in microseconds; `u64::MAX` where `waking` is clear.
    wake_us: Box<[u64]>,
}

fn bit(words: &[u64], at: usize) -> bool {
    words[at / 64] >> (at % 64) & 1 != 0
}

fn put(words: &mut [u64], at: usize, on: bool) {
    let mask = 1u64 << (at % 64);
    if on {
        words[at / 64] |= mask;
    } else {
        words[at / 64] &= !mask;
    }
}

/// Callers must call `keep_wake` after every write to a peer's record.
fn keep_wake(wake_us: &mut [u64], waking: &mut [u64], at: usize, peer: &Peer) {
    let wake = peer.record.wake_us(&peer.bounds);
    wake_us[at] = wake.unwrap_or(u64::MAX);
    put(waking, at, wake.is_some());
}

impl Router {
    /// The router of `slots`, which the driver's build checked, over endpoints whose policy bounds are `bounds` in endpoint order and whose clients share `routes`.
    pub(super) fn new(slots: &[Slot<'_>], bounds: Vec<Bounds>, routes: Arc<ShardRoutes>) -> Self {
        let mut peers: Box<[Peer]> = (bounds.into_iter())
            .map(|bounds| Peer {
                slot: 0,
                bounds,
                record: Record::START,
                accepted: 0,
                activations: 0,
                admitted: false,
                fault: None,
                activated: false,
            })
            .collect();
        for (at, slot) in slots.iter().enumerate() {
            for &endpoint in slot.endpoints {
                peers[endpoint as usize].slot = at as u32;
            }
        }
        let slots = (slots.iter())
            .map(|slot| (slot.shard, slot.endpoints.into()))
            .collect();
        let count = peers.len();
        let words = count.div_ceil(64);
        let mut router = Self {
            slots,
            peers,
            routes,
            owed: vec![0; words].into_boxed_slice(),
            polled: vec![0; words].into_boxed_slice(),
            waking: vec![0; words].into_boxed_slice(),
            due_us: vec![0; count].into_boxed_slice(),
            wake_us: vec![u64::MAX; count].into_boxed_slice(),
        };
        for at in 0..count {
            put(&mut router.owed, at, true);
            keep_wake(
                &mut router.wake_us,
                &mut router.waking,
                at,
                &router.peers[at],
            );
        }
        router
    }

    pub(super) fn slots(&self) -> u32 {
        self.slots.len() as u32
    }

    pub(super) fn peer(&self, endpoint: usize) -> &Peer {
        &self.peers[endpoint]
    }

    pub(super) fn peer_mut(&mut self, endpoint: usize) -> &mut Peer {
        &mut self.peers[endpoint]
    }

    /// Adds the datagrams a poll of `endpoint`'s client accepted to the endpoint's count.
    pub(super) fn heard(&mut self, endpoint: usize, accepted: u32) {
        self.peers[endpoint].accepted += u64::from(accepted);
    }

    pub(super) fn owe(&mut self, endpoint: usize) {
        put(&mut self.owed, endpoint, true);
    }

    /// Only clients polled last turn can have `activated` set.
    pub(super) fn begin(&mut self) {
        for word in 0..self.polled.len() {
            let mut bits = self.polled[word];
            while bits != 0 {
                self.peers[word * 64 + bits.trailing_zeros() as usize].activated = false;
                bits &= bits - 1;
            }
            self.polled[word] = 0;
        }
    }

    /// The first endpoint at or above `from` whose client this turn polls: it is owed a poll, or `now_us` has reached its `due_us`.
    pub(super) fn next_poll(&self, from: usize, now_us: u64) -> Option<usize> {
        let count = self.due_us.len();
        let mut at = from;
        while at < count {
            let end = (at / 64 * 64 + 64).min(count);
            let owed = self.owed[at / 64] >> (at % 64);
            let stop = if owed == 0 {
                end
            } else {
                at + owed.trailing_zeros() as usize
            };
            let due = (self.due_us[at..stop].iter()).position(|&due_us| now_us >= due_us);
            if let Some(ahead) = due {
                return Some(at + ahead);
            }
            if stop < end {
                return Some(stop);
            }
            at = end;
        }
        None
    }

    pub(super) fn polled(&mut self, endpoint: usize) {
        put(&mut self.polled, endpoint, true);
        put(&mut self.owed, endpoint, false);
    }

    /// The first endpoint at or above `from` whose client this turn polled.
    pub(super) fn next_polled(&self, from: usize) -> Option<usize> {
        let mut at = from;
        while at < self.due_us.len() {
            let bits = self.polled[at / 64] >> (at % 64);
            if bits != 0 {
                return Some(at + bits.trailing_zeros() as usize);
            }
            at = at / 64 * 64 + 64;
        }
        None
    }

    /// Reads through `read` the deadline of each client this turn polled or owes a poll, and returns the least `due_us`.
    pub(super) fn due_us(&mut self, mut read: impl FnMut(usize) -> Option<u64>) -> u64 {
        for word in 0..self.polled.len() {
            let mut bits = self.polled[word] | self.owed[word];
            while bits != 0 {
                let at = word * 64 + bits.trailing_zeros() as usize;
                self.due_us[at] = read(at).unwrap_or(u64::MAX);
                bits &= bits - 1;
            }
        }
        (self.due_us.iter()).fold(u64::MAX, |least, &due_us| least.min(due_us))
    }

    /// The first endpoint at or above `from` whose record's wake time `now_us` has reached.
    pub(super) fn next_tick(&self, from: usize, now_us: u64) -> Option<usize> {
        (self.wake_us.iter().enumerate().skip(from))
            .find(|&(at, &wake_us)| now_us >= wake_us && bit(&self.waking, at))
            .map(|(at, _)| at)
    }

    /// The turn at `now_us` as `endpoint`'s operations read it: under its session generation and its count of accepted datagrams.
    pub(super) fn turn(&self, endpoint: usize, now_us: u64) -> Turn {
        let peer = &self.peers[endpoint];
        Turn {
            now_us,
            generation: peer.record.generation,
            accepted: peer.accepted,
        }
    }

    /// The READY check of `endpoint`, read from its client's observer behind a poll: where the count of activating READYs moved, the earlier verdict is discarded and the shard the new session's READY named is compared with the slot's declared number.
    pub(super) fn check(&mut self, endpoint: usize, seen: SessionObserved) {
        let peer = &mut self.peers[endpoint];
        if seen.activations == peer.activations {
            return;
        }
        peer.activations = seen.activations;
        let declared = self.slots[peer.slot as usize].0;
        let named = seen.active.map(|active| active.shard);
        peer.admitted = named == Some(declared);
        peer.fault = named.filter(|named| *named != declared);
    }

    /// The endpoint at `place` of `slot`'s list. `None` for a slot the configuration does not hold and past the slot's last endpoint.
    pub(super) fn route(&self, slot: u32, place: u32) -> Option<usize> {
        let (_, endpoints) = self.slots.get(slot as usize)?;
        // A negative control's planted defect: behind the slot's own endpoints come the next slot's.
        #[cfg(test)]
        let strayed = if planted(Plant::NextSlot) {
            &*self.slots[(slot as usize + 1) % self.slots.len()].1
        } else {
            &[]
        };
        #[cfg(not(test))]
        let strayed: &[u32] = &[];
        (endpoints.iter().chain(strayed).nth(place as usize)).map(|&endpoint| endpoint as usize)
    }

    /// Whether `endpoint` holds its slot's fault, so that an offer passes it over.
    pub(super) fn faulted(&self, endpoint: usize) -> bool {
        self.peers[endpoint].fault.is_some()
    }

    /// Whether `endpoint` holds its slot's route, with `seen` as its client's observer reads its session: the session is active, its READY named the slot's declared shard, and the shard route is bound to its tenure. The route's half is what the endpoint's client asks ahead of every admission, read here through the observer and the shared table with no engine call. An endpoint whose session names another shard holds a route of that shard at most, never its slot's.
    fn holds(&self, endpoint: usize, seen: SessionObserved) -> bool {
        let declared = self.slots[self.peers[endpoint].slot as usize].0;
        (seen.active).is_some_and(|active| {
            active.shard == declared && self.routes.binds(active.shard, active.tenure)
        })
    }

    /// Whether the slot's route has moved from `endpoint` to another endpoint of its slot: `endpoint` does not hold it and another does. A route bound to one tenure is bound to none below it again, so until `endpoint`'s next activating READY its client refuses every request of the slot with nothing sent, and the route admits no reply to what its session sent before.
    pub(super) fn moved_from<'m, D: Datagrams<'m>>(
        &self,
        clients: &[Client<'m, D>],
        endpoint: usize,
    ) -> bool {
        let holds = |at: usize| self.holds(at, clients[at].observe());
        let (_, listed) = &self.slots[self.peers[endpoint].slot as usize];
        !holds(endpoint) && listed.iter().any(|&other| holds(other as usize))
    }

    /// The bytes a router of `slots` slots over `endpoints` endpoints holds on the heap.
    pub(super) fn bytes(slots: usize, endpoints: usize) -> usize {
        slots
            .saturating_mul(size_of::<(Shard, Box<[u32]>)>())
            .saturating_add(endpoints.saturating_mul(size_of::<Peer>() + size_of::<u32>()))
            .saturating_add(endpoints.saturating_mul(2 * size_of::<u64>()))
            .saturating_add(endpoints.div_ceil(64).saturating_mul(3 * size_of::<u64>()))
    }

    /// Gives the session policy `shown` for `endpoint` at `now_us`, keeps the record it returns, and carries its action out on the endpoint's client: the one place the driver opens a session or ends an opening. Where the record of an endpoint that holds no fault left up, the records of the slot's other endpoints are hastened, one that reads up, holds no fault and does not hold the slot's route behind an unrouted refusal the policy is shown for it; that showing returns no action and starts no reset of its own. Returns whether the decision opened a session.
    pub(super) fn signal<'m, D: Datagrams<'m>>(
        &mut self,
        clients: &mut [Client<'m, D>],
        endpoint: usize,
        shown: Signal,
        now_us: u64,
    ) -> bool {
        let peer = &mut self.peers[endpoint];
        let (next, action) = policy::decide(&peer.bounds, peer.record, shown, now_us);
        let left = peer.record.up() && !next.up() && peer.fault.is_none();
        peer.record = next;
        match action {
            Some(Action::Open) => clients[endpoint].session(now_us),
            Some(Action::Abandon) => clients[endpoint].abandon_opening(),
            None => {}
        }
        // An action is an engine call outside a poll.
        if action.is_some() {
            put(&mut self.owed, endpoint, true);
        }
        let slot = peer.slot as usize;
        keep_wake(&mut self.wake_us, &mut self.waking, endpoint, peer);
        #[cfg(test)]
        let left = left && !planted(Plant::NoReset);
        if left {
            for &other in self.slots[slot]
                .1
                .iter()
                .filter(|&&other| other as usize != endpoint)
            {
                let at = other as usize;
                // RESET BY THE SLOT: a record that reads up over a session that cannot serve the slot holds no opening time for the reset to bring nearer, so it first goes down as an unrouted refusal takes it.
                let stale = self.peers[at].record.up()
                    && self.peers[at].fault.is_none()
                    && !self.holds(at, clients[at].observe());
                let other = &mut self.peers[at];
                if stale {
                    (other.record, _) =
                        policy::decide(&other.bounds, other.record, Signal::Unrouted, now_us);
                }
                other.record = other.record.hastened(&other.bounds, now_us);
                keep_wake(&mut self.wake_us, &mut self.waking, at, other);
            }
        }
        action == Some(Action::Open)
    }

    /// The earliest time at which the passed time alone changes an endpoint's record.
    pub(super) fn wake_us(&self) -> Option<u64> {
        let least = (self.wake_us.iter()).fold(u64::MAX, |least, &wake_us| least.min(wake_us));
        (least != u64::MAX || self.waking.iter().any(|&word| word != 0)).then_some(least)
    }

    /// `endpoint`'s row, with `session` as its client's observer reads it.
    pub(super) fn row(&self, endpoint: usize, session: SessionObserved) -> PeerRow {
        let peer = &self.peers[endpoint];
        PeerRow {
            slot: peer.slot,
            admitted: peer.admitted,
            fault: peer.fault,
            session,
        }
    }
}
