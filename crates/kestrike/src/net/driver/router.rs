//! The router: the configured slots, and what the driver holds of each endpoint to choose where a request goes and when its session is opened again.
//!
//! Invariants owned by this module:
//!
//! - A KEY'S SLOT IS ITS ONLY SLOT: the key function gives an operation its slot at the submit, and [`Router::route`] reads that slot's list alone, so the offer loop walks no other slot's endpoints and no frame of a request reaches an endpoint of another slot, whatever those endpoints answer.
//! - READY IS A CHECK, ON EVERY ACTIVATING READY: the configuration declares each slot's shard number. [`Router::check`] compares the shard an endpoint's activating READY named with its slot's declared number whenever the engine's count of activating READYs moved, the first READY included, and a reconnect on a new session and a takeover among them. The comparison is read from the engine client's observer behind each poll, ahead of the turn's offers, and the earlier verdict is discarded with the READY that replaced its session. An endpoint whose READY named another shard holds its slot's fault from that READY to its next activating one and is offered no request meanwhile. The declared number never places a key.
//! - OFFERED ONCE A PEER: a waiting operation is offered to the endpoints of its slot in the configured order, to the next one only past an endpoint that refused it with nothing sent or that holds its slot's fault, and never again to an endpoint it has passed, but for the revisit below; one the engine has no room for waits at the same endpoint, where a later turn offers it again while it still waits and no stop of that turn's offers holds it back. An operation the engine admitted stays with its endpoint: a sent put is never offered to another. Nothing sent is the transport's word: where a transport reports no datagram taken for a post it may have placed, an INVALIDATE that waited for the engine's room at one endpoint may have reached that endpoint's owner, and it is offered to the slot's next endpoint all the same once the first refuses it.
//! - THE WAITING REQUEST'S REVISIT: only a get or a put that no engine admitted, refused or passed over for a fault at the place where it waited for the engine's room, revisits an earlier endpoint of its slot that now holds the slot's route. It is offered there once, in the turn of that refusal: admitted, it stops; where that engine has no room, it waits at that endpoint; refused there, the refusal is shown to that endpoint's policy and the walk goes on behind the place it had waited at. So a request that waited at a later endpoint while an earlier one took the slot at a higher tenure is served by the earlier one, where it would else end `OwnerUnavailable` though no engine ever admitted it. No admitted operation is walked again. The passed prefix is read only behind such a refusal: not at a first offer, which starts at the slot's first endpoint, and not while the engine's pressure continues. An operation that waits at the earlier endpoint stands there, and where that endpoint later refuses it, it walks on from that place as any waiting operation does, so an endpoint it passed before can be offered it again; none of them admitted it and no frame of it left. An INVALIDATE is never moved back, since one that waited for the engine's room may have reached that endpoint's owner.
//! - A FAULT IS PASSED OVER AS AN UNROUTED REFUSAL: an endpoint under its slot's fault is offered no request, and each operation that passes it over shows its session policy what a refusal for a route that stands elsewhere shows. The offer that passes the endpoint over is the trigger outside a standby recovery, beside a purge's question, as A QUESTION OPENS A STANDBY states, and the policy's due tick is what opens the session, one opening time later, also where no further offer follows. So the fault ends at the READY of an owner of the declared shard and stands at the READY of any other. While the endpoint answers each opening with a READY of another shard, the cost is at most one handshake each opening time while requests arrive for the slot or a purge of it waits unheard at the endpoint that holds the route. While the slot has no request to offer and no purge that so waits, nothing new is scheduled, and an opening that stands scheduled still comes due. A slot that recovers a standby differs: there the leaving and each such READY show the endpoint the refusal, and the due tick opens the session once an opening time with no request; an opening it leaves unanswered is followed on the policy's backoff, as at any endpoint that reads down. No request frame goes to the endpoint.
//! - ONE RECORD A PEER: the session policy keeps one record for each endpoint and decides each by that endpoint's own signals.
//! - STANDBY RECOVERY, in a slot of more than one endpoint: the walk stops at an endpoint that admits, so a standby listed behind the serving endpoint is offered nothing but the invalidate named below, and one that reads up over a session the route has left, over one the engine ended or under its slot's fault holds no opening time but a silence deadline. The one request that passes a serving endpoint is an invalidate that the endpoint's client refused for its spent request numbers: the walk offers that invalidate to the standby, and a refusal by the standby's client is shown to the standby's policy as any offer's is. The leaving of the endpoint that served shows that the slot needs the standby. So when the record of an endpoint leaves up with no fault of its own and at no deadline that purges' questions alone set, its generation was SEEN HOLDING the slot's route or the endpoint still holds it, and no other endpoint of the slot reads up and holds the route, the slot begins standby recovery, in [`Router::signal`]. Each other endpoint that reads up is first shown what an unrouted refusal shows, which takes its record down for one opening time, one under the slot's fault and one with no active session among them. Then each other endpoint of the slot, and no endpoint of another slot, has its record hastened, as [`Record::hastened`] states, once. A rekey's commit is such a leaving, of every endpoint at once: it ends the serving endpoint's session with every other one, so [`Router::leaving`] reads the leaving's qualification ahead of the commit, and behind the commit the slot recovers under records that all start anew, where each endpoint is opened at once and none is shown or hastened. While the slot recovers, [`Router::check`] classifies each counted activation behind the READY's check of the declared shard, the READY to an opening that was in flight at the leaving among them: an endpoint that reads up and holds the route ends the recovery, and one that reads up and does not is shown the unrouted refusal, so the policy's due tick opens a session with it one opening time later, with no further offer. A showing is the policy's decision alone: it opens no session, offers no request, ends no fault and hastens no one. So these showings start at most one opening of an endpoint each opening time while the time one opening time behind the showing stays below the clock's last value, which bounds the policy's starts for that endpoint and not its handshake frames, the openings behind a lost session or the sum over the slot, and an opening the endpoint leaves unanswered is followed on the policy's backoff. A leaving begins nothing where another endpoint of the slot reads up and holds the route, or where the generation that left was not seen holding it and does not hold it at the leaving: a deposed endpoint that answers at a lower tenure returns to up at each opening and leaves up at the next offer it refuses, and the slot's other endpoints keep their records and their backoff. A faulted endpoint served nothing, so its record's leaving up at a passed-over offer begins nothing either. Idleness begins no recovery, a recovery under way goes on without another offer, and a slot of one endpoint begins none.
//! - A QUESTION OPENS A STANDBY: while an endpoint of a slot holds the slot's route and admits its requests, no opening falls due at another endpoint that reads up over a session the route has left and holds no silence deadline, and the owner behind the route can be gone. An invalidate shows that by its wait alone, since its ending shows the session policy no silence. So where an invalidate that waits unheard at the endpoint that holds the route makes that endpoint's WHO HOLDS due, [`Router::show_standbys`] gives each other endpoint of the slot that reads up and does not hold the route, under the slot's fault or not, a silence deadline one opening time behind the question, or leaves it an earlier one, as [`Record::questioned`] states, and the due tick opens it there. The question takes no record down. The opening at a deadline that questions alone set is no leaving: that endpoint alone is opened, no STANDBY RECOVERY begins and the slot's other endpoints keep their records. Where a request's silence had set a deadline, the opening stays a leaving, also where a question brought it nearer. A refusal, a lost session and a READY act on the record as they do with no question. A datagram of that endpoint that its client accepts clears the deadline, and nothing sets it again but a further question that an invalidate makes due. A question that only a get or a put makes due sets none: the ending of such a request can show silence itself. An endpoint that answers each opening with a READY that does not hold the route is so opened at most once a question, and at most once an opening time. A deadline that stands at the end of the last of these invalidates stands on, and an endpoint that answers no opening is followed on the policy's backoff.
//! - NO ENDPOINT READS UP BETWEEN TWO CHECKS WHILE ITS SLOT RECOVERS: the recovery's beginning shows every other endpoint that reads up the refusal, and the endpoint that left reads down or opening. Each later activating READY is classified in its own turn, ahead of the next endpoint's poll, where its endpoint ends the recovery or is shown the refusal. The policy brings a record up at an activating READY alone, and an unrouted refusal takes a record that reads up down. So the armed check reads the one endpoint whose READY it classifies: no other endpoint of the slot reads up there, also where a response of a standing session bound a withdrawn route again, and the endpoint that ends a recovery is the one whose READY holds the route.
//! - SEEN HOLDING is a latch of one generation: [`Router::check`] sets it where it reads the session as holding the slot's route at its counted activation and clears it at the endpoint's next counted activation, and an endpoint that still holds the route at its leaving qualifies whatever the latch reads. The latch is what qualifies a serving endpoint whose session the engine ended, or whose route was withdrawn or raised by a successor no slot lists, since such an endpoint no longer holds the route when its record leaves up.
//! - THE ROWS' WORD: `rows_changed` reads false only where no member of an endpoint's row, as [`Router::row`] gives it beside its client's observer, was written since the word was last taken, so a caller that reads false holds rows that still stand. The word is true from the build and is set at each place the driver writes a member or calls the engine where the call can write one: the READY check's verdict, here; the session policy's action, here; a rekey's commit, here; and, in the driver's turn, a poll that accepted a datagram, dropped one or left its client's state other than it found it, and an INVALIDATE the engine left unsent. A signal that decides no action sets nothing: it changes the policy's record, which is no member of a row. Nothing but the take clears the word. A later writer of a row's member owes a set beside its write. The word rests on one premise about the engine's client, which is read from its code: of the calls the driver makes on a client, only its poll, its `session`, its `abandon_opening`, its `rekey` and an `invalidate` at a spent send sequence write what its observer reads.
//!
//! The READY check rests on the engine client's own word: each client holds its slot's declared shard, hands the shared shard routes an activating READY of that shard alone, and gives its observer the shard of every activating READY, so this module reads the shard a READY named whether or not it reached a route. A READY of another shard reaches none, and neither do the responses of its session or an ownership frame of another shard, so no endpoint raises the route of a shard that its slot does not declare. A route keeps its place for the table's life, and the table can be shared with a client that no driver built, which hands it the frames of any shard. The driver's build therefore holds a place of the table for each slot's declared shard as its last refusal, ahead of its first turn, and refuses a table that cannot give each of them one. No frame of another shard takes a held place, whatever brings it: the shards no slot declares share the spare places, one for each endpoint in a table of slots plus endpoints, and the table refuses the frames of each further one. The router itself reads the table and never changes it.

