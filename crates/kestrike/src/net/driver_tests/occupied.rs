//! The driver's set of occupied entries: what its build charges for it, and the entries a turn's passes read through it.

use crate::net::OwnerConfig;
use crate::net::driver::{DriverConfig, OperationId, Outcome, Request, Taken, take_read};
use crate::net::frame::Kind;
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::link::Faults;
use crate::net::owner_tests::{OWNER, key};
use crate::net::put::PutConfig;
use crate::net::serve::ServeConfig;
use crate::net::session::Caps;
use crate::storage::EngineBudget;
use crate::storage::owner_fixture::Shape;

use super::sessions::put_of;
use super::{Limits, Plant, SIZES, Scene, Sizes, config, plant, refusal, scene_sized, slot_zero};

/// The index of sent pending invalidates uses 256 buckets at 191, 192, and 193 entries. The 193rd entry starts a new group of 64, so the build charges two `u64` words in addition to the per-entry cost.
#[test]
fn the_build_charges_two_words_of_its_sets_of_entries_for_each_64_entries() {
    let charged = |entries| {
        let mut budget = EngineBudget::new(1 << 24);
        let sized = DriverConfig {
            entries,
            ..config()
        };
        assert_eq!(refusal(sized, &mut budget), None, "the build fits");
        budget.used()
    };
    let (below, full, above) = (charged(191), charged(192), charged(193));
    assert_eq!(above - full, full - below + 2 * size_of::<u64>());
}

/// A PASS READS THE OPERATIONS THE TABLE HOLDS, over a table whose high-water mark stands far above its operations. A table of 64 entries takes 40 gets at once behind an owner that takes no turn, one in each of its first 40 entries, and a turn reads the 40 in order, twice: in its step pass and for its returned time. All but the gets of entries 5, 17 and 38 are then cancelled, taken and retired, so the mark stands at 40 over three operations. One more get takes the entry freed last, entry 3, the last of the four gets the engine held: it is the newest operation and stands in the lowest entry. The next turn reads those four in each of the two passes, from the lowest entry up, and no other entry. A pass that walks to the mark reads 40 entries, a pass that takes the operations in the order of their submits reads entry 3 last, and a removal that leaves its entry in the set reads the entry of a retired get.
///
/// With the owner still silent, one invalidate then takes entry 2, the entry freed last but one, and the link refuses every send toward the owner for one round. That turn's offer leaves the INVALIDATE unsent, so the turn reads the five operations three times: in its step, in the pass behind the unsent INVALIDATE, and for its returned time, each from the lowest entry up. A pass behind an unsent INVALIDATE that walks to the mark reads 40 entries there. The invalidate is cancelled and taken ahead of what follows, which leaves the four gets.
///
/// The owner then takes its turns again and the policy is shown a lost session. The turn whose poll takes the next session's activating READY reads the four entries three times: in its step, in the pass behind that READY, and for its returned time.
///
/// In a build with debug assertions each turn reads the operations once more than these counts: the turn's debug assertion on the index of sent pending invalidates counts the pending ones through the driver's walk of every operation, which the record takes like any pass.
#[test]
fn a_turn_reads_the_operations_under_a_mark_of_forty_in_entry_order_and_no_other_entry() {
    let sizes = Sizes {
        entries: 64,
        ..SIZES
    };
    scene_sized(0x4337, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        scene.silent = true;
        // A table that has held no operation takes its entries from the lowest up, so the get of number `n` stands in entry `n`.
        let gets: Vec<_> = (0..40u8)
            .map(|n| scene.submit(key(n), Request::Get, &[], 10_000_000))
            .collect();
        scene.round();
        let reads = if cfg!(debug_assertions) { 3 } else { 2 };
        let every = (0..40).collect::<Vec<u32>>().repeat(reads);
        // The record starts here.
        drop(take_read());
        scene.round();
        assert_eq!(take_read(), every, "each entry below the mark holds a get");
        let kept = [5, 17, 38];
        let mut ending: Vec<usize> = (0..40).filter(|n| !kept.contains(n)).collect();
        for n in &ending {
            assert!(scene.cancel(gets[*n]), "this call cancelled the get");
        }
        // Each cancelled get ends in a turn, and its entry is free once its terminal was taken and the engine's request retired.
        for _ in 0..64 {
            scene.round();
            ending.retain(|n| !matches!(scene.take(gets[*n]), Taken::Done(_)));
            if ending.is_empty() && scene.driver.counters().entries_in_use == 3 {
                break;
            }
        }
        assert!(ending.is_empty(), "each cancelled get ended and was taken");
        assert_eq!(scene.driver.counters().entries_in_use, 3);
        let newest = scene.submit(key(40), Request::Get, &[], 10_000_000);
        drop(take_read());
        scene.round();
        assert_eq!(take_read(), [3, 5, 17, 38].repeat(reads));
        let held = [gets[5], gets[17], gets[38], newest];
        for id in held {
            assert!(
                matches!(scene.take(id), Taken::Pending),
                "the premise: the four gets stood through the turn"
            );
        }
        // The entries freed last are those of the four gets the engine held, freed in entry order, so entry 3 went to the newest get and entry 2 takes the invalidate.
        let asked = Request::Invalidate { low: 0, high: 9 };
        let unsent = scene.submit(key(41), asked, &[], 10_000_000);
        let refused = Faults {
            would_block: 100,
            ..Default::default()
        };
        scene.net.borrow_mut().set_faults(1, refused);
        drop(take_read());
        scene.round();
        let read = take_read();
        scene.net.borrow_mut().set_faults(1, Faults::default());
        assert_eq!(
            scene.driver.admitted_us(unsent),
            None,
            "the premise: the round's offer left the INVALIDATE unsent"
        );
        assert_eq!(
            read,
            [2, 3, 5, 17, 38].repeat(reads + 1),
            "the turn of the unsent INVALIDATE reads the five operations once in each pass, the pass behind that INVALIDATE among them"
        );
        assert!(scene.cancel(unsent), "this call cancelled the invalidate");
        assert_eq!(scene.end(unsent, 1).outcome, Outcome::Cancelled);
        scene.silent = false;
        let now = scene.now();
        scene.driver.lose_session(now);
        let before = scene.driver.session_generation(0);
        let mut activating = None;
        for _ in 0..2_000 {
            drop(take_read());
            scene.round();
            if scene.driver.session_generation(0) != before {
                activating = Some(take_read());
                break;
            }
        }
        let thrice = [3, 5, 17, 38].repeat(reads + 1);
        assert_eq!(
            activating.as_deref(),
            Some(&thrice[..]),
            "the turn of the activating READY"
        );
        for id in held {
            scene.cancel(id);
            scene.end(id, 200);
        }
        scene.drain();
    });
}

