//! PUTs waiting for journal space queue in BEGIN order. The owner revisits them only when space may have become available.

use super::frame::{Kind, Status};
use super::owner::{DrainStage, OwnerConfig};
use super::owner_tests::{FOUR_SLOTS, OWNER, key};
use super::put::{PutConfig, take_progress_visits};
use super::put_claim_wait_tests::{JOURNAL, open_log, open_log_over};
use super::put_record_wait_tests::{granted, supplied};
use super::put_tests::{
    Scene, cancel, error, fragmentable_storage, prepare, request, run_wait_scene,
};
use crate::failover::sim::layout;
use crate::storage::checkpoint::SuffixLimits;
use crate::storage::device::sim::Fault;
use crate::storage::owner_fixture::{storage_for_puts, write_tokens};
use crate::storage::{
    CaptureConfig, CapturePolicy, DeviceStatus, EngineBudget, IO_UNIT, SUFFIX_BUSY, SuffixLog,
    SuffixShort, WorkBudget,
};

/// The journal blocks of `failover::sim::layout`: 64 units less 9 and three slots of three.
const REGION: u64 = 64 - 9 - 9;

fn answers(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<(Kind, Option<Status>)> {
    (scene.replies(peer).iter())
        .map(|reply| (reply.kind, error(reply)))
        .collect()
}

fn four_puts(run_waiters: u32) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            run_waiters,
            ..FOUR_SLOTS.put
        },
        ..FOUR_SLOTS
    }
}

fn prepared(scene: &mut Scene<'_, '_>, peer: usize, at: u64, name: u8) -> u64 {
    let serial = scene.begin(peer, at, name);
    let shape = prepare(serial, 100, 60_000);
    let header = scene.frame(peer, Kind::PutPrepare, at, name, shape);
    scene.inject(peer, &header);
    serial
}

fn log<T>(scene: &Scene<'_, '_>, act: impl FnOnce(&mut SuffixLog) -> T) -> T {
    (scene.storage.with_suffix(act)).expect("the capture mutex is free")
}

fn sealed(scene: &Scene<'_, '_>) {
    assert!(matches!(scene.storage.probe_append(0), Some(Ok(_))));
    log(scene, SuffixLog::seal);
}

fn land(scene: &Scene<'_, '_>) {
    log(scene, |log| {
        let lsn = log.take(&mut [0; IO_UNIT]).expect("a sealed block");
        log.written(lsn);
    });
}

fn waits(scene: &mut Scene<'_, '_>, case: &str) {
    scene.polls(3);
    let report = scene.owner.put_report();
    assert_eq!(
        (answers(scene, 1), report.run_waiters),
        (vec![], 1),
        "{case}: premise: the PUT waits: {report:?}"
    );
    take_progress_visits();
    scene.polls(5);
    assert_eq!(
        (take_progress_visits(), answers(scene, 1)),
        (0, vec![]),
        "{case}: with the log as it stood, five turns visit the waiting PUT zero times"
    );
}

fn is_granted(scene: &mut Scene<'_, '_>, case: &str) {
    scene.polls(2);
    let report = scene.owner.put_report();
    assert_eq!(
        (answers(scene, 1), report.run_waiters),
        (vec![(Kind::PutReady, None)], 0),
        "{case}: the room wakes the waiting PUT: {report:?}"
    );
}

fn one_waits(name: &str, open: impl FnOnce(&Scene<'_, '_>), act: impl FnOnce(&mut Scene<'_, '_>)) {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        open(&scene);
        assert!(
            matches!(scene.storage.suffix_admits(1), Some(Err(_))),
            "{name}: premise: the log holds no widest record"
        );
        prepared(&mut scene, 1, request(1, 1), 10);
        waits(&mut scene, name);
        act(&mut scene);
        is_granted(&mut scene, name);
    });
}

#[test]
fn a_certified_end_that_rises_wakes_a_put_that_waits_beside_a_grant() {
    let narrow = SuffixLimits {
        uncertified: 11,
        ..JOURNAL
    };
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        open_log_over(&scene, (narrow, layout()), (0, 40), 0);
        sealed(&scene);
        land(&scene);
        granted(&mut scene, 0, 11, 20_000);
        prepared(&mut scene, 1, request(1, 1), 10);
        waits(&mut scene, "certified");
        log(&scene, |log| log.certified(1));
        is_granted(&mut scene, "certified");
    });
}

