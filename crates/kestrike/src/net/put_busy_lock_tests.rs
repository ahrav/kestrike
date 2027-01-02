//! Cases for a PUT whose publication finds the pool gate, the shard gate or the capture mutex busy.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;

use super::frame::{Kind, Status};
use super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::put_claim_wait_tests::open_log;
use super::put_tests::{Scene, error, prepare, request, scene_with};
use crate::storage::owner_fixture::{hold_shard, with_pool_held};
use crate::storage::volume_fixture::ServingTime;
use crate::storage::{AFTER_BIND, FillEnd, FillFailure, Observed, WorkBudget};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    Bind,
    Shard,
    Capture,
    Record,
}

const LOCKS: [Lock; 4] = [Lock::Bind, Lock::Shard, Lock::Capture, Lock::Record];

const NAME: u8 = 10;
const BODY: usize = 1_000;

fn object() -> Vec<u8> {
    named(NAME)
}

fn named(name: u8) -> Vec<u8> {
    payload(BODY, 13 + u64::from(name))
}

fn granted(scene: &mut Scene<'_, '_>, wait_ms: u32) -> (u64, u64) {
    granted_at(scene, 1, request(1, 1), NAME, wait_ms)
}

fn granted_at(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    at: u64,
    name: u8,
    wait_ms: u32,
) -> (u64, u64) {
    let begin = scene.frame(peer, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = wait_ms;
    });
    let serial = scene.one(peer, &begin).allocation;
    let header = scene.frame(
        peer,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, BODY as u32, 60_000),
    );
    assert_eq!(scene.one(peer, &header).kind, Kind::PutReady);
    (at, serial)
}

fn supply(scene: &mut Scene<'_, '_>, put: (u64, u64)) {
    supply_named(scene, 1, NAME, put);
}

fn supply_named(scene: &mut Scene<'_, '_>, peer: usize, name: u8, (at, serial): (u64, u64)) {
    let (data, body) = scene.fragment_from(peer, at, serial, name, &named(name), 0);
    scene.inject_edited(peer, &data, &body, |_| {});
}

fn ended(scene: &mut Scene<'_, '_>) -> Vec<(Kind, Option<Status>)> {
    ended_of(scene, 1)
}

fn ended_of(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<(Kind, Option<Status>)> {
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

fn turns_to_publish() -> u64 {
    let mut turns = 0;
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        open_log(&scene, 16);
        let put = granted(&mut scene, 2_000);
        supply(&mut scene, put);
        while scene.owner.put_report().published == 0 {
            scene.turns(1);
            turns += 1;
            assert!(turns < 64, "premise: the free scene publishes");
        }
    });
    turns
}

fn busy(scene: &mut Scene<'_, '_>, lock: Lock, during: impl FnOnce(&mut Scene<'_, '_>)) {
    let storage = scene.storage;
    match lock {
        Lock::Bind => with_pool_held(storage, || during(scene)),
        Lock::Shard => {
            let gate = hold_shard(storage);
            during(scene);
            drop(gate);
        }
        Lock::Capture | Lock::Record => {
            let (ask, asked) = mpsc::channel::<()>();
            let (holds, holding) = mpsc::channel::<()>();
            let (release, released) = mpsc::channel::<()>();
            std::thread::scope(|threads| {
                threads.spawn(move || {
                    if asked.recv().is_err() {
                        return;
                    }
                    let hold = || {
                        holds.send(()).expect("the owner's thread waits");
                        let _ = released.recv();
                    };
                    match lock {
                        Lock::Capture => (storage.with_suffix(|_| hold()))
                            .expect("premise: the capture mutex is free behind the bind"),
                        _ => with_pool_held(storage, hold),
                    }
                });
                AFTER_BIND.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        ask.send(()).expect("the holder waits");
                        holding.recv().expect("the holder took the lock");
                    }));
                });
                during(scene);
                let unreached = AFTER_BIND.with(|hook| hook.borrow_mut().take());
                drop(release);
                assert!(
                    unreached.is_none(),
                    "premise: a publication bound its record"
                );
            });
        }
    }
}

struct Kept {
    rest: (u64, usize),
    serving: Rc<Cell<u64>>,
}

