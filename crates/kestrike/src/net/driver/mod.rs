//! The request driver: one engine client for each configured owner endpoint behind one hub, turned by its caller, which routes each key to its slot's owner, serves get, miss, put and invalidate over any [`Datagrams`] transport and ends every operation once.
//!
//! Invariants owned by this module:
//!
//! - CALLER-DRIVEN: the driver reads no clock, starts no thread and touches no device. The caller passes the time to every call that needs one, the boot-nonce source and the key function at construction, and calls [`Driver::turn`] in its own loop.
//! - BOUNDED: the table's entries, the set of its occupied entries, its waiting queue and its index of sent pending invalidates are allocated at construction and charged to the caller's budget with the hub and its one receive batch, what the driver holds of each endpoint (its client, its policy record, its place in its slot's list and its stops of a turn's offers), and each client's request table and the client's own tables; a refused construction leaves the budget unchanged. A submit, a cancel, a take and a turn allocate nothing, and a full table refuses a submit. An entry whose count of operations reached its last value retires with its operation and takes no other.
//! - EVERY OPERATION ENDS ONCE: a submitted operation gets exactly one [`Terminal`], written by the first turn at or after its deadline at the latest, and a terminal stays as written. [`Counters::late_results`] counts the results dropped behind one. The promise stands for a driver that is turned: [`Driver::close`] runs no turn and writes no terminal, and leaves each operation that has none to its caller.
//! - A PASS READS THE OPERATIONS THE TABLE HOLDS: the driver keeps the set of the entries that hold an operation (`occupied`), one bit an entry, set where a submit takes an entry and cleared where a take or a turn's step releases one. The two passes of a turn over every operation, the pass behind an activating READY and the pass behind an unsent INVALIDATE, walk that set from the lowest entry up, so each reads the operations the table holds, in entry order, and no entry that holds none, however high the table's high-water mark stands. The walk takes a run of adjacent occupied entries at a time and counts through it, so over a table whose entries all hold an operation a pass counts from entry to entry as a walk of every entry does, beside one run taken from the set for each 64 entries.
//! - A put is begun with the engine at most once. One a send call was offered a frame of ends `Expired` or in the outcome the engine settled, `Unknown` where no reply settled it.
//! - An invalidate ends `Acknowledged` only on an INVALIDATED that names the request field its own engine call returned, with the key and the interval it sent, and that the engine admitted under the session that sent its INVALIDATE, taken no later than the turn whose poll of the invalidate's endpoint takes the activating READY of that endpoint's next session: that turn ends every invalidate sent to that endpoint before that READY, since EVERY ACTIVATION IS SEEN, below. ACKNOWLEDGED UNDER ITS SESSION: the owner answers an INVALIDATE under the session that carried it and drops an answer whose session ended first, so an INVALIDATED the engine admits under another session answers no INVALIDATE of this one, whatever request field, key and interval it names. The engine hands each INVALIDATED on with the epoch of the session that admitted it, the driver keeps the epoch of the session that sent each INVALIDATE, and the two must agree: an INVALIDATED of another epoch acknowledges nothing and counts as a late result. An epoch names a session inside one owner boot, and the session an owner opens behind its restart can bear an epoch a session of its earlier boot bore. Across owner boots the tie rests on three things: the owner, which answers only an INVALIDATE it took under a session of its own; the engine's admission, which holds each frame to both boot nonces of the active session, so it admits no frame of an earlier boot; and the engine's request fields, which never repeat over the client's life, so no INVALIDATE a later boot took bears the field of an earlier one.
//! - EVERY ACTIVATION IS SEEN: a poll of an endpoint's client accepts at most one activating READY, and it accepts one exactly where the engine's state read other than `Active` when the poll began and reads `Active` behind it, which is how the driver counts an activation. The ground is the session table's rule on a CHALLENGE: it takes one only where the client's last bootstrap frame is a HELLO and the CHALLENGE echoes it, and it refuses one that echoes a CONFIRM with no handshake, sequence or session changed, whether an owner answered a CONFIRM with it or an earlier owner boot sent it to an earlier client of the same boot nonce. A handshake stands pending only behind an accepted CHALLENGE, which sets the engine's state to `Opening` and draws a CONFIRM, and only an activating READY, which ends the pending handshake, sets the state to `Active`. A HELLO is drawn only by an opening, by the abandonment of one and by an opening's resend, each of which drops the pending handshake and leaves the state `Opening` or `Failed`. So while the state reads `Active` no handshake is pending and the client's last bootstrap frame is a CONFIRM: the table takes no CHALLENGE there, and the state leaves `Active` only where this driver opens a session or rekeys, which ends the handshake with the session. A poll that began `Active` therefore accepts no activating READY, and behind an activating READY no later frame of the same receive batch is taken as a CHALLENGE, so that poll ends `Active` behind its one activation. The session generation counts the activations the driver saw, which are the activations the engine accepted, up to its last value, where it stands. The count is a reading for the caller and for the session policy, which counts the ending of a get or a put only under the generation of its admission and counts none admitted at the last value: what ties an acknowledgment to the session of its invalidate is the epoch its record carries, not this number. A session the engine ends with no activating READY behind it, one whose send sequence is spent, changes neither the engine's state nor this count: its invalidates end by their deadline or a cancel, unless a later activation comes first.
//! - Every INVALIDATED the engine admitted reaches a turn's match: the engine keeps 64 of them between two reads and drops the next, a turn reads all it kept once, behind its one receive, and a build refuses a client whose one receive could bring more than the engine keeps.
//! - ONLY THE POLICY OPENS: the driver calls the engine's `session` and `abandon_opening` nowhere but for an action of `policy::decide`, whose record it keeps for each peer. A turn gives the policy what its poll showed, then what each operation's ending and each refusal showed, an invalidate's refusal only in a turn that offers it, and the passed time last, so what the poll read is weighed ahead of a deadline of the same turn. An abandonment takes the engine's state from `Opening` to `Failed`, never from or to `Active`, so it shows no activation and hides none. The READY that replaces a session ends what the session before it held unsettled: the engine fails its gets and ends its puts `Unknown`, or `NotStarted` where no send call was offered a frame of one, and the turn whose poll takes that READY ends `Failed` each invalidate sent before it that the turn's step and its acknowledgments left pending. An invalidate no engine call had sent is not ended: that turn offers it under the new session. A session whose send sequence is spent shows the policy its end as the `NoSession` refusal of the next offer, and the session that refusal opens is the later activation its invalidates then meet where its READY comes ahead of their deadline.
//!
//! An operation waits in its entry until a turn's engine call admits it. The engine's `RequestPressure` and `ReceivePressure` leave it waiting at its endpoint. Behind such a refusal the turn offers that endpoint's engine no later request it could not admit for want of the same room, as the `stops` module states: no later get behind a get refused for receive room, and no later get or put behind a get or a put refused for a request slot, until a signal shown to the session policy or an offered INVALIDATE lifts the stops. A request so held keeps its place in submit order, is refused by no engine in that turn and counts under no cause, and a later turn offers it where it still waits and no stop of that turn holds it back. A turn begins with no stop, so no stop holds back the first waiting request. An INVALIDATE that its endpoint's transport refuses or fails while that endpoint's session stands waits at its endpoint as well, and behind the first such one the turn offers that endpoint's engine no further INVALIDATE. An invalidate so held keeps its place in submit order and spends no send sequence and no request field. The refusing turn names THE INTERVAL'S TURN of that endpoint's client for the refused one, as [`Driver::turn`] states, and that turn or an earlier one offers the invalidate where it still waits and nothing of that turn holds it back, so no INVALIDATE leaves in a turn behind an earlier one of its endpoint that the transport refused in it. This hold states an order and no proof that the transport could take no later frame: a transport can return room between two offers of a turn, and an INVALIDATE it would have taken behind the refused one waits for a later turn. It stands for its endpoint alone, to the end of its turn, and holds no get and no put. An INVALIDATE that the engine leaves unsent for a spent send sequence ends its session and holds nothing back: each later INVALIDATE the turn offers that endpoint meets the engine's refusal for no session. An invalidate that its endpoint's client refuses for its spent request numbers is no refused send and holds nothing back either: no frame reached the transport, and each later INVALIDATE the turn offers that endpoint is refused alike and walks on. A refusal for `NoSession` or `Unrouted`, or of an invalidate for its client's spent request numbers, passes the operation it refused to the next endpoint of its slot and, past the slot's last endpoint, ends it [`Outcome::OwnerUnavailable`]; a get or a put that such a refusal meets at the endpoint where it waited for room is first offered, once, to an earlier endpoint of its slot that now holds the slot's route; one still waiting at its deadline never starts. An invalidate is not offered while a sent invalidate of its key and interval is pending, until the slot's route has moved from that one's endpoint to another endpoint of the slot: the owner holds one asker for a key and an interval under a session and answers the INVALIDATE of the highest sequence alone, so of two such invalidates out at once the earlier would never be acknowledged. The driver sends them one behind the other, each in the turn that ends the one before it, and each gets its own INVALIDATED. The route has moved from an endpoint once that endpoint no longer holds it and another endpoint of the slot does, as the router reads it: a route bound to one tenure is bound to none below it again, so the next one is never sent under the pending one's session, whose endpoint refuses it with nothing sent where the walk reaches it, the endpoint that holds the route is offered it under another owner's session, and no INVALIDATED of the pending one is admitted any more. The pending one stays with its endpoint and ends by its deadline, a cancel, that endpoint's next activating READY or the poll of that endpoint that withholds its session.
//!
//! # Sessions
//!
//! The driver opens a session at its first turn, behind a rekey's commit as at that turn, and again on the engine's state `Failed`, on a `NoSession` refusal, on a get its session ended or a sent invalidate its withheld session ended while the session stood, on an `Unrouted` refusal, and when the owner stays silent, each inside the bounds of [`SessionPolicy`]; the policy's module states the rule and the condition under which the client serves again. A put its session ended shows no lost session: it ends `Unknown`, or `NotStarted` where no send call was offered a frame of it, and an `Unknown` one shows silence where the client's poll accepted no datagram since its admission and nothing else. The next request offered to the endpoint while no later session of it is active is then refused with nothing sent and, with no further endpoint of its slot to take it, ends `OwnerUnavailable`; its refusal opens where the policy's record reads up: at once behind `NoSession`, which a spent send sequence leaves, and one opening time later behind `Unrouted`, which a withdrawn route leaves. A refusal that finds an opening in flight or the record down starts none. A client that submits nothing more opens nothing where the put showed no silence, no get was in flight, no sent invalidate was pending at a session its poll withheld, no operation submitted earlier still waits for an offer and the policy's record reads up with no silence deadline that an earlier request set: an operation that still waits is offered again in a later turn and its refusal opens as the next request's does, an `Unknown` put that showed silence opens at its silence deadline, a deadline that an earlier request set opens when it comes due unless an accepted datagram clears it first, and a get in flight that its session ended opens at once, as does a sent invalidate that a withheld session ended.
//!
//! The owner is heard only in a datagram the client's poll accepted. The driver reads the poll report's `accepted`, the third item of the engine's client the policy rests on beside `first_taken` and `abandon_opening`: it sums that field as its count of the peer's datagrams, which an admission keeps and a request's ending compares, and shows the policy a heard owner where a poll accepted one. A datagram the client dropped, whoever sent it, clears no silence deadline and keeps no request from showing silence. Three limits stand, which the policy's module states in full: a copy of the standing session's READY and an ownership frame of a kind other than HOLDER that the shard routes take count with no sequence check and still clear the deadline; a healthy owner all of whose datagrams since a request's admission the client dropped reads as silent and is opened again, once a floor, and at that opening's READY the gets in flight end `Failed`, one the caller cancelled `Cancelled`, and the puts `Unknown`, or `NotStarted` where no send call was offered a frame of one, and a request at or past its deadline in that turn `Expired`, or `NotStarted` where it is a put the engine never admitted; and a turn weighs one receive, so a call of [`Driver::turn`] at which a silence deadline stands due reads on ahead of its judgment, as that call's text states: a datagram of the owner that stood in the transport behind the frames of one receive is read, and it clears the deadline where the client accepts it. What is left is an opening over an owner that answers: where as many frames stand ahead of its datagram as the call draws, its own receive's and those of its passes, which read until their frames reach the transport's receive ring; where a pass's receive drew none while the transport holds frames, as one that failed or would block does; where the transport hands that datagram over out of order, loses it or receives it behind the judgment; and where the client reads it and does not accept it, which holds for a HOLDER and for the RESULT of a put that the call's own step ended `Unknown` and retired ahead of it.
//!
//! # Slots
//!
//! Every submit routes its key through the key function to a slot. The configuration lists the slots in one order, each with the shard number it declares and every endpoint that may be designated for that shard, the owner and its standbys; the key function maps a key to a slot by that order and the count alone, for get, put and invalidate alike, and an index at or above the slot count names no slot, whose operation ends `OwnerUnavailable` with nothing sent. A service gives every client of one shard set the same slot order, count, key function and declared numbers; nothing on the wire checks the order, the count or the function, and the declared number catches only an endpoint that stands under another slot's number.
//!
//! # Several owners
//!
//! The driver holds one engine client for each endpoint, to which its build declares the shard of the endpoint's slot. Each statement above on the client, the owner, the peer and the session holds for each endpoint by itself: its session, its generation, its policy record, its count of accepted datagrams, and the request fields its client counts.
//!
//! - The hub (`hub`) makes the turn's one receive on the transport and files each datagram for the endpoint the transport attributed it to; a datagram of no configured endpoint reaches no client and is counted in [`Counters::strangers`]. Each client sees its endpoint as its peer 0, and the hub holds no received lease behind a turn.
//! - During an endpoint’s poll, the driver lends the engine a range from the destination buffer of the pending GET named by the DATA frame.
//! - The router (`router`) offers a waiting operation to the endpoints of its slot in the configured order: to the next one only behind an endpoint that refused it with nothing sent, for no session, for no route or, where it is an invalidate, for its client's spent request numbers, or that holds its slot's fault. Nothing sent is the transport's word, and the router's module states what that leaves open for an INVALIDATE. Behind the slot's last endpoint the operation ends `OwnerUnavailable`; no frame of it reaches an endpoint of another slot. Only a get or a put that no engine admitted, refused or passed over for a fault at the place where it waited for the engine's room, revisits an earlier endpoint of its slot that now holds the slot's route, by one offer in the turn of that refusal, as the router's module states; no admitted operation is walked again and no INVALIDATE is moved back. An operation the engine admitted stays with its endpoint, so a put a send call was offered a frame of is never sent to a second endpoint: where its endpoint's session ends it, it ends `Unknown`, as possibly published.
//! - READY is a check: an endpoint whose activating READY names another shard than its slot declares holds the slot's fault until its next activating READY and is offered no request; the slot serves through an endpoint whose READY named the declared shard, and ends its requests `OwnerUnavailable` where none serves. The check runs on every activating READY of an endpoint, the first included. An operation that passes a faulted endpoint over shows its policy an unrouted refusal, so the driver opens a session with it anew one opening time later and the fault ends once an owner of the declared shard answers there. Each client holds its slot's declared shard, so the READY of another shard, the responses of its session and the ownership frames of another shard reach no route: an endpoint raises the route of its own slot's shard alone, and the owner that another slot declares keeps its route whatever this endpoint announces. The build holds a place of the shard route table for each declared shard, so the READY of an owner of the declared shard finds its shard's place whatever a client that no driver built hands the shared table.
//! - A takeover inside a slot is a route change: a standby's READY at a higher tenure raises the shared shard route, the former owner's client then refuses the slot's next request with nothing sent, and the router offers it to the standby. Where the serving endpoint of a slot of several endpoints leaves instead, the slot begins standby recovery, as the router's module states. When the policy record of an endpoint whose generation was seen holding the slot's route, or that still holds it, leaves up with no fault of its own, and no other endpoint of the slot reads up and holds the route, each other endpoint of the slot that reads up is shown an unrouted refusal, which takes it down for one opening time, one under the slot's fault and one with no active session among them, and the records of the slot's other endpoints start their backoff anew, once. Until an endpoint of the slot reads up and holds the route, each endpoint that an activating READY brings up without the route is shown the refusal again, so the driver opens a session with it one opening time later, with no request to trigger it. So a standby that takes no unusable READY, and no CHALLENGE to an earlier opening's last HELLO, meanwhile is opened within one opening time of the serving endpoint's leaving, whether its openings had failed or its record read up, and one opening time behind each READY of its that the slot cannot use, a READY to an earlier opening that it takes ahead of its hastened one among them. A recovery begins at such a leaving alone, whatever took the record from up: a refused offer, a get its session ended, a silence deadline or a rekey's commit. Idleness begins none, and neither does the leaving of an endpoint whose generation was not seen holding the route and that does not hold it, of a deposed endpoint that answers at a lower tenure or of a faulted one, which resets no one; a slot of one endpoint begins none.
//! - A configured set is fixed at the build. A successor that no slot lists is reached by no request: the slot's requests end `OwnerUnavailable` while the route stands above its listed endpoints' tenures.
//!
//! [`Driver::peers`] gives one row for each endpoint: its slot, whether its last activating READY was admitted, the slot's fault, and its client's session as the engine's observer reads it.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::records::Records;
use crate::storage::EngineBudget;