#[test]
fn a_reserved_end_that_rises_wakes_a_waiting_put() {
    one_waits(
        "reserved",
        |scene| open_log(scene, 5),
        |scene| {
            log(scene, |log| log.extend(16));
        },
    );
}

#[test]
fn a_journal_write_that_lands_wakes_a_waiting_put() {
    let short = SuffixLimits {
        queue_blocks: 6,
        ..JOURNAL
    };
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        open_log_over(&scene, (short, layout()), (0, 40), 0);
        sealed(&scene);
        let taken = log(&scene, |log| log.take(&mut [0; IO_UNIT]));
        prepared(&mut scene, 1, request(1, 1), 10);
        waits(&mut scene, "landed");
        log(&scene, |log| log.written(taken.expect("a sealed block")));
        is_granted(&mut scene, "landed");
    });
}

#[test]
fn a_log_that_opens_wakes_a_waiting_put() {
    let require = |scene: &Scene<'_, '_>| log(scene, SuffixLog::require);
    one_waits("opened", require, |scene| open_log(scene, 16));
}

/// When the reserved end reaches capacity, a refused PUT must request room again before a store step can reserve it.
fn asks_again(scene: &mut Scene<'_, '_>, case: &str) {
    const MARGIN: u64 = 2;
    assert_eq!(
        log(scene, |log| log.extension(16, MARGIN)),
        None,
        "{case}: premise: the head stands more than the margin under the reserved end"
    );
    scene.polls(1);
    let end = log(scene, |log| log.extension(16, MARGIN));
    let end = end.unwrap_or_else(|| {
        panic!("{case}: the raised capacity wakes the PUT, which asks for its room")
    });
    log(scene, |log| log.extend(end));
}

#[test]
fn a_pass_that_raises_the_floor_wakes_a_waiting_put_to_ask_for_its_room() {
    let open = |scene: &Scene<'_, '_>| {
        open_log_over(scene, (JOURNAL, layout()), (REGION, u64::MAX), 4);
        assert_eq!(log(scene, |log| log.recorded().end), REGION + 4);
    };
    one_waits("floor", open, |scene| {
        log(scene, |log| log.covered(REGION));
        asks_again(scene, "floor");
    });
}

#[test]
fn a_region_that_turns_wakes_a_waiting_put_to_ask_for_its_room() {
    let open = |scene: &Scene<'_, '_>| {
        open_log_over(scene, (JOURNAL, layout()), (0, u64::MAX), 0);
        log(scene, SuffixLog::turns);
        for _ in 0..REGION - 5 {
            sealed(scene);
            land(scene);
            log(scene, |log| log.certified(log.durable()));
        }
    };
    one_waits("turned", open, |scene| {
        log(scene, |log| log.covered(REGION - 5));
        asks_again(scene, "turned");
    });
}

