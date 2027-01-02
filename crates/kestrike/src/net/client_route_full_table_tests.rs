//! A full table refuses the frames of every shard outside it;
//! `ShardRoutes::refused` counts those frames.
//!
//! The scenario fills a `ShardRoutes` table of capacity 2 with the READYs of two shards, then sends it three
//! frames for a third shard: a READY (`ready`), a response (`admit`) and an ownership reply that names its
//! responder (`reply`). It checks each frame's result right after the frame: the frame is refused, the third
//! shard has no route and no slot, the table still holds 2 routes and `refused()` rose by one. A later READY of
//! a higher tenure for a held shard still raises that shard's route. The control sends the same frames to a
//! table of capacity 3, which is not full: it gives the third shard a route and refuses nothing.
//!
//! A place held ahead of its frames (`ShardRoutes::hold`) counts against the capacity from the claim. On a table
//! of capacity 2 with shard 7 held, shard 11 takes the spare place and every frame of shard 12 is refused and
//! counted, whichever call brings it; a frame of shard 7 then finds the held place, which counts once. The same
//! frames on a table of capacity 2 with nothing held give both places to shards 11 and 12 and refuse shard 7.

use super::client::route::tests::{SESSION, table, tenure};
use super::client::route::{Receiver, ShardRoutes};
use super::ownership::{OwnershipBody, Shard, Tenure, Validity, Volume, VolumeState};
use crate::failover::route::{FrameKind, HighWater, HolderFrame};

fn shard(n: u32) -> Shard {
    Shard::new(n).expect("a shard")
}

/// A serving ownership reply for `shard` in which the host of `tenure` names itself as the responder.
pub(super) fn serving_reply(shard: Shard, tenure: Tenure) -> OwnershipBody<'static> {
    OwnershipBody {
        shard,
        volume: Some(Volume {
            name: "vol-0123456789abcdef0",
            state: VolumeState::Active,
        }),
        tenure: Some(tenure),
        report_age_us: 0,
        responder: Some(tenure.host),
        validity: Validity::new(Validity::REPORT | Validity::SERVING | Validity::LIVE)
            .expect("a validity"),
    }
}

/// A table of `capacity` routes that holds the routes of shards 3 and 4, each bound by a READY.
fn table_holding_two(capacity: u32) -> ShardRoutes {
    let routes = table(capacity);
    assert!(
        routes.ready(shard(3), tenure(1, 1, 1), Some(SESSION)),
        "the first shard's READY binds"
    );
    assert!(
        routes.ready(shard(4), tenure(1, 1, 2), Some(SESSION)),
        "the second shard's READY binds"
    );
    assert_eq!(
        (routes.held(), routes.capacity(), routes.refused()),
        (2, capacity as usize, 0),
        "the table holds two routes and has refused nothing"
    );
    routes
}

/// What the table says of the third shard and of itself: the shard's route, its slot, the routes held and the
/// frames refused.
fn standing(routes: &ShardRoutes, third: Shard) -> (Option<HighWater>, Option<usize>, usize, u64) {
    (
        routes.route(third),
        routes.slot(third),
        routes.held(),
        routes.refused(),
    )
}

/// A table of capacity 2 that holds two shards refuses a READY, a response and an ownership reply for a third
/// shard, gives that shard no route and no slot, and counts each refused frame. A table that admitted an
/// n + 1st shard would bind the READY: `ready` would return true and the shard would have a route.
#[test]
fn a_full_table_refuses_every_frame_of_a_shard_outside_it() {
    let routes = table_holding_two(2);
    let (third, at) = (shard(5), tenure(1, 1, 3));

    let bound = routes.ready(third, at, Some(SESSION));
    assert!(
        !bound,
        "the full table refuses the READY of a shard outside it"
    );
    assert_eq!(
        standing(&routes, third),
        (None, None, 2, 1),
        "after the refused READY the shard has no route and no slot, the table holds 2 routes and \
         refused() counts the frame"
    );

    let admitted = routes.admit(third, at, || Some(SESSION));
    assert!(
        !admitted,
        "the full table refuses the response of a shard outside it"
    );
    assert_eq!(
        standing(&routes, third),
        (None, None, 2, 2),
        "after the refused response the shard has no route and no slot, the table holds 2 routes and \
         refused() counts the frame"
    );

    let merged = routes.reply(&serving_reply(third, at), Receiver::Unbound);
    assert_eq!(
        merged, None,
        "the full table refuses the ownership reply of a shard outside it"
    );
    assert_eq!(
        standing(&routes, third),
        (None, None, 2, 3),
        "after the refused reply the shard has no route and no slot, the table holds 2 routes and \
         refused() counts the frame"
    );

    let higher = tenure(1, 2, 1);
    assert!(
        routes.ready(shard(3), higher, Some(SESSION)),
        "a held shard's later READY still merges"
    );
    assert_eq!(
        routes.route(shard(3)),
        Some(HighWater::Bound(higher)),
        "the higher tenure raised the held shard's route"
    );
    assert_eq!(
        (routes.held(), routes.refused()),
        (2, 3),
        "a frame of a held shard is not refused"
    );
}