const PUTS: u32 = 8;

fn eight_puts() -> Sizes {
    Sizes {
        entries: PUTS + 2,
        limits: Limits {
            metadata_cap: 64,
            body_cap: 12 * FRAGMENT_LEN,
        },
        store_body: 12 * FRAGMENT_LEN as usize,
        shape: Some(Shape {
            units: 1008,
            slots: 400,
        }),
        owner: OwnerConfig {
            caps: Caps {
                slots: 16,
                window: 4,
            },
            serve: ServeConfig {
                slots: 16,
                ..OWNER.serve
            },
            request_slots: 16,
            peer_requests: 16,
            get_reserve: 8,
            peer_get_reserve: 8,
            put: PutConfig {
                puts: PUTS,
                peer_puts: PUTS,
                run_waiters: PUTS,
                ..OWNER.put
            },
            ..OWNER
        },
        ..SIZES
    }
}

fn checked() -> Vec<u32> {
    let entries = if cfg!(debug_assertions) { PUTS } else { 0 };
    (0..entries).collect()
}

fn eight_at_rest(scene: &mut Scene<'_, '_>, wait_us: u64) -> Vec<OperationId> {
    scene.open(1);
    let puts: Vec<_> = (0..PUTS as u8)
        .map(|n| {
            let (put, bytes) = put_of(1_000, u64::from(n));
            scene.submit(key(n), put, &bytes, wait_us)
        })
        .collect();
    for _ in 0..3 {
        scene.round();
    }
    scene.silent = true;
    for _ in 0..2 {
        scene.round();
    }
    for id in &puts {
        assert!(
            scene.driver.admitted_us(*id).is_some() && matches!(scene.take(*id), Taken::Pending),
            "premise: the engine holds each put and none has ended"
        );
    }
    puts
}

#[test]
fn a_turn_that_takes_no_datagram_reads_no_put_whose_reply_is_outstanding() {
    scene_sized(0x9E57, slot_zero, &[], eight_puts(), |mut scene| {
        let puts = eight_at_rest(&mut scene, 10_000_000);
        drop(take_read());
        for _ in 0..4 {
            scene.round();
        }
        assert_eq!(
            take_read(),
            checked().repeat(4),
            "four turns with no datagram"
        );
        for id in &puts {
            assert!(matches!(scene.take(*id), Taken::Pending));
        }
        scene.silent = false;
        for id in puts {
            assert_eq!(scene.end(id, 4_000).outcome, Outcome::Published);
        }
        scene.drain();
    });
}