use super::auth::{EntropyError, KeyEntry};
use super::client::{
    AdmissionRefusals, Client, ClientConfig, ClientMemory, Destinations, PollReport, SessionState,
};
use super::datagram::{Datagrams, PeerId};
use super::fetch::{FetchReport, OutcomeCounts};

mod asking;
mod config;
mod gets;
#[cfg(test)]
mod gets_tests;
pub(in crate::net) mod hub;
mod invalidates;
mod occupied;
#[cfg(test)]
test_module! { mod occupied_tests; }
mod operation;
mod policy;
mod rekey;
pub(crate) mod rekey_slot;
mod router;
mod stops;
pub(crate) mod table;
#[cfg(kani)]
mod table_kani;
#[cfg(test)]
mod table_rekey_tests;
#[cfg(test)]
mod table_sequences_tests;
#[cfg(test)]
mod table_tests;

#[cfg(test)]
use super::client::Invalidated;
#[cfg(test)]
use super::driver_tests::{Plant, planted};
use asking::Asking;
pub use config::{
    DriverConfig, DriverError, DriverMemory, KEY_NUMBER_BASE, KeyFunction, PeerMemory, Slot,
    boxes_fit, key_number, routes_needed, slots_stand,
};
use gets::Gets;
use hub::{Hub, Port};
use invalidates::Invalidates;
use occupied::{Occupied, Walk};
pub use operation::{
    Limits, Object, OperationId, Outcome, Refusal, Refused, Request, Submit, Taken, Terminal,
};
use operation::{Offered, Operation};
pub use policy::SessionPolicy;
#[cfg(test)]
pub(super) use policy::{Action, Record};
pub(super) use policy::{Bounds, Signal};
#[cfg(test)]
pub(super) use policy::{Standing, decide};
pub use rekey::{RekeyFailed, RekeyRefused};
pub use router::PeerRow;
use router::{Passed, Router};
use stops::Stops;

/// The most datagrams a client of this driver receives in one poll: the INVALIDATED frames the engine keeps until [`Client::take_invalidated`] takes them. The engine drops the INVALIDATED that arrives while it holds this many, and a turn empties them once, behind its poll, so a larger batch could bring acknowledgments the turn never reads. The number is the engine client's own bound, which its case `an_inbox_filled_to_its_bound_drops_nothing` pins at 64; the driver's case `a_batch_at_the_inbox_bound_acknowledges_every_invalidate_of_one_receive` fails where the engine keeps fewer than this. The hosted start reads the same constant, so it refuses a client's batch above it ahead of any native step and this build's refusal stays the driver's own.
pub(crate) const INVALIDATED_INBOX: u32 = 64;

#[cfg(test)]
thread_local! {
    /// The entries whose operations a turn's passes read on this thread, in the order read, once a case has asked for them.
    static READ: RefCell<Option<Vec<u32>>> = const { RefCell::new(None) };
    /// What the engines handed each get whose step took a fragment on this thread, once a case has asked for it and until the case takes the get's record.
    static EXPOSED: RefCell<Option<Vec<Exposed>>> = const { RefCell::new(None) };
    /// The buffer's place of each get whose step took a fragment on this thread, once a case has asked for the marks and until the case takes the get's mark.
    static HANDED: RefCell<Option<Vec<(usize, usize)>>> = const { RefCell::new(None) };
}

/// What an engine handed one get, as the get's steps took it: the bytes a terminal other than `Complete` never carries.
#[cfg(test)]
#[derive(Debug)]
pub(super) struct Exposed {
    /// The place of the get's buffer, its address and its length, which names the get while its operation or its terminal holds the buffer.
    buffer: (usize, usize),
    /// The endpoint whose engine handed the fragments out.
    pub(super) endpoint: u32,
    /// The fragments' bytes, in the order the steps took them.
    pub(super) bytes: Vec<u8>,
}

/// Notes for a case that the step of the get whose buffer is `buffer` took a fragment of `bytes` from the engine of `endpoint`, where a case on this thread asked for the record. The note calls no engine and reads no state of one: it keeps what the step's own take returned, and its growth stays out of the thread's count of allocations.
#[cfg(test)]
fn note_exposed(buffer: &[u8], endpoint: u32, bytes: &[u8]) {
    HANDED.with_borrow_mut(|marks| {
        let place = operation::place_of(buffer);
        if let Some(marks) = marks.as_mut().filter(|marks| !marks.contains(&place)) {
            crate::instrument::unmeasured(|| marks.push(place));
        }
    });
    EXPOSED.with_borrow_mut(|record| {
        let Some(record) = record else {
            return;
        };
        let buffer = operation::place_of(buffer);
        crate::instrument::unmeasured(|| {
            match record.iter_mut().find(|get| get.buffer == buffer) {
                Some(get) => get.bytes.extend_from_slice(bytes),
                None => record.push(Exposed {
                    buffer,
                    endpoint,
                    bytes: bytes.to_vec(),
                }),
            }
        });
    });
}

/// A case's record of what the engines hand the gets on this thread, which ends, with what it holds, where this drops.
#[cfg(test)]
pub(super) struct Exposing;

#[cfg(test)]
impl Drop for Exposing {
    fn drop(&mut self) {
        EXPOSED.set(None);
        HANDED.set(None);
    }
}

/// Arms both of this thread's recorders until the returned guard drops: the record of the fragments' bytes that the gets' steps take from their engines, which [`take_exposed`] reads, and, through [`mark`], the marks of the gets whose steps take a fragment, which [`take_handed`] reads.
#[cfg(test)]
pub(super) fn expose() -> Exposing {
    EXPOSED.set(Some(Vec::new()));
    mark()
}