fn kept(lock: Lock, wait_ms: u32, body: impl FnOnce(&mut Scene<'_, '_>, Kept)) {
    let turns = turns_to_publish();
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let serving = Rc::new(Cell::new(0));
        (scene.owner).set_serving_clock(Box::new(ServingTime(Rc::clone(&serving))));
        open_log(&scene, 16);
        let rest = held(&scene);
        let idle = scene.owner.report().retained;
        let put = granted(&mut scene, wait_ms);
        supply(&mut scene, put);
        scene.turns(turns - 1);
        let before = scene.owner.put_report();
        assert_eq!(
            (before.published, before.publish_retried),
            (0, 0),
            "{lock:?}: premise: the next turn publishes"
        );
        busy(&mut scene, lock, |scene| scene.turns(1));
        let report = scene.owner.put_report();
        assert_eq!(
            (
                ended(&mut scene),
                report.publish_retried > 0,
                report.failed_publish,
                report.published,
                scene.live()
            ),
            (vec![], true, 0, 0, 1),
            "{lock:?}: the busy lock refuses nothing and the PUT keeps its fill: {report:?}"
        );
        let census = scene.owner.report().retained;
        assert_eq!(
            (
                census.buffers,
                census.commands,
                census.reservations,
                census.packets - idle.packets
            ),
            (idle.buffers, idle.commands, idle.reservations, 1),
            "{lock:?}: the kept fill holds no buffer and no device command, and its lane keeps the one fragment's packet"
        );
        body(&mut scene, Kept { rest, serving });
    });
}

#[test]
fn a_lock_busy_for_one_turn_leaves_the_put_to_the_next_turn_which_publishes_it() {
    for lock in LOCKS {
        kept(lock, 2_000, |scene, _| {
            let written = scene.owner.volume_report().writes_submitted;
            let retried = scene.owner.put_report().publish_retried;
            scene.turns(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(scene),
                    report.published,
                    report.failed_publish,
                    report.publish_retried - retried,
                    scene.owner.volume_report().writes_submitted - written,
                    scene.visible(NAME)
                ),
                (vec![(Kind::PutResult, None)], 1, 0, 0, 0, true),
                "{lock:?}: the next turn publishes the body written once: {report:?}"
            );
            assert_eq!(scene.fetch(NAME), object(), "{lock:?}");
        });
    }
}

#[test]
fn a_lock_busy_past_the_deadline_ends_the_put_contended_and_its_units_and_slot_come_back() {
    const WAIT_MS: u32 = 30;
    for lock in LOCKS {
        let turns = turns_to_publish();
        scene_with(OWNER, &PRINCIPALS, |mut scene| {
            open_log(&scene, 16);
            let rest = held(&scene);
            let put = granted(&mut scene, WAIT_MS);
            supply(&mut scene, put);
            scene.turns(turns - 1);
            busy(&mut scene, lock, |scene| {
                scene.turns(1);
                let report = scene.owner.put_report();
                assert_eq!(
                    (ended(scene), report.publish_retried > 0, scene.live()),
                    (vec![], true, 1),
                    "{lock:?}: the PUT waits on the busy lock: {report:?}"
                );
                scene.turns(u64::from(WAIT_MS) * 10 + 20);
                let report = scene.owner.put_report();
                assert_eq!(
                    (ended(scene), report.failed_publish, report.published),
                    (vec![(Kind::PutError, Some(Status::Contended))], 1, 0),
                    "{lock:?}: the deadline ends the wait: {report:?}"
                );
            });
            scene.turns(20);
            assert_eq!(
                (scene.live(), held(&scene), scene.visible(NAME)),
                (0, rest, false),
                "{lock:?}: the ended fill gave its place, its slot and its units back"
            );
        });
    }
}

#[test]
fn an_invalidate_of_the_key_between_two_tries_ends_the_put_and_publishes_nothing() {
    for lock in LOCKS {
        kept(lock, 2_000, |scene, kept| {
            let invalidation = scene
                .owner
                .invalidate(&key(NAME), 4, &mut WorkBudget::new(1 << 12))
                .expect("the invalidation is acknowledged beside the kept fill");
            assert!(
                invalidation.revoked.is_some(),
                "{lock:?}: the invalidation revokes the kept fill"
            );
            scene.turns(3);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(scene),
                    report.published,
                    report.failed_publish,
                    scene.visible(NAME)
                ),
                (vec![(Kind::PutError, Some(Status::Contended))], 0, 1, false),
                "{lock:?}: the second try publishes nothing the invalidation covers: {report:?}"
            );
            scene.turns(20);
            assert_eq!((scene.live(), held(scene)), (0, kept.rest), "{lock:?}");
        });
    }
}

#[test]
fn a_serving_token_that_stops_admitting_fills_between_two_tries_ends_the_put_and_publishes_nothing()
{
    for lock in LOCKS {
        kept(lock, 2_000, |scene, kept| {
            let before = scene.owner.put_report();
            kept.serving.set(u64::MAX);
            scene.turns(3);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    report.failed_other - before.failed_other,
                    report.published,
                    report.publish_retried - before.publish_retried,
                    scene.live(),
                    scene.visible(NAME)
                ),
                (1, 0, 0, 0, false),
                "{lock:?}: the upload fails once its token stops admitting fills: {report:?}"
            );
            scene.turns(20);
            assert_eq!(held(scene), kept.rest, "{lock:?}");
        });
    }
}

