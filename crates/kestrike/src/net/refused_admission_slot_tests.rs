//! Every check of `Namespace::admit` runs before `build`: a refusal leaves
//! `build` uncalled and namespace state unchanged, and success calls `build`
//! exactly once.
//!
//! The documentation of `Namespace::admit` states this property with its
//! errors.
//!
//! Each test builds a `Namespace` over its own record type. A request of peer
//! 0 on wire slot 0 is admitted at generation 3, retains a row and is
//! released, so the slot holds a watermark and a retained row and binds
//! nothing. The peer's share, or in a second case the table, is then filled
//! with requests on other wire slots, and generation 5 on slot 0 is offered to
//! `admit`. The namespace is read through `Namespace::slot` for every wire
//! slot of every peer and through the table's census, before and after the
//! refused call, and the two readings are compared. The record builder counts
//! its calls.

use std::cell::Cell;

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::namespace::{Cached, Namespace, Operated, Operation, Refusal, Route};
use super::requests::{
    GENERATION_LIMIT, PeerCensus, RequestCensus, RequestId, RequestPressure, RequestTable,
};

/// A record or row standing for one request of `operation`, named by its
/// wire identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tagged {
    operation: Operation,
    wire: u64,
}

impl Operated for Tagged {
    fn operation(&self) -> Operation {
        self.operation
    }
}

type Names = Namespace<Tagged, Tagged>;

const PEERS: u16 = 2;
const WIDTH: u32 = 4;
/// Each peer's share of the table.
const SHARE: u32 = 2;
const PEER: PeerId = PeerId(0);
const OTHER: PeerId = PeerId(1);

/// Two peers with four wire slots apiece and a share of two requests each,
/// over a table of `slots` slots.
fn namespace(slots: u32) -> Names {
    Namespace::new(
        RequestTable::new(slots, PEERS, SHARE),
        WIDTH,
        &mut EngineBudget::new(1 << 16),
    )
    .unwrap()
}

fn wire(slot: u16, generation: u64) -> RequestId {
    RequestId::from_wire(u64::from(slot) << 48 | generation)
}

fn record(operation: Operation, wire: RequestId) -> Tagged {
    Tagged {
        operation,
        wire: wire.wire(),
    }
}

fn row(operation: Operation, wire: RequestId, epoch: u64, expires_us: u64) -> Cached<Tagged> {
    Cached {
        epoch,
        expires_us,
        outcome: record(operation, wire),
    }
}

/// One wire slot as `Namespace::slot` decodes it, with the retained row's
/// epoch, expiry and outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Slot {
    watermark: Option<u64>,
    active: Option<RequestId>,
    cached: Option<(u64, u64, Tagged)>,
    refused: Option<u64>,
}

/// Everything the namespace shows a caller: every wire slot of every peer,
/// the table's census, each peer's census and the count of operation
/// mismatches.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    slots: Vec<Slot>,
    census: RequestCensus,
    peers: Vec<PeerCensus>,
    wrong_operation: u64,
}

fn slot(names: &Names, peer: PeerId, slot: u16) -> Slot {
    let decoded = names.slot(peer, slot).expect("a slot inside the namespace");
    Slot {
        watermark: decoded.watermark,
        active: decoded.active,
        cached: decoded
            .cached
            .map(|row| (row.epoch, row.expires_us, row.outcome)),
        refused: decoded.refused,
    }
}

fn state(names: &Names) -> State {
    State {
        slots: (0..PEERS)
            .flat_map(|peer| (0..WIDTH as u16).map(move |at| (peer, at)))
            .map(|(peer, at)| slot(names, PeerId(peer), at))
            .collect(),
        census: names.census(),
        peers: (0..PEERS)
            .map(|peer| names.table().peer_census(PeerId(peer)))
            .collect(),
        wrong_operation: names.wrong_operation(),
    }
}

#[unit_fixture]
/// Offers `wire` of `peer` to `admit` with a builder that counts its calls,
/// and returns the admission's result and the count.
fn offer(names: &mut Names, peer: PeerId, wire: RequestId) -> (Result<RequestId, Refusal>, u32) {
    let built = Cell::new(0);
    let result = names.admit(peer, wire, || {
        built.set(built.get() + 1);
        record(Operation::Get, wire)
    });
    (result, built.get())
}

/// The generation the released request held on slot 0, and its row.
const SETTLED: u64 = 3;
/// The generation the refused admission offers on slot 0.
const OFFERED: u64 = 5;

#[unit_fixture]
fn released_row() -> Cached<Tagged> {
    row(Operation::Get, wire(0, SETTLED), 7, 900)
}

#[unit_fixture]
/// A namespace over `slots` table slots in which slot 0 of `PEER` holds the
/// watermark `SETTLED` and the retained row of a released request, and binds
/// nothing.
fn with_a_released_request(slots: u32) -> Names {
    let mut names = namespace(slots);
    let id = names
        .admit(PEER, wire(0, SETTLED), || {
            record(Operation::Get, wire(0, SETTLED))
        })
        .expect("an empty namespace admits");
    names.retain(PEER, 0, id, released_row());
    assert!(names.release(id, PEER, 0), "the request releases");
    assert_eq!(
        slot(&names, PEER, 0),
        Slot {
            watermark: Some(SETTLED),
            active: None,
            cached: Some((7, 900, record(Operation::Get, wire(0, SETTLED)))),
            refused: None,
        },
        "premise: the slot holds a watermark and a retained row and binds nothing"
    );
    names
}

fn admitted(names: &mut Names, peer: PeerId, wire: RequestId) -> RequestId {
    names
        .admit(peer, wire, || record(Operation::Put, wire))
        .expect("the filling request is admitted")
}

