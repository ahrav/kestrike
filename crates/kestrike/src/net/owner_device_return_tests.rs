//! The owner turn after a device returns its last reference to a chunk.
//!
//! Each turn drops the chunks whose last device reference returned before it releases
//! drained requests and grants read commands, so a device's return alone lets a read continue and a request
//! drain.
//!
//! The owner serves one client over the simulated storage and a link that withholds every transmit return, so
//! each read-response buffer the owner sent stays retained for the device. Two scenarios:
//!
//! - A GET's read stops with two buffers out while the client waits. In
//!   `owner_tests::a_withheld_return_stops_the_read_at_two_buffers_until_the_device_returns` the link returns its
//!   references there and exactly one `Owner::poll`, which receives no datagram, submits the read's next
//!   command. The counterpart here runs that one turn, with no link, client or device turn beside it and the
//!   references still withheld: it submits nothing, and the GET completes with its exact bytes once the link
//!   returns them.
//! - The client cancels the stalled GET, so the owner ends the request, which drains while the link holds its
//!   two chunks. From then on the client takes no turn and no datagram is in flight toward the owner. The link
//!   returns its references, and within four owner turns the peer's census shows no request and every buffer
//!   is back in its pool. In the counterpart the same four turns run with the references still withheld and the
//!   request stays draining with both buffers out.
//!
//! Each run decides what it saw into plain values, finishes the transfer, lets the owner and its pools go, and
//! the test asserts last, so a failed check ends in the test's own result line.

use std::cell::RefCell;
use std::rc::Rc;

use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{SimControl, arena, last_read, storage};

use super::datagram::PeerId;
use super::fetch::{Outcome, Releases};
use super::link::{Faults, Net, TxRelease, network};
use super::owner_tests::{
    TestOwner, client, collect, drive, key, open, payload, pool, read_custody, start,
};

/// The object's length: three read commands, one read buffer of the fixture each, so two buffers hold less
/// than it.
const OBJECT_LEN: usize = 45_000;

/// The link end the owner receives at.
const OWNER_SIDE: usize = 1;

/// The one client's peer.
const PEER: PeerId = PeerId(0);

/// Turns with the returns withheld before the read is taken as stalled: fewer than the client's retry budget,
/// so the client still waits.
const STALL_TURNS: u64 = 300;

/// Owner turns after the return within which the ended request must leave the census.
const DRAIN_TURNS: usize = 4;

/// What the owner's side showed at one point: datagrams queued toward the owner, datagrams the owner has
/// received, and read-response buffers out of the free stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Point {
    pending: usize,
    received: u64,
    custody: u32,
}

#[unit_fixture]
fn point(
    owner: &TestOwner<'_, '_, '_>,
    net: &Rc<RefCell<Net<'_>>>,
    buffers: &crate::storage::BufferArena<crate::storage::owner_fixture::TestPlatform>,
) -> Point {
    Point {
        pending: net.borrow().pending(OWNER_SIDE),
        received: owner.report().received,
        custody: read_custody(buffers),
    }
}

#[unit_fixture]
/// The peer's `(active, draining)` requests.
fn census(owner: &TestOwner<'_, '_, '_>) -> (u32, u32) {
    let census = owner.peer_census(PEER);
    (census.active, census.draining)
}

#[unit_fixture]
/// One turn of the link, the device and the owner at `turn`; the client takes none.
fn owner_turn(
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    net: &Rc<RefCell<Net<'_>>>,
    turn: u64,
) {
    net.borrow_mut().advance(turn);
    control.tick(64);
    owner.poll(turn * 100);
}

/// What the stalled read's run showed.
#[derive(Debug)]
struct Stalled {
    /// The GET's outcome, the most buffers out at any turn and the bytes the client took, after the stall.
    waiting: (Option<Outcome>, u32, usize),
    /// Before and after the one observed owner turn.
    before: Point,
    after: Point,
    /// Whether the observed turn submitted a read command.
    submitted: bool,
    /// The GET's outcome and whether the client's bytes equal the object, at the end.
    finished: (Option<Outcome>, bool),
    /// The peer's requests and the buffers out, at the end.
    left: ((u32, u32), u32),
}