/// Arms one of this thread's recorders until the returned guard drops: the marks of the gets whose steps take a fragment from their engines, which [`take_handed`] reads. It arms no record of the fragments' bytes, the recorder [`take_exposed`] reads.
#[cfg(test)]
pub(super) fn mark() -> Exposing {
    HANDED.set(Some(Vec::new()));
    Exposing
}

/// Takes this thread's mark of the get whose buffer `terminal` holds: whether a step of the get took a fragment from its engine, `false` too where no case asked for the marks. A case takes it while the get's terminal still holds the buffer, as it takes the get's record.
#[cfg(test)]
pub(super) fn take_handed(terminal: &Terminal) -> bool {
    HANDED.with_borrow_mut(|marks| {
        let Some(marks) = marks else { return false };
        let at = marks.iter().position(|place| terminal.stands_at(*place));
        at.map(|at| marks.swap_remove(at)).is_some()
    })
}

/// Takes from this thread's record what an engine handed the get whose buffer `terminal` holds: `None` where its steps took no fragment or no case asked for the record. A case takes it while the get's terminal still holds the buffer, so a later get whose buffer stands at the same place starts a record of its own.
#[cfg(test)]
pub(super) fn take_exposed(terminal: &Terminal) -> Option<Exposed> {
    EXPOSED.with_borrow_mut(|record| {
        let record = record.as_mut()?;
        let at = (record.iter()).position(|get| terminal.stands_at(get.buffer))?;
        Some(record.swap_remove(at))
    })
}

/// Notes for a case that a pass read the operation of entry `at`, where a case on this thread asked for the record; the record's own growth stays out of the thread's count of allocations.
#[cfg(test)]
fn note_read(at: u32) {
    READ.with_borrow_mut(|record| {
        if let Some(record) = record {
            crate::instrument::unmeasured(|| record.push(at));
        }
    });
}

/// Starts a case's record of the entries the passes read on this thread, and returns what the record held.
#[cfg(test)]
pub(super) fn take_read() -> Vec<u32> {
    READ.replace(Some(Vec::new())).unwrap_or_default()
}

/// One owned snapshot of the driver's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// The engines' fetch counters, summed over every endpoint's client.
    pub fetch: FetchReport,
    /// The gets an engine refused at admission, by cause, as the driver counts them over every endpoint: a get counts once under a cause, at the first admission offer an engine refuses for that cause. Later refusals of that get for that cause add nothing, at that endpoint or at another of its slot; one get can count under more than one cause; and a turn that does not offer a get does not refuse it. So each field is the number of gets an engine refused at least once for its cause, at most the gets submitted, and tells neither how many gets waited nor how long. No field carries the engines' own counts of refused offers, which each client keeps in [`Client::refusals`].
    pub refusals: AdmissionRefusals,
    /// Entries that hold an operation: pending, ended and untaken, or taken with its engine request still retiring. A retired entry holds none.
    pub entries_in_use: u32,
    /// Results dropped behind a terminal: each result the owner decided that the engine held in the turn whose deadline or cancel wrote the terminal, and each INVALIDATED the client handed on that acknowledged no pending invalidate, naming none by its request field, key, interval and session epoch. Not counted: a reply that arrives for a get or a put after that turn, which the driver no longer reads; a get's reply in the poll of its deadline's turn, which the engine drops; an owner's PUT ERROR that said the outcome is unknown, which the engine's outcome does not tell from no reply; and an INVALIDATED the engine dropped at its full inbox, which the client hands on to no one and no count of the driver holds.
    pub late_results: u64,
    /// Turns in which the transport failed the hub's receive or a client's send, or a frame failed to encode or tag, at least once: one count a turn, however many of its clients' polls reported a failure. The poll's other receives and sends stand, its turn does everything else a turn does, and the returned time takes no account of the failure: an operation can still end by its owner's reply in it, and where the failure lasts, operations end as under a silent owner, so this count and [`last_failure`](Self::last_failure) are what show it. An INVALIDATE the transport fails at its offer is no poll's failure: the engine reports it as no room, and the next turn offers it again.
    pub failed_polls: u64,
    /// What the last failed poll's report named, the last in endpoint order where several polls of one turn failed and the last where one poll failed more than once: `None` while no poll failed; `Some(None)` for a closed transport, a failure with no error number and a frame that failed to encode or tag alike; else the transport's error number. The value stays behind later polls that the transport served, so a rise of [`failed_polls`](Self::failed_polls) between two snapshots is what shows a new failure.
    pub last_failure: Option<Option<i32>>,
    /// Datagrams the hub dropped at its receive as of no configured endpoint: the transport attributed them to no peer, or to a peer index the driver holds no client for. No client saw them.
    pub strangers: u64,
    /// Datagrams the transport handed the hub's receives, a dropped one among them: [`Datagrams::rx_drawn`].
    pub received: u64,
    /// Of `received`, the frames of an endpoint's active session that its client refused because their sequence lies below the session's replay window, summed over the endpoints. Such a frame arrived whole and too late.
    pub stale: u64,
}

/// A request driver over transport `D`, borrowing its clients' receive pool and release boards for `'m`.
pub struct Driver<'m, D> {
    /// The transport behind the turn's one receive, which every client's port shares.
    hub: Rc<RefCell<Hub<'m, D>>>,
    /// One engine client for each endpoint, in endpoint order, each over its port of the hub.
    clients: Box<[Client<'m, Port<'m, D>>]>,
    /// The slots, and each endpoint's READY check and session policy record.
    router: Router,
    limits: Limits,
    key_function: KeyFunction,
    /// The table: each operation under its entry and the count of the entry's earlier operations, which its handle carries.
    operations: Records<Operation>,
    /// The entries of `operations` that hold an operation: an entry is a member from the submit that takes it to the take or the step that releases it. A turn's passes over every operation walk it.
    occupied: Occupied,
    /// `stepped` selects occupied entries for the step. Submission, successful cancellation, a touched request slot, and a drained upload tag select individual entries. The first turn with `now_us >= rest_us` selects all occupied entries. Rest and release remove entries from `stepped`.
    stepped: Occupied,
    /// `rest_us` is at or below the deadline of each get and each put that rests outside `stepped`. A turn that ends with `stepped` equal to `occupied` sets it to `u64::MAX`.
    rest_us: u64,
    /// `gets` holds the entry of each get an engine holds, from the offer that admits the get to the step that retires its request.
    gets: Gets,
    /// Among puts that waited for a source slot in the last step, `served` selects the lowest entry at or above the previous selection for first supply, wrapping to the lowest waiting entry.
    served: Served,
    /// The entries whose operations wait for the engine to admit them, in submit order. A turn's last pass over it keeps exactly those, so it never holds an entry twice and never grows past the table.
    waiting: VecDeque<u32>,
    /// The entries whose invalidates an engine call sent and that have no terminal yet, by key and interval: an invalidate joins in the offer that sends it and leaves at its ending, by its INVALIDATED, its deadline, a cancel, the next activation the driver sees at its own endpoint or the poll of that endpoint that withholds its session. A waiting invalidate of a key and interval is sent only once `Router::moved_from` reads the route as moved from the endpoint of each one held here; the limit of one for each endpoint of a slot rests on that read.
    invalidates: Invalidates,
    /// Each endpoint's stops of the offers' pass under way: behind a get or a put its engine refused for room, the pass offers that engine no later request it could not admit for want of that room, until a lift.
    stops: Stops,
    /// The gets an engine refused at admission, a get once a cause, which [`Counters::refusals`] gives.
    refusals: AdmissionRefusals,
    /// The place of one boot nonce for each client, in endpoint order, which a rekey draws into ahead of its checks. The build allocates it, from its own draws, and charges it, so a rekey allocates nothing. What it holds means nothing outside a rekey's call.
    nonces: Box<[[u8; 16]]>,
    /// The records the turns' deferral tests read so far, for a case to hold against the invalidates sent and pending.
    #[cfg(test)]
    deferral_reads: u64,
    #[cfg(test)]
    questions: u64,
    /// The frames the endpoints' polls counted as unrouted so far, [`PollReport::unrouted`] summed over every turn, for a case to hold a frame its client dropped at the shard routes.
    #[cfg(test)]
    unrouted: u64,
    late_results: u64,
    failed_polls: u64,
    last_failure: Option<Option<i32>>,
}

#[derive(Default)]
struct Served {
    first: Option<u32>,
    later: Option<u32>,
    lowest: Option<u32>,
}

impl Served {
    fn note(&mut self, at: u32) {
        self.lowest.get_or_insert(at);
        if self.first.is_none_or(|first| at >= first) {
            self.later.get_or_insert(at);
        }
    }

    fn next(&mut self) -> Option<u32> {
        self.first = self.later.take().or(self.lowest.take());
        self.lowest = None;
        self.first
    }
}