/// The control: the same three frames reach a table of capacity 3 that holds two shards. The table is not
/// full, so the READY binds the third shard's route, the response is admitted, the reply merges, and
/// `refused()` stays 0.
#[test]
fn a_table_with_room_gives_the_third_shard_a_route() {
    let routes = table_holding_two(3);
    let (third, at) = (shard(5), tenure(1, 1, 3));

    assert!(
        routes.ready(third, at, Some(SESSION)),
        "the READY binds the third shard"
    );
    let (route, slot, held, refused) = standing(&routes, third);
    assert_eq!(
        route,
        Some(HighWater::Bound(at)),
        "the third shard has its route"
    );
    assert!(slot.is_some(), "the third shard has a slot");
    assert_eq!(
        (held, refused),
        (3, 0),
        "the table holds 3 routes and refused nothing"
    );

    assert!(
        routes.admit(third, at, || Some(SESSION)),
        "the response is admitted"
    );
    let merged = routes.reply(&serving_reply(third, at), Receiver::Unbound);
    assert!(
        merged.is_some(),
        "the reply is merged, not refused: {merged:?}"
    );
    assert_eq!(
        standing(&routes, third),
        (Some(HighWater::Bound(at)), slot, 3, 0),
        "the route stands and nothing was refused"
    );
}

/// What a table made of the frames of [`arrive`], in arrival order.
#[derive(Debug, PartialEq, Eq)]
struct Arrived {
    /// What the unbound HOLDER of shard 11 merged as.
    spare: Option<bool>,
    /// For each frame of shard 12, whether the table took it and the frames refused so far: its READY, its
    /// response, its HOLDER at an unbound receiver, at a bound one and at the newest one, and a frame of no session.
    third: [(bool, u64); 6],
    /// What the unbound HOLDER of shard 7 merged as, and whether shard 7's READY bound.
    declared: (Option<bool>, bool),
    /// The places given out and the frames refused at the end.
    table: (usize, u64),
}

/// Sends `routes` the frames of three shards: an unbound HOLDER of shard 11; six frames of shard 12, one by each
/// call a shard's first frame can arrive through; then an unbound HOLDER of shard 7 and its READY.
fn arrive(routes: &ShardRoutes) -> Arrived {
    let (declared, spare, third) = (shard(7), shard(11), shard(12));
    let (own, other, last) = (tenure(1, 1, 1), tenure(1, 1, 2), tenure(1, 1, 3));
    let first = routes.reply(&serving_reply(spare, other), Receiver::Unbound);
    let holder = serving_reply(third, last);
    let ready = HolderFrame {
        tenure: last,
        kind: FrameKind::Ready,
    };
    let frames: [&dyn Fn() -> bool; 6] = [
        &|| routes.ready(third, last, Some(SESSION)),
        &|| routes.admit(third, last, || Some(SESSION)),
        &|| routes.reply(&holder, Receiver::Unbound).is_some(),
        &|| routes.reply(&holder, Receiver::Bound(last)).is_some(),
        &|| (routes.reply(&holder, Receiver::Newest(last, SESSION))).is_some(),
        &|| routes.observe(third, ready).is_some(),
    ];
    let third = frames.map(|frame| (frame(), routes.refused()));
    let merged = routes.reply(&serving_reply(declared, own), Receiver::Unbound);
    let bound = routes.ready(declared, own, Some(SESSION));
    Arrived {
        spare: first,
        third,
        declared: (merged, bound),
        table: (routes.held(), routes.refused()),
    }
}