#[test]
fn the_owner_s_close_between_two_tries_ends_the_put_with_no_reply() {
    for lock in LOCKS {
        kept(lock, 2_000, |scene, _| {
            let now = scene.turn * 100;
            let _ = scene.owner.close(now);
            scene.turns(6);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended(scene),
                    report.published,
                    scene.live(),
                    scene.visible(NAME)
                ),
                (vec![], 0, 0, false),
                "{lock:?}: {report:?}"
            );
        });
    }
}

#[test]
fn a_follower_joined_between_two_tries_reads_the_publication_or_ends_a_fill_kept_with_one_credit() {
    for lock in LOCKS {
        let returned = matches!(lock, Lock::Capture | Lock::Record);
        kept(lock, 2_000, |scene, kept| {
            let before = scene.owner.put_report();
            let follower = scene
                .storage
                .join_fill(&key(NAME), u64::MAX, 4, &mut WorkBudget::new(1 << 12))
                .expect("a follower joins the kept fill");
            scene.turns(1);
            let report = scene.owner.put_report();
            let end = follower.observe(4, &mut WorkBudget::new(1 << 12));
            let expected = match returned {
                true => (Kind::PutError, Some(Status::Contended)),
                false => (Kind::PutResult, None),
            };
            assert_eq!(
                (
                    ended(scene),
                    report.publish_followed,
                    report.failed_publish,
                    report.publish_retried - before.publish_retried,
                    scene.visible(NAME)
                ),
                (
                    vec![expected],
                    u64::from(returned),
                    u64::from(returned),
                    0,
                    !returned
                ),
                "{lock:?}: a try behind the walk returned the row's credit, and a try ahead of it kept both: {report:?}"
            );
            match returned {
                true => assert_eq!(
                    end,
                    Ok(Observed::Ended(FillEnd::Failed(FillFailure::Contended))),
                    "{lock:?}"
                ),
                false => assert!(
                    matches!(end, Ok(Observed::Ended(FillEnd::Published(_)))),
                    "{lock:?}: {end:?}"
                ),
            }
            drop(follower);
            scene.turns(20);
            if returned {
                assert_eq!((scene.live(), held(scene)), (0, kept.rest), "{lock:?}");
            }
        });
    }
}

#[test]
fn two_puts_that_wait_on_a_busy_capture_mutex_leave_a_get_served_and_publish_once_it_is_free() {
    let lock = Lock::Capture;
    {
        let turns = turns_to_publish();
        scene_with(OWNER, &PRINCIPALS, |mut scene| {
            open_log(&scene, 16);
            let resident = granted_at(&mut scene, 1, request(1, 1), 12, 2_000);
            supply_named(&mut scene, 1, 12, resident);
            scene.turns(turns + 20);
            assert_eq!(ended(&mut scene), [(Kind::PutResult, None)]);
            let first = granted_at(&mut scene, 1, request(1, 2), NAME, 2_000);
            let second = granted_at(&mut scene, 0, request(1, 1), 11, 2_000);
            supply_named(&mut scene, 1, NAME, first);
            supply_named(&mut scene, 0, 11, second);
            scene.turns(turns - 1);
            busy(&mut scene, lock, |scene| {
                scene.turns(2);
                let report = scene.owner.put_report();
                assert_eq!(
                    (
                        ended_of(scene, 1),
                        ended_of(scene, 0),
                        report.published,
                        report.failed_publish,
                        scene.live()
                    ),
                    (vec![], vec![], 1, 0, 2),
                    "{lock:?}: both PUTs keep their fills: {report:?}"
                );
                assert!(report.publish_retried >= 1, "{lock:?}: {report:?}");
                let get = scene.get(1, request(0, 1), 12);
                scene.inject(1, &get);
                scene.turns(6);
                let replies: Vec<_> = (scene.sent_whole(1).into_iter())
                    .filter(|(reply, _)| reply.request == get.request && reply.kind != Kind::Parked)
                    .map(|(reply, body)| (reply.kind, reply.key, reply.index, body))
                    .collect();
                assert_eq!(
                    replies,
                    [(Kind::Data, key(12), 0, named(12))],
                    "{lock:?}: a GET reads the resident object whole beside the two waiting PUTs"
                );
                assert_eq!(
                    scene.owner.put_report().published,
                    1,
                    "{lock:?}: both PUTs wait on"
                );
            });
            scene.turns(2);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    ended_of(&mut scene, 1),
                    ended_of(&mut scene, 0),
                    report.published,
                    report.failed_publish,
                    scene.visible(NAME),
                    scene.visible(11)
                ),
                (
                    vec![(Kind::PutResult, None)],
                    vec![(Kind::PutResult, None)],
                    3,
                    0,
                    true,
                    true
                ),
                "{lock:?}: {report:?}"
            );
        });
    }
}
