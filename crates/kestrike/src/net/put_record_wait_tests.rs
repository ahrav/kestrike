//! A fill whose body is written waits for the journal's room for its record.
//!
//! The scene grants PUTs before opening the  so that the reserved end limits publication after admission.
//! Extending the reserved end restores journal room.

use super::frame::{Kind, Status};
use super::owner::DrainStage;
use super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::put::take_progress_visits;
use super::put_claim_wait_tests::open_log;
use super::put_tests::suffix_log::{LIMITS, open, seal};
use super::put_tests::{Scene, error, prepare, request, scene_over, scene_with};
use crate::storage::owner_fixture::{CHUNK_LEN, FIXTURE, storage_prefixed_as};
use crate::storage::warm_sim::{SuffixRecord, whole_block_records};
use crate::storage::{IO_UNIT, ROOM_UNASKED, SuffixShort, WorkBudget};

pub(super) fn granted(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    name: u8,
    wait_ms: u32,
) -> (u64, u64) {
    let at = request(1, 1);
    let begin = scene.frame(peer, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = wait_ms;
    });
    let serial = scene.one(peer, &begin).allocation;
    let header = scene.frame(
        peer,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, 100, 60_000),
    );
    assert_eq!(scene.one(peer, &header).kind, Kind::PutReady);
    (at, serial)
}

pub(super) fn supplied(scene: &mut Scene<'_, '_>, peer: usize, name: u8, (at, serial): (u64, u64)) {
    let object = payload(100, 23);
    let (data, body) = scene.fragment_from(peer, at, serial, name, &object, 0);
    scene.inject_edited(peer, &data, &body, |_| {});
    scene.turns(10);
}

pub(super) fn ended(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<(Kind, Option<Status>)> {
    let replies = scene.replies(peer);
    replies
        .iter()
        .filter(|reply| matches!(reply.kind, Kind::PutResult | Kind::PutError))
        .map(|reply| (reply.kind, error(reply)))
        .collect()
}

fn held(scene: &Scene<'_, '_>) -> (u64, usize) {
    let domain = scene.storage.domain_report().expect("a live storage");
    (domain.free_units, domain.filling_slots)
}

fn waiting(wait_ms: u32, body: impl FnOnce(&mut Scene<'_, '_>, (u64, usize))) {
    waiting_under(|scene| open_log(scene, 0), wait_ms, body);
}

fn required(scene: &Scene<'_, '_>) {
    (scene.storage.with_suffix(|log| log.hold(true))).expect("the capture mutex is free");
}

fn waiting_under(
    log: impl FnOnce(&Scene<'_, '_>),
    wait_ms: u32,
    body: impl FnOnce(&mut Scene<'_, '_>, (u64, usize)),
) {
    waiting_behind(0, log, wait_ms, body);
}

/// [`waiting_under`] for a PUT whose body comes `turns` turns behind its READY.
fn waiting_behind(
    turns: u64,
    log: impl FnOnce(&Scene<'_, '_>),
    wait_ms: u32,
    body: impl FnOnce(&mut Scene<'_, '_>, (u64, usize)),
) {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let rest = held(&scene);
        let put = granted(&mut scene, 1, 10, wait_ms);
        log(&scene);
        scene.turns(turns);
        supplied(&mut scene, 1, 10, put);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(&mut scene, 1),
                report.record_waiters,
                report.record_waits,
                report.failed_publish,
                scene.live()
            ),
            (vec![], 1, 1, 0, 1),
            "the fill waits with its body written; the wrong form ends it ObjectPressure: {report:?}"
        );
        assert_eq!(super::owner_entry_tests::uploads(&mut scene).1, Some(1));
        body(&mut scene, rest);
    });
}

