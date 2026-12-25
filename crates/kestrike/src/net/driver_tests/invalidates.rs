//! The driver's index of its sent pending invalidates, held through the driver over the simulated link: what a deferral test reads, the order of two invalidates of one key and interval beside many pending others, the INVALIDATED that names no pending invalidate, and the build's charge.
//!
//! The burst cases each turn one driver beside one owner, as the scenes of the parent module do, with a client batch of 64, so that one turn sends a burst of 64 and one receive has room for as many INVALIDATEDs. The cases hold the offers and the acknowledgments, and not that a burst's INVALIDATEDs arrive in one receive, which the parent module's case of a batch at the inbox bound holds. The cases of a shared chain and of two chains run the parent module's own scene, and the case of the build's charge builds drivers and turns none. The index's own cases, on its chains alone, stand in its module; the cases that hold one request field, and one key and interval, at two endpoints stand among the cases for several owners.

use crate::net::driver::{DriverConfig, OperationId, Outcome, Request, Taken};
use crate::net::frame::Kind;
use crate::net::owner_tests::key;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::storage::EngineBudget;

use super::{
    Plant, SIZES, Scene, Sizes, an_invalidated_of_another_acknowledges_nothing, config, plant,
    refusal, scene_sized, slot_zero,
};

/// The interval every invalidate of these cases asks for.
const ASKED: Request = Request::Invalidate { low: 0, high: 9 };

/// A scene whose client batch and link take a burst of 64 INVALIDATEs in one turn, with a table of 80 entries.
fn burst_scene(seed: u64, body: impl FnOnce(Scene<'_, '_>)) {
    let sizes = Sizes {
        batch: 64,
        entries: 80,
        ..SIZES
    };
    scene_sized(seed, slot_zero, &[], sizes, body);
}

/// Holds every INVALIDATED back `turns` turns on the link.
fn delay_invalidated(scene: &Scene<'_, '_>, turns: u64) {
    let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Delay(turns));
    let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
    scene.net.borrow_mut().set_rules(chain);
}

/// Sixty-four invalidates of distinct keys queued between two turns, beside an owner that answers none, then eight more, one a turn. The turn behind the burst sends all 64. Its first offer makes no test, since nothing is sent yet; the test of each later one stands behind the `k` sent ahead of it in that pass, `k` from 1 to 63, so the 63 tests together may read `1 + 2 + … + 63` records, which is 2,016. Each later turn makes one test, behind every invalidate sent so far. A test that reads the table to its mark reads the table's 64 records: 63 tests, 4,032 in the pass.
fn the_deferral_tests_of_a_burst_and_of_one_more_a_turn() {
    burst_scene(0xD1F, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let mut ids: Vec<OperationId> = (1..=64)
            .map(|n| scene.submit(key(n), ASKED, &[], 400_000))
            .collect();
        let before = scene.driver.deferral_reads();
        scene.round();
        assert!(
            (ids.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
            "the burst's 64 INVALIDATEs left in one turn"
        );
        let read = scene.driver.deferral_reads() - before;
        let sent_ahead: u64 = (1..=63).sum();
        assert!(
            read <= sent_ahead,
            "a deferral test read more records than the invalidates sent and pending: {read} in the burst's pass, over {sent_ahead}"
        );
        for more in 0..8 {
            let id = scene.submit(key(65 + more), ASKED, &[], 400_000);
            let before = scene.driver.deferral_reads();
            scene.round();
            assert!(scene.driver.admitted_us(id).is_some(), "it left at once");
            let (read, sent) = (scene.driver.deferral_reads() - before, 64 + u64::from(more));
            assert!(
                read <= sent,
                "a deferral test read more records than the invalidates sent and pending: {read} over {sent}"
            );
            ids.push(id);
        }
        scene.silent = false;
        for id in ids {
            assert_eq!(scene.end(id, 400).outcome, Outcome::Acknowledged);
        }
        scene.drain();
    });
}

/// No deferral test reads more records than the invalidates sent and pending at that test: the index's chain for a waiting invalidate's key and interval holds sent pending invalidates alone.
#[test]
fn no_deferral_test_reads_more_records_than_the_invalidates_sent_and_pending() {
    the_deferral_tests_of_a_burst_and_of_one_more_a_turn();
}

/// The control: with every deferral test reading the table to its mark, the burst's pass reads 4,032 records over the 2,016 its sent invalidates allow.
#[test]
#[should_panic(
    expected = "a deferral test read more records than the invalidates sent and pending: 4032 in the burst's pass, over 2016"
)]
fn negative_control_a_deferral_test_that_reads_the_table_to_its_mark_reads_past_the_invalidates_sent()
 {
    let _planted = plant(Plant::TableRead);
    the_deferral_tests_of_a_burst_and_of_one_more_a_turn();
}

/// Requires each of `ids` to have left: an engine call sent its INVALIDATE.
fn sent(scene: &Scene<'_, '_>, ids: &[OperationId], what: &str) {
    let left = |id: &OperationId| scene.driver.admitted_us(*id).is_some();
    assert!(ids.iter().all(left), "{what}");
}

