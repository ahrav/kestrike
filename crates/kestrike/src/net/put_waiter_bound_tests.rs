//! The PUTs waiting for a free run never exceed `run_waiters`, also when `run_waiters` is below `puts`.
//!
//! Live PUTs, waiters included, never exceed `puts`, which the owner bounds by `request_slots - get_reserve`,
//! or the per-peer cap, and a waiter keeps its request slot and its fill record until it releases. The waiter
//! count never exceeds `run_waiters` (`W`), so the request slots, fill records and promises that waiters hold
//! are each at most `W`.
//!
//! The module documentation of `net::put` states both bounds, as its `Reserves` and `Run waiters` invariants,
//! and the documentation of `PutConfig::run_waiters` states that each waiter retains a request slot and a fill
//! record.
//!
//! The owner here has `puts` 2, `peer_puts` 1 and `run_waiters` (`W`) 1, over a fragmented volume with no free
//! run for an extent. Two peers each send a three-extent PREPARE, in separate polls and in one poll. After every
//! poll the scenario reads `put_report().run_waiters` against `W` and against `Owner::waiting_placements()`, the
//! live PUTs against `puts`, and the escrow against one waiter's promise. Exactly one PUT waits; the other ends
//! `StoragePressure`, counted in `run_wait_refused`. The last test runs the same steps with `W` equal to `puts`:
//! both PUTs wait, so the refusal comes from the cap.

use std::cell::Cell;

use super::frame::{Kind, Status};
use super::owner::OwnerConfig;
use super::owner_tests::OWNER;
use super::put::PutConfig;
use super::put_tests::{
    Scene, cancel, error, escrow, fragmentable_storage, one_extent, pin_holes, request,
    run_wait_scene, three_extents,
};

/// `OWNER` with the run-waiter cap `W` at `run_waiters`.
fn capped(run_waiters: u32) -> OwnerConfig {
    assert_eq!(
        (OWNER.put.puts, OWNER.put.peer_puts),
        (2, 1),
        "premise: the owner admits two PUTs, one for each peer"
    );
    OwnerConfig {
        put: PutConfig {
            run_waiters,
            ..OWNER.put
        },
        ..OWNER
    }
}

/// Polls until maintenance has evicted the one object the scene published, so no later poll changes the volume.
pub(super) fn settle(scene: &mut Scene<'_, '_>) {
    for _ in 0..100 {
        if scene.storage.maintain_totals().evicted == 1 {
            return;
        }
        scene.polls(1);
    }
    panic!("premise: maintenance evicts the scene's published object");
}

/// The PUTs waiting for a run after a poll, checked against the cap `cap`, the placements that wait, and `puts`.
fn waiters(scene: &Scene<'_, '_>, cap: u32, at: &str) -> u32 {
    let counted = scene.owner.put_report().run_waiters;
    assert!(
        counted <= cap,
        "waiter count never exceeds W: {at}: {counted} PUTs wait under a cap of {cap}"
    );
    assert_eq!(
        counted,
        scene.owner.waiting_placements(),
        "{at}: the count is the placements that wait"
    );
    assert!(
        scene.live() <= OWNER.put.puts,
        "live PUTs: {at}: {} live",
        scene.live()
    );
    counted
}

/// The escrow one waiting three-extent PUT holds: its promise.
fn one_promise() -> u64 {
    let charge = Cell::new(0);
    run_wait_scene(fragmentable_storage(), capped(1), |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            waiters(&scene, 1, "lone waiter"),
            1,
            "premise: a three-extent PREPARE finds no run and waits"
        );
        charge.set(escrow(&scene));
        drop(pins);
    });
    assert!(charge.get() > 0, "premise: a waiter holds a promise");
    charge.get()
}