#[test]
fn a_pass_that_ends_its_hold_on_an_unopened_log_wakes_a_waiting_put() {
    let config = CaptureConfig {
        n_max: 1 << 12,
        slot_bound: 1 << 12,
        byte_trigger: u64::MAX,
        time_ceiling_ns: 1_000_000,
        paced_unit_ns: 100_000,
        fast_unit_ns: 100_000,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: 1 << 12,
        extent_words: 1 << 12,
    };
    let mut policy = CapturePolicy::new(config, 0, &mut EngineBudget::unlimited()).unwrap();
    let counter = std::cell::Cell::new(0);
    let open = |scene: &Scene<'_, '_>| {
        let started = scene.storage.start_capture(1 << 12, true, 1 << 12);
        counter.set(started.expect("a pass starts"));
        log(scene, |log| log.hold(true));
    };
    one_waits("hold", open, |scene| {
        let ended = scene.storage.finish_capture(&mut policy, counter.get());
        ended.expect("the pass ends");
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GrantEnd {
    Published,
    Failed,
    Cancelled,
    TimedOut,
    SessionEnded,
}

#[test]
fn each_end_of_a_granted_put_wakes_the_put_that_waits_for_its_room() {
    use GrantEnd::{Cancelled, Failed, Published, SessionEnded, TimedOut};
    for end in [Published, Failed, Cancelled, TimedOut, SessionEnded] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let case = format!("{end:?}");
            open_log(&scene, 6);
            assert_eq!(
                (
                    scene.storage.suffix_admits(1),
                    scene.storage.suffix_admits(2)
                ),
                (Some(Ok(())), Some(Err(SuffixShort::Room))),
                "{case}: premise: the log holds one widest record"
            );
            let wait_ms = if end == TimedOut { 20 } else { 20_000 };
            let (at, serial) = granted(&mut scene, 0, 11, wait_ms);
            prepared(&mut scene, 1, request(1, 1), 10);
            waits(&mut scene, &case);
            match end {
                Published => supplied(&mut scene, 0, 11, (at, serial)),
                Failed => {
                    let object = super::owner_tests::payload(100, 23);
                    let (data, body) = scene.fragment_from(0, at, serial, 11, &object, 0);
                    scene.inject_edited(0, &data, &body, |_| {});
                    scene.polls(3);
                    let write = write_tokens(&scene.control)
                        .pop()
                        .expect("the fill's write");
                    scene
                        .control
                        .fault(write, Fault::Status(DeviceStatus::Kernel(-5)));
                    scene.turns(4);
                }
                Cancelled => {
                    let header = scene.frame(0, Kind::PutCancel, at, 11, cancel(serial));
                    scene.inject(0, &header);
                }
                TimedOut => scene.polls(200),
                SessionEnded => scene.reopen(0),
            }
            is_granted(&mut scene, &case);
        });
    }
}

#[test]
fn waiting_puts_are_granted_in_begin_order_and_one_refusal_answers_every_later_one() {
    run_wait_scene(storage_for_puts(16, 4), four_puts(4), |mut scene| {
        open_log(&scene, 5);
        let (first, second, third) = (request(1, 1), request(1, 1), request(2, 1));
        let serial = prepared(&mut scene, 1, first, 11);
        scene.polls(1);
        prepared(&mut scene, 0, second, 12);
        scene.polls(1);
        prepared(&mut scene, 1, third, 13);
        scene.polls(3);
        assert_eq!(
            (
                answers(&mut scene, 1),
                answers(&mut scene, 0),
                scene.owner.put_report().run_waiters
            ),
            (vec![], vec![], 3),
            "premise: key 11, key 12 and key 13 wait in this order"
        );
        take_progress_visits();
        scene.polls(5);
        assert_eq!(
            take_progress_visits(),
            0,
            "five turns visit none of the three"
        );
        log(&scene, |log| log.extend(6));
        scene.polls(1);
        assert_eq!(
            (
                take_progress_visits(),
                answers(&mut scene, 1),
                answers(&mut scene, 0)
            ),
            (2, vec![(Kind::PutReady, None)], vec![]),
            "room for one record: key 11 takes it, key 12 is refused, and that refusal answers key 13 unvisited"
        );
        supplied(&mut scene, 1, 11, (first, serial));
        let report = scene.owner.put_report();
        assert_eq!(
            (
                answers(&mut scene, 1),
                answers(&mut scene, 0),
                report.run_waiters
            ),
            (
                vec![(Kind::PutAck, None), (Kind::PutResult, None)],
                vec![(Kind::PutReady, None)],
                1
            ),
            "the published PUT gives its room to key 12, ahead of key 13: {report:?}"
        );
    });
}

#[test]
fn a_put_that_begins_behind_a_full_line_leaves_the_room_to_the_line() {
    run_wait_scene(storage_for_puts(16, 4), four_puts(2), |mut scene| {
        open_log(&scene, 5);
        prepared(&mut scene, 1, request(1, 1), 11);
        scene.polls(1);
        prepared(&mut scene, 0, request(1, 1), 12);
        scene.polls(3);
        assert_eq!(
            scene.owner.put_report().run_waiters,
            2,
            "premise: two wait at a cap of two"
        );
        let serial = scene.begin(1, request(2, 1), 13);
        let shape = prepare(serial, 100, 60_000);
        let header = scene.frame(1, Kind::PutPrepare, request(2, 1), 13, shape);
        log(&scene, |log| log.extend(6));
        scene.inject(1, &header);
        scene.polls(1);
        let replies = scene.replies(1);
        let granted: Vec<_> = (replies.iter())
            .filter(|reply| reply.kind == Kind::PutReady)
            .map(|reply| reply.key)
            .collect();
        assert_eq!(
            granted,
            [key(11)],
            "the PREPARE and the room come in one turn, and the first of the line takes the room: {replies:?}"
        );
    });
}