/// The later of two invalidates of one key and interval waits for the earlier's ending, beside 60 sent pending invalidates of other keys, and an INVALIDATED that names no pending invalidate is dropped and counted once. The link holds every INVALIDATED back 60 turns, so the owner has answered each sent invalidate and nothing is acknowledged while the case ends three of them itself. Keys 100 and 101 each have two invalidates: the earlier leaves with the burst and the later waits unoffered. A cancel ends key 100's earlier one, and its later one leaves in that turn and no sooner; the deadline ends key 101's earlier one, and its later one leaves in that turn. Key 102's one invalidate is cancelled with no other behind it. The 60 others stay pending through all three endings. Then the INVALIDATEDs arrive: each of the 60 acknowledges its own invalidate, and the three of the ended invalidates acknowledge nothing, two that name the key and interval of a pending invalidate under the ended one's request field and one whose key no pending invalidate has; each is counted once. The two later invalidates end `Acknowledged` by their own INVALIDATEDs.
#[test]
fn the_later_of_two_invalidates_of_one_key_and_interval_waits_for_the_earlier_s_ending_beside_many_pending_others()
 {
    burst_scene(0x1AB, |mut scene| {
        scene.open(1);
        delay_invalidated(&scene, 60);
        let others: Vec<OperationId> = (1..=60)
            .map(|n| scene.submit(key(n), ASKED, &[], 400_000))
            .collect();
        let deadline_us = scene.now() + 3_500;
        let cancelled = scene.submit(key(100), ASKED, &[], 400_000);
        let expired = scene.submit(key(101), ASKED, &[], 3_500);
        let lone = scene.submit(key(102), ASKED, &[], 400_000);
        let later = [100, 101].map(|n| scene.submit(key(n), ASKED, &[], 400_000));
        let waits = |scene: &Scene<'_, '_>| later.map(|id| scene.driver.admitted_us(id));
        scene.round();
        sent(&scene, &others, "the 60 others left with the burst");
        sent(&scene, &[cancelled, expired, lone], "each key's first left");
        for _ in 0..24 {
            scene.round();
            assert_eq!(
                waits(&scene),
                [None; 2],
                "an invalidate left while a sent one of its key and interval was pending"
            );
        }
        assert!(scene.cancel(cancelled) && scene.cancel(lone));
        let ended = scene.end(cancelled, 1);
        assert_eq!(ended.outcome, Outcome::Cancelled);
        assert_eq!(
            waits(&scene),
            [Some(ended.decided_us), None],
            "key 100's later invalidate leaves in the turn that ends the earlier, and key 101's waits on"
        );
        assert_eq!(scene.end(lone, 1).outcome, Outcome::Cancelled);
        let ended = scene.end(expired, 12);
        assert_eq!(
            (ended.outcome, ended.decided_us),
            (Outcome::Expired, deadline_us)
        );
        assert_eq!(
            waits(&scene)[1],
            Some(deadline_us),
            "key 101's later invalidate leaves in the turn of the earlier's deadline"
        );
        for id in &others {
            assert_eq!(scene.take(*id), Taken::Pending, "another key's ending");
        }
        for id in others.into_iter().chain(later) {
            let terminal = scene.end(id, 200);
            assert_eq!(
                (terminal.outcome, terminal.endpoint),
                (Outcome::Acknowledged, Some(0)),
                "an invalidate's own INVALIDATED did not acknowledge it"
            );
        }
        let late = scene.driver.counters().late_results;
        assert_eq!(
            late, 3,
            "each INVALIDATED of an ended invalidate is dropped and counted once"
        );
        scene.drain();
    });
}

/// An INVALIDATED of another key, another high bound or another low bound whose lookup reads the pending invalidate's own chain acknowledges nothing: the match compares the key and the whole interval of each record its lookup yields. In the table of six entries of the parent module's scenes, whose index has eight buckets, key 7 under versions 0 to 9, key 1 under versions 0 to 17 and key 1 under versions 8 to 9 each file in the bucket of key 1 under versions 0 to 9. The scene's one deferral test holds that premise: it reads the pending invalidate's record where the row shares its chain. A match that took the lookup's word for the key or for a bound would acknowledge the pending invalidate.
#[test]
fn an_invalidated_in_the_pending_invalidate_s_chain_under_another_key_or_interval_acknowledges_nothing()
 {
    for other in [(key(7), 0, 9), (key(1), 0, 17), (key(1), 8, 9)] {
        let read = an_invalidated_of_another_acknowledges_nothing((0, 9), other);
        assert_eq!(
            read, 1,
            "the premise: {other:?} files in the chain of key 1 under versions 0 to 9"
        );
    }
}