#[test]
fn a_publication_that_asks_no_room_ends_object_pressure_behind_its_body() {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        ROOM_UNASKED.set(true);
        let put = granted(&mut scene, 1, 10, 2_000);
        open_log(&scene, 0);
        let written = scene.owner.volume_report().writes_submitted;
        supplied(&mut scene, 1, 10, put);
        ROOM_UNASKED.set(false);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(&mut scene, 1),
                report.failed_publish,
                report.record_refused
            ),
            (vec![(Kind::PutError, Some(Status::ObjectPressure))], 1, 0),
            "a refusal with no wait counts as a failed publication alone: {report:?}"
        );
        assert!(scene.owner.volume_report().writes_submitted > written);
    });
}

#[test]
fn a_fill_whose_body_is_written_waits_unvisited_for_the_journal_s_room_and_publishes_when_it_comes()
{
    waiting(2_000, |scene, _| {
        assert_eq!(scene.storage.suffix_admits(1), Some(Err(SuffixShort::Room)));
        take_progress_visits();
        scene.turns(5);
        assert_eq!(
            (take_progress_visits(), ended(scene, 1)),
            (0, vec![]),
            "while the log's room stands, a turn visits the waiting fill zero times"
        );
        (scene.storage.with_suffix(|log| log.extend(16))).expect("the capture mutex is free");
        scene.polls(1);
        assert_eq!(take_progress_visits(), 1, "the room's return is one visit");
        scene.turns(2);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(scene, 1),
                report.published,
                report.failed_publish,
                report.record_waiters,
                scene.live()
            ),
            (vec![(Kind::PutResult, None)], 1, 0, 0, 0),
            "{report:?}"
        );
        assert!(scene.visible(10));
    });
}

#[test]
fn a_moved_word_with_no_room_is_one_visit_of_two_waiting_fills_and_the_room_publishes_both() {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let first = granted(&mut scene, 1, 10, 2_000);
        let second = granted(&mut scene, 0, 11, 2_000);
        open_log(&scene, 0);
        supplied(&mut scene, 0, 11, second);
        supplied(&mut scene, 1, 10, first);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(&mut scene, 0),
                ended(&mut scene, 1),
                report.record_waiters,
                report.record_waits
            ),
            (vec![], vec![], 2, 2),
            "both fills wait: {report:?}"
        );
        take_progress_visits();
        scene.turns(3);
        assert_eq!(take_progress_visits(), 0, "the word stands");
        (scene.storage.with_suffix(|log| log.extend(5))).expect("the capture mutex is free");
        assert_eq!(
            scene.storage.suffix_admits(1),
            Some(Err(SuffixShort::Room)),
            "premise: five reserved blocks refuse a widest record"
        );
        scene.turns(3);
        assert_eq!(
            (
                take_progress_visits(),
                scene.owner.put_report().record_waiters
            ),
            (1, 2),
            "a moved word with the room still short reads the first waiter alone, once"
        );
        (scene.storage.with_suffix(|log| log.extend(16))).expect("the capture mutex is free");
        scene.polls(1);
        assert_eq!(take_progress_visits(), 2, "each waiter is read once");
        scene.turns(2);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(&mut scene, 0),
                ended(&mut scene, 1),
                report.published,
                report.failed_publish,
                report.record_waiters
            ),
            (
                vec![(Kind::PutResult, None)],
                vec![(Kind::PutResult, None)],
                2,
                0,
                0
            ),
            "{report:?}"
        );
    });
}

