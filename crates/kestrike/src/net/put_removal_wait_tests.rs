//! A fill whose key has no entry waits while a record that removes an entry of that key stands in a block of the
//! suffix log that is not durable (NO-RESURRECTION of the publication).
//!
//! The scene's volume admits no layout for the log, so its delta writer ends the metadata at the first block that
//! is due. Each case therefore takes a due block out of the log's hands itself: at the return of the publication
//! that was kept, a second thread seals the block and takes it as its writer would, and the case reports the write
//! when it wants the block to land. The removal of each case is `Storage::invalidate`, which removes the entry and
//! records its REMOVE with no coverage committed, as an INVALIDATE does ahead of its answer.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::channel;

use super::frame::{Kind, Status};
use super::owner::DrainStage;
use super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::put_claim_wait_tests::{JOURNAL, open_log};
use super::put_record_wait_tests::{ended, held};
use super::put_tests::{Scene, prepare, request, scene_with};
use crate::storage::checkpoint::UNIT_LEN;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{KEPT_FOR_REMOVAL, Storage, WorkBudget};

/// Grants the PUT of generation `generation` of `peer`, of object `name`, with `wait_ms` to its deadline.
fn granted(
    scene: &mut Scene<'_, '_>,
    (peer, generation): (usize, u64),
    name: u8,
    wait_ms: u32,
) -> (u64, u64) {
    let at = request(1, generation);
    let begin = scene.frame(peer, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = wait_ms;
    });
    let serial = scene.one(peer, &begin).allocation;
    let ready = scene.frame(
        peer,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, 100, 60_000),
    );
    assert_eq!(scene.one(peer, &ready).kind, Kind::PutReady);
    (at, serial)
}

/// Sends the body of a granted PUT and runs ten turns, so its fill is written and reaches its publication.
fn supplied(scene: &mut Scene<'_, '_>, peer: usize, name: u8, (at, serial): (u64, u64)) {
    let object = payload(100, 23);
    let (data, body) = scene.fragment_from(peer, at, serial, name, &object, 0);
    scene.inject_edited(peer, &data, &body, |_| {});
    scene.turns(10);
}

/// Runs `f` over the log of `storage`.
fn logged<T>(
    storage: &Storage<TestPlatform>,
    f: impl FnOnce(&mut crate::storage::SuffixLog) -> T,
) -> T {
    storage.with_suffix(f).expect("the capture mutex is free")
}

/// Seals the log's open block whatever its age and writes every sealed block.
pub(super) fn land_all(storage: &Storage<TestPlatform>) {
    logged(storage, |log| {
        log.seal_cut();
        while let Some(lsn) = log.take(&mut [0; UNIT_LEN]) {
            log.written(lsn);
        }
    });
}

/// What a case does to the log at the return of a publication that was kept for a removal's block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// The block that is due is sealed and taken for its write, which stays out.
    Submitted,
    /// As `Submitted`, and the write is reported, so the block is durable ahead of the PUT's park.
    Landed,
    /// The log is closed, which drops its open block with the REMOVE.
    Closed,
}

/// Runs `put`, in which one publication is kept for a removal's block, and does `behind` to the log at that
/// publication's return, ahead of the PUT's park. Returns when the log's writer had next to look at it as the hook
/// found it, and the block that the log handed out, `None` behind a close.
fn kept(
    scene: &mut Scene<'_, '_>,
    behind: Behind,
    put: impl FnOnce(&mut Scene<'_, '_>),
) -> (Option<u64>, Option<u64>) {
    let storage = scene.storage;
    let (ask, asked) = channel();
    let (done, taken) = channel();
    let found = Rc::new(Cell::new(None));
    std::thread::scope(|scope| {
        scope.spawn(move || {
            if asked.recv().is_err() {
                return;
            }
            let taken = logged(storage, |log| {
                let due = log.due();
                if behind == Behind::Closed {
                    log.close();
                    return (due, None);
                }
                due.inspect(|due| log.flush_due(*due));
                let lsn = log.take(&mut [0; UNIT_LEN]);
                if let (Behind::Landed, Some(lsn)) = (behind, lsn) {
                    log.written(lsn);
                }
                (due, lsn)
            });
            done.send(taken).expect("the publication waits");
        });
        let seen = Rc::clone(&found);
        KEPT_FOR_REMOVAL.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                ask.send(()).expect("the second thread waits");
                seen.set(taken.recv().ok());
            }));
        });
        put(scene);
        let unreached = KEPT_FOR_REMOVAL.with(|hook| hook.borrow_mut().take());
        assert!(
            unreached.is_none(),
            "premise: a publication was kept for a removal's block; the form with no question publishes the fill"
        );
    });
    found.get().expect("the second thread answered")
}