use std::sync::Arc;

use crate::net::client::route::ShardRoutes;
use crate::net::client::{Client, SessionObserved};
use crate::net::datagram::Datagrams;
use crate::net::frame::OtherVersion;
use crate::net::ownership::Shard;

use super::asking::Asking;
use super::config::Slot;
use super::operation::Turn;
use super::policy::{self, Action, Bounds, Record, Signal, Standing};
#[cfg(test)]
use crate::net::driver_tests::{Plant, planted};

/// One endpoint's row of the driver's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerRow {
    /// The slot the configuration lists the endpoint under.
    pub slot: u32,
    /// Whether the endpoint's last activating READY named its slot's declared shard: the router offers the slot's requests to such an endpoint. It says nothing of whether that session still stands, which `session.active` shows.
    pub admitted: bool,
    /// The slot's fault at this endpoint: the shard its last activating READY named in place of the slot's declared one. The endpoint is offered no request while it stands, which is until its next activating READY. The driver opens that session at the next turn behind a rekey's commit, which starts every endpoint's record anew, and, where the endpoint's record reads up, one opening time behind a request of the slot that passed it over, behind the leaving that began its slot's standby recovery and, while that slot recovers, behind each of its activating READYs that names another shard, and at the silence deadline that a purge's question at the endpoint that holds the slot's route sets. A record that reads down keeps its next-open time, which that leaving brings to no later than one opening time behind it, and an opening in flight is followed as it stands.
    pub fault: Option<Shard>,
    /// The engine client's session as its observer reads it at this call; its `active` is `None` while no session is active.
    pub session: SessionObserved,
    /// The wire versions of the last owner datagram that a poll of this endpoint's client dropped at the version field. A poll that reports such a datagram replaces the stored versions. A poll that accepts a datagram and reports none clears the field. Every other poll preserves it.
    pub other_version: Option<OtherVersion>,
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
    /// SEEN HOLDING: whether the session of the endpoint's last counted activation held its slot's route at that activation.
    routed: bool,
    other_version: Option<OtherVersion>,
    /// Whether this turn's poll took an activating READY.
    pub(super) activated: bool,
    /// Whether this turn's poll withheld the endpoint's session: the shard route stopped admitting the session's tenure.
    pub(super) withheld: bool,
    asking: Asking,
    /// Whether purges' questions alone set the record's silence deadline: set where a question finds the record up with none, and ended by the next decision that changes the record.
    question_alone: bool,
    /// Whether an INVALIDATE that this turn's offers made to the endpoint was not taken while the endpoint's session stood: the transport refused or failed it, or its frame failed to encode or tag. The turn offers the endpoint's engine no further INVALIDATE behind it; each turn's poll clears it.
    pub(super) send_refused: bool,
}