#[test]
fn the_wait_ends_one_answer_ahead_of_the_put_s_own_deadline_with_object_pressure_and_its_slot_and_units_come_back()
 {
    const WAIT_MS: u32 = 300;
    /// 200 of the PUT's 300 ms pass ahead of its body, so a time that counts from the wait ends past the deadline.
    const AHEAD: u64 = 2_000;
    for opened in [true, false] {
        let refused = if opened {
            Status::ObjectPressure
        } else {
            Status::Contended
        };
        let begun = std::cell::Cell::new(0);
        let log = |scene: &Scene<'_, '_>| {
            begun.set(scene.turn * 100);
            if opened {
                open_log(scene, 0);
            } else {
                required(scene);
            }
        };
        waiting_behind(AHEAD, log, WAIT_MS, |scene, rest| {
            let deadline = begun.get() + u64::from(WAIT_MS) * 1_000;
            let before = scene.owner.put_report();
            while scene.turn * 100 < deadline - 20_000 {
                scene.turns(1);
            }
            assert_eq!(
                (ended(scene, 1), scene.owner.put_report().record_waiters),
                (vec![], 1),
                "opened {opened}: the fill waits to within 20 ms of its deadline"
            );
            while scene.turn * 100 < deadline - 2_000 {
                scene.polls(1);
            }
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(scene, 1),
                    report.failed_publish - before.failed_publish,
                    report.record_refused - before.record_refused,
                    report.record_waiters,
                    report.published
                ),
                (vec![(Kind::PutError, Some(refused))], 1, 1, 0, 0),
                "opened {opened}: the wait ends with the status of a refused record, ahead of the deadline at which \
                 the client gives up and reads the outcome as unknown: {report:?}"
            );
            assert_eq!(
                super::owner_entry_tests::uploads(scene).0.journal,
                Some(1),
                "opened {opened}: the host's report counts the PUT among those the journal had no room for"
            );
            scene.turns(20);
            assert_eq!(
                (scene.live(), held(scene), scene.visible(10)),
                (0, rest, false),
                "opened {opened}: the ended fill gave its place, its slot and its units back"
            );
        });
    }
}

#[derive(Debug, Clone, Copy)]
enum Ending {
    LogClosed,
    LogOpenedAndClosed,
    StorageClosed,
    DeviceLost,
    Drained,
    OwnerClosed,
}

#[test]
fn a_fill_written_ahead_of_the_journal_s_open_waits_unvisited_and_publishes_at_the_open_or_at_the_end_of_the_pass_s_hold()
 {
    for opens in [true, false] {
        waiting_under(required, 2_000, |scene, _| {
            take_progress_visits();
            scene.turns(5);
            assert_eq!(
                (take_progress_visits(), ended(scene, 1)),
                (0, vec![]),
                "opens {opens}: while the log stands unopened, a turn visits the waiting fill zero times"
            );
            if opens {
                open_log(scene, 16);
            } else {
                (scene.storage.with_suffix(|log| log.hold(false)))
                    .expect("the capture mutex is free");
            }
            scene.turns(3);
            let recorded = scene.storage.with_suffix(|log| !log.idle());
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(scene, 1),
                    report.published,
                    report.failed_publish,
                    report.record_waiters,
                    recorded
                ),
                (vec![(Kind::PutResult, None)], 1, 0, 0, Ok(opens)),
                "opens {opens}: the fill publishes, recorded in the log that opened alone: {report:?}"
            );
            assert!(scene.visible(10));
        });
    }
}

#[test]
fn a_closed_log_a_closed_storage_a_lost_device_a_drain_and_a_close_each_end_a_waiting_fill_ahead_of_its_deadline()
 {
    let short: fn(&Scene<'_, '_>) = |scene| open_log(scene, 0);
    let unopened: fn(&Scene<'_, '_>) = required;
    let endings = [
        (short, Ending::LogClosed, Some(Status::ObjectPressure)),
        (
            unopened,
            Ending::LogOpenedAndClosed,
            Some(Status::ObjectPressure),
        ),
        (short, Ending::StorageClosed, Some(Status::Closed)),
        (unopened, Ending::StorageClosed, Some(Status::Closed)),
        (short, Ending::DeviceLost, Some(Status::OwnerUnavailable)),
        (unopened, Ending::DeviceLost, Some(Status::OwnerUnavailable)),
        (short, Ending::Drained, Some(Status::OwnerUnavailable)),
        (unopened, Ending::Drained, Some(Status::OwnerUnavailable)),
        (short, Ending::OwnerClosed, None),
        (unopened, Ending::OwnerClosed, None),
    ];
    for (log, ending, status) in endings {
        waiting_under(log, 30_000, |scene, _| {
            let now = scene.turn * 100;
            match ending {
                Ending::LogClosed | Ending::LogOpenedAndClosed => {
                    if matches!(ending, Ending::LogOpenedAndClosed) {
                        open_log(scene, 16);
                    }
                    (scene.storage.with_suffix(|log| log.close()))
                        .expect("the capture mutex is free");
                }
                Ending::StorageClosed => scene.storage.close(),
                Ending::DeviceLost => scene.control.set_gone(),
                Ending::Drained => scene.owner.drain(DrainStage::Fills, now),
                Ending::OwnerClosed => {
                    let _ = scene.owner.close(now);
                }
            }
            scene.turns(6);
            let report = scene.owner.put_report();
            let expected: Vec<_> = status
                .map(|status| (Kind::PutError, Some(status)))
                .into_iter()
                .collect();
            assert_eq!(
                (
                    ended(scene, 1),
                    report.record_waiters,
                    report.published,
                    scene.live()
                ),
                (expected, 0, 0, 0),
                "{ending:?}: the waiting fill ends inside six turns, 30 s ahead of its deadline: {report:?}"
            );
        });
    }
}

