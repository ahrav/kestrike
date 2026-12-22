//! Every frame of the window is handled at its own cursor in receive order, so
//! authentication, session admission, request state, lookup, read start and refusal complete for one
//! frame before the next begins.
//!
//! Each test injects the GETs of one receive burst into an owner whose storage admits a window of eight
//! keys, polls the owner, and reads what the window left: the windows the owner prepared, the lookups
//! that reached their pin, the read commands the device accepted, and the ERROR frames the peer was
//! sent. The frames of a window differ, so the effects tell the order they were handled in.
//! `window_tests::a_refusal_lands_before_a_fresh_sequence_duplicate_in_the_same_window` holds the
//! miss-then-hit order of one request.
//!
//! A test copies what it reads out of the scene and asserts once the scene is gone, so a failed
//! assertion unwinds with no owner, link or device alive.

use crate::storage::owner_fixture::storage_windowed;

use super::frame::Status;
use super::owner::{OwnerConfig, Windows};
use super::owner_tests::PRINCIPALS;
use super::put_tests::{Scene, request, scene_over};
use super::window_tests::{config, errors, hit_charge, submitted, windows};

/// The resident key's name and a name no object is published under.
const RESIDENT: u8 = 1;
const ABSENT: u8 = 9;

/// What one receive burst left behind.
#[derive(Debug, PartialEq, Eq)]
struct Effects {
    /// The windows the owner prepared and the GETs they held.
    windows: Windows,
    /// Lookups that reached their pin.
    lookups: u64,
    /// Read commands the device accepted.
    reads: usize,
    /// The ERRORs sent to peer 0, by request, in sending order.
    errors: Vec<(u64, Status)>,
}

#[unit_fixture]
/// Injects GETs of `gets`, each a request and a key name, from peer 0 into one receive burst of an
/// owner configured by `config` over a storage whose index admits a window of eight keys, polls the
/// owner four times, and returns the burst's effects.
fn burst(config: OwnerConfig, gets: &[(u64, u8)]) -> Effects {
    let mut effects = None;
    scene_over(
        storage_windowed(8, 8),
        config,
        &PRINCIPALS,
        |mut scene: Scene<'_, '_>| {
            let reads = submitted(&scene.control);
            let lookups = scene.owner.lookups();
            for &(request, name) in gets {
                let get = scene.get(0, request, name);
                scene.inject(0, &get);
            }
            scene.polls(4);
            effects = Some(Effects {
                windows: scene.owner.windows(),
                lookups: scene.owner.lookups() - lookups,
                reads: submitted(&scene.control) - reads,
                errors: errors(&scene.sent(0)),
            });
        },
    );
    effects.expect("the scene ran its body")
}

/// Two GETs of the resident key on one wire slot, with generations 1 and 2: the first frame binds the
/// slot and starts its read before the second is looked at, so the second finds the slot busy and is
/// refused `RequestPressure` with no lookup of its own. Handled in the other order, generation 2 would be
/// admitted and generation 1 dropped as older, with no ERROR.
#[test]
fn the_earlier_generation_on_a_slot_is_admitted_before_the_later_one_is_looked_at() {
    let (earlier, later) = (request(0, 1), request(0, 2));
    let effects = burst(config(8), &[(earlier, RESIDENT), (later, RESIDENT)]);

    assert_eq!(
        effects,
        Effects {
            windows: windows(1, 2),
            lookups: 1,
            reads: 1,
            errors: vec![(later, Status::RequestPressure)],
        }
    );
}

/// Three GETs of one peer that are each refused draw their ERRORs in receive order, each after its own
/// lookup. The GETs arrive on wire slots 2, 0 and 1, so receive order differs from the order of their wire
/// slots and of their request ids.
#[test]
fn three_refused_gets_draw_their_errors_in_receive_order() {
    let gets = [2, 0, 1].map(|slot| (request(slot, 1), ABSENT));
    let effects = burst(config(8), &gets);

    assert_eq!(
        effects,
        Effects {
            windows: windows(1, 3),
            lookups: 3,
            reads: 0,
            errors: gets.map(|(request, _)| (request, Status::Missing)).to_vec(),
        }
    );
}

/// Each GET of a window spends its own allowance: with `lookup_work` at exactly one hit's charge, a
/// miss followed by two hits in one window ends `Missing` and funds both hits, each of which looks its key
/// up and starts its read.
#[test]
fn each_get_of_a_window_spends_its_own_allowance() {
    let config = OwnerConfig {
        lookup_work: hit_charge(),
        ..config(8)
    };
    let miss = request(0, 1);
    let effects = burst(
        config,
        &[
            (miss, ABSENT),
            (request(1, 1), RESIDENT),
            (request(2, 1), RESIDENT),
        ],
    );

    assert_eq!(
        effects,
        Effects {
            windows: windows(1, 3),
            lookups: 3,
            reads: 2,
            errors: vec![(miss, Status::Missing)],
        }
    );
}
