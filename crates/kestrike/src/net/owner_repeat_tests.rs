//! The owner answers a wire INVALIDATE on receipt when an acknowledged coverage write from the same tenure covers
//! its entry. For a held INVALIDATE, the owner replies when it receives acknowledgment of a page write covering the
//! entry.

use super::frame::Kind;
use super::owner::INVALIDATIONS;
use super::owner_drain_tests::{
    Plant, commits, fenced, invalidated_toward, wire_invalidate_over, with_plant,
};
use super::owner_tests::{PRINCIPALS, key, wide_key};
use super::put_tests::{fenced_coverage, request, scene, versions};
use crate::storage::page_coverage::{Cover, ENTRY_LEN, Progress, page_len, page_of};
use crate::storage::store::sim::Arm;
use crate::storage::store_tests::{record, seeded_under};
use crate::storage::{CacheVersion, WorkBudget};

/// The owner replies on receipt using the repeat's request ID.
#[test]
fn a_repeat_of_an_acknowledged_invalidate_is_answered_with_no_page_write() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        let first = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(invalidated_toward(&mut scene, 1), [first.request]);
        let before = commits(&store, 1);
        let repeat = wire_invalidate_over(&mut scene, 1, 3, 1, (3, 5));
        assert_ne!(repeat.request, first.request);
        assert_eq!(invalidated_toward(&mut scene, 1), [repeat.request]);
        assert_eq!(scene.owner.held_invalidations(), 0);
        assert!(!scene.owner.cover_waits());
        let mut later = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut later, 0)
            .unwrap();
        assert_eq!((later, commits(&store, 1)), (Vec::new(), before));
    });
}

/// The predecessor's page write committed the entry over `[3, 5]`, and the owner's fence write committed that
/// page under the owner's session. That commit lets the owner acknowledge the `[3, 5]` resend on receipt. The
/// owner holds the wider `[3, 6]` until its own page write commits it.
#[test]
fn a_successor_answers_a_resend_of_an_entry_its_fence_write_committed_with_no_page_write() {
    let earlier = crate::storage::next_session();
    scene(&PRINCIPALS, |mut scene| {
        let store = seeded_under(scene.owner.tenure());
        assert_eq!(earlier.generation(), scene.owner.tenure().generation());
        assert!(
            earlier.get() < scene.owner.tenure().get(),
            "premise: the scene's tenure follows the earlier session"
        );
        let (mut predecessor, mut lane) = fenced_coverage(&store, &earlier);
        assert_eq!(
            predecessor.cover_page(&mut lane, &[(key(1), versions(3, 5))]),
            Ok(Progress::Done)
        );
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let before = commits(&store, 1);
        let resend = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        assert_eq!(invalidated_toward(&mut scene, 1), [resend.request]);
        assert_eq!(scene.owner.held_invalidations(), 0);
        let wider = wire_invalidate_over(&mut scene, 1, 3, 1, (3, 6));
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        assert_eq!(scene.owner.held_invalidations(), 1);
        assert_eq!(commits(&store, 1), before);
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(acknowledged, [(key(1), versions(3, 6))]);
        assert_eq!(commits(&store, 1), before + 1);
        assert_eq!(invalidated_toward(&mut scene, 1), [wider.request]);
    });
}

/// The owner holds the other peer's frame over `asked`, the held entry's interval or one inside it, while the held
/// entry awaits an acknowledged commit, whether the timed-out write committed or not, and answers both peers once a
/// later page write is acknowledged.
fn a_frame_with_no_acknowledged_commit_waits(asked: (u64, u64)) {
    for commit in [false, true] {
        scene(&PRINCIPALS, |mut scene| {
            let (store, mut client) = fenced(&mut scene);
            let before = commits(&store, 1);
            let first = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
            store.schedule(Arm::Timeout { commit });
            let mut acknowledged = Vec::new();
            (scene.owner)
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
            assert_eq!(commits(&store, 1), before + usize::from(commit));
            let other = wire_invalidate_over(&mut scene, 0, 2, 1, asked);
            let sent = |scene: &mut _| (invalidated_toward(scene, 0), invalidated_toward(scene, 1));
            assert_eq!(
                (
                    acknowledged.len(),
                    scene.owner.held_invalidations(),
                    sent(&mut scene)
                ),
                (0, 2, (Vec::new(), Vec::new())),
                "no INVALIDATED ahead of an acknowledged commit, commit: {commit}"
            );
            for _ in 0..3 {
                (scene.owner)
                    .cover_pending(&mut client, &mut acknowledged, 0)
                    .unwrap();
            }
            scene.turns(4);
            let mut entries = vec![(key(1), versions(3, 5))];
            entries.extend((asked != (3, 5)).then(|| (key(1), versions(asked.0, asked.1))));
            assert_eq!(acknowledged, entries);
            assert_eq!(
                sent(&mut scene),
                (vec![other.request], vec![first.request]),
                "commit: {commit}"
            );
        });
    }
}