impl<'m, D: Datagrams<'m>> Driver<'m, D> {
    /// The bytes [`new`](Self::new) charges for the driver's own records, in one debit ahead of its clients' request tables and of what each client charges itself: the table of `entries` operations, the set of its occupied entries, the set of the entries its step reads, each endpoint's places of its gets over `request_slots` request slots, each entry's place in the waiting queue, the index of sent pending invalidates, the hub with its one receive batch, the least batch of `clients`, and what the driver holds of each endpoint: its client, its row of the router over `slots` slots, its stops of a turn's offers and the place of its drawn boot nonce. The hub and the clients are sized by the transport's type `D`. The function takes no transport and builds nothing, so a caller sums the driver's charge ahead of any allocation. A sum of the terms past `usize` reads `usize::MAX`.
    pub fn charge(
        clients: &[ClientConfig],
        entries: u32,
        slots: usize,
        request_slots: u32,
    ) -> usize {
        let endpoints = clients.len();
        Records::<Operation>::metadata_bytes(entries)
            .saturating_add(Occupied::bytes(entries))
            .saturating_add(Occupied::bytes(entries))
            .saturating_add(Gets::bytes(endpoints, request_slots))
            .saturating_add((entries as usize).saturating_mul(size_of::<u32>()))
            .saturating_add(Invalidates::bytes(entries))
            .saturating_add(Hub::<D>::bytes(hub_batch(clients)))
            .saturating_add(endpoints.saturating_mul(size_of::<Client<'m, Port<'m, D>>>()))
            .saturating_add(Router::bytes(slots, endpoints))
            .saturating_add(Stops::bytes(endpoints))
            .saturating_add(endpoints.saturating_mul(size_of::<[u8; 16]>()))
    }

    /// Builds the hub over `transport`, one engine client for each of `config.clients` over its port of the hub, each with a request table built from `memory.endpoint` and a boot nonce filled by `nonce`, and a table of `config.entries` operations, charging all of it to `budget`. `nonce` is called once for each client, in endpoint order. Each nonce it fills must differ from that of every earlier client of this principal the owner has seen, and from the other clients' of this driver; a fill of fixed values serves a simulation whose owners start with them.
    ///
    /// The receive view is shared: the clients' fetch boxes are held together to its data capacity, and its control reserve once, by each client's own check, to the transport's receive ring plus that client's own batch, so to the ring plus the largest batch where the clients' batches differ. The clients add no second ring and no second batch, since the hub receives once a turn for the least batch of the clients and holds no received lease behind a turn.
    ///
    /// # Errors
    ///
    /// `Entries` for a table of no entry, `Clients` for no client, more clients than a peer index names or another count of boards and sources in `memory`, `Slots` as [`slots_stand`] judges the slots over the clients, `Batch` for a client batch above the 64 INVALIDATED frames the engine keeps between two turns, `BackoffCeiling` and `SilenceFloor` as the policy's two values stand against each client's timing, `Boxes` for fetch boxes that together pass the receive view's data capacity, `Routes` for a shard route table of fewer routes than [`routes_needed`], `Budget` when the table's bytes, the hub's, what the driver holds of each endpoint or a request table's do not fit, `Client` as [`Client::initialize`] refuses a client, the first in endpoint order, a fetch or an upload retry interval under one microsecond among its refusals, as the client's `Config` naming the interval's field, `Nonce` for a fill that handed two clients one nonce, and last `Routes` for a table whose vacant places do not take the declared shards that have none; `budget` and `memory.routes` are unchanged on every error, `nonce` runs only where a client's own checks reach it, a nonce drawn for a build that is then refused reached no owner, since no client polls inside the build, and a refused build drops `transport`: a client that refuses hands back its port of the hub, and the build drops that port and the hub, which holds `transport`.
    ///
    /// The build holds a place of `memory.routes` for each slot's declared shard, all of them or none, as its last refusal, ahead of its first turn, so the frames of other shards, which a client that no driver built can hand the shared table, share the spare places and a declared shard's READY finds its own. The build hands each client its slot's declared shard (`Client::declare`), so the driver's own clients hand the table the frames of their slots' shards alone. A client takes a frame only in a turn, so no frame reaches the table between a client's build and the claim. A held place holds no route and stays for the table's life, and a later build over the same table finds it held.
    pub fn new(
        config: DriverConfig<'_>,
        memory: DriverMemory<'m>,
        transport: D,
        keys: &[KeyEntry<'_>],
        key_epoch: u32,
        budget: &mut EngineBudget,
        mut nonce: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<Self, DriverError> {
        if config.entries == 0 {
            return Err(DriverError::Entries);
        }
        let endpoints = config.clients.len();
        if !config::clients_stand(endpoints, memory.peers.len()) {
            return Err(DriverError::Clients);
        }
        if !slots_stand(config.slots, endpoints) {
            return Err(DriverError::Slots);
        }
        if (config.clients.iter()).any(|client| client.batch > INVALIDATED_INBOX) {
            return Err(DriverError::Batch);
        }
        let bounds = (config.clients.iter())
            .map(|client| Bounds::new(config.policy, client))
            .collect::<Result<Vec<_>, _>>()?;
        let asking = config.clients.iter().map(Asking::new).collect();
        if !boxes_fit(config.clients, memory.receive.data_cap()) {
            return Err(DriverError::Boxes);
        }
        if memory.routes.capacity() < routes_needed(config.slots.len(), endpoints) {
            return Err(DriverError::Routes);
        }
        let entries = config.entries as usize;
        let request_slots = memory.endpoint.request_slots();
        let batch = hub_batch(config.clients);
        let mut staged = *budget;
        // The driver's own records are one debit, sized by the function a caller sums them with.
        let table = Self::charge(
            config.clients,
            config.entries,
            config.slots.len(),
            request_slots,
        );
        staged.charge(table).map_err(DriverError::Budget)?;
        let hub = Hub::new(transport, memory.receive, batch, endpoints as u16);
        // Each nonce the fill handed out, so a fill that hands two clients one nonce is refused.
        let mut drawn = Vec::with_capacity(endpoints);
        let mut repeated = false;
        let mut clients = Vec::with_capacity(endpoints);
        for (at, (client, peer)) in config.clients.iter().zip(memory.peers).enumerate() {
            let requests =
                (memory.endpoint.request_table(&mut staged)).map_err(DriverError::Budget)?;
            let memory = ClientMemory {
                receive: memory.receive,
                releases: peer.releases,
                requests,
                sources: peer.sources,
                routes: memory.routes.clone(),
            };
            let fill = |filled: &mut [u8; 16]| {
                nonce(filled)?;
                repeated |= drawn.contains(filled);
                drawn.push(*filled);
                Ok(())
            };
            let port = Port::new(&hub, PeerId(at as u16));
            let built = Client::initialize_with_nonce(
                *client,
                memory,
                port,
                keys,
                key_epoch,
                &mut staged,
                fill,
            );
            // A refused client hands back its port of the hub, which drops here; the hub keeps the transport, and the refused build drops it.
            let built = built.map_err(|refused| refused.error);
            clients.push(built.map_err(DriverError::Client)?);
            if repeated {
                return Err(DriverError::Nonce);
            }
        }
        // EACH CLIENT HOLDS ITS SLOT'S SHARD: the slot list stands, so each endpoint is listed once and names a client. A client takes a frame only in a turn, so none reaches a client ahead of its declaration.
        for slot in config.slots {
            for &endpoint in slot.endpoints {
                clients[endpoint as usize].declare(slot.shard);
            }
        }
        // A PLACE FOR EACH DECLARED SHARD, ALL OR NONE: the build's last refusal, so a refused build leaves the table as it leaves the budget. A client takes a frame only in a turn, so no frame takes a place for another shard ahead of the claim.
        if !(memory.routes).hold(config.slots.iter().map(|slot| slot.shard)) {
            return Err(DriverError::Routes);
        }
        *budget = staged;
        Ok(Self {
            hub,
            clients: clients.into(),
            router: Router::new(config.slots, bounds, asking, memory.routes),
            limits: config.limits,
            key_function: config.key_function,
            operations: Records::new(config.entries),
            occupied: Occupied::new(config.entries),
            stepped: Occupied::new(config.entries),
            rest_us: u64::MAX,
            gets: Gets::new(endpoints, request_slots),
            served: Served::default(),
            waiting: VecDeque::with_capacity(entries),
            invalidates: Invalidates::new(config.entries),
            stops: Stops::new(endpoints),
            refusals: AdmissionRefusals::default(),
            nonces: drawn.into(),
            #[cfg(test)]
            deferral_reads: 0,
            #[cfg(test)]
            questions: 0,
            #[cfg(test)]
            unrouted: 0,
            late_results: 0,
            failed_polls: 0,
            last_failure: None,
        })
    }

    /// The activations the driver saw at endpoint `endpoint` so far, each a turn that began outside `Active` and ended `Active`: 0 until the endpoint's first session is active, and one more for each of its sessions the driver saw become active since; a session that ends with no activating READY behind it changes nothing here. By EVERY ACTIVATION IS SEEN of the module's invariants the count equals the engine's count of the activating READYs that endpoint's client accepted, which the endpoint's row of [`peers`](Self::peers) gives. At `u64::MAX`, its last value, the count stands, and every session that becomes active from then on reads that one value. Invalidates end there as below it: no rule on an operation's terminal reads this count. The session policy alone reads it, to count the ending of a get or a put only under the generation of its admission, and it counts none admitted at the last value.
    ///
    /// # Panics
    ///
    /// Where `endpoint` is at or above the count of the driver's clients.
    pub fn session_generation(&self, endpoint: u32) -> u64 {
        self.router.peer(endpoint as usize).record.generation
    }

    /// Takes `submit` into a free entry at `now_us`, the time of the caller's call, to wait there until a turn's engine call admits it.
    ///
    /// # Errors
    ///
    /// `Invalid` as [`Limits::admits`] judges the submit at `now_us`, then `Busy` for a table with no free entry, a retired entry among those gone. A refusal changes nothing, allocates nothing and returns the submit whole.
    pub fn submit(&mut self, submit: Submit, now_us: u64) -> Result<OperationId, Refused> {
        let cause = if !self.limits.admits(&submit, now_us) {
            Some(Refusal::Invalid)
        } else if !self.operations.has_free() {
            Some(Refusal::Busy)
        } else {
            None
        };
        if let Some(cause) = cause {
            return Err(Refused { cause, submit });
        }
        // The key function runs ahead of the entry's take, so a function that fails leaves the table as it was.
        let slot = (self.key_function)(&submit.key, self.router.slots());
        let Ok((entry, generation)) = self.operations.insert(Operation::new(submit, slot)) else {
            unreachable!("a free entry takes the operation")
        };
        self.occupied.set(entry);
        self.stepped.set(entry);
        self.waiting.push_back(entry);
        Ok(OperationId { entry, generation })
    }

    /// Cancels operation `id`, a handle of this driver, and returns whether this call did: true for an operation with no terminal that no earlier call cancelled. The next turn acts on it, after its poll and behind its deadline: at or after the deadline the operation ends as its deadline ends it, `NotStarted` where it is a put the engine has not admitted and `Expired` otherwise; else a get or an invalidate ends `Cancelled`, where an invalidate the engine had sent may have applied, a put the engine has not admitted ends `NotStarted`, and a put the engine holds, whose BEGIN that poll may still send, ends in the outcome the engine settles, or `Expired` at its deadline. The engine sends a PUT CANCEL only for a put it has not settled and a send call was offered a frame of: a put it had settled keeps that outcome, one no send call was offered a frame of ends `NotStarted` at once, and any other ends as a reply of the owner settles it, or `Unknown` where none does, whether or not the transport took its PUT CANCEL.
    pub fn cancel(&mut self, id: OperationId) -> bool {
        let marked =
            (self.operations.get_mut(id.entry, id.generation)).is_some_and(Operation::cancel);
        if marked {
            self.stepped.set(id.entry);
        }
        marked
    }

    /// Reads and removes the terminal of operation `id`, a handle of this driver: the handle of another driver is read as one of this driver's own. The entry takes another operation once the terminal was taken and the engine's request retired, which a later turn may complete; an entry whose count of operations stands at its last value takes none and retires.
    pub fn take(&mut self, id: OperationId) -> Taken {
        let Some(operation) = self.operations.get_mut(id.entry, id.generation) else {
            return Taken::Gone;
        };
        let taken = operation.take();
        if operation.released() {
            self.release(id.entry);
        }
        taken
    }

    /// The time of the turn whose engine call admitted operation `id`, a handle of this driver, for an invalidate the turn in which the transport took its INVALIDATE: `None` while the engine has not admitted the operation, and for a handle that names no operation of the table. A caller that publishes an admission ahead of the terminal reads it here; the terminal carries the same time.
    pub fn admitted_us(&self, id: OperationId) -> Option<u64> {
        (self.operations.get(id.entry, id.generation)).and_then(Operation::admitted_us)
    }

    /// Whether operation `id`, a handle this driver issued, has left the table: its terminal was taken and the engine's request retired, so its entry takes another operation or, at its last count, none. False while the operation is pending, while its terminal stands untaken, and while the engine still retires its request.
    pub fn retired(&self, id: OperationId) -> bool {
        self.operations.get(id.entry, id.generation).is_none()
    }

    /// One turn at `now_us`, which is at or after the time of every earlier call: makes the hub's one receive and polls each endpoint's client, in endpoint order; gives the session policy what each poll showed of its endpoint, a datagram it accepted, then an activating READY, which starts the endpoint's next session generation, or the engine's state `Failed` or `Opening`, and reads the READY check from the client's observer; supplies first one put that waited for a source slot in the step before, and steps, in entry order, every operation but a get or a put at rest (its deadline, a cancel, the engine's progress and outcome, what its ended engine request shows the policy, the retirement of that request); matches the INVALIDATED frames the poll received; ends `Failed` the invalidates sent before the activating READY the poll took that none of its INVALIDATEDs acknowledged, and the invalidates still pending under a session the poll withheld, whose ending shows the policy a lost session; offers each waiting operation to the engine in submit order, an invalidate only while no sent invalidate of its key and interval holds it back and its endpoint's transport has refused no INVALIDATE of this turn while the endpoint's session stood, as the module's text states, a get or a put only where no stop of this pass at its endpoint holds it back, and gives the policy what each refusal shows; where an INVALIDATE stays unsent behind its offer, reads every operation's engine outcome once more, and what an ending decided there shows the policy; and gives the policy the passed time last, so a datagram the poll accepted or a READY it took is weighed ahead of a deadline that came in the same turn; and behind the passed time sends one WHO HOLDS through the client of each endpoint whose record reads up and whose question is due. Where that last hand-off finds a silence deadline due at a record that reads up, on which the policy's decision opens a session, the call leaves that one decision unjudged and reads on: it makes passes, each of which reads and does nothing else, as [`read_on`](Self::read_on) states one, until no silence deadline stands due, a pass's receive drew no frame from the transport, read as the rise of [`Datagrams::rx_drawn`] across that receive, or the frames the passes drew have reached the transport's receive ring ([`Datagrams::rx_ring`], read in that call), and it makes one pass at the least. It then hands each record whose silence deadline still stands due its passed time, in endpoint order: THE CALL AT A DUE SILENCE DEADLINE IS THE ONE THAT JUDGES IT, and it opens unless what the call read took the record from up or cleared the deadline, which an accepted datagram, an activating READY, an opening that the engine holds, a refusal for the route that the READY check or a slot's recovery shows, and a sent invalidate that a withheld session ended each do. Every other timer of the policy and of an engine fires once a call, in the body above; the WHO HOLDS goes out once, behind the judgment, for the operations that the body's step found unheard; and what a pass read stands for the next call's step as what that call's poll reads does. A session the policy opens in a turn has its HELLO offered to the transport in the next turn's poll, where the engine queued one: an opening the session table refuses, at a retired peer or a spent bootstrap sequence, queues no HELLO and leaves the engine's state `Failed`.
    ///
    /// Returns the earliest time the driver knows a turn has work that no arriving datagram brings, where a time at or before `now_us`, the engine's 0 among them, means at once: the engine's own deadline, which is 0 while a HELLO waits to leave behind a poll whose transport refused no send, and else the retry time of the refused send; the deadline of each operation with no terminal, for the gets and the puts at rest through one kept time at or before each of their deadlines; the policy's next-open time, the abandonment of its opening in flight or its silence deadline; the time at which an endpoint's next question is due while its record reads up; `now_us` while an ended request waits to retire, in a turn in which the policy opened a session, whatever retry time a send that the poll's transport refused left in the engine, and behind a call one of whose receives returned a datagram, the body's or a pass's, whether or not a client accepted it or the hub filed it, since a receive call returns one batch at the most and the transport may hold more than the call's receives returned; and THE INTERVAL'S TURN, `now_us` plus the interval of an endpoint's client ([`Client::capacity_interval_us`], the lesser of its fetch and upload retry intervals), for each of two waits for local capacity that no datagram brings back: an INVALIDATE this turn offered at that endpoint and the engine left unsent, whatever the cause, a session whose send sequence that offer spent among them, and a put whose next fragment the engine refused a source slot for in this turn's step. The turn at that time offers the INVALIDATE again, and supplies the fragment where the device has returned a slot. The operation's own deadline stands among the deadlines, so the lesser of the two is returned. An invalidate that waits behind a pending one of its key and interval asks for no turn of its own: the turn that ends the pending one offers it, and so does the first turn that finds the slot's route moved from the pending one's endpoint to another, which the READY that moves it brings. A GET GAINS NO WAKE, refused for a request slot or for receive room, and neither does a put that waits for a request slot: the driver takes and drops each fragment lease inside its own step, so the room that a get or a put that waits for a request slot needs returns where the driver retires the request that holds it, ahead of that turn's offers, which offer it again. Two limits stand. Where an INVALIDATE stays unsent, the pass behind the offers can end and retire a request that the INVALIDATE's offer ended with its session, so its room returns behind the offers, and the INVALIDATE's own time, at most its deadline, brings the turn that offers again a get or a put that waits for a request slot, and a get that waits for receive room. And the rule rests on a release board that carries no lease of an earlier client when the driver is built, and on no caller that holds a lease across the driver's turns: the return of such a lease brings no datagram and no turn. `None` when the driver knows of no such time. The returned time bounds no caller's sleep and gives no leave to sleep past it. The driver sees no datagram that stands behind a receive that returned none, which a receive that failed, would block or dropped every frame it took does, and it sees no change another holder makes to the shard routes its client shares, which ends the session's gets and puts at the next poll once the route stops admitting the session's tenure. So a caller turns again within a period of its own, whatever time a turn returned. A submit or a cancel behind the turn gives the next turn work at once, whatever time this one returned.
    pub fn turn(&mut self, now_us: u64) -> Option<u64> {
        // ONE RECEIVE A TURN: the hub files what the transport returned, and each client's poll takes its own endpoint's datagrams.
        let received = self.hub.borrow_mut().receive();
        // Whether a decision of this turn opened a session, whose HELLO then waits for the next turn's poll.
        let mut opened = false;
        let mut failed = None;
        // Whether any endpoint's poll took an activating READY.
        let mut any_activated = false;
        let mut any_withheld = false;
        let Self {
            clients,
            router,
            operations,
            gets,
            occupied,
            stepped,
            #[cfg(test)]
            unrouted,
            ..
        } = self;
        for at in 0..clients.len() {
            let began = clients[at].state();
            let mut entries = Entries {
                operations,
                gets,
                endpoint: at,
            };
            let report = clients[at].poll_into(now_us, &mut entries);
            #[cfg(test)]
            {
                *unrouted += u64::from(report.unrouted);
            }
            #[cfg(test)]
            let handed = !planted(Plant::TouchedUnread) && !planted(Plant::RestedUndrained);
            #[cfg(not(test))]
            let handed = true;
            clients[at].drain_touched(|slot| {
                if let Some(entry) = gets.entry_at(at, slot).filter(|_| handed) {
                    stepped.set(entry);
                }
            });
            clients[at].drain_rested(|entry| {
                if handed && occupied.holds(entry) {
                    stepped.set(entry);
                }
            });
            failed = report.failed.or(failed);
            router.begin_asking(at);
            let (opens, activated, withheld) =
                Self::told(router, clients, at, began, &report, now_us);
            opened |= opens;
            any_activated |= activated;
            any_withheld |= withheld;
        }
        // NO LEASE BEHIND A TURN: what no client took is dropped.
        self.hub.borrow_mut().finish();
        self.count_failed(failed);
        // Whether a sent invalidate is pending, read behind each step and each offer, and whether an INVALIDATE this turn offered stayed unsent.
        let (mut sent, mut unsent) = (false, false);
        // THE INTERVAL'S TURN: the least interval of an endpoint's client that a wait of this turn armed.
        let mut armed_us: Option<u64> = None;
        // At `now_us >= rest_us` the step reads every occupied entry, so each resting get and put reaches its deadline check in this turn.
        if now_us >= self.rest_us {
            self.stepped.copy(&self.occupied);
            self.rest_us = u64::MAX;
        }
        if self.served.lowest.is_some()
            && let Some(at) = self.served.next()
            && let Some((_, operation)) = self.operations.slot_mut(at)
        {
            operation.supply_ahead(&mut self.clients[operation.endpoint()]);
        }
        let mut walk = Walk::default();
        while let Some(at) = self.read(&self.stepped, &mut walk) {
            let Some((_, operation)) = self.operations.slot_mut(at) else {
                continue;
            };
            let endpoint = operation.endpoint();
            #[cfg(test)]
            if operation.strand(&self.clients[endpoint]) {
                self.waiting.push_back(at);
                continue;
            }
            let turn = self.router.turn(endpoint, now_us);
            #[cfg(test)]
            if planted(Plant::RouteEndInTheStep)
                && self.router.peer(endpoint).withheld
                && let Some(shown) = operation.withhold(turn)
            {
                self.invalidates.unfile(at);
                opened |= (self.router).signal(&mut self.clients, endpoint, shown, now_us);
                continue;
            }
            let (dropped, shown) =
                operation.advance(&mut self.clients[endpoint], turn, &mut self.gets);
            self.late_results += u64::from(dropped);
            let unheard = operation.unheard(turn);
            if let Some(admitted_us) = unheard {
                self.router.waits(endpoint, admitted_us);
                #[cfg(test)]
                operation.repeat(&mut self.clients[endpoint]);
                #[cfg(test)]
                if self.router.asks_alone(endpoint, admitted_us, now_us) {
                    self.questions += u64::from(self.clients[endpoint].who_holds());
                }
            }
            // A put whose next fragment waits for a source slot arms the interval of its endpoint's client.
            if operation.starved() {
                let interval_us = self.clients[endpoint].capacity_interval_us();
                armed_us = armed_us.into_iter().chain([interval_us]).min();
                self.served.note(at);
            }
            sent |= operation.invalidation().is_some();
            if operation.invalidation().is_none() {
                self.invalidates.unfile(at);
            }
            let rested = operation.rests(unheard).or_else(|| {
                let (id, deadline_us) = operation.put_rests(unheard)?;
                (self.clients[endpoint].rest_put(id, at)).then_some(deadline_us)
            });
            if let Some(deadline_us) = rested {
                self.stepped.clear(at);
                self.rest_us = self.rest_us.min(deadline_us);
            }
            if operation.released() {
                self.release(at);
            }
            if let Some(shown) = shown {
                opened |= (self.router).signal(&mut self.clients, endpoint, shown, now_us);
            }
        }
        #[cfg(test)]
        if cfg!(debug_assertions) {
            self.check_rest();
        }
        self.acknowledge(now_us);
        // The acknowledgments come first, the offers last: every invalidate still sent and pending here at an endpoint whose poll took an activating READY went out before that READY, and no INVALIDATED the engine admitted ahead of that READY named it.
        if any_activated || any_withheld {
            opened |= self.outlived(now_us);
        }
        // One the engine has no room for keeps its place; an entry whose operation no longer waits leaves the queue. An invalidate keeps its place unoffered while a sent invalidate of its key and interval is pending, one this pass sent among them, so each such invalidate leaves behind the ending of the one before it. A pending one whose endpoint the slot's route has moved from holds none back: the walk takes the next past that endpoint's refusal to the endpoint that holds the route. A get or a put keeps its place unoffered where a stop of this pass at its endpoint holds it back, and an invalidate behind an INVALIDATE that its endpoint's transport refused in this pass.
        self.stops.lift();
        self.waiting.retain(|&at| {
            let live = |at| self.operations.get(at, self.operations.generation_of(at)?);
            let deferred = sent
                && live(at).is_some_and(|new| {
                    new.unsent()
                        && new.interval().is_some_and(|(key, first, last)| {
                            // ONE LOOKUP: every sent pending invalidate of the waiting one's key and interval stands in the one chain the index gives for them, so the test reads that chain's records and no other.
                            let filed = self.invalidates.filed(key, first, last);
                            // A negative control's planted defect: the test reads every entry of the table to its mark. With the plant off the range it adds is empty.
                            #[cfg(test)]
                            let filed = {
                                let whole = planted(Plant::TableRead);
                                let mark = if whole {
                                    self.operations.high_water()
                                } else {
                                    0
                                };
                                (filed.filter(move |_| !whole)).chain(0..mark)
                            };
                            filed.filter_map(live).any(|out| {
                                #[cfg(test)]
                                {
                                    self.deferral_reads += 1;
                                }
                                out.defers(new)
                                    && !self.router.moved_from(&self.clients, out.endpoint())
                            })
                        })
                });
            deferred
                || (self.operations.slot_mut(at)).is_some_and(|(_, operation)| {
                    let (router, clients) = (&mut self.router, &mut self.clients);
                    // OFFERED ONCE A PEER: the operation walks its slot's endpoints in order, to the next one only past a refusal with nothing sent or a fault, and ends past the last.
                    let waits = operation.waiting() && {
                        let (slot, saved) = operation.stands();
                        // THE WAITING REQUEST'S REVISIT: a get or a put that waited for room at a place behind the slot's first may be offered once to an earlier endpoint, behind this turn's refusal at that place alone.
                        let mut revisits = saved > 0 && operation.revisits();
                        let mut place = saved;
                        loop {
                            let Some(endpoint) = router.route(slot, place) else {
                                operation.unavailable(now_us);
                                break false;
                            };
                            // A FAULT IS PASSED OVER AS AN UNROUTED REFUSAL: nothing is offered, and the endpoint's policy opens a session anew.
                            let shown = if router.faulted(endpoint) {
                                Some(Signal::Unrouted)
                            } else {
                                operation.stand_at(place, endpoint);
                                // THE STOP SKIPS THE ENGINE'S CALL ALONE: the engine could not admit the operation, for want of the room it refused the request that set the stop, so the operation waits at this endpoint as a refusal would leave it, refused by no engine and counted under no cause. The walk reached this place as it does with no stop, so an operation of an unserved slot still ends above.
                                let held = |&room| self.stops.stands(endpoint, room);
                                if operation.rooms().iter().any(held) {
                                    break true;
                                }
                                // NO FURTHER INVALIDATE BEHIND A REFUSED SEND: this endpoint's transport refused or failed an INVALIDATE of this pass while its session stood, so the invalidate keeps its place unoffered, spends no send sequence and no request field, and waits for the turn that this one names for the refused one, within the interval of this endpoint's client. No call runs for it, so it lifts no stop.
                                let stopped =
                                    router.peer(endpoint).send_refused && operation.unsent();
                                #[cfg(test)]
                                let stopped = stopped && !planted(Plant::EveryInvalidateOffered);
                                if stopped {
                                    break true;
                                }
                                let turn = router.turn(endpoint, now_us);
                                let (client, counted) =
                                    (&mut clients[endpoint], &mut self.refusals);
                                match operation.offer(client, self.limits, turn, counted) {
                                    Offered::Admitted => {
                                        joined(&mut self.invalidates, at, operation);
                                        if let Some(request) = operation.get() {
                                            self.gets.file(endpoint, request, at);
                                        }
                                        break false;
                                    }
                                    Offered::Waits(room) => {
                                        self.stops.set(endpoint, room);
                                        break true;
                                    }
                                    // AN INVALIDATE THE ENGINE LEFT UNSENT arms the interval of its endpoint's client, whatever left it unsent. It may have ended its session, and the requests the session held with it, so the stops are lifted and the turn reads every operation once more.
                                    Offered::Unsent => {
                                        let interval_us = clients[endpoint].capacity_interval_us();
                                        armed_us = armed_us.into_iter().chain([interval_us]).min();
                                        unsent = true;
                                        self.stops.lift();
                                        // NO FURTHER INVALIDATE BEHIND THIS ONE where its session stands: its frame was not taken, where it failed to encode or tag or the transport refused or failed it, or the engine left it unsent for a spent send sequence and ended the session. The engine's state does not change behind either kind of unsent INVALIDATE, so it cannot tell them apart; the observer's active session can: it is gone where the sequence was spent. Only a frame not taken under a session that stands holds the endpoint's later INVALIDATEs of this pass back; behind the engine's own refusal each is offered and meets the refusal for no session.
                                        let stands = clients[endpoint].observe().active;
                                        router.peer_mut(endpoint).send_refused = stands.is_some();
                                        break true;
                                    }
                                    Offered::Refused(shown) => Some(shown),
                                    // Spent request numbers show the policy nothing: the invalidate walks on as past any refusal with nothing sent, and the endpoint's session stands. The refusal changed no client and ran no transport; it lifts the stops all the same, as every offered INVALIDATE does.
                                    Offered::NumbersSpent => {
                                        self.stops.lift();
                                        None
                                    }
                                }
                            };
                            if let Some(shown) = shown {
                                opened |= router.signal(clients, endpoint, shown, now_us);
                                // A SIGNAL LIFTS EVERY STOP: the policy's decision may have opened or ended a session.
                                self.stops.lift();
                            }
                            // The one offer at an earlier endpoint that holds the route, else the place behind the furthest one this walk reached, which behind that one offer is the place behind the saved one.
                            let earlier = (std::mem::take(&mut revisits))
                                .then(|| router.holder_before(clients, slot, saved))
                                .flatten();
                            place = earlier.unwrap_or(place.max(saved) + 1);
                        }
                    };
                    // AN OFFERED INVALIDATE LIFTS EVERY STOP. One the transport took ran the caller's transport inside this pass, which may have dropped a lease that an earlier client of its release board handed out, and so returned receive boxes; one the engine left unsent lifted them at its offer. One that this pass held back behind a refused send was offered to no engine and lifts none.
                    let taken = operation.invalidation().is_some();
                    sent |= taken;
                    if taken {
                        self.stops.lift();
                    }
                    waits
                })
        });
        // The index holds exactly the invalidates sent and pending: each joined in the offer that sent it and left at its ending.
        debug_assert_eq!(
            self.invalidates.len() as usize,
            (self.each(&self.occupied))
                .filter_map(Operation::invalidation)
                .count()
        );
        // An INVALIDATE the engine did not send may have spent its session's send sequence, which ends that session's gets and puts inside the engine behind this turn's step: each operation is read once more, and what its ending shows the session policy with it.
        if unsent {
            // THE ROWS' WORD: the engine ends a session whose send sequence an INVALIDATE spent, and leaves the frame unsent.
            self.router.mark_rows();
            let mut walk = Walk::default();
            while let Some(at) = self.read(&self.occupied, &mut walk) {
                let Some((_, operation)) = self.operations.slot_mut(at) else {
                    continue;
                };
                let endpoint = operation.endpoint();
                let turn = self.router.turn(endpoint, now_us);
                let settled = operation.settle(&mut self.clients[endpoint], turn, &mut self.gets);
                // `settle` can end a resting get or put; selecting its entry lets a later step retire its request.
                if !operation.pending() {
                    self.stepped.set(at);
                }
                if let Some(shown) = settled {
                    opened |= (self.router).signal(&mut self.clients, endpoint, shown, now_us);
                }
            }
        }
        // The passed time comes last, behind everything the turn read. A silence deadline that stands due at a record that reads up is left unjudged here.
        let mut passed = Passed::of(opened);
        for at in 0..self.clients.len() {
            passed |= (self.router).tick(&mut self.clients, at, now_us);
        }
        // THE ONE BRANCH TO THE READING: a call whose hand-offs left no due silence deadline goes on as it stands.
        let (received, opened) = if passed.left() {
            self.read_on(now_us, received, passed.opened())
        } else {
            (received, passed.opened())
        };
        for at in 0..self.clients.len() {
            if self.router.asks(at, now_us) {
                let _taken = self.clients[at].who_holds();
                #[cfg(test)]
                {
                    self.questions += u64::from(_taken);
                }
            }
        }
        // When `stepped` equals `occupied`, `u64::MAX` represents an empty set of resting deadlines.
        if self.rest_us != u64::MAX && self.stepped.equals(&self.occupied) {
            self.rest_us = u64::MAX;
        }
        let rest_us = (self.rest_us != u64::MAX).then_some(self.rest_us);
        let wakes = (self.each(&self.stepped)).filter_map(|operation| operation.wake_us(now_us));
        // A turn makes one receive call, and a transport promises no empty queue behind a call that returned datagrams, whether or not a client accepted any of them. One that returned none proves no empty queue either, and that wait is the caller's to bound.
        let more = (received > 0).then_some(now_us);
        (self.clients.iter())
            .filter_map(Client::next_deadline_us)
            .chain(more)
            .chain(armed_us.map(|interval_us| now_us.saturating_add(interval_us)))
            // The engine names no turn at once for a HELLO that waits behind a send its poll's transport refused; the turn that opened does.
            .chain(opened.then_some(now_us))
            .chain(self.router.wake_us())
            .chain(wakes)
            .chain(rest_us)
            .min()
    }

    /// The reading of a call at `now_us` whose last hand-off left a silence deadline due and unjudged, and the judgment behind it, as [`turn`](Self::turn) states both. `received` and `opened` are what the turn's body leaves its tail; returns them with the datagrams the passes received and with whether a signal of a pass or the judgment opened a session.
    ///
    /// ONE PASS READS AND DOES NOTHING ELSE: the hub's one receive of at most one batch; for each endpoint, in order, its client's [`Client::read_into`], which takes what the hub filed for it and runs nothing else of a poll, and behind it what a turn does with a poll's report, in the one copy [`told`](Self::told); the count of a failed receive; the hub's finish, which drops each lease that nobody took; and the match of the INVALIDATED frames with the ending of the invalidates that an activation or a withheld session of the pass leaves, in the turn's own copies, since the engine keeps 64 INVALIDATED frames between two reads. A pass steps no operation, supplies nothing, offers nothing, asks no question and hands no policy its passed time, and its clients send nothing, expire nothing and run no timer. So a pass gives the transport no frame, admits nothing and fires no timer, and what it read stands in the engines and the router for the next call's step as what that call's poll read stands for it: the marks of the gets and puts that a read touched stay in their client until that poll drains them.
    ///
    /// The function is cold and stands out of line: a call reaches it behind the one branch on what its hand-offs left.
    #[cold]
    #[inline(never)]
    fn read_on(&mut self, now_us: u64, mut received: usize, mut opened: bool) -> (usize, bool) {
        // THE BOUND COUNTS FRAMES: the passes read until the frames they drew reach the transport's receive ring, and one pass is made whatever the body's own receive drew, which is not read here. The count of drawn frames is read around each pass's receive: its rise is what that receive drew, whichever endpoint a frame was filed for and whether it was handed in at all, where no other consumer draws from the transport's source between the two reads.
        let ring = u64::from(self.hub.borrow().ring());
        let mut drawn = 0;
        loop {
            let stood = self.hub.borrow().received();
            received += self.hub.borrow_mut().receive();
            let drew = self.hub.borrow().received() - stood;
            drawn += drew;
            let mut failed = None;
            let (mut any_activated, mut any_withheld) = (false, false);
            let Self {
                clients,
                router,
                operations,
                gets,
                #[cfg(test)]
                unrouted,
                ..
            } = self;
            for at in 0..clients.len() {
                let began = clients[at].state();
                let mut entries = Read(Entries {
                    operations,
                    gets,
                    endpoint: at,
                });
                let report = clients[at].read_into(now_us, &mut entries);
                #[cfg(test)]
                {
                    *unrouted += u64::from(report.unrouted);
                }
                failed = report.failed.or(failed);
                let (opens, activated, withheld) =
                    Self::told(router, clients, at, began, &report, now_us);
                opened |= opens;
                any_activated |= activated;
                any_withheld |= withheld;
            }
            // NO LEASE BEHIND A PASS: what no client took is dropped ahead of the next receive.
            self.hub.borrow_mut().finish();
            self.count_failed(failed);
            self.acknowledge(now_us);
            if any_activated || any_withheld {
                opened |= self.outlived(now_us);
            }
            // The reading ends where the receive drew no frame, where the passes' frames reached the ring, and where no silence deadline stands due: each such endpoint's client accepted a datagram, or another signal of the pass took its record from up.
            if drew == 0 || drawn >= ring || !self.router.silent(now_us) {
                break;
            }
        }
        // THE JUDGMENT: each record whose silence deadline still stands due is handed its passed time, in endpoint order, behind everything the call read.
        for at in 0..self.clients.len() {
            opened |= self.router.judge(&mut self.clients, at, now_us);
        }
        (received, opened)
    }

    /// What the driver does with one client's report of what it received, in the one copy a turn's poll and a pass's read share: adds the datagrams the client accepted to the endpoint's count and shows the policy a heard owner, ahead of the signal of the engine's state; sets THE ROWS' WORD; keeps whether the client's session became active and whether the client withheld it; and makes the READY check. `began` is the engine's state ahead of the client's call. It clears the endpoint's mark of a refused INVALIDATE: in a turn that stands ahead of the offers, which set and read the mark, and in a pass it stands behind them, where nothing of the call reads the mark again. Returns whether a decision opened a session, whether the session became active, and whether the client withheld it.
    #[inline(always)]
    fn told(
        router: &mut Router,
        clients: &mut [Client<'m, Port<'m, D>>],
        at: usize,
        began: SessionState,
        report: &PollReport,
        now_us: u64,
    ) -> (bool, bool, bool) {
        let mut opened = false;
        let heard = report.accepted;
        #[cfg(test)]
        let heard = if planted(Plant::HolderHeard) {
            heard + report.holders
        } else {
            heard
        };
        router.heard(at, heard, report.other_version);
        // The peer was heard where the client accepted a datagram: one the client dropped, whoever sent it, is no word of the owner's.
        if heard > 0 {
            opened |= router.signal(clients, at, Signal::Heard, now_us);
        }
        let state = clients[at].state();
        // THE ROWS' WORD: a poll writes a member of its endpoint's row with a datagram it accepted, with a datagram it dropped or a frame it left unsent because its session's send sequence was spent, each of which it counts among the dropped, or by leaving the session's state other than it found it, and by nothing else.
        let wrote = report.accepted > 0 || report.dropped > 0 || state != began;
        // A negative control's planted defect: the poll sets no word.
        #[cfg(test)]
        let wrote = wrote && !planted(Plant::PollUnmarked);
        if wrote {
            router.mark_rows();
        }
        let activated = began != SessionState::Active && state == SessionState::Active;
        // A send the turn before was refused holds no INVALIDATE back in this one.
        let peer = router.peer_mut(at);
        (peer.activated, peer.send_refused) = (activated, false);
        let withheld = report.withheld;
        #[cfg(test)]
        let withheld = (withheld && !planted(Plant::PurgeKeptAtTheRoute))
            || (report.holders > 0 && planted(Plant::PurgeEndedAtAnyHolder));
        router.peer_mut(at).withheld = withheld;
        let shown = match state {
            SessionState::Active if activated => Some(Signal::Activated),
            SessionState::Failed => Some(Signal::Failed),
            SessionState::Opening => Some(Signal::Reopened),
            SessionState::Active | SessionState::Idle => None,
        };
        if let Some(shown) = shown {
            opened |= router.signal(clients, at, shown, now_us);
        }
        // READY IS A CHECK: the observer is read behind the poll, ahead of every offer of this turn. The engine's count of activating READYs moves only on a READY the poll accepted, so a poll that accepted nothing leaves the verdict as it stands. The check stands behind the endpoint's own `Activated`, so where its slot recovers a standby it reads the record that READY brought up.
        if report.accepted > 0 {
            router.check(at, clients[at].observe(), now_us);
        }
        (opened, activated, withheld)
    }

    /// Counts a turn's or a pass's failed receive or send, where one of its clients reported a failure, and keeps the last.
    #[inline(always)]
    fn count_failed(&mut self, failed: Option<Option<i32>>) {
        if failed.is_some() {
            self.failed_polls += 1;
            self.last_failure = failed;
        }
    }

    /// Ends, in the one copy a turn and a pass share, the invalidates that an activation or a withheld session leaves: each invalidate sent before the activating READY that its endpoint's client took and still pending, and each sent invalidate still pending under a session that its endpoint's client withheld, whose ending shows the policy a lost session. Returns whether a decision opened a session.
    #[inline(always)]
    fn outlived(&mut self, now_us: u64) -> bool {
        let mut opened = false;
        let mut walk = Walk::default();
        while let Some(at) = self.read(&self.occupied, &mut walk) {
            let Some((_, operation)) = self.operations.slot_mut(at) else {
                continue;
            };
            let endpoint = operation.endpoint();
            let peer = self.router.peer(endpoint);
            if peer.activated {
                operation.outlive(now_us);
                self.invalidates.unfile(at);
            } else if peer.withheld {
                // If the poll withheld the session, each pending sent invalidate ends `Failed` in the same pass.
                let turn = self.router.turn(endpoint, now_us);
                let shown = operation.withhold(turn);
                self.invalidates.unfile(at);
                if let Some(shown) = shown {
                    opened |= (self.router).signal(&mut self.clients, endpoint, shown, now_us);
                }
            }
        }
        opened
    }

    /// Closes the driver at `now_us`, which is at or after the time of every earlier call, and gives its transport back: closes each endpoint's engine client, in endpoint order, by [`Client::close`] as it stands, and takes the transport out of the hub once each client is gone with its port. A client's close ends as cancelled each get it has not decided and hands the transport their CANCELs, and with them each frame of an earlier give-up that the engine still holds due: the CANCEL that a turn queued for a get it ended, at a cancel or at the get's deadline, and that no poll has sent since, under the status it was queued with, and the CANCEL or the PUT CANCEL of a request the engine gave up while its owner may still hold it, where the engine's rule made one due and no poll's send took it. The pass goes on until every CANCEL went out or was dropped, or the transport refuses a send; it makes no receive call, waits for no reply and offers no CANCEL twice: one the transport took or failed is not sent again. A send the transport refuses ends that client's pass alone, so the whole close makes at most one refused send call for each endpoint and waits for nothing.
    ///
    /// The close runs no turn and writes no terminal: an operation that has none gets none of the driver's, which its caller ends, and a terminal that was written and not taken goes with the driver. For an invalidate the close sends no frame, and for a put it ends it sends none either, the PUT CANCEL of a put its caller cancelled among them: the one frame of a put that its pass can offer is a PUT CANCEL the engine holds due for an upload it gave up earlier, its resends spent. The close settles nothing: a put that a send call was offered a frame of, and an invalidate that was sent, can have taken effect at the owner or take it yet, and one that still waits in the driver was sent nothing. The gets it cancels count in each client's fetch report, which the close consumes with the client, so a caller reads [`counters`](Self::counters) ahead of the call. A driver that is dropped with no close sends nothing and drops its transport.
    ///
    /// Returns the report of the close's sends with the transport, whose device the caller stops. The report is the clients' reports of their closes folded into one, field by field: `received`, `accepted`, `sent`, `dropped`, `unrouted`, `holders` and `decided` are each the sum over the clients, held at the field's last value where the sum would pass it; `blocked` is true where the transport refused a send of any client's close, so that CANCELs stayed unsent; `withheld` is true where any client's report holds it; and `failed` and `other_version` each hold what the last client in endpoint order that reported one named. A close makes no receive call and no poll, so it leaves `received`, `accepted`, `unrouted`, `holders` and `decided` zero, `withheld` false and `other_version` unset. A CANCEL whose send the transport failed counts as gone out and lost: it shows in `failed` and not in `blocked`. A CANCEL whose session ended, or whose session's send sequence ran out, is dropped with no send call and shows in `dropped` alone. A report in which `dropped` is zero, `blocked` false and `failed` unset says that the transport took each CANCEL, and nothing of the owner.
    #[must_use = "the report's `dropped`, `blocked` and `failed` say whether a CANCEL stayed unsent or was lost"]
    pub fn close(self, now_us: u64) -> (PollReport, D) {
        let Self { hub, clients, .. } = self;
        let mut report = PollReport::default();
        for client in clients {
            // The port the client's close returns is dropped here, so behind the last client the hub's one share is the driver's own.
            let (closed, _) = client.close(now_us);
            report = folded(report, closed);
        }
        (report, Hub::into_transport(hub))
    }

    /// Drops the operation of `entry` from the table and takes the entry out of the occupied set: the one removal, which a take and a turn's step share.
    fn release(&mut self, entry: u32) {
        self.operations.remove(entry);
        self.occupied.clear(entry);
        self.stepped.clear(entry);
    }

    /// The next entry `walk` reads: the next that holds an operation. A PASS READS THE OPERATIONS THE TABLE HOLDS: each pass over every operation takes its entries here, from a walk of its own. A walk gives a run of entries as they stood when it reached the run, so each entry it gives still holds its operation while a pass releases no entry but the one its walk gave last, which is the one release a pass makes.
    #[inline]
    fn read(&self, set: &Occupied, walk: &mut Walk) -> Option<u32> {
        let at = set.next(walk)?;
        debug_assert!(
            self.operations.generation_of(at).is_some(),
            "entry {at} holds no operation: its release left it in the occupied set, or a pass released it ahead of its walk"
        );
        #[cfg(test)]
        note_read(at);
        Some(at)
    }

    fn each<'a>(&'a self, set: &'a Occupied) -> impl Iterator<Item = &'a Operation> {
        let mut walk = Walk::default();
        std::iter::from_fn(move || self.read(set, &mut walk)).filter_map(|at| {
            let generation = self.operations.generation_of(at)?;
            self.operations.get(at, generation)
        })
    }

    /// `check_rest` requires every occupied entry outside `stepped` to hold a pending get with zero available fragments or a pending put with zero fragments to supply, and zero outcomes. A violation triggers a panic.
    #[cfg(test)]
    fn check_rest(&self) {
        if planted(Plant::TouchedUnread) || planted(Plant::RestedUndrained) {
            return;
        }
        let mut walk = Walk::default();
        while let Some(at) = self.occupied.next(&mut walk) {
            if self.stepped.holds(at) {
                continue;
            }
            let operation = (self.operations.generation_of(at))
                .and_then(|generation| self.operations.get(at, generation))
                .expect("an occupied entry holds an operation");
            let client = &self.clients[operation.endpoint()];
            let idle = operation.pending()
                && match operation.put() {
                    Some((id, supplied)) => client.put_idle(id, supplied),
                    None => (operation.get())
                        .is_some_and(|id| client.terminal(id).is_none() && !client.holds_next(id)),
                };
            assert!(
                idle,
                "entry {at} stands outside the step with a fragment to take or to supply, an outcome or no pending get or put"
            );
        }
    }

    #[cfg(test)]
    pub(super) fn gets_filed(&self) -> usize {
        self.gets.len()
    }

    /// Shows the session policy a lost session of endpoint 0 at `now_us`, as a get ended by its session does, so a case replaces a session through the policy's own opening.
    #[cfg(test)]
    pub(super) fn lose_session(&mut self, now_us: u64) {
        (self.router).signal(&mut self.clients, 0, Signal::Lost, now_us);
    }

    /// The session policy's record of endpoint 0.
    #[cfg(test)]
    pub(super) fn record(&self) -> Record {
        self.record_of(0)
    }

    /// The session policy's record of `endpoint`.
    #[cfg(test)]
    pub(super) fn record_of(&self, endpoint: usize) -> Record {
        self.router.peer(endpoint).record
    }

    /// An owned snapshot of the counters: the engines' fetch counters summed over every endpoint's client, the driver's counts of the gets an engine refused at admission, the late results, the failed polls with the last failure and the strangers as the last turn left them, and the entries in use at this call, which a submit and a take change between turns.
    pub fn counters(&self) -> Counters {
        let clients = self.clients.iter();
        Counters {
            fetch: (clients.map(Client::fetch_report))
                .reduce(summed)
                .unwrap_or_default(),
            refusals: self.refusals,
            entries_in_use: self.operations.live(),
            late_results: self.late_results,
            failed_polls: self.failed_polls,
            last_failure: self.last_failure,
            strangers: self.hub.borrow().strangers(),
            received: self.hub.borrow().received(),
            stale: self.clients.iter().map(Client::stale).sum(),
        }
    }

    /// One row for each endpoint, in endpoint order: its slot, whether its last activating READY named the slot's declared shard, the slot's fault where it named another, and its client's session as the observer reads it at this call.
    pub fn peers(&self) -> impl ExactSizeIterator<Item = PeerRow> + '_ {
        (self.clients.iter().enumerate()).map(|(at, client)| self.router.row(at, client.observe()))
    }

    /// THE ROWS' WORD: whether a row of [`peers`](Self::peers) could differ from what it gave when this was last asked; true at the first asking. The call takes the word, so a caller that asks behind each turn reads whether that turn could have changed a row, and one that asks more seldom reads true where any call between could have. A false word says that every row is as it was; a true one says only that a call ran that can write a row's member.
    pub fn peers_changed(&mut self) -> bool {
        self.router.take_rows_changed()
    }

    /// The records the turns' deferral tests read so far.
    #[cfg(test)]
    pub(super) fn deferral_reads(&self) -> u64 {
        self.deferral_reads
    }

    #[cfg(test)]
    pub(super) fn questions(&self) -> u64 {
        self.questions
    }

    /// The frames the endpoints' polls counted as unrouted so far.
    #[cfg(test)]
    pub(super) fn unrouted(&self) -> u64 {
        self.unrouted
    }

    /// The engine client of endpoint 0, for a test's reading of its session and its requests.
    #[cfg(test)]
    pub(super) fn client(&self) -> &Client<'m, Port<'m, D>> {
        &self.clients[0]
    }

    /// The engine client of `endpoint`, for a test's reading of that endpoint's own counts.
    #[cfg(test)]
    pub(super) fn client_of(&self, endpoint: usize) -> &Client<'m, Port<'m, D>> {
        &self.clients[endpoint]
    }

    /// The engine client of `endpoint`, for a case that calls one client apart from the driver.
    #[cfg(test)]
    pub(super) fn client_of_mut(&mut self, endpoint: usize) -> &mut Client<'m, Port<'m, D>> {
        &mut self.clients[endpoint]
    }

    /// Whether the terminal of operation `id` stands, written and taken by no call, for a case's premise.
    #[cfg(test)]
    pub(super) fn ended(&self, id: OperationId) -> bool {
        (self.operations.get(id.entry, id.generation)).is_some_and(Operation::ended)
    }

    /// The engine client of endpoint 0, for a test that sets a count of its session or the request field of its invalidates.
    #[cfg(test)]
    pub(super) fn client_mut(&mut self) -> &mut Client<'m, Port<'m, D>> {
        &mut self.clients[0]
    }

    /// The leases the hub holds between two turns.
    #[cfg(test)]
    pub(super) fn hub_held(&self) -> usize {
        self.hub.borrow().held()
    }

    /// Hands the driver's transport to `script`, for a case that scripts or reads it between two calls.
    #[cfg(test)]
    pub(super) fn over<R>(&mut self, script: impl FnOnce(&mut D) -> R) -> R {
        script(self.hub.borrow_mut().transport_mut())
    }

    /// Sets the session generation of endpoint 0, so a test reaches the count's last value.
    #[cfg(test)]
    pub(super) fn start_generation_at(&mut self, generation: u64) {
        self.router.peer_mut(0).record.generation = generation;
    }

    /// Starts free entry `entry` at `generation`, so a test reaches an entry's last generation.
    #[cfg(test)]
    pub(super) fn start_entry_at(&mut self, entry: u32, generation: u64) {
        self.operations.start_slot_at(entry, generation);
    }

    /// Ends `Acknowledged` each pending invalidate whose own endpoint's client received an INVALIDATED that names its request field, key and interval under the epoch of the session that sent it. An invalidate sent before the READY this turn's poll of its endpoint took is still pending here, so an INVALIDATED the engine admitted ahead of that READY, under the invalidate's own session, acknowledges it, and one the engine admitted behind that READY carries the replacing session's epoch, which inside one owner boot is another epoch, and acknowledges nothing there. A client's request fields never repeat, so no later invalidate of that endpoint bears the field an earlier one bore. Two clients count their request fields apart, so an INVALIDATED acknowledges only an invalidate its own client sent: the match is one lookup of the index by the INVALIDATED's key and interval, which gives the entries of one bucket, then, of each entry found, the endpoint, the request field and the epoch, and the key and the interval of its record, since a bucket holds the entries of other keys and intervals too and a key and interval can stand sent and pending at more than one endpoint of its slot. Behind this call the turn ends `Failed` each invalidate that is still pending and was sent before an activating READY that this turn's poll of its endpoint took. An INVALIDATED that acknowledges no pending invalidate so is dropped and counted.
    #[inline(always)]
    fn acknowledge(&mut self, now_us: u64) {
        for endpoint in 0..self.clients.len() {
            while let Some(invalidated) = self.clients[endpoint].take_invalidated() {
                #[cfg(test)]
                let invalidated = Invalidated {
                    request: (planted(Plant::OldestAcknowledged))
                        .then(|| {
                            (self
                                .each(&self.occupied)
                                .filter_map(Operation::invalidation))
                            .min()
                        })
                        .flatten()
                        .unwrap_or(invalidated.request),
                    ..invalidated
                };
                let named = (self.invalidates)
                    .filed(&invalidated.key, invalidated.low, invalidated.high)
                    .find_map(|at| {
                        let generation = self.operations.generation_of(at)?;
                        let operation = self.operations.get(at, generation)?;
                        (operation.endpoint() == endpoint
                            && operation.acknowledged_by(&invalidated))
                        .then_some((at, generation))
                    });
                match named.and_then(|(at, generation)| {
                    Some((at, self.operations.get_mut(at, generation)?))
                }) {
                    Some((at, operation)) => {
                        operation.acknowledge(now_us);
                        self.invalidates.unfile(at);
                    }
                    None => self.late_results += 1,
                }
            }
        }
    }
}