#[unit_fixture]
/// Stalls a GET's read behind withheld returns, then runs exactly one owner turn with the link's references
/// still withheld. The run then returns the references and finishes the GET.
fn stalled_read() -> Stalled {
    let object = payload(OBJECT_LEN, 31);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 31, [Faults::default(); 2]);
    net.borrow_mut().set_tx_release(TxRelease::Withheld);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 10, &object)],
        vec![owner_end],
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let id = client
        .get(key(1), 64, 1 << 20, turn * 100, 30_000_000)
        .unwrap();
    let mut bytes = Vec::new();
    let mut most = 0;
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        STALL_TURNS,
        |clients| {
            collect(clients[0], id, &mut bytes);
            most = most.max(read_custody(&buffers));
            false
        },
    );
    let waiting = (client.outcome(id), most, bytes.len());
    let before = point(&owner, &nets[0], &buffers);
    let read = last_read(&control);
    owner.poll(turn * 100);
    let after = point(&owner, &nets[0], &buffers);
    let submitted = last_read(&control) != read;
    nets[0].borrow_mut().release_tx();
    nets[0].borrow_mut().set_tx_release(TxRelease::AtDelivery);
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn + 1,
        20_000,
        |clients| {
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    collect(&mut client, id, &mut bytes);
    let finished = (client.outcome(id), bytes == object);
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        2_000,
        |_| false,
    );
    let left = (census(&owner), read_custody(&buffers));
    Stalled {
        waiting,
        before,
        after,
        submitted,
        finished,
        left,
    }
}

#[unit_fixture]
/// The premises of the stalled-read run: the read stopped at two retained buffers with the client still
/// waiting on a part of the object, and the observed turn received no datagram.
fn assert_stalled(seen: &Stalled) {
    let (outcome, most, taken) = seen.waiting;
    assert_eq!(outcome, None, "the GET still waits: {seen:?}");
    assert_eq!(
        (most, seen.before.custody),
        (2, 2),
        "the read stopped at two buffers, both retained for the device: {seen:?}"
    );
    assert!(
        taken > 0 && taken < OBJECT_LEN,
        "the client took what the two buffers held: {seen:?}"
    );
    assert_eq!(
        (seen.after.pending, seen.after.received),
        (seen.before.pending, seen.before.received),
        "no datagram reached the owner in the observed turn: {seen:?}"
    );
}

/// The turn in which a device's return alone restarts the stalled read, run with the references still withheld,
/// submits nothing, so that restart is owed to the return. Once the link returns them the GET completes all the
/// same.
#[test]
fn without_a_device_return_the_same_turn_submits_no_read() {
    let seen = stalled_read();
    assert_stalled(&seen);
    assert!(
        !seen.submitted,
        "no chunk was droppable, so the turn submitted no read: {seen:?}"
    );
    assert_eq!(seen.after.custody, 2, "both buffers stay out: {seen:?}");
    assert_eq!(
        seen.finished,
        (Some(Outcome::Complete), true),
        "the GET completed with its exact bytes after the later return: {seen:?}"
    );
    assert_eq!(
        seen.left,
        ((0, 0), 0),
        "the request drained and every buffer returned: {seen:?}"
    );
}

/// What the ended request's run showed.
#[derive(Debug)]
struct Ended {
    /// The GET's outcome and the most buffers out at any turn, after the stall and before the cancel.
    waiting: (Option<Outcome>, u32),
    /// The peer's requests once the owner took the cancel and no datagram was left in flight toward it.
    ended: (u32, u32),
    /// Before and after the observed owner turns.
    before: Point,
    after: Point,
    /// The peer's requests after each observed owner turn.
    turns: Vec<(u32, u32)>,
    /// The peer's requests and the buffers out, at the end.
    left: ((u32, u32), u32),
}

