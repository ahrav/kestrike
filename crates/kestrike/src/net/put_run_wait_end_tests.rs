//! A PUT that ends while it waits for a free run leaves the owner's run-waiter count, so the next waiter is
//! admitted at the cap.
//!
//! An owner under `PutConfig::run_waiters = 1` runs over a fragmented volume, where a three-extent PREPARE
//! finds no free run. The PREPARE's poll raises `Owner::put_report().run_waiters` to 1 and `run_waits` by one,
//! and each later poll adds one to `run_waits` and none to `place_waits`. The waiter then ends while it still
//! waits, in one scene by a PUT CANCEL and in the other by its deadline. After the end the count is 0 and no
//! placement waits. A second PUT that then begins to wait is admitted as the one waiter: `run_waiters` is 1,
//! `run_wait_refused` and `failed_other` stand, and it receives no PUT ERROR.
//!
//! Two tests per exit read the same scene. The first keeps `run_wait_scene`'s audit, which compares the count
//! with the owner's waiting placements after every turn, and judges the count after the end. The second runs
//! without that audit and judges only what the count's fall is for: the next waiter is admitted at the cap. A
//! count that stayed at 1 would end that PUT `StoragePressure` in the turn it begins to wait.

use super::frame::{Header, Kind, Status};
use super::owner::OwnerConfig;
use super::owner_tests::OWNER;
use super::put::{PutConfig, PutReport};
use super::put_tests::{
    Scene, cancel, error, escrow, fragmentable_storage, one_extent, pin_holes, request,
    run_wait_scene, three_extents,
};

/// How the first waiter ends while it waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    /// The client's PUT CANCEL.
    Cancel,
    /// The deadline its BEGIN set, five milliseconds after the BEGIN.
    Deadline,
}

/// What one scene showed, read after the scene's last turn.
#[derive(Debug)]
struct Seen {
    /// The PUT ERROR statuses the first PUT's peer received at the end.
    end_errors: Vec<Status>,
    /// The report, the owner's waiting placements and the escrow after the first waiter ended.
    ended: (PutReport, u32, u64),
    /// The report before the second PUT's PREPARE.
    before_second: PutReport,
    /// The PUT ERROR statuses the second PUT's peer received from its PREPARE's poll on.
    second_errors: Vec<Status>,
    /// The report and the owner's waiting placements after the second PUT's PREPARE's poll.
    second: (PutReport, u32),
    /// The report and the owner's waiting placements three polls later.
    later: (PutReport, u32),
}

/// The owner's configuration with the run-waiter cap at one.
fn one_waiter() -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            run_waiters: 1,
            ..OWNER.put
        },
        ..OWNER
    }
}

/// The count and the waits of `scene`'s owner: `(run_waiters, run_waits, place_waits, run_wait_refused)`.
fn waits(scene: &Scene<'_, '_>) -> (u32, u64, u64, u64) {
    let report = scene.owner.put_report();
    (
        report.run_waiters,
        report.run_waits,
        report.place_waits,
        report.run_wait_refused,
    )
}

/// Runs the scene: a first PUT waits for a run and ends by `exit` while it waits, then a second PUT begins to wait. `audited` keeps the audit of `run_wait_scene`; without it the scene's own reads are the only checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fill {
    Extent,
    Sequence,
}

fn waiting(fill: Fill, serial: u64) -> impl FnOnce(&mut Header) {
    move |header| match fill {
        Fill::Extent => one_extent(serial, 50)(header),
        Fill::Sequence => three_extents(serial)(header),
    }
}