#[test]
fn a_frame_of_an_entry_with_no_acknowledged_commit_waits_for_one() {
    a_frame_with_no_acknowledged_commit_waits((3, 5));
    a_frame_with_no_acknowledged_commit_waits((4, 4));
}

#[test]
#[should_panic(
    expected = "no INVALIDATED ahead of an acknowledged commit, commit: false\n  left: (0, 1, ([562949953421313], []))\n right: (0, 2, ([], []))"
)]
fn control_an_owner_that_answers_from_its_coverage_answers_ahead_of_the_commit() {
    with_plant(Plant::RepeatFromCoverage, || {
        a_frame_with_no_acknowledged_commit_waits((4, 4))
    });
}

/// The owner answers an interval inside the acknowledged interval of its key on receipt. It holds a wider interval
/// until the owner receives acknowledgment of a page write covering the wider interval.
#[test]
fn a_repeat_inside_the_acknowledged_interval_is_answered_and_a_wider_one_takes_a_commit() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        let _ = invalidated_toward(&mut scene, 1);
        let before = commits(&store, 1);
        let inside = wire_invalidate_over(&mut scene, 1, 3, 1, (4, 4));
        assert_eq!(invalidated_toward(&mut scene, 1), [inside.request]);
        assert_eq!(commits(&store, 1), before);
        let wider = wire_invalidate_over(&mut scene, 1, 1, 1, (3, 6));
        assert_eq!(scene.owner.held_invalidations(), 1);
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(acknowledged, [(key(1), versions(3, 6))]);
        assert_eq!(commits(&store, 1), before + 1);
        assert_eq!(invalidated_toward(&mut scene, 1), [wider.request]);
    });
}

#[test]
fn a_repeat_is_answered_at_a_full_held_list_where_a_new_entry_is_declined() {
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(409_600));
    scene(&PRINCIPALS, |mut scene| {
        let (_store, mut client) = fenced(&mut scene);
        wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        let _ = invalidated_toward(&mut scene, 1);
        for name in 100..100 + INVALIDATIONS as u16 {
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner)
                .invalidate_interval(&wide_key(name), versions(3, 5), 4, &mut budget)
                .unwrap();
        }
        assert_eq!(scene.owner.held_invalidations(), INVALIDATIONS);
        let fresh = scene.frame(1, Kind::Invalidate, request(3, 1), 9, |header| {
            header.allocation = 3;
            header.offset = 5;
        });
        scene.inject(1, &fresh);
        scene.turns(4);
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        assert_eq!(scene.owner.report().invalidations_full, 1);
        let repeat = wire_invalidate_over(&mut scene, 1, 1, 1, (3, 5));
        assert_eq!(invalidated_toward(&mut scene, 1), [repeat.request]);
        assert_eq!(scene.owner.held_invalidations(), INVALIDATIONS);
        assert_eq!(scene.owner.report().invalidations_full, 1);
    });
}

/// The store's size limit makes the tenure write key 1's page saturated. The owner then answers an INVALIDATE of
/// another key of that page on receipt, and holds an INVALIDATE of a key of another page.
#[test]
fn an_invalidate_on_a_page_the_tenure_wrote_saturated_is_answered_with_no_page_write() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        store.0.borrow_mut().limit = page_len(0);
        let pages = record().pages;
        let on = |name: &u8| page_of(&key(*name), pages) == page_of(&key(1), pages);
        let same = (2..u8::MAX).find(|name| on(name)).unwrap();
        let other = (2..u8::MAX).find(|name| !on(name)).unwrap();
        let first = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(invalidated_toward(&mut scene, 1), [first.request]);
        let known = scene
            .owner
            .coverage_mut()
            .unwrap()
            .known(page_of(&key(1), pages));
        assert!(known.unwrap().value().saturated);
        let before = commits(&store, 1);
        let unasked = wire_invalidate_over(&mut scene, 1, 3, same, (7, 9));
        assert_eq!(invalidated_toward(&mut scene, 1), [unasked.request]);
        assert_eq!(
            (scene.owner.held_invalidations(), commits(&store, 1)),
            (0, before)
        );
        wire_invalidate_over(&mut scene, 1, 1, other, (7, 9));
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        assert_eq!(scene.owner.held_invalidations(), 1);
    });
}