/// The log's durable end and its certified end.
fn ends(scene: &Scene<'_, '_>) -> (u64, u64) {
    logged(scene.storage, |log| {
        (log.durable(), log.recorded().certified)
    })
}

/// A scene over an open log in which object 10 was published by peer 0, its INSERT's block was written, and the
/// object was then removed: its REMOVE stands in the log's open block, which is not durable. `body` gets the scene
/// and that block.
fn removed(body: impl FnOnce(&mut Scene<'_, '_>, u64)) {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        open_log(&scene, 16);
        let put = granted(&mut scene, (0, 1), 10, 2_000);
        supplied(&mut scene, 0, 10, put);
        assert_eq!(ended(&mut scene, 0), [(Kind::PutResult, None)]);
        land_all(scene.storage);
        let block = ends(&scene).0;
        let gone = (scene.storage).invalidate(&key(10), 4, &mut WorkBudget::new(1 << 20));
        assert!(
            gone.is_ok_and(|gone| gone.removed.is_some()) && !scene.visible(10),
            "premise: the object is removed, and its REMOVE is recorded"
        );
        assert_eq!(
            ends(&scene).0,
            block,
            "premise: the REMOVE's block {block} is not durable"
        );
        body(&mut scene, block);
    });
}

/// [`removed`], and a PUT of object 10 by peer 1 with `wait_ms` to its deadline, whose fill is written and whose
/// publication was kept for the REMOVE's block, with `behind` done to the log at its return.
fn waiting(wait_ms: u32, behind: Behind, body: impl FnOnce(&mut Scene<'_, '_>, u64)) {
    removed(|scene, block| {
        let (_, taken) = kept(scene, behind, |scene| {
            let put = granted(scene, (1, 1), 10, wait_ms);
            supplied(scene, 1, 10, put);
        });
        assert_eq!(taken, (behind != Behind::Closed).then_some(block));
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(scene, 1),
                (report.removal_waiters, report.removal_waits),
                (report.record_waiters, report.record_waits),
                (report.failed_publish, scene.live(), scene.visible(10)),
            ),
            (vec![], (1, 1), (0, 0), (0, 1, false)),
            "the fill waits with its body written, in a count of its own, and no reader reads it: {report:?}"
        );
        body(scene, block);
    });
}

/// The publication that is kept sends the removal's block ahead of its gathering time: the open block is due at
/// its first record, where it was due one flush interval behind it. Once the block's write is reported, the next
/// pass publishes the fill. Nothing certified a block meanwhile, so the wait ends at the durable end and needs no
/// step of the store.
#[test]
fn a_fill_whose_key_s_removal_is_not_durable_waits_written_and_publishes_once_the_removal_s_block_is_written()
 {
    removed(|scene, block| {
        let gathered = logged(scene.storage, |log| log.due());
        let (hastened, taken) = kept(scene, Behind::Submitted, |scene| {
            let put = granted(scene, (1, 1), 10, 2_000);
            supplied(scene, 1, 10, put);
        });
        assert_eq!(
            (
                gathered.zip(hastened).map(|(late, early)| late - early),
                taken
            ),
            (Some(u64::from(JOURNAL.flush_ns)), Some(block)),
            "the kept publication sent the REMOVE's block ahead by its whole flush interval"
        );
        scene.turns(5);
        let report = scene.owner.put_report();
        assert_eq!(
            (ended(scene, 1), report.removal_waiters, scene.visible(10)),
            (vec![], 1, false),
            "while the block's write is out, the fill waits and no reader reads it: {report:?}"
        );
        logged(scene.storage, |log| log.written(block));
        scene.turns(2);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(scene, 1),
                (report.published, report.failed_publish),
                (report.removal_waiters, report.removal_waits),
                (scene.live(), scene.visible(10)),
            ),
            (vec![(Kind::PutResult, None)], (2, 0), (0, 1), (0, true)),
            "{report:?}"
        );
        assert_eq!(
            ends(scene),
            (block + 1, 0),
            "the durable end passed the block, and the certified end stands at the log's start"
        );
    });
}

/// A fill of another key asks as if no fill waited: it publishes inside the turns of an unhindered upload, while
/// the fill of the removed key still waits. A waiter that counted among the record waiters would park it.
#[test]
fn a_fill_of_another_key_publishes_beside_a_fill_that_waits_for_a_removal_s_block() {
    waiting(2_000, Behind::Submitted, |scene, _| {
        let other = granted(scene, (0, 2), 11, 2_000);
        supplied(scene, 0, 11, other);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(scene, 0),
                ended(scene, 1),
                (report.removal_waiters, report.record_waiters),
                scene.visible(11),
            ),
            (vec![(Kind::PutResult, None)], vec![], (1, 0), true),
            "{report:?}"
        );
    });
}