fn scene(fill: Fill, exit: Exit, audited: bool) -> Seen {
    let mut seen = None;
    run_wait_scene(fragmentable_storage(), one_waiter(), |mut scene| {
        if !audited {
            scene.audit = None;
        }
        let pins = pin_holes(scene.storage, 8);
        let at = request(1, 1);
        let begun = scene.turn * 100;
        let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| {
            if exit == Exit::Deadline {
                header.remaining_ms = 5;
            }
        });
        let authority = scene.one(1, &begin);
        assert_eq!(
            authority.kind,
            Kind::PutAuthority,
            "premise: the first BEGIN is admitted"
        );
        let serial = authority.allocation;
        let prepare = scene.frame(1, Kind::PutPrepare, at, 10, waiting(fill, serial));
        scene.inject(1, &prepare);
        scene.polls(1);
        assert!(
            scene.replies(1).is_empty(),
            "premise: the PREPARE finds no free run and waits"
        );
        assert_eq!(
            waits(&scene),
            (1, 1, 0, 0),
            "premise: the PREPARE's poll raises the count to one and counts one run wait"
        );
        assert_eq!(
            escrow(&scene) > 0,
            fill == Fill::Sequence,
            "premise: a waiting placement holds its promised units and a waiting claim holds none"
        );
        for poll in 1..=3 {
            scene.polls(1);
            assert_eq!(
                waits(&scene),
                (1, 1 + poll, 0, 0),
                "premise: each later poll counts one run wait and no place wait"
            );
        }
        // The waiter ends while it still waits.
        match exit {
            Exit::Cancel => {
                let frame = scene.frame(1, Kind::PutCancel, at, 10, cancel(serial));
                scene.inject(1, &frame);
                scene.polls(2);
            }
            Exit::Deadline => {
                while (scene.turn + 2) * 100 < begun + 5_000 {
                    scene.polls(1);
                    assert!(
                        scene.replies(1).is_empty(),
                        "premise: no reply before the deadline"
                    );
                    assert_eq!(
                        (
                            scene.owner.put_report().run_waiters,
                            scene.owner.waiting_placements()
                        ),
                        (1, 1),
                        "premise: the PUT waits until its deadline"
                    );
                }
                scene.polls(4);
            }
        }
        let end_errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        let ended = (
            scene.owner.put_report(),
            scene.owner.waiting_placements(),
            escrow(&scene),
        );
        // A second PUT begins to wait.
        let at = request(0, 1);
        let serial = scene.begin(1, at, 11);
        let before_second = scene.owner.put_report();
        let prepare = scene.frame(1, Kind::PutPrepare, at, 11, waiting(fill, serial));
        scene.inject(1, &prepare);
        scene.polls(1);
        let second = (scene.owner.put_report(), scene.owner.waiting_placements());
        let mut second_errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        scene.polls(3);
        second_errors.extend(scene.replies(1).iter().filter_map(error));
        let later = (scene.owner.put_report(), scene.owner.waiting_placements());
        seen = Some(Seen {
            end_errors,
            ended,
            before_second,
            second_errors,
            second,
            later,
        });
        drop(pins);
    });
    seen.expect("the scene ran to its end")
}

/// The waiter's end lowered the count once: the count is zero, no placement waits and the escrow is returned.
fn judge_the_end(exit: Exit, seen: &Seen, status: Status) {
    assert_eq!(
        seen.end_errors,
        [status],
        "{exit:?}: premise: the waiter ended with one PUT ERROR"
    );
    let (report, waiting, escrow) = &seen.ended;
    assert_eq!(
        (*waiting, *escrow),
        (0, 0),
        "{exit:?}: premise: the ended PUT waits no longer and holds no promise"
    );
    assert_eq!(
        report.run_waiters, 0,
        "{exit:?}: the waiter that ended left the run-waiter count: {report:?}"
    );
    assert_eq!(
        report.run_wait_refused, 0,
        "{exit:?}: the end is no refusal at the cap: {report:?}"
    );
}