#[test]
fn an_invalidate_beside_a_waiting_fill_is_recorded_and_one_of_the_fill_s_own_key_ends_it_contended()
{
    for own in [false, true] {
        scene_with(OWNER, &PRINCIPALS, |mut scene| {
            let resident = granted(&mut scene, 0, 12, 2_000);
            supplied(&mut scene, 0, 12, resident);
            assert_eq!(ended(&mut scene, 0), [(Kind::PutResult, None)]);
            assert!(scene.visible(12), "premise: key 12 is resident");
            let put = granted(&mut scene, 1, 10, 2_000);
            open_log(&scene, 5);
            supplied(&mut scene, 1, 10, put);
            assert_eq!(
                (
                    ended(&mut scene, 1),
                    scene.owner.put_report().record_waiters
                ),
                (vec![], 1),
                "own {own}: premise: the fill waits"
            );
            let name = if own { 10 } else { 12 };
            let invalidation = scene
                .owner
                .invalidate(&key(name), 4, &mut WorkBudget::new(1 << 12))
                .expect("the invalidation is acknowledged beside the waiting fill");
            assert_eq!(
                (
                    invalidation.removed.is_some(),
                    invalidation.revoked.is_some()
                ),
                (!own, own),
                "own {own}: the resident's REMOVE is recorded in the room the waiting fill leaves"
            );
            scene.turns(3);
            let waits = u32::from(!own);
            assert_eq!(
                (
                    ended(&mut scene, 1),
                    scene.owner.put_report().record_waiters,
                    scene.visible(12)
                ),
                (
                    Vec::from_iter(own.then_some((Kind::PutError, Some(Status::Contended)))),
                    waits,
                    own
                ),
                "own {own}: the INVALIDATE of the fill's own key ends its wait, and another key's leaves it"
            );
            (scene.storage.with_suffix(|log| log.extend(16))).expect("the capture mutex is free");
            scene.turns(3);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(&mut scene, 1),
                    report.record_waiters,
                    report.failed_publish,
                    scene.visible(10)
                ),
                (
                    Vec::from_iter((!own).then_some((Kind::PutResult, None))),
                    0,
                    u64::from(own),
                    !own
                ),
                "own {own}: {report:?}"
            );
        });
    }
}

/// The same turn for an upload whose body is written: the INVALIDATE of its key came a turn ahead of the end of its
/// wait for the journal's room. The wrong form answers that the journal is short, and counts the wait as one that
/// ended so.
#[test]
fn an_invalidation_a_turn_ahead_of_the_end_of_a_record_s_wait_is_the_cause_that_the_client_hears() {
    let mut last = None;
    for (status, refused) in [(Status::ObjectPressure, 1), (Status::Contended, 0)] {
        waiting(300, |scene, _| {
            while scene.owner.put_report().record_waiters == 1 && last != Some(scene.turn) {
                scene.polls(1);
            }
            if last.replace(scene.turn - 1).is_some() {
                let done = (scene.owner).invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12));
                assert!(
                    done.is_ok_and(|done| done.revoked.is_some()),
                    "premise: the upload still waits, and the INVALIDATE revokes its attempt"
                );
                scene.polls(1);
            }
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(scene, 1),
                    (report.failed_publish, report.record_refused),
                    report.record_waiters
                ),
                (vec![(Kind::PutError, Some(status))], (1, refused), 0),
                "{report:?}"
            );
        });
    }
}