#[test]
fn a_prepare_that_comes_again_for_a_waiting_put_is_answered_with_no_question_to_the_log() {
    run_wait_scene(storage_for_puts(16, 4), four_puts(4), |mut scene| {
        open_log(&scene, 5);
        let at = request(1, 1);
        let serial = prepared(&mut scene, 1, at, 11);
        scene.polls(3);
        assert_eq!(answers(&mut scene, 1), []);
        SUFFIX_BUSY.set(1);
        take_progress_visits();
        for _ in 0..4 {
            let shape = prepare(serial, 100, 60_000);
            let again = scene.frame(1, Kind::PutPrepare, at, 11, shape);
            scene.inject(1, &again);
            scene.polls(1);
        }
        let asked = 1 - SUFFIX_BUSY.replace(0);
        assert_eq!(
            (asked, take_progress_visits(), answers(&mut scene, 1)),
            (0, 0, vec![(Kind::PutAuthority, None); 4]),
            "each PREPARE draws PUT AUTHORITY, and neither it nor its turn asks the log or visits the PUT"
        );
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitEnd {
    StorageClosed,
    Drained,
    OwnerClosed,
    Invalidated,
}

#[test]
fn a_closed_storage_a_drain_a_close_and_an_invalidate_each_end_a_waiting_put_at_once() {
    use WaitEnd::{Drained, Invalidated, OwnerClosed, StorageClosed};
    let ends = [
        (StorageClosed, Some(Status::Closed)),
        (Drained, Some(Status::OwnerUnavailable)),
        (OwnerClosed, None),
        (Invalidated, Some(Status::Contended)),
    ];
    for (end, status) in ends {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            open_log(&scene, 5);
            prepared(&mut scene, 1, request(1, 1), 10);
            scene.polls(3);
            assert_eq!(
                (answers(&mut scene, 1), scene.live()),
                (vec![], 1),
                "{end:?}: premise"
            );
            let now = scene.turn * 100;
            match end {
                StorageClosed => scene.storage.close(),
                Drained => scene.owner.drain(DrainStage::Fills, now),
                OwnerClosed => drop(scene.owner.close(now)),
                Invalidated => {
                    let mut budget = WorkBudget::new(1 << 12);
                    let done = scene.owner.invalidate(&key(10), 4, &mut budget);
                    assert!(
                        done.is_ok_and(|done| done.revoked.is_some()),
                        "premise: the attempt is revoked"
                    );
                }
            }
            scene.polls(2);
            let report = scene.owner.put_report();
            let expected: Vec<_> = (status.map(|status| (Kind::PutError, Some(status))))
                .into_iter()
                .collect();
            assert_eq!(
                (answers(&mut scene, 1), report.run_waiters, scene.live()),
                (expected, 0, 0),
                "{end:?}: the wait ends inside two turns, 30 s ahead of its deadline: {report:?}"
            );
        });
    }
}

#[test]
fn a_reserved_end_that_rises_by_16_384_blocks_wakes_a_put_that_waits_beside_a_grant() {
    let wide = crate::failover::records::Layout {
        units: 40_000,
        ..layout()
    };
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        open_log_over(&scene, (JOURNAL, wide), (0, 6), 0);
        granted(&mut scene, 0, 11, 20_000);
        prepared(&mut scene, 1, request(1, 1), 10);
        waits(&mut scene, "16,384");
        let room = |scene: &Scene<'_, '_>| scene.storage.suffix_room() & 1;
        let before = room(&scene);
        log(&scene, |log| log.extend(6 + 16_384));
        assert_eq!(
            (before, room(&scene), scene.storage.suffix_admits(2)),
            (0, 0, Some(Ok(()))),
            "premise: the log is short for one record at neither end, and the raised end holds two"
        );
        is_granted(&mut scene, "16,384");
    });
}