/// The second PUT is admitted as the one waiter at the cap of one, and keeps waiting.
fn judge_the_next_waiter(exit: Exit, seen: &Seen) {
    let (before, (report, waiting)) = (&seen.before_second, &seen.second);
    assert_eq!(
        seen.second_errors,
        [],
        "{exit:?}: the next waiter receives no PUT ERROR"
    );
    assert_eq!(
        (report.run_wait_refused, report.failed_other),
        (before.run_wait_refused, before.failed_other),
        "{exit:?}: the next waiter is not refused at the cap: {report:?}"
    );
    assert_eq!(
        (report.run_waiters, *waiting),
        (1, 1),
        "{exit:?}: the next waiter is the one waiter: {report:?}"
    );
    assert_eq!(
        (report.run_waits, report.place_waits),
        (before.run_waits + 1, before.place_waits),
        "{exit:?}: its PREPARE's poll counts one run wait: {report:?}"
    );
    let (later, waiting) = &seen.later;
    assert_eq!(
        (later.run_waiters, *waiting, later.run_wait_refused),
        (1, 1, before.run_wait_refused),
        "{exit:?}: it still waits three polls later: {later:?}"
    );
    assert_eq!(
        (later.run_waits, later.place_waits),
        (before.run_waits + 4, before.place_waits),
        "{exit:?}: each later poll counts one run wait and no place wait: {later:?}"
    );
}

/// A waiter that a PUT CANCEL ends leaves the count, under the scene's audit of the count against the waiting placements after every turn.
#[test]
fn a_cancelled_run_waiter_leaves_the_count() {
    let seen = scene(Fill::Sequence, Exit::Cancel, true);
    judge_the_end(Exit::Cancel, &seen, Status::Cancelled);
    assert_eq!(
        seen.ended.0.cancelled, 1,
        "the cancel is tallied once: {:?}",
        seen.ended.0
    );
    judge_the_next_waiter(Exit::Cancel, &seen);
}

/// A waiter that its deadline ends leaves the count, under the same audit. The deadline of a waiting placement ends the PUT with storage pressure.
#[test]
fn a_run_waiter_past_its_deadline_leaves_the_count() {
    let seen = scene(Fill::Sequence, Exit::Deadline, true);
    judge_the_end(Exit::Deadline, &seen, Status::StoragePressure);
    judge_the_next_waiter(Exit::Deadline, &seen);
}

/// A failed write whose place the hold set does not take stops the pool's fills for the tenure, and no free run that
/// forms later helps a waiter. Each waiter ends within two polls of the stop, far ahead of its deadline, and is counted
/// under failed writes and not under payload pressure.
#[test]
fn a_run_waiter_ends_at_once_where_a_failed_write_stops_the_pool_s_fills() {
    for fill in [Fill::Extent, Fill::Sequence] {
        run_wait_scene(fragmentable_storage(), one_waiter(), |mut scene| {
            let pins = pin_holes(scene.storage, 8);
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
            let prepare = scene.frame(1, Kind::PutPrepare, at, 10, waiting(fill, serial));
            scene.inject(1, &prepare);
            scene.polls(3);
            assert_eq!(waits(&scene), (1, 3, 0, 0), "{fill:?}: premise: it waits");
            assert!(scene.replies(1).is_empty(), "{fill:?}: premise: no reply");
            crate::storage::owner_fixture::stop_fills(scene.storage, true);
            scene.polls(2);
            let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
            assert_eq!(errors, [Status::StoragePressure], "{fill:?}");
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    report.run_waiters,
                    scene.owner.waiting_placements(),
                    escrow(&scene),
                    report.reserve_refused_writes_failed,
                    report.reserve_refused_payload
                ),
                (0, 0, 0, 1, 0),
                "{fill:?}: {report:?}"
            );
            crate::storage::owner_fixture::stop_fills(scene.storage, false);
            drop(pins);
        });
    }
}