/// Five reserved blocks refuse the waiting fill's record and hold the REMOVE of another key's resident. The log's
/// first block on the device then holds that REMOVE and nothing else, under the slot, the incarnation and the version
/// that the resident's lease named ahead of it. A form that clears the mapping and leaves the record out answers the
/// INVALIDATE alike, and the next warm load brings the object back.
#[test]
fn the_remove_of_a_resident_beside_a_waiting_fill_stands_on_the_device_under_the_resident_s_identity()
 {
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    scene_over(storage, OWNER, &PRINCIPALS, |mut scene| {
        let resident = granted(&mut scene, 0, 12, 2_000);
        supplied(&mut scene, 0, 12, resident);
        assert_eq!(ended(&mut scene, 0), [(Kind::PutResult, None)]);
        let (named, version) = {
            let mut reader = scene.storage.register().expect("a registration");
            let lease = reader.lookup(&key(12), 4, &mut WorkBudget::new(1 << 16));
            let id = lease.expect("premise: key 12 is resident").id();
            let mut facts = Vec::new();
            scene.storage.slot_facts_into(&mut facts).unwrap();
            (id.record_tag(), facts[id.slot_index()].version)
        };
        let put = granted(&mut scene, 1, 10, 2_000);
        open(&scene, LIMITS, (0, 5), 0);
        supplied(&mut scene, 1, 10, put);
        let removal = (scene.owner).invalidate(&key(12), 4, &mut WorkBudget::new(1 << 12));
        assert!(removal.is_ok_and(|done| done.removed.is_some()));
        assert_eq!(seal(&mut scene), 1, "the REMOVE fills one block");
        assert_eq!(
            (
                ended(&mut scene, 1),
                scene.owner.put_report().record_waiters
            ),
            (vec![], 1),
            "the fill waits on behind the block"
        );
        let (_, session) = (scene.storage.attached_pair()).expect("an attached volume");
        let unit = (scene.storage.with_suffix(|log| log.unit(0))).expect("a free capture mutex");
        let at = unit.expect("an open log") as usize * IO_UNIT;
        let block = scene.control.device(at, IO_UNIT);
        let records = whole_block_records(&block, session, 0).expect("the log's first block");
        let [SuffixRecord::Remove { identity, .. }] = records[..] else {
            panic!("one REMOVE: {records:?}")
        };
        assert_eq!(
            (
                identity.key,
                identity.allocation,
                identity.session,
                identity.version
            ),
            (key(12), named, session, version)
        );
    });
}

#[test]
fn an_invalidate_of_a_fill_that_waits_for_the_journal_s_open_ends_it_ahead_of_the_open() {
    waiting_under(required, 2_000, |scene, _| {
        let done = scene
            .owner
            .invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12));
        assert!(
            done.is_ok_and(|done| done.revoked.is_some() && done.removed.is_none()),
            "premise: the key has an attempt and no resident, so the INVALIDATE records nothing"
        );
        scene.turns(3);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(scene, 1),
                report.record_waiters,
                report.failed_publish,
                scene.live()
            ),
            (vec![(Kind::PutError, Some(Status::Contended))], 0, 1, 0),
            "the fill ends with the log unopened, and gives its place back once: {report:?}"
        );
        open_log(scene, 16);
        scene.turns(3);
        assert_eq!(
            (ended(scene, 1), scene.visible(10)),
            (vec![], false),
            "the open publishes no version that the INVALIDATE named"
        );
    });
}
