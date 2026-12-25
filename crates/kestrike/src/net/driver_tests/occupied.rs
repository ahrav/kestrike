//! The driver's set of occupied entries: what its build charges for it, and the entries a turn's passes read through it.

use crate::net::driver::{DriverConfig, Outcome, Request, Taken, take_read};
use crate::net::link::Faults;
use crate::net::owner_tests::key;
use crate::storage::EngineBudget;

use super::{SIZES, Sizes, config, refusal, scene_sized, slot_zero};

/// BOUNDED, for the set of occupied entries: the build charges one word for each 64 entries or part of them. Between tables of 191, 192 and 193 entries nothing of the charge moves but what one entry costs and the set's words, since the index of sent pending invalidates holds 256 buckets for each of the three, so the 193rd entry costs what the 192nd does and one word more. A build that leaves the set out of its charge charges the two entries alike.
#[test]
fn the_build_charges_a_word_of_the_occupied_set_for_each_64_entries() {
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
    assert_eq!(above - full, full - below + size_of::<u64>());
}

/// A PASS READS THE OPERATIONS THE TABLE HOLDS, over a table whose high-water mark stands far above its operations. A table of 64 entries takes 40 gets at once behind an owner that takes no turn, one in each of its first 40 entries, and a turn reads the 40 in order, twice: in its step pass and for its returned time. All but the gets of entries 5, 17 and 38 are then cancelled, taken and retired, so the mark stands at 40 over three operations. One more get takes the entry freed last, entry 3, the last of the four gets the engine held: it is the newest operation and stands in the lowest entry. The next turn reads those four in each of the two passes, from the lowest entry up, and no other entry. A pass that walks to the mark reads 40 entries, a pass that takes the operations in the order of their submits reads entry 3 last, and a removal that leaves its entry in the set reads the entry of a retired get.
///
/// With the owner still silent, one invalidate then takes entry 2, the entry freed last but one, and the link refuses every send toward the owner for one round. That turn's offer leaves the INVALIDATE unsent, so the turn reads the five operations three times: in its step, in the pass behind the unsent INVALIDATE, and for its returned time, each from the lowest entry up. A pass behind an unsent INVALIDATE that walks to the mark reads 40 entries there. The invalidate is cancelled and taken ahead of what follows, which leaves the four gets.
///
/// The owner then takes its turns again and the policy is shown a lost session. The turn whose poll takes the next session's activating READY reads the four entries four times: between the two halves of that poll, where the gets of the endpoint take the fragments a receive brought, in its step, in the pass behind that READY, and for its returned time. A turn whose poll accepts no datagram makes no pass between the halves, as the counts above hold: the owner takes no turn there.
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
        let activated = [3, 5, 17, 38].repeat(reads + 2);
        assert_eq!(
            activating.as_deref(),
            Some(&activated[..]),
            "the turn of the activating READY reads the four operations between its poll's halves, in its step, behind the READY and for its returned time"
        );
        for id in held {
            scene.cancel(id);
            scene.end(id, 200);
        }
        scene.drain();
    });
}