#[test]
fn a_waiting_claim_and_a_waiting_placement_share_the_cap_of_one() {
    for claim_first in [true, false] {
        run_wait_scene(fragmentable_storage(), capped(1), |mut scene| {
            let pins = pin_holes(scene.storage, 8);
            settle(&mut scene);
            let at = request(1, 1);
            let waiting = scene.begin(1, at, 10);
            let header = if claim_first {
                scene.frame(1, Kind::PutPrepare, at, 10, one_extent(waiting, 50))
            } else {
                scene.frame(1, Kind::PutPrepare, at, 10, three_extents(waiting))
            };
            scene.inject(1, &header);
            scene.polls(1);
            assert_eq!(
                waiters(&scene, 1, "first PREPARE"),
                1,
                "claim first {claim_first}: premise: the first PREPARE finds no run and waits"
            );
            assert!(
                scene.replies(1).is_empty(),
                "claim first {claim_first}: premise: the waiter gets no reply"
            );
            let serial = scene.begin(0, at, 11);
            let before = scene.owner.put_report();
            let header = if claim_first {
                scene.frame(0, Kind::PutPrepare, at, 11, three_extents(serial))
            } else {
                scene.frame(0, Kind::PutPrepare, at, 11, one_extent(serial, 50))
            };
            scene.inject(0, &header);
            scene.polls(1);
            let errors: Vec<_> = scene.replies(0).iter().filter_map(error).collect();
            assert_eq!(
                errors,
                [Status::StoragePressure],
                "claim first {claim_first}: the PUT of the other kind finds no run beside the cap's one waiter \
                 and ends; the wrong form counts the two kinds apart"
            );
            assert_eq!(waiters(&scene, 1, "second PREPARE"), 1);
            let report = scene.owner.put_report();
            assert_eq!(
                (report.run_wait_refused, report.reserve_refused),
                (before.run_wait_refused + 1, before.reserve_refused),
                "claim first {claim_first}: the refusal is the cap's: {report:?}"
            );
            assert_eq!(scene.live(), 1, "claim first {claim_first}");
            drop(pins);
        });
    }
}

/// Peer 1's PREPARE waits; peer 0's, polls later, finds no run with the cap's one waiter present and ends
/// `StoragePressure` in its poll. Through every poll one PUT waits, holding one request slot and one promise,
/// and the waiting peer's second BEGIN is refused.
#[test]
fn a_second_put_in_a_later_poll_ends_at_a_cap_of_one_below_puts() {
    let promise = one_promise();
    run_wait_scene(fragmentable_storage(), capped(1), |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let waiter = request(1, 1);
        let waiting = scene.begin(1, waiter, 10);
        let header = scene.frame(1, Kind::PutPrepare, waiter, 10, three_extents(waiting));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            waiters(&scene, 1, "first PREPARE"),
            1,
            "premise: the first PREPARE finds no run and waits"
        );
        assert!(
            scene.replies(1).is_empty(),
            "premise: the waiter gets no reply"
        );
        assert_eq!((scene.live(), escrow(&scene)), (1, promise));

        // The per-peer cap: the waiter keeps its peer's one PUT.
        let over = scene.frame(1, Kind::PutBegin, request(2, 1), 12, |_| {});
        assert_eq!(
            error(&scene.one(1, &over)),
            Some(Status::RequestPressure),
            "per-peer cap: the waiting peer holds its one PUT"
        );
        assert_eq!(waiters(&scene, 1, "second BEGIN of the waiting peer"), 1);
        assert_eq!(scene.live(), 1);

        let at = request(1, 1);
        let serial = scene.begin(0, at, 11);
        assert_eq!(waiters(&scene, 1, "BEGIN of the second peer"), 1);
        assert_eq!(scene.live(), 2, "premise: the second peer's PUT is live");
        let before = scene.owner.put_report();
        let header = scene.frame(0, Kind::PutPrepare, at, 11, three_extents(serial));
        scene.inject(0, &header);
        scene.polls(1);
        let errors: Vec<_> = scene.replies(0).iter().filter_map(error).collect();
        assert_eq!(
            errors,
            [Status::StoragePressure],
            "waiter count never exceeds W: the second PUT finds no run beside the cap's one waiter and ends"
        );
        assert_eq!(waiters(&scene, 1, "second PREPARE"), 1);
        let report = scene.owner.put_report();
        assert_eq!(
            (report.run_wait_refused, report.reserve_refused),
            (before.run_wait_refused + 1, before.reserve_refused),
            "the refusal is the cap's: {report:?}"
        );
        assert_eq!(
            (scene.live(), escrow(&scene)),
            (1, promise),
            "one waiter holds one request slot and one promise"
        );
        for poll in 0..5 {
            scene.polls(1);
            assert_eq!(waiters(&scene, 1, "later poll"), 1, "poll {poll}");
            assert!(
                scene.replies(1).is_empty(),
                "poll {poll}: the waiter still waits"
            );
            assert_eq!((scene.live(), escrow(&scene)), (1, promise), "poll {poll}");
        }
        assert_eq!(
            scene.owner.put_report().run_wait_refused,
            before.run_wait_refused + 1,
            "the lone waiter's retries never meet the cap"
        );

        // The waiter keeps its request slot until it releases.
        let end = scene.frame(1, Kind::PutCancel, waiter, 10, cancel(waiting));
        scene.inject(1, &end);
        scene.polls(20);
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Cancelled]);
        assert_eq!(waiters(&scene, 1, "after the waiter's cancel"), 0);
        assert_eq!((scene.live(), escrow(&scene)), (0, 0));
        drop(pins);
    });
}