/// A place held ahead of its frames keeps its shard a route. On a table of capacity 2, shard 7 is held: the place
/// counts from the claim and once, and until a frame reaches it the shard reads as one with no route, bound to no
/// tenure at its slot. Shard 11's HOLDER takes the spare place. Each of shard 12's six frames is refused and counted,
/// so a hold that a READY alone honoured, or an unbound HOLDER alone, would let one of the others in. Shard 7's
/// HOLDER then merges as a candidate and its READY binds, and the table still counts two places, where a first route
/// counted again in its held place would read three. The control: with nothing held, a HOLDER that names no tenure
/// leaves no route and takes no place, the same frames give shards 11 and 12 the two places, and shard 7's HOLDER and
/// READY are refused.
///
/// The hold marks its shard as a declared one and no frame does: the table reads shard 7 as declared from the claim
/// on, ahead of its first route and behind it, and reads shard 11, whose route a frame gave its place, and shard 12,
/// which has none, as undeclared, also behind the hold that the full table refused shard 12. A hold of a shard that
/// a frame gave its place marks that place and leaves its route. A table that marks each place it gives reads shard
/// 11 as declared behind its HOLDER, and one that marks at the claim alone reads it as undeclared behind its hold.
#[test]
fn a_place_held_ahead_of_its_frames_is_kept_for_its_shard_and_counted_once() {
    let (declared, own) = (shard(7), tenure(1, 1, 1));
    let routes = table(2);
    assert!(routes.hold([declared]), "a table with room holds the place");
    assert!(
        routes.hold([declared]),
        "a second hold finds the place held"
    );
    assert_eq!(
        (routes.held(), routes.refused()),
        (1, 0),
        "the held place counts once, from the claim"
    );
    assert_eq!(routes.route(declared), None, "a held place holds no route");
    assert!(routes.declares(declared), "the hold marks its shard");
    assert!(!routes.binds(declared, own), "a held place binds no tenure");
    let at = routes.slot(declared).expect("the held place has its slot");
    assert!(
        !routes.bound_at(at, declared, own),
        "a held place is bound to no tenure at its slot"
    );

    let refused = [1, 2, 3, 4, 5, 6].map(|count| (false, count));
    assert_eq!(
        arrive(&routes),
        Arrived {
            spare: Some(true),
            third: refused,
            declared: (Some(true), true),
            table: (2, 6),
        },
        "over a held place"
    );
    assert_eq!(routes.route(declared), Some(HighWater::Bound(own)));
    assert!(
        routes.bound_at(at, declared, own),
        "the slot the hold gave is the shard's slot once its READY bound"
    );
    assert_eq!(routes.route(shard(12)), None);
    assert!(
        !routes.hold([shard(12)]),
        "a full table holds no place for a further shard"
    );
    assert_eq!(
        (routes.held(), routes.refused()),
        (2, 6),
        "a refused hold changes nothing and is no refused frame"
    );
    let marked = [7, 11, 12].map(|number| routes.declares(shard(number)));
    assert_eq!(
        marked,
        [true, false, false],
        "the marks of the held shard, of the one a frame placed and of the one with no place"
    );

    let unheld = table(2);
    // A frame that leaves no route claims nothing: a HOLDER that names no tenure reaches a vacant place and the
    // table counts no place for its shard.
    let unnamed = OwnershipBody {
        tenure: None,
        ..serving_reply(declared, own)
    };
    assert_eq!(unheld.reply(&unnamed, Receiver::Unbound), Some(false));
    assert_eq!(
        standing(&unheld, declared),
        (None, None, 0, 0),
        "a frame that left no route took a place"
    );
    assert_eq!(
        arrive(&unheld),
        Arrived {
            spare: Some(true),
            third: [true, true, true, true, true, true].map(|taken| (taken, 0)),
            declared: (None, false),
            table: (2, 2),
        },
        "with nothing held"
    );
    assert_eq!(unheld.route(declared), None);
    // A later build that declares a shard a frame placed: the hold finds the place, marks it and leaves its route.
    let placed = unheld.route(shard(11));
    assert!(!unheld.declares(shard(11)), "a frame marked its place");
    assert!(unheld.hold([shard(11)]), "a placed shard has its place");
    assert_eq!(
        (
            unheld.declares(shard(11)),
            unheld.route(shard(11)),
            unheld.held()
        ),
        (true, placed, 2),
        "the mark, the route and the places behind the hold of a placed shard"
    );
}