#[unit_fixture]
/// `with_a_released_request` whose peer then holds its whole share on wire
/// slots 1 and 2, with room left in the table.
fn peer_share_full() -> Names {
    let mut names = with_a_released_request(4);
    admitted(&mut names, PEER, wire(1, 1));
    admitted(&mut names, PEER, wire(2, 1));
    assert_eq!(names.table().room(PEER), Err(RequestPressure::Peer));
    assert_eq!(names.table().room(OTHER), Ok(()));
    names
}

#[unit_fixture]
/// `with_a_released_request` over three table slots, all live: the other
/// peer holds two and `PEER` one, below its share.
fn table_full() -> Names {
    let mut names = with_a_released_request(3);
    admitted(&mut names, OTHER, wire(0, 1));
    admitted(&mut names, OTHER, wire(1, 1));
    admitted(&mut names, PEER, wire(1, 1));
    assert_eq!(names.table().room(PEER), Err(RequestPressure::Table));
    names
}

#[test]
fn an_admission_refused_for_a_full_peer_share_leaves_the_slot_and_census_as_they_were() {
    let mut names = peer_share_full();
    let before = state(&names);
    let (result, built) = offer(&mut names, PEER, wire(0, OFFERED));
    assert_eq!(result, Err(Refusal::Pressure(RequestPressure::Peer)));
    assert_eq!(built, 0, "a refusal leaves `build` uncalled");
    assert_eq!(
        state(&names),
        before,
        "a refusal for a full peer share leaves namespace state unchanged"
    );
}

#[test]
fn an_admission_refused_for_a_full_table_leaves_the_slot_and_census_as_they_were() {
    let mut names = table_full();
    let before = state(&names);
    let (result, built) = offer(&mut names, PEER, wire(0, OFFERED));
    assert_eq!(result, Err(Refusal::Pressure(RequestPressure::Table)));
    assert_eq!(built, 0, "a refusal leaves `build` uncalled");
    assert_eq!(
        state(&names),
        before,
        "a refusal for a full table leaves namespace state unchanged"
    );
}

/// The caller of a pressure-refused admission settles the refused identity
/// with a refusal row. Because the refusal changed nothing, the generation
/// is still fresh: it becomes the watermark, the row becomes the retained
/// row, and the same identity then routes `Same` with that row.
#[test]
fn a_pressure_refused_identity_settles_to_the_watermark_and_routes_same_with_its_row() {
    for mut names in [peer_share_full(), table_full()] {
        let identity = wire(0, OFFERED);
        let (result, _) = offer(&mut names, PEER, identity);
        assert!(matches!(result, Err(Refusal::Pressure(_))), "{result:?}");
        assert!(
            matches!(names.route(PEER, identity, Operation::Get), Route::Fresh),
            "the refused identity is still fresh"
        );
        let refusal = row(Operation::Get, identity, 7, 1_200);
        names.settle(PEER, identity, Some(refusal));
        assert_eq!(
            slot(&names, PEER, 0),
            Slot {
                watermark: Some(OFFERED),
                active: None,
                cached: Some((7, 1_200, record(Operation::Get, identity))),
                refused: None,
            },
            "the settled generation is the watermark and its row the retained row"
        );
        let route = match names.route(PEER, identity, Operation::Get) {
            Route::Same { active, cached } => Some((
                active,
                cached.map(|row| (row.epoch, row.expires_us, row.outcome)),
            )),
            _ => None,
        };
        assert_eq!(
            route,
            Some((None, Some((7, 1_200, record(Operation::Get, identity))))),
            "the settled identity routes `Same` with its row"
        );
    }
}

/// The refusals that precede the room check, each compared with the state
/// before it: outside the peers, outside the width, a bound slot, a
/// generation at and below the watermark, and the last generation.
#[test]
fn the_refusals_before_the_room_check_leave_namespace_state_unchanged() {
    let mut names = peer_share_full();
    let offers = [
        (PeerId(PEERS), wire(0, OFFERED), Refusal::Outside),
        (PEER, wire(WIDTH as u16, OFFERED), Refusal::Outside),
        (PEER, wire(1, 2), Refusal::Busy),
        (PEER, wire(0, SETTLED), Refusal::Stale),
        (PEER, wire(0, SETTLED - 1), Refusal::Stale),
        (PEER, wire(0, GENERATION_LIMIT), Refusal::Exhausted),
        (OTHER, wire(3, GENERATION_LIMIT), Refusal::Exhausted),
    ];
    for (peer, identity, refusal) in offers {
        let before = state(&names);
        let (result, built) = offer(&mut names, peer, identity);
        assert_eq!(result, Err(refusal), "{peer:?} {identity:?}");
        assert_eq!(built, 0, "{refusal:?} leaves `build` uncalled");
        assert_eq!(state(&names), before, "{refusal:?} leaves state unchanged");
    }
}

/// The sibling without the fault: the same slot with room in the peer's
/// share and the table. The admission succeeds, calls `build` exactly once,
/// raises the watermark, binds the handle and clears the retained row.
#[test]
fn an_admission_with_room_builds_once_and_binds_the_slot() {
    let mut names = with_a_released_request(4);
    admitted(&mut names, PEER, wire(1, 1));
    let before = state(&names);
    let (result, built) = offer(&mut names, PEER, wire(0, OFFERED));
    let id = result.expect("the peer and the table have room");
    assert_eq!(built, 1, "success calls `build` exactly once");
    assert_eq!(
        slot(&names, PEER, 0),
        Slot {
            watermark: Some(OFFERED),
            active: Some(id),
            cached: None,
            refused: None,
        }
    );
    assert_eq!(names.census().live(), before.census.live() + 1);
    assert_eq!(
        names.table().peer_census(PEER),
        PeerCensus {
            active: SHARE,
            draining: 0
        }
    );
}