#[unit_fixture]
/// Stalls a GET's read behind withheld returns and cancels the GET, so its request ends while the link holds
/// its chunks. The client then takes no turn. `DRAIN_TURNS` owner turns follow, after the link returned its
/// references when `returned` is set and with them still withheld otherwise. The run then returns the
/// references in either case and lets the owner settle.
fn ended_request(returned: bool) -> Ended {
    let object = payload(OBJECT_LEN, 31);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 31, [Faults::default(); 2]);
    net.borrow_mut().set_tx_release(TxRelease::Withheld);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 10, &object)],
        vec![owner_end],
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let id = client
        .get(key(1), 64, 1 << 20, turn * 100, 30_000_000)
        .unwrap();
    let mut most = 0;
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        STALL_TURNS,
        |_| {
            most = most.max(read_custody(&buffers));
            false
        },
    );
    let waiting = (client.outcome(id), most);
    client.cancel(id);
    // The client's turns here send the CANCEL; the owner-only turns after them take every datagram still in
    // flight toward the owner.
    let mut turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        8,
        |_| false,
    );
    for _ in 0..64 {
        owner_turn(&mut owner, &control, &nets[0], turn);
        turn += 1;
    }
    let ended = census(&owner);
    let before = point(&owner, &nets[0], &buffers);
    if returned {
        nets[0].borrow_mut().release_tx();
    }
    let mut turns = Vec::with_capacity(DRAIN_TURNS);
    for _ in 0..DRAIN_TURNS {
        owner_turn(&mut owner, &control, &nets[0], turn);
        turn += 1;
        turns.push(census(&owner));
    }
    let after = point(&owner, &nets[0], &buffers);
    nets[0].borrow_mut().release_tx();
    nets[0].borrow_mut().set_tx_release(TxRelease::AtDelivery);
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        2_000,
        |_| false,
    );
    let left = (census(&owner), read_custody(&buffers));
    Ended {
        waiting,
        ended,
        before,
        after,
        turns,
        left,
    }
}

#[unit_fixture]
/// The premises both ended-request runs share: the read stopped at two retained buffers, the cancel ended the
/// request with both still out, and from the first observed turn to the last no datagram was in flight toward
/// the owner and the owner received none.
fn assert_ended(seen: &Ended) {
    assert_eq!(
        seen.waiting,
        (None, 2),
        "the read stopped at two buffers with the GET waiting: {seen:?}"
    );
    assert_eq!(
        (seen.ended, seen.before.custody),
        ((0, 1), 2),
        "the cancelled request drains while the link holds its two chunks: {seen:?}"
    );
    assert_eq!(
        (seen.before.pending, seen.after.pending),
        (0, 0),
        "no datagram was in flight toward the owner: {seen:?}"
    );
    assert_eq!(
        seen.after.received, seen.before.received,
        "no datagram reached the owner in the observed turns: {seen:?}"
    );
}

/// A device's return alone lets a request drain. The link returns the two references of a
/// request that ended while it held them, and within the owner turns that follow, which receive nothing, the
/// request leaves the peer's census and both buffers return to the pool.
#[test]
fn a_device_return_alone_drains_the_ended_request() {
    let seen = ended_request(true);
    assert_ended(&seen);
    assert_eq!(
        (seen.turns.last().copied(), seen.after.custody),
        (Some((0, 0)), 0),
        "the returned chunks dropped and the request drained with no frame from its client: {seen:?}"
    );
    assert_eq!(
        seen.left,
        ((0, 0), 0),
        "nothing is left at the end: {seen:?}"
    );
}

/// The same owner turns with the references still withheld leave the request draining and both buffers out,
/// so the drain above is owed to the return. Once the link returns them the request drains all the same.
#[test]
fn without_a_device_return_the_ended_request_stays_draining() {
    let seen = ended_request(false);
    assert_ended(&seen);
    assert_eq!(
        (seen.turns.as_slice(), seen.after.custody),
        ([(0, 1); DRAIN_TURNS].as_slice(), 2),
        "the device still holds both chunks, so the request keeps draining: {seen:?}"
    );
    assert_eq!(
        seen.left,
        ((0, 0), 0),
        "the request drained after the later return: {seen:?}"
    );
}