/// Both peers' PREPAREs arrive in one poll and both find no run: one registers as the cap's one waiter and the
/// other ends `StoragePressure` in that poll.
#[test]
fn two_puts_in_one_poll_leave_one_waiter_at_a_cap_of_one_below_puts() {
    let promise = one_promise();
    run_wait_scene(fragmentable_storage(), capped(1), |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let serials =
            [(0, 10), (1, 11)].map(|(peer, name)| (peer, name, scene.begin(peer, at, name)));
        assert_eq!(scene.live(), 2, "premise: both PUTs are live");
        let before = scene.owner.put_report();
        for (peer, name, serial) in serials {
            let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
            scene.inject(peer, &header);
        }
        scene.polls(1);
        let errors: Vec<_> = [0, 1]
            .into_iter()
            .flat_map(|peer| scene.replies(peer))
            .filter_map(|reply| error(&reply))
            .collect();
        assert_eq!(
            errors,
            [Status::StoragePressure],
            "waiter count never exceeds W: one of the two PUTs ends in the poll"
        );
        assert_eq!(waiters(&scene, 1, "both PREPAREs"), 1);
        let report = scene.owner.put_report();
        assert_eq!(
            (report.run_wait_refused, report.reserve_refused),
            (before.run_wait_refused + 1, before.reserve_refused),
            "the refusal is the cap's: {report:?}"
        );
        assert_eq!(
            (scene.live(), escrow(&scene)),
            (1, promise),
            "one waiter holds one request slot and one promise"
        );
        for poll in 0..5 {
            scene.polls(1);
            assert_eq!(waiters(&scene, 1, "later poll"), 1, "poll {poll}");
            assert_eq!((scene.live(), escrow(&scene)), (1, promise), "poll {poll}");
        }
        drop(pins);
    });
}

/// The same steps with `W` equal to `puts`: both PUTs wait and none is refused, so the refusals above come from
/// the cap below `puts`, not from the volume.
#[test]
fn with_the_cap_at_puts_both_puts_wait() {
    let promise = one_promise();
    run_wait_scene(fragmentable_storage(), capped(2), |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let serials =
            [(0, 10), (1, 11)].map(|(peer, name)| (peer, name, scene.begin(peer, at, name)));
        let before = scene.owner.put_report();
        for (peer, name, serial) in serials {
            let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
            scene.inject(peer, &header);
        }
        for poll in 0..5 {
            scene.polls(1);
            assert_eq!(waiters(&scene, 2, "cap at puts"), 2, "poll {poll}");
            assert!(
                scene.replies(0).is_empty() && scene.replies(1).is_empty(),
                "poll {poll}: neither PUT is answered"
            );
            assert_eq!(
                (scene.live(), escrow(&scene)),
                (2, 2 * promise),
                "poll {poll}"
            );
        }
        assert_eq!(
            scene.owner.put_report().run_wait_refused,
            before.run_wait_refused,
            "no PUT met the cap"
        );
        drop(pins);
    });
}