/// ONE RECEIVE A TURN: the hub receives the least batch of the clients, so each client's own poll takes everything filed for it.
fn hub_batch(clients: &[ClientConfig]) -> u32 {
    (clients.iter().map(|client| client.batch).min()).unwrap_or(0)
}

/// JOINS WHERE ITS OFFER IS SENT: files `at`, the entry of `operation`, which an engine call has just admitted, in the index of sent pending invalidates where the operation is an invalidate, whose admission is the send of its INVALIDATE. An entry is offered only while its operation waits, so it is admitted, and filed, once.
fn joined(invalidates: &mut Invalidates, at: u32, operation: &Operation) {
    if let Some((key, low, high)) = operation.interval() {
        invalidates.file(at, key, low, high);
    }
}

/// Two reports of the engine's clients folded into one by the rule [`Driver::close`] states, `later` the report of the later client in endpoint order. Every field is named, so a field the report gains is folded here or fails to build. Visible in `net` for the case that reads the fold over reports no close of a case returns.
pub(super) fn folded(earlier: PollReport, later: PollReport) -> PollReport {
    PollReport {
        received: earlier.received.saturating_add(later.received),
        accepted: earlier.accepted.saturating_add(later.accepted),
        sent: earlier.sent.saturating_add(later.sent),
        dropped: earlier.dropped.saturating_add(later.dropped),
        unrouted: earlier.unrouted.saturating_add(later.unrouted),
        blocked: earlier.blocked || later.blocked,
        failed: later.failed.or(earlier.failed),
        other_version: later.other_version.or(earlier.other_version),
        holders: earlier.holders.saturating_add(later.holders),
        withheld: earlier.withheld || later.withheld,
        decided: earlier.decided.saturating_add(later.decided),
    }
}