/// An owner that goes by the marks gives a maintenance call its least while the volume is under no need. An upload that
/// waits for a run is a need of its own: each call then takes the owner's most, and its least again behind the upload's
/// end. The calls are read one by one, from the first turn in which the upload waits.
#[test]
fn a_run_waiter_gives_each_maintenance_call_the_owner_s_most_until_it_ends() {
    let storage = fragmentable_storage();
    let least = storage.maintain_minimum();
    let config = OwnerConfig {
        maintain_by_marks: true,
        maintain_work: 4 * least,
        ..one_waiter()
    };
    run_wait_scene(storage, config, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        let funded = |scene: &mut Scene<'_, '_>| {
            let called = scene.owner.report().maintained;
            for _ in 0..64 {
                scene.polls(1);
                if scene.owner.report().maintained > called + 1 {
                    return scene.owner.maintain_funded().0;
                }
            }
            panic!("premise: the owner calls the maintenance");
        };
        // Each call of `turns` polls in which the upload waited, or did not wait, both ahead and behind.
        let each = |scene: &mut Scene<'_, '_>, turns: u32, waiting: usize| {
            let mut steps = Vec::new();
            for _ in 0..turns {
                let ahead = (
                    scene.owner.put_report().run_waiters,
                    scene.owner.report().maintained,
                );
                scene.polls(1);
                let (waits, called) = (
                    scene.owner.put_report().run_waiters,
                    scene.owner.report().maintained,
                );
                if called > ahead.1 && [ahead.0, waits].map(|waits| waits as usize) == [waiting; 2]
                {
                    steps.push(scene.owner.maintain_funded().0);
                }
            }
            steps
        };
        assert_eq!(
            funded(&mut scene),
            least,
            "premise: the volume is under no need"
        );
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let prepare = scene.frame(1, Kind::PutPrepare, at, 10, waiting(Fill::Extent, serial));
        scene.inject(1, &prepare);
        scene.polls(1);
        assert_eq!(scene.owner.put_report().run_waiters, 1, "premise: it waits");
        let steps = each(&mut scene, 64, 1);
        assert!(steps.len() > 1, "premise: the owner calls the maintenance");
        let most = vec![4 * least; steps.len()];
        assert_eq!(steps, most, "each call while the upload waits");
        let frame = scene.frame(1, Kind::PutCancel, at, 10, cancel(serial));
        scene.inject(1, &frame);
        scene.polls(2);
        assert_eq!(scene.owner.put_report().run_waiters, 0, "premise: it ended");
        let steps = each(&mut scene, 64, 0);
        assert!(steps.len() > 1, "premise: the owner calls the maintenance");
        assert_eq!(
            steps,
            vec![least; steps.len()],
            "each call behind the upload's end"
        );
        drop(pins);
    });
}

/// After a cancelled waiter the next PUT that begins to wait is admitted at the cap of one; the scene runs without the audit, so the verdict is the second PUT's own fate.
#[test]
fn the_next_waiter_is_admitted_at_the_cap_after_a_cancelled_waiter() {
    let seen = scene(Fill::Sequence, Exit::Cancel, false);
    judge_the_next_waiter(Exit::Cancel, &seen);
    judge_the_end(Exit::Cancel, &seen, Status::Cancelled);
}

/// After a waiter its deadline ended the next PUT that begins to wait is admitted at the cap of one; the scene runs without the audit.
#[test]
fn the_next_waiter_is_admitted_at_the_cap_after_a_waiter_past_its_deadline() {
    let seen = scene(Fill::Sequence, Exit::Deadline, false);
    judge_the_next_waiter(Exit::Deadline, &seen);
    judge_the_end(Exit::Deadline, &seen, Status::StoragePressure);
}

#[test]
fn a_cancelled_one_extent_run_waiter_leaves_the_count() {
    let seen = scene(Fill::Extent, Exit::Cancel, true);
    judge_the_end(Exit::Cancel, &seen, Status::Cancelled);
    assert_eq!(
        seen.ended.0.cancelled, 1,
        "the cancel is tallied once: {:?}",
        seen.ended.0
    );
    judge_the_next_waiter(Exit::Cancel, &seen);
}

#[test]
fn a_one_extent_run_waiter_past_its_deadline_ends_with_storage_pressure_and_leaves_the_count() {
    let seen = scene(Fill::Extent, Exit::Deadline, true);
    judge_the_end(Exit::Deadline, &seen, Status::StoragePressure);
    judge_the_next_waiter(Exit::Deadline, &seen);
}