#[test]
fn a_put_at_rest_ends_expired_in_the_first_turn_at_or_after_its_deadline() {
    for undrained in [false, true] {
        scene_sized(0x9E58, slot_zero, &[], eight_puts(), |mut scene| {
            let wait_us = 4_000;
            let puts = eight_at_rest(&mut scene, wait_us);
            let deadline_us = scene.now() - 5 * super::ROUND_US + wait_us;
            let _planted = undrained.then(|| plant(Plant::RestedUndrained));
            while scene.now() < deadline_us {
                for id in &puts {
                    assert!(matches!(scene.take(*id), Taken::Pending));
                }
                scene.round();
            }
            scene.round();
            for id in puts {
                let Taken::Done(terminal) = scene.take(id) else {
                    panic!("a put stands past its deadline, undrained: {undrained}");
                };
                assert_eq!(
                    (terminal.outcome, terminal.decided_us),
                    (Outcome::Expired, deadline_us),
                    "undrained: {undrained}"
                );
            }
        });
    }
}

#[test]
fn a_put_cancelled_at_rest_sends_its_cancel_in_the_next_two_turns() {
    scene_sized(0x9E59, slot_zero, &[], eight_puts(), |mut scene| {
        let puts = eight_at_rest(&mut scene, 10_000_000);
        let cancels = |scene: &Scene<'_, '_>| {
            let cancel = |frame: &&(u8, u64, u64, u64)| frame.0 == Kind::PutCancel as u8;
            scene.put_frames.iter().filter(cancel).count()
        };
        assert_eq!(cancels(&scene), 0, "premise: no cancel has left");
        assert!(scene.cancel(puts[3]), "this call cancelled the put");
        drop(take_read());
        scene.round();
        let read = [vec![3], checked(), vec![3]].concat();
        assert_eq!(take_read(), read, "the cancelled put alone");
        scene.round();
        assert_eq!(
            cancels(&scene),
            1,
            "the put's PUT CANCEL stands on the link"
        );
    });
}

#[test]
fn a_replaced_session_ends_each_put_at_rest_unknown_in_the_turn_of_its_ready() {
    scene_sized(0x9E5A, slot_zero, &[], eight_puts(), |mut scene| {
        let puts = eight_at_rest(&mut scene, 10_000_000);
        scene.silent = false;
        let now = scene.now();
        scene.driver.lose_session(now);
        let before = scene.driver.session_generation(0);
        for _ in 0..2_000 {
            if scene.driver.session_generation(0) != before {
                break;
            }
            scene.round();
        }
        assert_ne!(scene.driver.session_generation(0), before, "premise");
        let decided = scene.now() - super::ROUND_US;
        for id in puts {
            let Taken::Done(terminal) = scene.take(id) else {
                panic!("a put of the replaced session stands behind the turn of its READY");
            };
            assert_eq!(
                (terminal.outcome, terminal.decided_us),
                (Outcome::Unknown, decided)
            );
        }
    });
}

fn name(n: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key[31] = 0x52;
    key
}

#[test]
fn a_put_that_waits_for_the_one_source_slot_is_supplied_while_later_puts_ask_for_it() {
    let sizes = Sizes {
        sources: Some(1),
        ..eight_puts()
    };
    scene_sized(0x9E5B, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let small = |scene: &mut Scene<'_, '_>, n: u32| {
            let (put, bytes) = put_of(1_000, u64::from(n));
            scene.submit(name(n), put, &bytes, 10_000_000)
        };
        let mut smalls: Vec<_> = (0..PUTS - 1).map(|n| small(&mut scene, n)).collect();
        let mut next = PUTS - 1;
        let (put, bytes) = put_of(11 * FRAGMENT_LEN as usize + 4, 99);
        let large = scene.submit(name(u32::MAX), put, &bytes, 10_000_000);
        let (mut published, mut ended) = (0, None);
        for round in 0..600 {
            scene.round();
            for at in 0..smalls.len() {
                if let Taken::Done(terminal) = scene.take(smalls[at]) {
                    assert_eq!(terminal.outcome, Outcome::Published);
                    published += 1;
                    smalls[at] = small(&mut scene, next);
                    next += 1;
                }
            }
            if let Taken::Done(terminal) = scene.take(large) {
                assert_eq!(terminal.outcome, Outcome::Published);
                ended = Some((round, published));
            }
        }
        assert!(
            ended.is_some(),
            "the put of twelve fragments stands behind 600 rounds in which {published} puts of one fragment published"
        );
        assert!(
            ended.is_some_and(|(_, before)| published >= before + 100),
            "premise: puts of one fragment asked for the slot throughout, and {published} published, {ended:?} at the large put's end"
        );
    });
}