/// One configured slot.
struct Listed {
    /// The shard the configuration declares for the slot.
    shard: Shard,
    /// The slot's endpoints in the configured order.
    endpoints: Box<[u32]>,
    /// STANDBY RECOVERY: whether the slot recovers a standby, from the leaving of its serving endpoint to the counted activation of an endpoint that holds its route.
    recovering: bool,
    /// Whether a rekey's commit is a leaving of the slot's serving endpoint, as [`Router::leaving`] read it ahead of that commit. It means nothing outside a rekey's call.
    leaves: bool,
}

/// The slots in configuration order and each endpoint's state.
pub(super) struct Router {
    slots: Box<[Listed]>,
    peers: Box<[Peer]>,
    /// The shard routes every endpoint's client shares, which the router reads and never changes.
    routes: Arc<ShardRoutes>,
    /// THE ROWS' WORD, as the module's list states it: true from the build, set at each place that list names, and cleared by its take alone.
    rows_changed: bool,
}

impl Router {
    /// The router of `slots`, which the driver's build checked, over endpoints whose policy bounds are `bounds` in endpoint order and whose clients share `routes`.
    pub(super) fn new(
        slots: &[Slot<'_>],
        bounds: Vec<Bounds>,
        asking: Vec<Asking>,
        routes: Arc<ShardRoutes>,
    ) -> Self {
        let mut peers: Box<[Peer]> = (bounds.into_iter().zip(asking))
            .map(|(bounds, asking)| Peer {
                slot: 0,
                bounds,
                record: Record::START,
                accepted: 0,
                activations: 0,
                admitted: false,
                fault: None,
                routed: false,
                other_version: None,
                activated: false,
                withheld: false,
                asking,
                question_alone: false,
                send_refused: false,
            })
            .collect();
        for (at, slot) in slots.iter().enumerate() {
            for &endpoint in slot.endpoints {
                peers[endpoint as usize].slot = at as u32;
            }
        }
        let slots = (slots.iter())
            .map(|slot| Listed {
                shard: slot.shard,
                endpoints: slot.endpoints.into(),
                recovering: false,
                leaves: false,
            })
            .collect();
        Self {
            slots,
            peers,
            routes,
            rows_changed: true,
        }
    }

    /// Sets THE ROWS' WORD: a call that can write a member of an endpoint's row was made.
    #[inline]
    pub(super) fn mark_rows(&mut self) {
        self.rows_changed = true;
    }

    /// Reads, ahead of a rekey's checks and its commit, the slots for which that commit is a leaving of the serving endpoint: behind the commit no client holds a session to read. A slot is one where an endpoint of it reads up under no fault and its leaving qualifies, as [`qualifies`](Self::qualifies) states. The reading changes no record, no latch and no slot's recovery, so a refused rekey leaves each as it was, and it allocates nothing.
    pub(super) fn leaving<'m, D: Datagrams<'m>>(&mut self, clients: &[Client<'m, D>]) {
        for slot in 0..self.slots.len() {
            let leaves = (self.slots[slot].endpoints.iter()).any(|&endpoint| {
                let peer = &self.peers[endpoint as usize];
                let left = peer.record.up() && peer.fault.is_none();
                left && self.qualifies(clients, endpoint as usize)
            });
            self.slots[slot].leaves = leaves;
        }
    }

    /// Behind a rekey's commit, which ended every session: each slot that [`leaving`](Self::leaving) read stands in STANDBY RECOVERY, a recovery under way stays, and every endpoint's policy record starts anew, so the next turn's passed time opens a session with each endpoint and the READY check classifies each activation of a recovering slot. Sets THE ROWS' WORD, since the rekey wrote what each client's observer reads.
    pub(super) fn rekeyed(&mut self) {
        for slot in &mut self.slots {
            slot.recovering |= slot.leaves;
        }
        for peer in &mut self.peers {
            peer.record = peer.record.anew();
        }
        self.mark_rows();
    }

    /// Takes THE ROWS' WORD: returns it and leaves it false.
    #[inline]
    pub(super) fn take_rows_changed(&mut self) -> bool {
        std::mem::take(&mut self.rows_changed)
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
    pub(super) fn heard(&mut self, endpoint: usize, accepted: u32, other: Option<OtherVersion>) {
        let peer = &mut self.peers[endpoint];
        peer.accepted += u64::from(accepted);
        if other.is_some() || accepted > 0 {
            peer.other_version = other;
        }
    }

    /// Starting a turn clears `endpoint`'s waiting admissions and preserves its question cooldown.
    pub(super) fn begin_asking(&mut self, endpoint: usize) {
        self.peers[endpoint].asking.begin();
    }

    /// Records for `endpoint`'s question a request admitted at `admitted_us`, an invalidate where `purge`, that waits unheard in this turn.
    pub(super) fn waits(&mut self, endpoint: usize, admitted_us: u64, purge: bool) {
        self.peers[endpoint].asking.waits(admitted_us, purge);
    }

    #[cfg(test)]
    pub(super) fn asks_alone(&self, endpoint: usize, admitted_us: u64, now_us: u64) -> bool {
        let peer = &self.peers[endpoint];
        planted(Plant::QuestionEachPurge)
            && peer.record.up()
            && peer.asking.alone(admitted_us, now_us)
    }

    /// `asks` returns `true` when `endpoint`'s record is up and its question is due at `now_us`. A `true` result starts the endpoint's next cooldown.
    pub(super) fn asks(&mut self, endpoint: usize, now_us: u64) -> bool {
        #[cfg(test)]
        if planted(Plant::NoQuestion) {
            return false;
        }
        let peer = &mut self.peers[endpoint];
        peer.record.up() && peer.asking.ask(now_us)
    }

    /// A QUESTION OPENS A STANDBY: behind `endpoint`'s question, due at `now_us`, brings each other endpoint of its slot that does not hold the slot's route the silence deadline of [`Record::questioned`]. Changes nothing where no invalidate makes the question due, as [`Asking::purge_asks`] reads it, or where `endpoint` does not hold the route, as in the turn whose poll moved it. The body runs behind a due question alone, at most once a cooldown of the endpoint, so it stands out of line, cold and never inlined.
    #[cold]
    #[inline(never)]
    pub(super) fn show_standbys<'m, D: Datagrams<'m>>(
        &mut self,
        clients: &[Client<'m, D>],
        endpoint: usize,
        now_us: u64,
    ) {
        let peer = &self.peers[endpoint];
        let slot = peer.slot as usize;
        if !peer.asking.purge_asks(now_us) || !self.holds(endpoint, clients[endpoint].observe()) {
            return;
        }
        #[cfg(test)]
        if planted(Plant::RouteMovesInTheQuestion) {
            crate::net::driver_tests::raised(&self.routes, clients[endpoint].observe());
        }
        for place in 0..self.slots[slot].endpoints.len() {
            let other = self.slots[slot].endpoints[place] as usize;
            // The endpoint that asks gets no deadline, also where the route has left it since the check above.
            if other != endpoint && !self.holds(other, clients[other].observe()) {
                let peer = &mut self.peers[other];
                peer.question_alone |= peer.record.standing == (Standing::Up { silence_us: None });
                peer.record = peer.record.questioned(&peer.bounds, now_us);
                #[cfg(test)]
                if planted(Plant::FirstStandbyAlone) {
                    break;
                }
            }
        }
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

    /// The READY check of `endpoint` at `now_us`, read from its client's observer behind a poll: where the count of activating READYs moved, the earlier verdict is discarded and the shard the new session's READY named is compared with the slot's declared number. Behind that verdict the counted activation is read for STANDBY RECOVERY. Whether its session holds the slot's route is kept as the latch of this generation, in place of the generation's before it. Where the slot recovers and the endpoint's record reads up, the endpoint ends the recovery where it holds the route and is else shown an unrouted refusal, the policy's decision alone.
    #[inline]
    pub(super) fn check(&mut self, endpoint: usize, seen: SessionObserved, now_us: u64) {
        if seen.activations != self.peers[endpoint].activations {
            self.counted(endpoint, seen, now_us);
        }
    }

    /// The rest of [`check`](Self::check) behind its comparison, for a count that moved. It runs at an activating READY alone, which is rare, so it stands out of line, cold and never inlined, and the turn pays the comparison alone at each poll that accepted a datagram.
    #[cold]
    #[inline(never)]
    fn counted(&mut self, endpoint: usize, seen: SessionObserved, now_us: u64) {
        // THE ROWS' WORD: the verdict's two members are written below.
        self.rows_changed = true;
        let peer = &mut self.peers[endpoint];
        peer.activations = seen.activations;
        let slot = peer.slot as usize;
        let declared = self.slots[slot].shard;
        let named = seen.active.map(|active| active.shard);
        peer.admitted = named == Some(declared);
        peer.fault = named.filter(|named| *named != declared);
        let holds = self.holds(endpoint, seen);
        let (peer, slot) = (&mut self.peers[endpoint], &mut self.slots[slot]);
        let latched = holds;
        #[cfg(test)]
        let latched = latched || (planted(Plant::LatchKept) && peer.routed);
        peer.routed = latched;
        let armed = slot.recovering && peer.record.up();
        #[cfg(test)]
        let armed = armed && !planted(Plant::ActivationUnshown);
        if !armed {
            return;
        }
        if holds {
            #[cfg(test)]
            if planted(Plant::RecoveryKept) {
                return;
            }
            slot.recovering = false;
        } else {
            (peer.record, _) = policy::decide(&peer.bounds, peer.record, Signal::Unrouted, now_us);
        }
    }

    /// The endpoint at `place` of `slot`'s list. `None` for a slot the configuration does not hold and past the slot's last endpoint.
    pub(super) fn route(&self, slot: u32, place: u32) -> Option<usize> {
        let endpoints = &self.slots.get(slot as usize)?.endpoints;
        // A negative control's planted defect: behind the slot's own endpoints come the next slot's.
        #[cfg(test)]
        let strayed = if planted(Plant::NextSlot) {
            &*self.slots[(slot as usize + 1) % self.slots.len()].endpoints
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

    /// Whether `endpoint` holds its slot's route, with `seen` as its client's observer reads its session: the session is active, its READY named the slot's declared shard, and the shard route is bound to its tenure. The route's half is what the endpoint's client asks ahead of every admission, read here through the observer and the shared table with no engine call. An endpoint whose session names another shard holds no route: its client hands the routes nothing of that shard.
    fn holds(&self, endpoint: usize, seen: SessionObserved) -> bool {
        // A negative control's planted defect: an endpoint with no active session reads as holding the route.
        #[cfg(test)]
        if seen.active.is_none() && planted(Plant::SessionlessHolds) {
            return true;
        }
        let declared = self.slots[self.peers[endpoint].slot as usize].shard;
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
        let listed = &self.slots[self.peers[endpoint].slot as usize].endpoints;
        !holds(endpoint) && listed.iter().any(|&other| holds(other as usize))
    }

    /// THE WAITING REQUEST'S REVISIT: the first place below `place` of `slot`'s list whose endpoint holds the slot's route, as each client's observer and the shared table read it. An endpoint that holds the route holds no fault, since its READY named the declared shard. The body runs behind a refusal or a pass over a fault at a waited place alone, so it stands out of line, cold and never inlined: the walk runs for every waiting operation in every turn and holds none of this code.
    #[cold]
    #[inline(never)]
    pub(super) fn holder_before<'m, D: Datagrams<'m>>(
        &self,
        clients: &[Client<'m, D>],
        slot: u32,
        place: u32,
    ) -> Option<u32> {
        let listed = &self.slots.get(slot as usize)?.endpoints;
        (listed.iter().take(place as usize))
            .position(|&at| self.holds(at as usize, clients[at as usize].observe()))
            .map(|earlier| earlier as u32)
    }

    /// The bytes a router of `slots` slots over `endpoints` endpoints holds on the heap.
    pub(super) fn bytes(slots: usize, endpoints: usize) -> usize {
        slots
            .saturating_mul(size_of::<Listed>())
            .saturating_add(endpoints.saturating_mul(size_of::<Peer>() + size_of::<u32>()))
    }

    /// Gives the session policy `shown` for `endpoint` at `now_us`, keeps the record it returns, and carries its action out on the endpoint's client: the one place the driver opens a session or ends an opening. Where the record of an endpoint that holds no fault left up, but at a deadline that purges' questions alone set, the slot's STANDBY RECOVERY may begin, as [`recover`](Self::recover) states. Returns whether the decision opened a session.
    pub(super) fn signal<'m, D: Datagrams<'m>>(
        &mut self,
        clients: &mut [Client<'m, D>],
        endpoint: usize,
        shown: Signal,
        now_us: u64,
    ) -> bool {
        let peer = &mut self.peers[endpoint];
        let (next, action) = policy::decide(&peer.bounds, peer.record, shown, now_us);
        // The opening at a deadline that purges' questions alone set is no leaving, as A QUESTION OPENS A STANDBY states.
        let question = peer.question_alone && shown == Signal::Tick;
        peer.question_alone = peer.question_alone && next == peer.record;
        let left = peer.record.up() && !next.up() && peer.fault.is_none() && !question;
        peer.record = next;
        match action {
            Some(Action::Open) => clients[endpoint].session(now_us),
            Some(Action::Abandon) => clients[endpoint].abandon_opening(),
            None => {}
        }
        // THE ROWS' WORD: each action is a call that writes its client's session. A signal that decides none changes the policy's record alone, which is no member of a row.
        self.rows_changed |= action.is_some();
        #[cfg(test)]
        let left = left && !planted(Plant::NoReset);
        if left {
            self.recover(clients, endpoint, now_us);
        }
        action == Some(Action::Open)
    }

    /// STANDBY RECOVERY begins behind the leaving of `endpoint`, whose record left up under no fault at `now_us`, where that leaving qualifies, as [`qualifies`](Self::qualifies) states. The slot then recovers: each other endpoint that reads up, none of which holds the route, is shown an unrouted refusal, the policy's decision alone, which returns no action and begins nothing of its own, and each other endpoint's record is hastened. The body runs at such a leaving alone, so it stands out of line, cold and never inlined: [`signal`](Self::signal) runs for every endpoint in every turn and holds none of this code.
    #[cold]
    #[inline(never)]
    fn recover<'m, D: Datagrams<'m>>(
        &mut self,
        clients: &[Client<'m, D>],
        endpoint: usize,
        now_us: u64,
    ) {
        if !self.qualifies(clients, endpoint) {
            return;
        }
        let slot = self.peers[endpoint].slot as usize;
        self.slots[slot].recovering = true;
        for &other in self.slots[slot]
            .endpoints
            .iter()
            .filter(|&&other| other as usize != endpoint)
        {
            let other = &mut self.peers[other as usize];
            // A record that reads up holds no next-open time for the hastening to bring nearer, so it first goes down as an unrouted refusal takes it.
            let shown = other.record.up();
            #[cfg(test)]
            let shown = shown && !(planted(Plant::FaultedMateUnshown) && other.fault.is_some());
            if shown {
                (other.record, _) =
                    policy::decide(&other.bounds, other.record, Signal::Unrouted, now_us);
            }
            other.record = other.record.hastened(&other.bounds, now_us);
        }
    }

    /// Whether the leaving of `endpoint`, whose record reads up under no fault of its own, begins its slot's STANDBY RECOVERY, with each client's session as its observer reads it. It does not in a slot of one endpoint, which is read ahead of any route; where the generation that leaves was not SEEN HOLDING the slot's route and does not hold it now; or where another endpoint of the slot reads up and holds the route.
    fn qualifies<'m, D: Datagrams<'m>>(&self, clients: &[Client<'m, D>], endpoint: usize) -> bool {
        let listed = &self.slots[self.peers[endpoint].slot as usize].endpoints;
        if listed.len() < 2 {
            return false;
        }
        let holds = |at: usize| self.holds(at, clients[at].observe());
        let qualified = self.peers[endpoint].routed || holds(endpoint);
        #[cfg(test)]
        let qualified = qualified || planted(Plant::EveryLeavingQualifies);
        let served = (listed.iter().map(|&other| other as usize))
            .any(|at| at != endpoint && self.peers[at].record.up() && holds(at));
        qualified && !served
    }

    /// The earliest record transition or question deadline determines the next wake. A question deadline counts only while its endpoint's record is up.
    pub(super) fn wake_us(&self) -> Option<u64> {
        (self.peers.iter())
            .flat_map(|peer| {
                let asks = peer.asking.due_us().filter(|_| peer.record.up());
                peer.record.wake_us(&peer.bounds).into_iter().chain(asks)
            })
            .min()
    }

    /// `endpoint`'s row, with `session` as its client's observer reads it.
    pub(super) fn row(&self, endpoint: usize, session: SessionObserved) -> PeerRow {
        let peer = &self.peers[endpoint];
        PeerRow {
            slot: peer.slot,
            admitted: peer.admitted,
            fault: peer.fault,
            session,
            other_version: peer.other_version,
        }
    }
}