/// The block lands behind the publication's question and ahead of the PUT's park. The PUT compares the stamp it
/// read ahead of the question, so the next pass asks again and publishes. A stamp read behind the answer equals
/// the stamp behind the landing, and the PUT would sleep to its deadline.
#[test]
fn a_removal_s_block_that_lands_between_the_question_and_the_park_wakes_the_fill() {
    removed(|scene, block| {
        let (_, taken) = kept(scene, Behind::Landed, |scene| {
            let put = granted(scene, (1, 1), 10, 2_000);
            supplied(scene, 1, 10, put);
        });
        let report = scene.owner.put_report();
        assert_eq!(
            (
                taken,
                ended(scene, 1),
                (report.removal_waits, report.removal_waiters),
                report.published,
                scene.visible(10),
            ),
            (Some(block), vec![(Kind::PutResult, None)], (1, 0), 2, true),
            "{report:?}"
        );
    });
}

/// A block that never lands leaves the fill to its deadline: the wait ends one answer ahead of it with the status
/// of a refused record, as a wait for the journal's room does, and the fill gives back what it held. The block
/// never lands where its write stays out, and where the log's close dropped its open block with the REMOVE.
#[test]
fn the_wait_for_a_removal_s_block_ends_one_answer_ahead_of_the_put_s_deadline_with_object_pressure_and_its_slot_and_units_come_back()
 {
    const WAIT_MS: u32 = 300;
    for behind in [Behind::Submitted, Behind::Closed] {
        removed(|scene, _| {
            let rest = held(scene);
            let begun = scene.turn * 100;
            kept(scene, behind, |scene| {
                let put = granted(scene, (1, 1), 10, WAIT_MS);
                supplied(scene, 1, 10, put);
            });
            let deadline = begun + u64::from(WAIT_MS) * 1_000;
            let before = scene.owner.put_report();
            assert_eq!(before.removal_waiters, 1, "premise: the fill waits");
            while scene.turn * 100 < deadline - 20_000 {
                scene.turns(1);
            }
            assert_eq!(
                (ended(scene, 1), scene.owner.put_report().removal_waiters),
                (vec![], 1),
                "{behind:?}: the fill waits to within 20 ms of its deadline"
            );
            while scene.turn * 100 < deadline - 2_000 {
                scene.polls(1);
            }
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(scene, 1),
                    report.failed_publish - before.failed_publish,
                    (report.removal_waiters, report.record_waiters),
                    report.published - before.published,
                ),
                (
                    vec![(Kind::PutError, Some(Status::ObjectPressure))],
                    1,
                    (0, 0),
                    0
                ),
                "{behind:?}: the wait ends ahead of the deadline at which the client gives up: {report:?}"
            );
            scene.turns(20);
            assert_eq!(
                (scene.live(), held(scene), scene.visible(10)),
                (0, rest, false),
                "{behind:?}: the ended fill gave its place, its slot and its units back"
            );
        });
    }
}

#[derive(Debug, Clone, Copy)]
enum Ending {
    StorageClosed,
    Drained,
    OwnerClosed,
    Invalidated,
}

/// Each end of the tenure and an INVALIDATE of the waiting key end the wait at once, 30 s ahead of the deadline.
#[test]
fn a_closed_storage_a_drain_a_close_and_an_invalidate_of_its_key_each_end_a_fill_that_waits_for_a_removal_s_block()
 {
    let endings = [
        (Ending::StorageClosed, Some(Status::Closed)),
        (Ending::Drained, Some(Status::OwnerUnavailable)),
        (Ending::OwnerClosed, None),
        (Ending::Invalidated, Some(Status::Contended)),
    ];
    for (ending, status) in endings {
        waiting(30_000, Behind::Submitted, |scene, _| {
            let now = scene.turn * 100;
            match ending {
                Ending::StorageClosed => scene.storage.close(),
                Ending::Drained => scene.owner.drain(DrainStage::Fills, now),
                Ending::OwnerClosed => {
                    let _ = scene.owner.close(now);
                }
                Ending::Invalidated => {
                    let done = scene
                        .owner
                        .invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12));
                    assert!(
                        done.is_ok_and(|done| done.revoked.is_some()),
                        "premise: the INVALIDATE revokes the waiting fill's attempt"
                    );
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
                    (report.removal_waiters, report.published),
                    scene.live(),
                ),
                (expected, (0, 1), 0),
                "{ending:?}: the waiting fill ends inside six turns and publishes nothing: {report:?}"
            );
        });
    }
}