/// The sum of two clients' fetch counters, field by field. Every field is named, so a field the report gains is summed here or fails to build.
fn summed(a: FetchReport, b: FetchReport) -> FetchReport {
    fn each<const N: usize>(a: [u64; N], b: [u64; N]) -> [u64; N] {
        std::array::from_fn(|at| a[at] + b[at])
    }
    let (a_outcomes, b_outcomes) = (a.outcomes, b.outcomes);
    FetchReport {
        get_retries: a.get_retries + b.get_retries,
        ack_retries: a.ack_retries + b.ack_retries,
        gap_acks: a.gap_acks + b.gap_acks,
        parked_answers: a.parked_answers + b.parked_answers,
        reordered: a.reordered + b.reordered,
        dropped: a.dropped + b.dropped,
        data_pressure: a.data_pressure + b.data_pressure,
        outcomes: OutcomeCounts {
            complete: a_outcomes.complete + b_outcomes.complete,
            missing: a_outcomes.missing + b_outcomes.missing,
            pressure: a_outcomes.pressure + b_outcomes.pressure,
            failed: a_outcomes.failed + b_outcomes.failed,
            incomplete: a_outcomes.incomplete + b_outcomes.incomplete,
            timed_out: a_outcomes.timed_out + b_outcomes.timed_out,
            cancelled: a_outcomes.cancelled + b_outcomes.cancelled,
            session_ended: a_outcomes.session_ended + b_outcomes.session_ended,
        },
        gets_per_datagram: each(a.gets_per_datagram, b.gets_per_datagram),
        first_send_us: a.first_send_us.saturating_add(b.first_send_us),
        first_sends: each(a.first_sends, b.first_sends),
    }
}

struct Entries<'a> {
    operations: &'a mut Records<Operation>,
    gets: &'a Gets,
    endpoint: usize,
}

impl Destinations for Entries<'_> {
    #[inline(never)]
    fn destination(
        &mut self,
        request: super::requests::RequestId,
        offset: u64,
        len: usize,
    ) -> Option<&mut [u8]> {
        let at = self.gets.entry(self.endpoint, request)?;
        let (_, operation) = self.operations.slot_mut(at)?;
        operation.destination(self.endpoint, request, offset, len)
    }
}

/// The sink of a pass's read: a turn's [`Entries`] under a type of its own. The engine client builds its receive once for each sink type, so a pass's read runs an instance of its own and the turn's instance keeps its one caller, which leaves it in line in the turn.
struct Read<'a>(Entries<'a>);

impl Destinations for Read<'_> {
    #[inline(always)]
    fn destination(
        &mut self,
        request: super::requests::RequestId,
        offset: u64,
        len: usize,
    ) -> Option<&mut [u8]> {
        self.0.destination(request, offset, len)
    }
}