/// A frame whose entry another session holds becomes a held pair while the acknowledged page value blocks the
/// entry, and the acknowledged write that carries the entry answers both askers.
#[test]
fn a_frame_of_an_entry_another_session_holds_is_held_and_answered_with_it() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        let wide = wire_invalidate_over(&mut scene, 1, 2, 1, (0, 10));
        let now = scene.turn * 100;
        let write = scene.owner.cover_begin(None, now).unwrap().unwrap();
        let narrow = wire_invalidate_over(&mut scene, 1, 3, 1, (3, 5));
        let mut acknowledged = Vec::new();
        let ended = (scene.owner).cover_end(write.run(&mut client), &mut acknowledged, now);
        assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
        scene.turns(4);
        assert_eq!(acknowledged, [(key(1), versions(0, 10))]);
        assert_eq!(invalidated_toward(&mut scene, 1), [wide.request]);
        assert_eq!(scene.owner.held_invalidations(), 1);
        let before = commits(&store, 1);
        let other = wire_invalidate_over(&mut scene, 0, 2, 1, (3, 5));
        assert_eq!(
            (
                scene.owner.held_invalidations(),
                invalidated_toward(&mut scene, 0),
                commits(&store, 1)
            ),
            (2, Vec::new(), before),
            "the frame waits for the write of the held entry"
        );
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, now)
            .unwrap();
        scene.turns(4);
        assert_eq!(acknowledged, [(key(1), versions(3, 5))]);
        assert_eq!(
            (
                invalidated_toward(&mut scene, 0),
                invalidated_toward(&mut scene, 1)
            ),
            (vec![other.request], vec![narrow.request])
        );
        assert_eq!(scene.owner.held_invalidations(), 0);
    });
}

/// A store that is away. The page of key 1 holds the tenure's acknowledged value at the page cap, a new key's
/// INVALIDATE saturates the page in memory, and its saturated write ends with an unknown outcome. The owner answers
/// a repeat of an acknowledged entry of that page on receipt, and holds a frame of a key the page value lacks.
#[test]
fn a_repeat_on_a_page_saturated_in_memory_is_answered_while_the_store_is_away() {
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(4_096));
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        let pages = record().pages;
        let at = page_of(&key(1), pages);
        let mut names = (2..u8::MAX).filter(|name| page_of(&key(*name), pages) == at);
        let fits = (record().page_cap.get() as usize - page_len(0)) / ENTRY_LEN;
        let first = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(invalidated_toward(&mut scene, 1), [first.request]);
        let mut filled = 1;
        while filled < fits {
            let batch = (fits - filled).min(64);
            for name in names.by_ref().take(batch) {
                let mut budget = WorkBudget::new(1 << 12);
                (scene.owner)
                    .invalidate_interval(&key(name), versions(3, 5), 4, &mut budget)
                    .unwrap();
            }
            let mut acknowledged = Vec::new();
            (scene.owner)
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
            assert_eq!(acknowledged.len(), batch);
            filled += batch;
        }
        let before = commits(&store, 1);
        let fresh = names.next().unwrap();
        wire_invalidate_over(&mut scene, 1, 3, fresh, (3, 5));
        store.schedule(Arm::Unavailable);
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        let absent = names.next().unwrap();
        let fencing = scene.owner.coverage_mut().unwrap();
        let known = fencing.known(at).unwrap();
        assert_eq!(
            (known.value().saturated, known.value().encoded_len()),
            (false, page_len(fits)),
            "premise: the known value is the acknowledged page at its cap"
        );
        assert!(
            !fencing.admits(&key(absent), CacheVersion(9)),
            "premise: the page is saturated in memory"
        );
        assert_eq!(
            (
                acknowledged.len(),
                scene.owner.held_invalidations(),
                invalidated_toward(&mut scene, 1),
                commits(&store, 1)
            ),
            (0, 1, Vec::new(), before),
            "premise: the saturated write has no known outcome"
        );
        let repeat = wire_invalidate_over(&mut scene, 1, 1, 1, (3, 5));
        assert_eq!(invalidated_toward(&mut scene, 1), [repeat.request]);
        assert_eq!(
            (scene.owner.held_invalidations(), commits(&store, 1)),
            (1, before)
        );
        wire_invalidate_over(&mut scene, 0, 2, absent, (3, 5));
        assert!(invalidated_toward(&mut scene, 0).is_empty());
        assert_eq!(scene.owner.held_invalidations(), 2);
    });
}

thread_local! {
    /// `HELD_SCANS` counts calls to `Owner::hold_invalidation` that scan the held list on this thread.
    pub(super) static HELD_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn an_entry_that_equals_no_held_row_scans_no_held_row() {
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(409_600));
    scene(&PRINCIPALS, |mut scene| {
        let (_store, mut client) = fenced(&mut scene);
        HELD_SCANS.with(|scans| scans.set(0));
        let scans = || HELD_SCANS.with(std::cell::Cell::get);
        for name in 100..164 {
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner)
                .invalidate_interval(&wide_key(name), versions(3, 5), 4, &mut budget)
                .unwrap();
        }
        wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        assert_eq!(
            (scene.owner.held_invalidations(), scans()),
            (65, 0),
            "65 entries, each equal to no held row"
        );
        let resend = wire_invalidate_over(&mut scene, 1, 3, 1, (3, 5));
        let mut budget = WorkBudget::new(1 << 12);
        let joined =
            (scene.owner).invalidate_interval(&wide_key(100), versions(3, 5), 4, &mut budget);
        assert!(matches!(joined, Ok(None)), "{joined:?}");
        assert_eq!(
            (scene.owner.held_invalidations(), scans()),
            (65, 2),
            "a held entry joins its row"
        );
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(acknowledged.len(), 65);
        assert_eq!(invalidated_toward(&mut scene, 1), [resend.request]);
    });
}