/// A turn's deferral test reads one chain of the index: the chain in which its waiting invalidate's key and interval file. Beside a sent pending invalidate of key 1 under versions 0 to 9, the test of an invalidate of key 2 under the same versions reads no record. Of the eight buckets that the index has for these scenes' table of six entries, the first files in bucket 2 and the second in bucket 3, each worked apart from the code, by integer arithmetic over the rule that the index states for a bucket; the three rows of the case above file in bucket 2 by the same arithmetic. A deferral test that reads every sent pending invalidate, whatever its bucket, reads the pending one's record here.
#[test]
fn a_deferral_test_reads_no_record_of_a_sent_invalidate_that_files_in_another_chain() {
    let read = an_invalidated_of_another_acknowledges_nothing((0, 9), (key(2), 0, 9));
    assert_eq!(
        read, 0,
        "a deferral test read a sent pending invalidate that files outside its waiting invalidate's chain: key 1 under versions 0 to 9, beside key 2 under them"
    );
}

/// A READY's turn fails the earlier of two invalidates of one key and interval and offers the later, beside 30 sent pending invalidates of other keys, which it fails as well. The link holds every INVALIDATED back 50 turns, so none is acknowledged when the READY that replaces the session comes. That turn ends each sent invalidate `Failed` and then offers the one that waited, which leaves under the new session in that same turn and ends `Acknowledged`. The entries of the failed invalidates then take 30 more of the same keys, which leave at once and are each acknowledged: an invalidate the READY's turn ended holds none back. An index that took an ended entry out only where a later deferral test met it would keep each of the 30 others' entries that stands outside key 100's chain, which that turn's one deferral test does not read, and the turn's own count of the invalidates sent and pending fails it.
#[test]
fn a_readys_turn_fails_the_earlier_invalidate_and_offers_the_later_beside_many_pending_others() {
    burst_scene(0x1AC, |mut scene| {
        scene.open(1);
        delay_invalidated(&scene, 50);
        let others: Vec<OperationId> = (1..=30)
            .map(|n| scene.submit(key(n), ASKED, &[], 40_000))
            .collect();
        let [replaced, waiting] = [0, 1].map(|_| scene.submit(key(100), ASKED, &[], 40_000));
        scene.round();
        sent(&scene, &others, "the 30 others left with the burst");
        let now = scene.now();
        scene.driver.lose_session(now);
        let failed = scene.end(replaced, 100);
        assert_eq!(
            (failed.outcome, scene.driver.session_generation(0)),
            (Outcome::Failed, 2),
            "the READY's turn ends the sent invalidate"
        );
        for id in others {
            let Taken::Done(terminal) = scene.take(id) else {
                panic!("the READY's turn ends every invalidate sent before it");
            };
            assert_eq!(
                (terminal.outcome, terminal.decided_us),
                (Outcome::Failed, failed.decided_us)
            );
        }
        assert_eq!(
            scene.driver.admitted_us(waiting),
            Some(failed.decided_us),
            "the invalidate that waited leaves in the READY's turn"
        );
        let again: Vec<OperationId> = (1..=30)
            .map(|n| scene.submit(key(n), ASKED, &[], 40_000))
            .collect();
        scene.round();
        sent(
            &scene,
            &again,
            "an invalidate waited behind one the READY ended",
        );
        for id in again.into_iter().chain([waiting]) {
            let terminal = scene.end(id, 200);
            assert_eq!(
                (terminal.outcome, terminal.endpoint),
                (Outcome::Acknowledged, Some(0))
            );
        }
        let late = scene.driver.counters().late_results;
        assert_eq!(
            late, 0,
            "the engine refused the replaced session's INVALIDATEDs"
        );
        scene.drain();
    });
}

/// The driver's build charges each table entry what it allocates for it, the index's link and buckets among it. A build of one entry more, compared with the thread's allocation counters over the two builds, is charged exactly the bytes it allocates more: from 5 entries to 6, which share eight buckets, and from 8 to 9, where the index takes 16 buckets for eight. The second step is charged 32 bytes more than the first, the eight further buckets of four bytes each. A build that allocated the index and charged nothing for it would be charged eight bytes short of its allocation at the first step and 40 short at the second.
#[test]
fn the_build_charges_each_entry_what_it_allocates_with_the_index_s_link_and_buckets() {
    let build = |entries: u32| {
        let mut budget = EngineBudget::new(1 << 24);
        let config = DriverConfig {
            entries,
            ..config()
        };
        let (refused, charged, allocated) =
            crate::instrument::charged(&mut budget, |budget| refusal(config, budget));
        assert_eq!(refused, None, "the build fits");
        (charged, allocated)
    };
    let step = |from: u32| {
        let ((charged, allocated), (more_charged, more_allocated)) = (build(from), build(from + 1));
        (more_charged - charged, more_allocated - allocated)
    };
    let (charged, allocated) = step(5);
    assert_eq!(charged, allocated, "the sixth entry's charge and its bytes");
    let (charged_wider, allocated_wider) = step(8);
    assert_eq!(
        charged_wider, allocated_wider,
        "the ninth entry's charge and its bytes"
    );
    assert_eq!(
        charged_wider - charged,
        32,
        "eight more buckets of four bytes each"
    );
}
