//! Single- and multi-extent PUTs both wait when the requested extent exceeds the longest free run.
//!
//! The fragmented volume's longest free run is at most 41 units. The PUT keeps its request slot and fill record
//! while its reply remains pending.

use super::frame::{Kind, Status};
use super::owner::{DrainStage, OwnerConfig};
use super::owner_drain_tests::{commits, fenced};
use super::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS, client_config, key};
use super::parked_tests::drive;
use super::put::{PutConfig, PutReport, take_progress_visits};
use super::put_record_wait_tests::{ended, supplied};
use super::put_tests::{
    Scene, error, escrow, fragmentable_storage, one_extent, pin_holes, prepare, request,
    run_wait_scene, scene_over, three_extents,
};
use super::put_waiter_bound_tests::settle;
use super::upload::UploadOutcome;
use crate::failover::records::{Layout, Suffix};
use crate::storage::checkpoint::SuffixLimits;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    CacheVersion, ExtentReservation, IO_UNIT, Readiness, RefusalReason, ReserveError,
    SubmitRefusal, SuffixShort, WorkBudget,
};

type Lane = Client<Shared, MemLog>;

/// `UNITS` exceeds the fragmented volume's 41-unit upper bound on free-run length.
const UNITS: u32 = 50;

fn refusals(report: &PutReport) -> (u64, u64, u64, u64) {
    (
        report.reserve_refused,
        report.reserve_refused_payload,
        report.run_wait_refused,
        report.failed_other,
    )
}

fn held(scene: &Scene<'_, '_>) -> (u64, usize) {
    let domain = scene.storage.domain_report().expect("a live storage");
    (domain.free_units, domain.filling_slots)
}

fn answers(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<(Kind, Option<Status>)> {
    let replies = scene.replies(peer);
    replies
        .iter()
        .map(|reply| (reply.kind, error(reply)))
        .collect()
}

#[test]
fn a_one_extent_prepare_with_no_free_run_waits_and_reaches_ready_once_a_run_forms() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let (before, rest) = (scene.owner.put_report(), held(&scene));
        let written = scene.owner.volume_report().writes_submitted;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            answers(&mut scene, 1),
            [],
            "a PREPARE of one extent that finds no free run waits for one; the wrong form ends it \
             StoragePressure in its own poll"
        );
        assert_eq!(
            scene.storage.domain_report().unwrap().kept_run,
            u64::from(UNITS),
            "premise: the claim found no run of its {UNITS} units and raised the kept run to them"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.run_waiters,
                scene.owner.waiting_placements(),
                scene.live()
            ),
            (1, 1, 1),
            "the PUT is the one run waiter: {report:?}"
        );
        assert_eq!(report.run_waits, before.run_waits + 1, "{report:?}");
        assert_eq!(refusals(&report), refusals(&before), "{report:?}");
        assert_eq!(
            (held(&scene), escrow(&scene)),
            (rest, 0),
            "a waiting claim holds no unit, no slot and no promise"
        );
        for poll in 1..=6 {
            if poll == 3 {
                let resent = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS));
                scene.inject(1, &resent);
            }
            scene.polls(1);
            let replies = scene.replies(1);
            let drawn: Vec<_> = replies
                .iter()
                .map(|reply| (reply.kind, reply.allocation))
                .collect();
            let owed = if poll == 3 {
                vec![(Kind::PutAuthority, serial)]
            } else {
                vec![]
            };
            assert_eq!(
                drawn, owed,
                "poll {poll}: the waiter's PREPARE that comes again draws the PUT's AUTHORITY, and a poll with \
                 no frame of its client draws nothing; the wrong form leaves that PREPARE unanswered"
            );
            let report = scene.owner.put_report();
            assert_eq!(
                (report.run_waiters, report.run_waits),
                (1, before.run_waits + 1 + poll),
                "poll {poll}: one run wait a poll: {report:?}"
            );
            assert_eq!(
                refusals(&report),
                refusals(&before),
                "poll {poll}: {report:?}"
            );
            assert_eq!(held(&scene), rest, "poll {poll}");
            assert_eq!(
                scene.owner.volume_report().writes_submitted,
                written,
                "poll {poll}: a waiting claim writes nothing, so a restart finds nothing of it"
            );
        }
        pins.remove(0).cancel().unwrap();
        scene.polls(4);
        assert_eq!(
            answers(&mut scene, 1),
            [(Kind::PutReady, None)],
            "the waiter claims the run two joined holes make; the wrong form never claims again"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.run_waiters,
                scene.owner.waiting_placements(),
                scene.live()
            ),
            (0, 0, 1),
            "the PUT that claimed left the count: {report:?}"
        );
        assert_eq!(refusals(&report), refusals(&before), "{report:?}");
        assert_eq!(
            held(&scene),
            (rest.0 + 1 - u64::from(UNITS), rest.1),
            "the fill holds its units in the pin's slot count: one pin returned, one fill claimed"
        );
        drop(pins);
    });
}

#[test]
fn of_two_fills_at_once_the_second_waits_for_a_second_run_and_with_two_runs_neither_waits() {
    for runs in [1_usize, 2] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let mut pins = pin_holes(scene.storage, 8);
            settle(&mut scene);
            for run in 0..runs {
                let pin = pins.remove(run);
                pin.cancel()
                    .expect("pins 0 and 2 return: holes 0 and 1 join, then holes 2 and 3");
            }
            let at = request(1, 1);
            let serials =
                [(0, 10), (1, 11)].map(|(peer, name)| (peer, name, scene.begin(peer, at, name)));
            let before = scene.owner.put_report();
            for (peer, name, serial) in serials {
                let header =
                    scene.frame(peer, Kind::PutPrepare, at, name, one_extent(serial, UNITS));
                scene.inject(peer, &header);
            }
            scene.polls(4);
            let mut seen: Vec<_> = (0..2).flat_map(|peer| answers(&mut scene, peer)).collect();
            assert_eq!(
                seen,
                vec![(Kind::PutReady, None); runs],
                "{runs} runs: each run serves one fill and no fill is refused"
            );
            let report = scene.owner.put_report();
            let waiting = 2 - runs as u32;
            assert_eq!(
                (
                    report.run_waiters,
                    scene.owner.waiting_placements(),
                    scene.live()
                ),
                (waiting, waiting, 2),
                "{runs} runs: the fill without a run waits: {report:?}"
            );
            assert_eq!(
                refusals(&report),
                refusals(&before),
                "{runs} runs: {report:?}"
            );
            if runs == 2 {
                assert_eq!(
                    report.run_waits, before.run_waits,
                    "two runs: neither fill waited: {report:?}"
                );
            } else {
                super::put::take_proven_run_waits();
                scene.polls(3);
                assert_eq!(
                    super::put::take_proven_run_waits(),
                    3,
                    "one run: the first fill's claim left the run bound above the longest run and the \
                     waiter's refused claim stored it, so each pass proves the wait from the bound; the \
                     wrong form claims under the pool gate each pass"
                );
                pins.remove(1).cancel().unwrap();
                scene.polls(4);
                seen = (0..2).flat_map(|peer| answers(&mut scene, peer)).collect();
                assert_eq!(
                    seen,
                    [(Kind::PutReady, None)],
                    "one run: the second fill claims the second run"
                );
                let report = scene.owner.put_report();
                assert_eq!(
                    (report.run_waiters, scene.live()),
                    (0, 2),
                    "one run: {report:?}"
                );
                assert_eq!(refusals(&report), refusals(&before), "one run: {report:?}");
            }
            drop(pins);
        });
    }
}

/// An INVALIDATE of a waiting upload's key leaves the upload nothing to publish. It waits alone and no run forms, so no
/// pass makes a claim for it. The wrong form leaves it to the visit of a pass: it then keeps its place, and the later
/// ones behind it, until a run forms or its span ends.
#[test]
fn an_invalidation_of_a_waiting_claim_s_key_ends_it_in_the_next_turn_and_it_takes_no_later_run() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let rest = held(&scene);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS));
        scene.inject(1, &header);
        scene.polls(2);
        assert_eq!(
            (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
            (vec![], 1),
            "premise: the claim waits"
        );
        let before = scene.owner.put_report();
        let invalidation = scene
            .owner
            .invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12))
            .expect("the invalidation is acknowledged while the claim waits");
        assert_eq!(
            (invalidation.removed, invalidation.revoked.is_some()),
            (None, true),
            "premise: the key has no object, and the invalidation revokes the waiter's attempt"
        );
        scene.polls(1);
        assert_eq!(
            answers(&mut scene, 1),
            [(Kind::PutError, Some(Status::Contended))]
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.run_waiters,
                scene.owner.waiting_placements(),
                scene.live()
            ),
            (0, 0, 0),
            "the ended waiter left the count: {report:?}"
        );
        assert_eq!(
            (report.reserve_refused, report.failed_other),
            (before.reserve_refused + 1, before.failed_other + 1),
            "the end is one reservation refusal: {report:?}"
        );
        pins.remove(0).cancel().unwrap();
        scene.polls(8);
        assert_eq!(
            (answers(&mut scene, 1), held(&scene)),
            (vec![], (rest.0 + 1, rest.1 - 1)),
            "one pin returned, and the run that forms is nobody's"
        );
        assert!(!scene.visible(10), "the invalidated key has no object");
        drop(pins);
    });
}

/// The timer ends an upload ahead of the look for those that an INVALIDATE revoked. The turn behind this INVALIDATE is
/// the one in which the wait's span ends, and its client hears `Contended`, as it does in each earlier turn. The
/// first scene finds that turn. The wrong form answers that the storage is short of a run.
#[test]
fn an_invalidation_a_turn_ahead_of_the_end_of_a_run_wait_s_span_is_the_cause_that_the_client_hears()
{
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SHORT_SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    let mut last = None;
    for status in [Status::StoragePressure, Status::Contended] {
        run_wait_scene(fragmentable_storage(), config, |mut scene| {
            let pins = pin_holes(scene.storage, 8);
            settle(&mut scene);
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
            let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS));
            scene.inject(1, &header);
            scene.polls(1);
            let before = scene.owner.put_report();
            while scene.owner.put_report().run_waiters == 1 && last != Some(scene.turn) {
                scene.polls(1);
            }
            if last.replace(scene.turn - 1).is_some() {
                let done = (scene.owner).invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12));
                assert!(
                    done.is_ok_and(|done| done.revoked.is_some()) && scene.live() == 1,
                    "premise: the upload still waits, and the INVALIDATE revokes its attempt"
                );
                scene.polls(1);
            }
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    report.reserve_refused - before.reserve_refused,
                    report.reserve_refused_payload - before.reserve_refused_payload,
                    (report.run_waiters, scene.live())
                ),
                (
                    vec![(Kind::PutError, Some(status))],
                    1,
                    u64::from(status == Status::StoragePressure),
                    (0, 0)
                ),
                "{report:?}"
            );
            drop(pins);
        });
    }
}

#[test]
fn a_run_waiter_ends_at_the_client_s_resend_span_and_a_served_one_keeps_its_own_deadline() {
    const SPAN_US: u64 = 63_000;
    const OWN_MS: u32 = 2_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    for (sequence, served) in [(false, false), (false, true), (true, false), (true, true)] {
        run_wait_scene(fragmentable_storage(), config, |mut scene| {
            let case = format!("sequence {sequence}, served {served}");
            let mut pins = pin_holes(scene.storage, 8);
            settle(&mut scene);
            let at = request(1, 1);
            let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| {
                header.remaining_ms = OWN_MS;
            });
            let serial = scene.one(1, &begin).allocation;
            let header = if sequence {
                scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial))
            } else {
                scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS))
            };
            let began = scene.turn * 100;
            scene.inject(1, &header);
            scene.polls(1);
            assert_eq!(
                (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
                (vec![], 1),
                "{case}: premise: the PREPARE waits"
            );
            if served {
                scene.polls(20);
                for pin in pins.drain(..3) {
                    pin.cancel().unwrap();
                }
                scene.polls(10);
                assert_eq!(
                    (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
                    (vec![(Kind::PutReady, None)], 0),
                    "{case}: premise: the waiter is served inside the span"
                );
            }
            while (scene.turn + 10) * 100 < began + SPAN_US {
                scene.polls(1);
            }
            assert_eq!(
                (answers(&mut scene, 1), scene.live()),
                (vec![], 1),
                "{case}: the PUT stands ten polls ahead of the span's end, with no frame from its client"
            );
            scene.polls(12);
            let report = scene.owner.put_report();
            if served {
                assert_eq!(
                    (answers(&mut scene, 1), scene.live()),
                    (vec![], 1),
                    "{case}: a served PUT keeps the deadline of its BEGIN, {OWN_MS} ms; the wrong form ends it \
                     at the span of its wait: {report:?}"
                );
            } else {
                assert_eq!(
                    answers(&mut scene, 1),
                    [(Kind::PutError, Some(Status::StoragePressure))],
                    "{case}: a waiter whose client sends nothing more ends at the span of that client's \
                     resends; the wrong form holds its place to the deadline of its BEGIN, {OWN_MS} ms"
                );
                assert_eq!(
                    (
                        report.run_waiters,
                        scene.owner.waiting_placements(),
                        scene.live()
                    ),
                    (0, 0, 0),
                    "{case}: the ended waiter left the count: {report:?}"
                );
            }
            drop(pins);
        });
    }
}

#[test]
fn a_client_whose_fill_finds_no_run_hears_storage_pressure_inside_its_resends() {
    let upload = client_config(0).upload;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: u64::from(upload.attempts) * upload.retry_us,
            ..OWNER.put
        },
        ..OWNER
    };
    run_wait_scene(fragmentable_storage(), config, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let id = scene.clients[0]
            .put(key(10), CacheVersion(0), scene.turn * 100, 2_000_000)
            .expect("the client admits its PUT");
        let metadata_len = UNITS * IO_UNIT as u32 - 2048;
        let (mut prepared, mut waited) = (false, false);
        for _ in 0..1_000 {
            prepared = prepared
                || scene.clients[0]
                    .prepare(id, metadata_len, 1, 60_000)
                    .is_ok();
            drive(&mut scene, 1);
            waited |= scene.owner.put_report().run_waiters == 1;
            if scene.clients[0].put_outcome(id).is_some() {
                break;
            }
        }
        assert!(waited, "premise: the client's fill waited for a run");
        assert_eq!(
            scene.clients[0].put_outcome(id),
            Some(UploadOutcome::Failed(Status::StoragePressure)),
            "a span of the client's resends times its retry time leaves the owner's answer one retry time \
             to arrive; the wrong form waits out the client's whole ladder and the client ends Unknown"
        );
        assert_eq!(scene.owner.put_report().run_waiters, 0);
        drop(pins);
    });
}

#[test]
fn a_prepare_that_arrives_beside_a_waiter_leaves_the_run_to_the_waiter() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let waiting = scene.begin(1, at, 10);
        let fresh = scene.begin(0, at, 11);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(waiting, UNITS));
        scene.inject(1, &header);
        scene.polls(2);
        assert_eq!(
            (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
            (vec![], 1),
            "premise: the first fill waits for a run"
        );
        pins.remove(0).cancel().unwrap();
        let header = scene.frame(0, Kind::PutPrepare, at, 11, one_extent(fresh, UNITS));
        scene.inject(0, &header);
        scene.polls(4);
        assert_eq!(
            (answers(&mut scene, 1), answers(&mut scene, 0)),
            (vec![(Kind::PutReady, None)], vec![]),
            "one run stands for two fills: the fill that waited claims it, and the PREPARE that arrived in \
             the turn of the run waits behind it; the wrong form claims at the PREPARE, ahead of the \
             waiters' pass, and the waiter loses each run to the next fresh PREPARE"
        );
        let before = scene.owner.put_report();
        assert_eq!(
            (
                before.run_waiters,
                scene.owner.waiting_placements(),
                scene.live()
            ),
            (1, 1, 2),
            "the fresh fill is the one waiter: {before:?}"
        );
        pins.remove(1).cancel().unwrap();
        scene.polls(4);
        assert_eq!(
            answers(&mut scene, 0),
            [(Kind::PutReady, None)],
            "the fill that waited behind claims the second run"
        );
        let report = scene.owner.put_report();
        assert_eq!((report.run_waiters, scene.live()), (0, 2), "{report:?}");
        assert_eq!(refusals(&report), refusals(&before), "{report:?}");
        drop(pins);
    });
}

#[test]
fn a_waiting_claim_s_retry_at_a_busy_pool_gate_keeps_it_waiting() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS));
        scene.inject(1, &header);
        scene.polls(2);
        assert_eq!(
            (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
            (vec![], 1),
            "premise: the claim waits"
        );
        pins.remove(0).cancel().unwrap();
        let before = scene.owner.put_report();
        let storage = scene.storage;
        crate::storage::owner_fixture::with_pool_held(storage, || scene.polls(1));
        let report = scene.owner.put_report();
        assert_eq!(
            (report.run_waiters, report.place_waits, report.run_waits),
            (1, before.place_waits + 1, before.run_waits),
            "the returned pin raised the run bound, so the retry tries the gate, finds it busy and counts \
             one place wait, as a waiting placement's does; the wrong form ends the PUT Contended: {report:?}"
        );
        assert_eq!(refusals(&report), refusals(&before), "{report:?}");
        scene.polls(4);
        assert_eq!(
            answers(&mut scene, 1),
            [(Kind::PutReady, None)],
            "the free gate lets the next retry claim the run"
        );
        let report = scene.owner.put_report();
        assert_eq!((report.run_waiters, scene.live()), (0, 1), "{report:?}");
        assert_eq!(refusals(&report), refusals(&before), "{report:?}");
        drop(pins);
    });
}

#[test]
fn a_waiting_claim_that_meets_the_clean_reserve_waits_on_and_its_span_s_end_counts_that_refusal() {
    const SPAN_US: u64 = 4_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    run_wait_scene(fragmentable_storage(), config, |mut scene| {
        let mut pins = pin_holes(scene.storage, 3);
        settle(&mut scene);
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let promising = scene.begin(0, at, 11);
        let began = scene.turn * 100;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS));
        scene.inject(1, &header);
        scene.polls(1);
        let header = scene.frame(0, Kind::PutPrepare, at, 11, three_extents(promising));
        scene.inject(0, &header);
        scene.polls(1);
        let before = scene.owner.put_report();
        let claimable = scene.storage.domain_report().unwrap().claimable_units;
        assert!(
            claimable + 1 < u64::from(UNITS),
            "premise: beside the promise the {claimable} claimable units, and the pin's one, are fewer \
             than the claim's {UNITS}"
        );
        assert_eq!(
            (answers(&mut scene, 1), before.run_waiters),
            (vec![], 2),
            "the placement's refused pass stored the run bound, so the waiting claim's retry runs and meets \
             the clean reserve beside the promise; it waits on for units, as a placement that holds its \
             promise does; the wrong form ends it StoragePressure at that claim: {before:?}"
        );
        pins.remove(0).cancel().unwrap();
        scene.polls(3);
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(&mut scene, 1), scene.live()),
            (vec![], 2),
            "two holes joined and the run bound rose, so the waiter claims again and waits on: {report:?}"
        );
        assert_eq!(refusals(&report), refusals(&before), "{report:?}");
        while scene.turn * 100 < began + SPAN_US + 400 && scene.live() == 2 {
            scene.polls(1);
        }
        assert_eq!(
            answers(&mut scene, 1),
            [(Kind::PutError, Some(Status::StoragePressure))],
            "the waiter ends at the span of its wait"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.reserve_refused_clean_reserve,
                report.reserve_refused_payload,
                report.reserve_refused
            ),
            (
                before.reserve_refused_clean_reserve + 1,
                before.reserve_refused_payload,
                before.reserve_refused + 1
            ),
            "the end counts in the part of the waiter's last refusal, the clean reserve; the wrong form \
             counts every span's end as a claim that found no run: {report:?}"
        );
        drop(pins);
    });
}

/// Opens the owner's suffix log by the storage's own call, under the owner's shard and session, with its reserved
/// end `end` blocks from its start and limits under which no flush comes due inside a scene, so each record stands
/// in the open block and the head stays at the start.
pub(super) fn asks_until(scene: &mut Scene<'_, '_>, (at, serial): (u64, u64), until_us: u64) {
    while scene.turn * 100 < until_us {
        let shape = prepare(serial, 100, 60_000);
        let again = scene.frame(1, Kind::PutPrepare, at, 10, shape);
        scene.inject(1, &again);
        scene.polls(10);
        let replies = answers(scene, 1);
        assert_eq!(
            replies,
            [(Kind::PutAuthority, None)],
            "the owner holds the PUT, which waits"
        );
    }
}

pub(super) const JOURNAL: SuffixLimits = SuffixLimits {
    flush_ns: u32::MAX,
    queue_blocks: 8,
    oldest_ns: 1 << 41,
    uncertified: 16,
    rest_ns: 50_000_000,
};

pub(super) fn open_log(scene: &Scene<'_, '_>, end: u64) {
    open_log_over(
        scene,
        (JOURNAL, crate::failover::sim::layout()),
        (0, end),
        0,
    );
}

pub(super) fn open_log_over(
    scene: &Scene<'_, '_>,
    (limits, layout): (SuffixLimits, Layout),
    (start, end): (u64, u64),
    floor: u64,
) {
    let tenure = scene.owner.tenure();
    let identity = (crate::storage::Crc32c::detect(), tenure.shard());
    let own = Suffix {
        session: tenure.get(),
        start,
        certified: start,
        end,
    };
    let opened =
        (scene.storage).with_suffix(|log| log.open(identity, (limits, &layout), own, floor));
    assert_eq!(
        opened,
        Ok(true),
        "premise: the log opens under the owner's tenure"
    );
}

/// The wrong form grants the PREPARE at once: the client then sends its bytes, the fill writes them, and the
/// publication's record is refused at the reserved end, so the PUT ends `ObjectPressure` behind its bytes.
#[test]
fn a_prepare_short_of_journal_room_waits_while_its_client_asks_and_ends_object_pressure_one_answer_ahead_of_its_deadline()
 {
    const SPAN_US: u64 = 63_000;
    const WAIT_MS: u32 = 200;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    for extended in [true, false] {
        run_wait_scene(fragmentable_storage(), config, |mut scene| {
            let case = format!("extended {extended}");
            // The widest record's last block lies five blocks past the head at the most, so a reserved end five
            // blocks ahead holds no record for certain, and one sixteen blocks ahead holds three.
            open_log(&scene, 5);
            assert_eq!(
                scene.storage.suffix_admits(1),
                Some(Err(SuffixShort::Room)),
                "{case}"
            );
            let object = super::owner_tests::payload(100, 23);
            let at = request(1, 1);
            let begun = scene.turn * 100;
            let begin = scene.frame(1, Kind::PutBegin, at, 10, |header| {
                header.remaining_ms = WAIT_MS;
            });
            let serial = scene.one(1, &begin).allocation;
            let (before, rest) = (scene.owner.put_report(), held(&scene));
            let written = scene.owner.volume_report().writes_submitted;
            let header = scene.frame(
                1,
                Kind::PutPrepare,
                at,
                10,
                super::put_tests::prepare(serial, 100, 60_000),
            );
            let began = scene.turn * 100;
            scene.inject(1, &header);
            scene.polls(3);
            assert_eq!(
                answers(&mut scene, 1),
                [],
                "{case}: the PREPARE draws no reply"
            );
            asks_until(&mut scene, (at, serial), began + 2 * SPAN_US);
            let report = scene.owner.put_report();
            assert_eq!(
                (answers(&mut scene, 1), report.run_waiters, held(&scene)),
                (vec![], 1, rest),
                "{case}: the PREPARE waits with no claim and no grant: {report:?}"
            );
            if extended {
                (scene.storage.with_suffix(|log| log.extend(16)))
                    .expect("the capture mutex is free");
                assert_eq!(
                    (
                        scene.storage.suffix_admits(3),
                        scene.storage.suffix_admits(4)
                    ),
                    (Some(Ok(())), Some(Err(SuffixShort::Room))),
                    "{case}"
                );
                scene.polls(2);
                let report = scene.owner.put_report();
                assert_eq!(
                    (answers(&mut scene, 1), report.run_waiters),
                    (vec![(Kind::PutReady, None)], 0),
                    "{case}: the claim follows the room: {report:?}"
                );
                let (data, body) = scene.fragment_from(1, at, serial, 10, &object, 0);
                scene.inject_edited(1, &data, &body, |_| {});
                scene.turns(10);
                let report = scene.owner.put_report();
                assert_eq!(
                    (
                        report.published - before.published,
                        report.failed_publish,
                        report.refused_journal
                    ),
                    (1, 0, 0),
                    "{case}: the granted PUT publishes: {report:?}"
                );
                return;
            }
            let deadline = begun + u64::from(WAIT_MS) * 1_000;
            asks_until(&mut scene, (at, serial), deadline - 4_000);
            while scene.turn * 100 < deadline - 2_000 {
                scene.polls(1);
            }
            let report = scene.owner.put_report();
            assert_eq!(
                answers(&mut scene, 1),
                [(Kind::PutError, Some(Status::ObjectPressure))],
                "{case}: the wait ends ahead of the deadline with the journal's status: {report:?}"
            );
            assert_eq!(
                (
                    report.refused_journal,
                    report.failed_publish,
                    report.run_waiters,
                    scene.live(),
                    held(&scene),
                    scene.owner.volume_report().writes_submitted - written
                ),
                (1, 0, 0, 0, rest, 0),
                "{case}: no byte of the PUT was asked for or written: {report:?}"
            );
        });
    }
}

/// Two PUTs hold a place when the first PREPARE comes, over a journal whose six reserved blocks hold one widest
/// record and not two. The wrong form asks room for every PUT that holds a place: the first PREPARE then finds
/// the journal short and waits, though no PUT holds a grant.
#[test]
fn a_prepare_asks_journal_room_for_the_puts_that_hold_a_grant_and_itself_and_not_for_one_ahead_of_its_grant()
 {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        open_log(&scene, 6);
        assert_eq!(
            (
                scene.storage.suffix_admits(1),
                scene.storage.suffix_admits(2)
            ),
            (Some(Ok(())), Some(Err(SuffixShort::Room)))
        );
        let at = request(1, 1);
        let first = scene.begin(1, at, 10);
        let second = scene.begin(0, at, 11);
        assert_eq!(scene.live(), 2, "premise: both PUTs hold a place");
        let header = scene.frame(
            1,
            Kind::PutPrepare,
            at,
            10,
            super::put_tests::prepare(first, 100, 60_000),
        );
        scene.inject(1, &header);
        scene.polls(3);
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(&mut scene, 1), report.journal_waits),
            (vec![(Kind::PutReady, None)], 0),
            "the first PREPARE asks room for its own record alone and is granted: {report:?}"
        );
        let header = scene.frame(
            0,
            Kind::PutPrepare,
            at,
            11,
            super::put_tests::prepare(second, 100, 60_000),
        );
        scene.inject(0, &header);
        scene.polls(3);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                answers(&mut scene, 0),
                report.journal_waits,
                report.run_waiters
            ),
            (vec![], 1, 1),
            "the second asks room for the granted PUT's record and its own, and waits: {report:?}"
        );
    });
}

#[test]
fn each_prepare_waits_behind_the_one_grant_and_takes_it_when_the_put_that_holds_it_is_cancelled() {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        open_log(&scene, 6);
        assert_eq!(
            scene.storage.suffix_admits(2),
            Some(Err(SuffixShort::Room)),
            "premise: the journal has room for one record"
        );
        let mut holder: Option<(usize, u64, u8, u64)> = None;
        for turn in 0..5 {
            let (peer, name) = (turn as usize % 2, 10 + turn);
            let at = request(peer as u16, u64::from(turn) + 1);
            let serial = scene.begin(peer, at, name);
            let shape = super::put_tests::prepare(serial, 100, 60_000);
            let header = scene.frame(peer, Kind::PutPrepare, at, name, shape);
            scene.inject(peer, &header);
            scene.polls(3);
            if let Some((other, held, key, granted)) = holder {
                assert_eq!(answers(&mut scene, peer), [], "turn {turn}: waits");
                let stop = super::put_tests::cancel(granted);
                let header = scene.frame(other, Kind::PutCancel, held, key, stop);
                scene.inject(other, &header);
                scene.polls(4);
                let ended = [(Kind::PutError, Some(Status::Cancelled))];
                assert_eq!(answers(&mut scene, other), ended, "turn {turn}");
            }
            let ready = vec![(Kind::PutReady, None)];
            assert_eq!(answers(&mut scene, peer), ready, "turn {turn}: granted");
            holder = Some((peer, at, name, serial));
        }
    });
}

#[derive(Debug, Clone, Copy)]
enum Refusing {
    Held,
    Short,
    Closed,
}

#[test]
fn a_prepare_of_several_extents_ends_contended_at_a_required_log_that_never_opened_and_object_pressure_at_a_log_that_opened()
 {
    let cases = [
        (Refusing::Held, SuffixShort::Unopened, Status::Contended),
        (Refusing::Short, SuffixShort::Room, Status::ObjectPressure),
        (Refusing::Closed, SuffixShort::Room, Status::ObjectPressure),
    ];
    for (log, short, status) in cases {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            match log {
                Refusing::Held => (scene.storage.with_suffix(|log| log.hold(true)))
                    .expect("the capture mutex is free"),
                Refusing::Short => open_log(&scene, 5),
                Refusing::Closed => {
                    open_log(&scene, 16);
                    (scene.storage.with_suffix(|log| log.close()))
                        .expect("the capture mutex is free");
                }
            }
            assert_eq!(
                scene.storage.suffix_admits(1),
                Some(Err(short)),
                "{log:?}: premise: the log refuses room for one record"
            );
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
            let before = scene.owner.put_report();
            let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            scene.inject(1, &header);
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    report.refused_journal - before.refused_journal,
                    report.run_waiters,
                    scene.live()
                ),
                (vec![(Kind::PutError, Some(status))], 1, 0, 0),
                "{log:?}: the PREPARE ends in its own poll, counted as the journal's refusal, with `Contended` \
                 for a tenure that is starting and `ObjectPressure` for a log that opened; the wrong form \
                 answers `ObjectPressure` for all three: {report:?}"
            );
        });
    }
}

/// Units of the later fill: one free hole of the fragmented volume holds them, so its claim takes a part of the run
/// the first waiter needs.
const LATER: u32 = 30;

#[test]
fn a_waiter_that_has_waited_half_its_span_keeps_a_later_waiter_from_the_parts_of_its_run() {
    const SPAN_US: u64 = 4_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    for held in [false, true] {
        run_wait_scene(fragmentable_storage(), config, |mut scene| {
            let mut pins = pin_holes(scene.storage, 8);
            settle(&mut scene);
            let at = request(1, 1);
            let first = scene.begin(1, at, 10);
            let later = scene.begin(0, at, 11);
            let began = scene.turn * 100;
            let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(first, UNITS));
            scene.inject(1, &header);
            scene.polls(2);
            assert_eq!(
                (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
                (vec![], 1),
                "premise: the first fill waits for a run of {UNITS} units"
            );
            while held && scene.turn * 100 < began + SPAN_US / 2 + 200 {
                scene.polls(1);
            }
            let before = scene.owner.put_report();
            let header = scene.frame(0, Kind::PutPrepare, at, 11, one_extent(later, LATER));
            scene.inject(0, &header);
            scene.polls(4);
            let report = scene.owner.put_report();
            if !held {
                assert_eq!(
                    (answers(&mut scene, 0), report.run_waiters),
                    (vec![(Kind::PutReady, None)], 1),
                    "in the first half of the first waiter's span a later fill of {LATER} units claims one \
                     free hole from the pass behind its PREPARE: {report:?}"
                );
                drop(pins);
                return;
            }
            assert_eq!(
                (
                    answers(&mut scene, 0),
                    answers(&mut scene, 1),
                    report.run_waiters,
                    scene.live()
                ),
                (vec![], vec![], 2, 2),
                "the first waiter has waited half its span, so the later fill claims nothing and waits \
                 behind it, though a free hole holds its {LATER} units; the wrong form lets each later \
                 waiter take the parts of the first waiter's run as they come free: {report:?}"
            );
            assert_eq!(refusals(&report), refusals(&before), "{report:?}");
            pins.remove(0).cancel().unwrap();
            scene.polls(4);
            assert_eq!(
                (answers(&mut scene, 1), answers(&mut scene, 0)),
                (vec![(Kind::PutReady, None)], vec![(Kind::PutReady, None)]),
                "two holes join into the first waiter's run and it claims it; the later fill is then the \
                 first waiter of the pass and claims its hole"
            );
            let report = scene.owner.put_report();
            assert_eq!((report.run_waiters, scene.live()), (0, 2), "{report:?}");
            assert_eq!(refusals(&report), refusals(&before), "{report:?}");
            drop(pins);
        });
    }
}

/// A scene whose first fill of `UNITS` units has waited past half of its span of 4 ms while a later fill of `LATER`
/// units, whose PREPARE came behind that half, is held from the free hole that holds it. `body` gets the scene,
/// the pins and the report at that point.
fn behind_a_first_waiter_past_its_half(
    body: impl FnOnce(
        &mut Scene<'_, '_>,
        &mut Vec<crate::storage::ExtentReservation<'_, crate::storage::test_platform::TestPlatform>>,
    ),
) {
    const SPAN_US: u64 = 4_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    run_wait_scene(fragmentable_storage(), config, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let first = scene.begin(1, at, 10);
        let later = scene.begin(0, at, 11);
        let began = scene.turn * 100;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(first, UNITS));
        scene.inject(1, &header);
        scene.polls(2);
        while scene.turn * 100 < began + SPAN_US / 2 + 200 {
            scene.polls(1);
        }
        let header = scene.frame(0, Kind::PutPrepare, at, 11, one_extent(later, LATER));
        scene.inject(0, &header);
        scene.polls(2);
        assert_eq!(
            (
                answers(&mut scene, 0),
                answers(&mut scene, 1),
                scene.owner.put_report().run_waiters
            ),
            (vec![], vec![], 2),
            "premise: the first waiter is past its half and holds the later fill"
        );
        body(&mut scene, &mut pins);
        drop(pins);
    });
}

#[test]
fn a_later_waiter_claims_its_hole_while_the_window_rests() {
    behind_a_first_waiter_past_its_half(|scene, _| {
        scene.owner.put_window_rests(true);
        scene.polls(1);
        assert_eq!(
            (
                answers(scene, 0),
                answers(scene, 1),
                scene.owner.put_report().run_waiters
            ),
            (vec![(Kind::PutReady, None)], vec![], 1),
            "the window rests and makes no run, so the pass holds no one behind the first waiter: the later \
             fill claims its free hole in the next pass and the first waits on; the wrong form holds the \
             later fill through the rest"
        );
    });
    behind_a_first_waiter_past_its_half(|scene, _| {
        scene.owner.put_window_rests(true);
        scene.owner.put_window_rests(false);
        scene.polls(3);
        assert_eq!(
            (answers(scene, 0), scene.owner.put_report().run_waiters),
            (vec![], 2),
            "a window that rests no longer leaves the hold standing"
        );
    });
}

/// The turn that grants the first waiter asks the later one too. The wrong form keeps the first one's hold to the end
/// of the pass that granted it, and the later one, whose hole stands free, hears nothing in that turn.
#[test]
fn the_grant_of_the_first_waiter_ends_its_hold_in_the_same_turn() {
    behind_a_first_waiter_past_its_half(|scene, pins| {
        pins.remove(0).cancel().unwrap();
        scene.polls(1);
        let ready = vec![(Kind::PutReady, None)];
        assert_eq!(
            (answers(scene, 1), answers(scene, 0)),
            (ready.clone(), ready)
        );
    });
}

/// One upload may wait for a run, and one does, so a later one cannot wait behind it. Ahead of the first one's half
/// span, and while the allocator's window rests, the later one claims its free hole at its PREPARE. From that half on
/// it is refused, and the hole stays. The wrong form lets each later upload claim at the full count, and a stream of
/// them takes the parts of the first one's run as they come free.
#[test]
fn at_the_full_count_a_later_upload_leaves_the_first_waiter_its_holes_from_half_of_its_span_on() {
    let config = OwnerConfig {
        put: PutConfig {
            run_waiters: 1,
            run_wait_us: SHORT_SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    for (past_half, rests) in [(false, false), (true, true), (true, false)] {
        run_wait_scene(fragmentable_storage(), config, |mut scene| {
            let case = format!("past half {past_half}, the window rests {rests}");
            let pins = pin_holes(scene.storage, 8);
            settle(&mut scene);
            let at = request(1, 1);
            let (first, later) = (scene.begin(1, at, 10), scene.begin(0, at, 11));
            let began = scene.turn * 100;
            let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(first, UNITS));
            scene.inject(1, &header);
            scene.polls(2);
            while past_half && scene.turn * 100 < began + SHORT_SPAN_US / 2 + 200 {
                scene.polls(1);
            }
            scene.owner.put_window_rests(rests);
            let (before, (free, slots)) = (scene.owner.put_report(), held(&scene));
            let header = scene.frame(0, Kind::PutPrepare, at, 11, one_extent(later, LATER));
            scene.inject(0, &header);
            scene.polls(1);
            let report = scene.owner.put_report();
            let granted = !past_half || rests;
            let reads = match granted {
                true => (Kind::PutReady, None),
                false => (Kind::PutError, Some(Status::StoragePressure)),
            };
            let taken = u64::from(LATER) * u64::from(granted);
            assert_eq!(
                (
                    (answers(&mut scene, 1), answers(&mut scene, 0)),
                    report.run_waiters,
                    report.run_wait_refused - before.run_wait_refused,
                    held(&scene)
                ),
                (
                    (vec![], vec![reads]),
                    1,
                    u64::from(!granted),
                    (free - taken, slots + usize::from(granted))
                ),
                "{case}: {report:?}"
            );
            drop(pins);
        });
    }
}

#[test]
fn an_invalidation_of_the_first_waiter_s_key_ends_its_hold_in_the_next_pass() {
    behind_a_first_waiter_past_its_half(|scene, _| {
        let before = scene.owner.put_report();
        let invalidation = scene
            .owner
            .invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12))
            .expect("the invalidation is acknowledged while the claim waits");
        assert!(
            invalidation.revoked.is_some(),
            "premise: the invalidation revokes the first waiter's attempt"
        );
        scene.polls(1);
        assert_eq!(
            (answers(scene, 1), answers(scene, 0)),
            (
                vec![(Kind::PutError, Some(Status::Contended))],
                vec![(Kind::PutReady, None)]
            ),
            "the pass ends the revoked first waiter ahead of its hold, and the later fill claims its hole in \
             the same pass; the wrong form lets a waiter that can publish nothing hold the later fill until a \
             run forms or its span ends"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.run_waiters,
                report.reserve_refused,
                report.failed_other
            ),
            (0, before.reserve_refused + 1, before.failed_other + 1),
            "the revoked waiter ends as one reservation refusal: {report:?}"
        );
        assert!(!scene.visible(10), "the invalidated key has no object");
    });
}

fn four_puts(run_wait_us: u64) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            run_waiters: 4,
            run_wait_us,
            ..FOUR_SLOTS.put
        },
        ..FOUR_SLOTS
    }
}

type Pins<'s> = Vec<ExtentReservation<'s, TestPlatform>>;

fn full_table(config: OwnerConfig, removed: bool, body: impl FnOnce(Scene<'_, '_>, Pins<'_>)) {
    let storage = crate::storage::owner_fixture::storage_for_puts(8, config.put.puts);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        scene.audit = Some(Box::new(|owner| {
            if let Err(defect) = owner.check_marked_waiters() {
                panic!("{defect}");
            }
        }));
        let at = request(3, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, prepare(serial, 0, 60_000));
        scene.inject(1, &header);
        scene.turns(10);
        assert_eq!(
            answers(&mut scene, 1),
            [(Kind::PutReady, None), (Kind::PutResult, None)],
            "premise: key 10 is published"
        );
        open_log(&scene, 16);
        let mut pins = Vec::new();
        let refused = loop {
            let mut budget = WorkBudget::new(1 << 20);
            match scene.storage.reserve(Some(0), Some(0), &mut budget) {
                Ok(pin) => pins.push(pin),
                Err(error) => break error,
            }
        };
        assert!(
            matches!(refused, ReserveError::ObjectSlotsFull) && pins.len() >= 3,
            "premise: direct claims hold every free slot, {} of them: {refused:?}",
            pins.len()
        );
        if removed {
            let removal = scene
                .owner
                .invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12));
            assert!(
                removal.is_ok_and(|done| done.removed.is_some()),
                "premise: the invalidation removes key 10 under the open log"
            );
            scene.polls(1);
        }
        assert_eq!(
            scene.storage.awaits_certified(),
            removed,
            "premise: the removed key's slot waits for a certified end, which no step of the scene raises"
        );
        body(scene, pins);
    });
}

fn prepare_empty(scene: &mut Scene<'_, '_>, peer: usize, at: u64, name: u8) {
    let serial = scene.begin(peer, at, name);
    let header = scene.frame(peer, Kind::PutPrepare, at, name, prepare(serial, 0, 60_000));
    scene.inject(peer, &header);
}

fn room(report: &PutReport) -> (u32, u32, u64, u64) {
    (
        report.room_waiters,
        report.run_waiters,
        report.reserve_refused,
        report.reserve_refused_slots,
    )
}

#[test]
fn a_prepare_that_finds_no_slot_while_a_removal_waits_for_its_certified_end_waits_and_is_granted_once_a_slot_returns()
 {
    full_table(
        four_puts(OWNER.put.run_wait_us),
        true,
        |mut scene, mut pins| {
            let before = scene.owner.put_report();
            let rest = held(&scene);
            prepare_empty(&mut scene, 1, request(1, 1), 11);
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (answers(&mut scene, 1), room(&report)),
                (
                    vec![],
                    (1, 1, before.reserve_refused, before.reserve_refused_slots)
                ),
                "the PREPARE finds no slot while a removed key's slot waits for its certified end: it waits with \
             no reply and counts no refusal; the wrong form ends it StoragePressure in the PREPARE's turn"
            );
            assert_eq!(super::owner_entry_tests::uploads(&mut scene).1, Some(1));
            assert_eq!(
                held(&scene),
                rest,
                "the waiting PUT holds its fill record alone: no slot is claimed and no unit taken"
            );
            assert!(
                scene.storage.asks_certified() && scene.storage.presses_certified(),
                "the storage asks the store for a certified end while the fill waits, and the ask serves a claim"
            );
            take_progress_visits();
            scene.polls(5);
            assert_eq!(
                (take_progress_visits(), answers(&mut scene, 1)),
                (0, vec![]),
                "no slot came back, so no poll visits the waiting PUT; the wrong form claims again each poll"
            );
            pins.pop().expect("a pin").cancel().unwrap();
            scene.polls(1);
            let visits = take_progress_visits();
            scene.turns(4);
            let report = scene.owner.put_report();
            assert_eq!(
                (visits, answers(&mut scene, 1), room(&report)),
                (
                    1,
                    vec![(Kind::PutReady, None), (Kind::PutResult, None)],
                    (0, 0, before.reserve_refused, before.reserve_refused_slots)
                ),
                "a slot came back to the pool, the poll behind it visits the waiting PUT once, and its claim is \
             granted: {report:?}"
            );
            assert_eq!(report.published, before.published + 1, "{report:?}");
            drop(pins);
        },
    );
}

#[test]
fn a_prepare_that_finds_no_slot_while_no_removal_waits_ends_storage_pressure_in_its_turn() {
    full_table(
        four_puts(OWNER.put.run_wait_us),
        false,
        |mut scene, pins| {
            let before = scene.owner.put_report();
            prepare_empty(&mut scene, 1, request(1, 1), 11);
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (answers(&mut scene, 1), room(&report), report.room_waits),
                (
                    vec![(Kind::PutError, Some(Status::StoragePressure))],
                    (
                        0,
                        0,
                        before.reserve_refused + 1,
                        before.reserve_refused_slots + 1
                    ),
                    before.room_waits
                ),
                "with no removal waiting no slot comes back, so the PREPARE ends in its turn as it did; the \
             wrong form holds the client for the span of a wait that nothing ends: {report:?}"
            );
            drop(pins);
        },
    );
}

/// The INVALIDATE comes between an upload's BEGIN and its PREPARE, and the PREPARE finds no free slot. The wrong form
/// looks for such uploads behind an INVALIDATE alone: this one then waits for a slot that it can publish nothing in.
#[test]
fn a_prepare_behind_its_key_s_invalidation_that_finds_no_slot_ends_in_its_turn() {
    full_table(four_puts(OWNER.put.run_wait_us), true, |mut scene, pins| {
        let serial = scene.begin(1, request(1, 1), 11);
        let done = (scene.owner).invalidate(&key(11), 4, &mut WorkBudget::new(1 << 12));
        assert!(done.is_ok_and(|done| done.revoked.is_some()));
        scene.polls(2);
        assert_eq!((answers(&mut scene, 1), scene.live()), (vec![], 1));
        let empty = prepare(serial, 0, 60_000);
        let header = scene.frame(1, Kind::PutPrepare, request(1, 1), 11, empty);
        scene.inject(1, &header);
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(&mut scene, 1), report.room_waits, scene.live()),
            (vec![(Kind::PutError, Some(Status::Contended))], 1, 0),
            "{report:?}"
        );
        drop(pins);
    });
}

#[test]
fn puts_that_wait_for_a_slot_are_granted_in_the_order_they_came_and_a_poll_visits_none_that_cannot_move()
 {
    full_table(
        four_puts(OWNER.put.run_wait_us),
        true,
        |mut scene, mut pins| {
            let before = scene.owner.put_report();
            prepare_empty(&mut scene, 1, request(1, 1), 11);
            scene.polls(1);
            prepare_empty(&mut scene, 0, request(1, 1), 12);
            scene.polls(1);
            prepare_empty(&mut scene, 1, request(2, 1), 13);
            scene.polls(3);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    answers(&mut scene, 0),
                    room(&report)
                ),
                (
                    vec![],
                    vec![],
                    (3, 3, before.reserve_refused, before.reserve_refused_slots)
                ),
                "premise: three PUTs wait for a slot, key 11 first, then key 12, then key 13: {report:?}"
            );
            take_progress_visits();
            scene.polls(5);
            assert_eq!(
                take_progress_visits(),
                0,
                "no room came back: five polls visit none of the three; the wrong form visits each one each poll"
            );
            pins.pop().expect("a pin").cancel().unwrap();
            scene.polls(1);
            let visits = take_progress_visits();
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    visits,
                    answers(&mut scene, 1),
                    answers(&mut scene, 0),
                    report.room_waiters
                ),
                (3, vec![(Kind::PutReady, None)], vec![], 2),
                "one slot came back: the first to come claims it, the second's claim is refused, and the third, \
             which that refusal proves refused, is read for the time of its wait alone; the wrong form grants a \
             later one first or claims for all three: {report:?}"
            );
            scene.turns(6);
            assert_eq!(answers(&mut scene, 1), [(Kind::PutResult, None)]);
            take_progress_visits();
            scene.polls(5);
            assert_eq!(
                take_progress_visits(),
                0,
                "behind the granted PUT's publication, the two that wait are visited by none of five polls"
            );
            pins.pop().expect("a pin").cancel().unwrap();
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    take_progress_visits(),
                    answers(&mut scene, 0),
                    answers(&mut scene, 1),
                    report.room_waiters
                ),
                (2, vec![(Kind::PutReady, None)], vec![], 1),
                "the next slot goes to the second to come, ahead of the third: {report:?}"
            );
            assert_eq!(
                (report.reserve_refused, report.run_waiters),
                (before.reserve_refused, 1),
                "no PUT was refused: {report:?}"
            );
            drop(pins);
        },
    );
}

#[test]
fn the_turn_behind_the_end_of_the_last_upload_tells_the_storage_that_no_fill_waits_for_room() {
    let config = four_puts(OWNER.put.run_wait_us);
    full_table(config, true, |mut scene, mut pins| {
        prepare_empty(&mut scene, 1, request(1, 1), 11);
        scene.polls(1);
        assert!(scene.storage.told_fills_wait(), "premise: the PUT waits");
        let revoked = (scene.owner).invalidate(&key(11), 4, &mut WorkBudget::new(1 << 12));
        assert!(revoked.is_ok(), "premise: {revoked:?}");
        pins.pop().expect("a pin").cancel().unwrap();
        scene.polls(1);
        assert_eq!(
            (answers(&mut scene, 1), scene.live()),
            (vec![(Kind::PutError, Some(Status::Contended))], 0),
            "premise: the visit for the slot that came back ends the last upload"
        );
        scene.polls(1);
        assert!(
            !scene.storage.told_fills_wait(),
            "with no upload live by then the storage would hold the word until the next one"
        );
        drop(pins);
    });
}

#[test]
fn a_put_that_waits_for_a_slot_no_store_returns_ends_at_its_span_while_a_get_is_answered() {
    const SPAN_US: u64 = 4_000;
    full_table(four_puts(SPAN_US), true, |mut scene, pins| {
        let before = scene.owner.put_report();
        let serial = scene.begin(1, request(1, 1), 11);
        let began = scene.turn * 100;
        let empty = prepare(serial, 0, 60_000);
        let header = scene.frame(1, Kind::PutPrepare, request(1, 1), 11, empty);
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            (
                answers(&mut scene, 1),
                scene.owner.put_report().room_waiters
            ),
            (vec![], 1),
            "premise: the PUT waits for a slot"
        );
        let (waiting, since) = (scene.owner.fills_waiting()).expect("an upload waits for room");
        assert!(
            waiting == 1 && (began..=scene.turn * 100).contains(&since),
            "{waiting} uploads wait since {since} us, and the PUT began at {began} us"
        );
        let wait = crate::host::serve::fills_wait(&scene.owner).expect("what the fills wait for");
        assert_eq!(
            wait.to_string(),
            format!(
                "fills: 1 uploads wait for room behind a removal that waits for the certified end, the first \
                 since {since} us"
            )
        );
        take_progress_visits();
        assert_eq!(
            scene.fetch(1).len(),
            1000,
            "a GET of a resident key is answered while the PUT waits"
        );
        assert_eq!(
            (take_progress_visits(), answers(&mut scene, 1)),
            (0, vec![]),
            "the GET's turns visit no waiting PUT"
        );
        while scene.turn * 100 < began + SPAN_US + 400 && scene.live() != 0 {
            scene.polls(1);
        }
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(&mut scene, 1), room(&report), scene.live()),
            (
                vec![(Kind::PutError, Some(Status::StoragePressure))],
                (
                    0,
                    0,
                    before.reserve_refused + 1,
                    before.reserve_refused_slots + 1
                ),
                0
            ),
            "the certified end never comes: the PUT ends at the span of its wait with the status of its \
             refusal, counted for a slot, and nothing waits behind it; the wrong form waits to the client's \
             own deadline: {report:?}"
        );
        assert!(
            scene.turn * 100 <= began + SPAN_US + 400,
            "the wait ended inside its span"
        );
        assert_eq!(
            (
                scene.owner.fills_waiting(),
                crate::host::serve::fills_wait(&scene.owner)
            ),
            (None, None),
            "no upload waits behind the PUT's end"
        );
        drop(pins);
    });
}

#[test]
fn a_waiter_three_eighths_into_its_span_leaves_a_later_fill_its_free_hole() {
    const SPAN_US: u64 = 4_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    run_wait_scene(fragmentable_storage(), config, |mut scene| {
        let pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let at = request(1, 1);
        let first = scene.begin(1, at, 10);
        let later = scene.begin(0, at, 11);
        let began = scene.turn * 100;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(first, UNITS));
        scene.inject(1, &header);
        scene.polls(2);
        assert_eq!(
            (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
            (vec![], 1),
            "premise: the first fill waits for a run of {UNITS} units"
        );
        while scene.turn * 100 < began + SPAN_US * 3 / 8 {
            scene.polls(1);
        }
        let header = scene.frame(0, Kind::PutPrepare, at, 11, one_extent(later, LATER));
        scene.inject(0, &header);
        scene.polls(4);
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(&mut scene, 0), report.run_waiters),
            (vec![(Kind::PutReady, None)], 1),
            "1,500 microseconds into the first waiter's span of 4,000 a later fill of {LATER} units claims \
             one free hole: {report:?}"
        );
        drop(pins);
    });
}

/// A scene whose first upload, of `UNITS` units, has waited for units past half of its span of 4 ms while a later one
/// of `LATER` units, which the free units and one run hold, is held behind it. `body` gets the scene, the first
/// upload's serial and the time at which its wait began. No unit returns to the pool from there on.
fn behind_a_first_upload_short_of_units(body: impl FnOnce(&mut Scene<'_, '_>, u64, u64)) {
    over_fillers_short_of_units(|scene, _, first, began| body(scene, first, began));
}

/// [`behind_a_first_upload_short_of_units`] with the direct claims of 40 units each that hold the rest of the volume.
fn over_fillers_short_of_units(
    body: impl for<'s> FnOnce(&mut Scene<'s, '_>, &mut Pins<'s>, u64, u64),
) {
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SHORT_SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    run_wait_scene(fragmentable_storage(), config, |mut scene| {
        let mut pins = pin_holes(scene.storage, 0);
        settle(&mut scene);
        scene.polls(4);
        let domain = scene.storage.domain_report().expect("a live storage");
        let (claimable, run) = (domain.claimable_units, domain.longest_run);
        let fits = |units: u32| u64::from(units) <= claimable && u64::from(units) <= run;
        assert!(
            fits(LATER) && !fits(UNITS),
            "premise: the free units hold the later upload and not the first: {domain:?}"
        );
        let at = request(1, 1);
        let first = scene.begin(1, at, 10);
        let later = scene.begin(0, at, 11);
        let began = scene.turn * 100;
        let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(first, UNITS));
        scene.inject(1, &header);
        while scene.turn * 100 < began + SHORT_SPAN_US / 2 + 200 {
            scene.polls(1);
        }
        let header = scene.frame(0, Kind::PutPrepare, at, 11, one_extent(later, LATER));
        scene.inject(0, &header);
        scene.polls(4);
        let report = scene.owner.put_report();
        let now = scene.storage.domain_report().expect("a live storage");
        assert_eq!(
            (
                answers(&mut scene, 1),
                answers(&mut scene, 0),
                report.room_waiters,
                (now.free_units, now.free_slots)
            ),
            (vec![], vec![], 2, (domain.free_units, domain.free_slots)),
            "premise: the first upload waits for units and holds the later one: {report:?}"
        );
        body(&mut scene, &mut pins, first, began);
        drop(pins);
    });
}

const SHORT_SPAN_US: u64 = 4_000;

#[derive(Debug, Clone, Copy)]
enum FirstEnd {
    Cancelled,
    AtItsSpan,
    Withdrawn,
}

/// The first upload's hold keeps the later one from the allocator, and its end returns nothing to the pool, so no
/// return of room visits the later one. The wrong form leaves the ended upload's bound standing: the later one then
/// ends `StoragePressure` at its own span, though it fits and is the first. Behind a withdrawal both end.
#[test]
fn a_later_upload_that_fits_is_granted_in_the_turn_in_which_the_first_that_waits_for_units_ends() {
    let ready = (Kind::PutReady, None);
    let error = |status| (Kind::PutError, Some(status));
    for (end, first_reads, later_reads) in [
        (FirstEnd::Cancelled, error(Status::Cancelled), ready),
        (FirstEnd::AtItsSpan, error(Status::StoragePressure), ready),
        (
            FirstEnd::Withdrawn,
            error(Status::Closed),
            error(Status::Closed),
        ),
    ] {
        behind_a_first_upload_short_of_units(|scene, first, began| {
            let (free, slots) = held(scene);
            match end {
                FirstEnd::Cancelled => {
                    let stop = super::put_tests::cancel(first);
                    let header = scene.frame(1, Kind::PutCancel, request(1, 1), 10, stop);
                    scene.inject(1, &header);
                    scene.polls(1);
                }
                FirstEnd::AtItsSpan => {
                    while scene.turn * 100 < began + SHORT_SPAN_US + 400
                        && scene.owner.put_report().failed_other == 0
                    {
                        scene.polls(1);
                    }
                }
                FirstEnd::Withdrawn => {
                    assert_eq!(scene.storage.withdraw(), Readiness::Withheld);
                    scene.polls(1);
                }
            }
            let granted = usize::from(later_reads == ready);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(scene, 1),
                    answers(scene, 0),
                    (report.room_waiters, report.run_waiters),
                    held(scene)
                ),
                (
                    vec![first_reads],
                    vec![later_reads],
                    (0, 0),
                    (free - u64::from(LATER) * granted as u64, slots + granted)
                ),
                "{end:?}: {report:?}"
            );
        });
    }
}

/// An INVALIDATE of the first upload's key leaves it nothing to publish, and returns no room. The wrong form tells
/// an upload that waits for room at a return of room alone: the first then ends at its span, and holds the later one,
/// which fits, until there.
#[test]
fn an_invalidation_of_the_first_upload_that_waits_for_units_ends_it_and_its_hold_in_the_next_turn()
{
    behind_a_first_upload_short_of_units(|scene, _, _| {
        let done = (scene.owner).invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12));
        assert!(
            done.is_ok_and(|done| done.revoked.is_some() && done.removed.is_none()),
            "premise: the key has an attempt and no resident"
        );
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(scene, 1), answers(scene, 0), report.run_waiters),
            (
                vec![(Kind::PutError, Some(Status::Contended))],
                vec![(Kind::PutReady, None)],
                0
            ),
            "{report:?}"
        );
        assert!(!scene.visible(10), "the invalidated key has no object");
    });
}

/// The first upload that waits for units holds the later one, which fits. Once the allocator's window rests, the first
/// holds nobody, and that change returns no room. The wrong form asks no pass at it, and the later one waits for a
/// room that need not come.
#[test]
fn a_later_upload_that_fits_is_granted_in_the_turn_behind_the_one_in_which_the_window_began_to_rest()
 {
    behind_a_first_upload_short_of_units(|scene, _, _| {
        scene.owner.put_window_rests(true);
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(scene, 1), answers(scene, 0), report.room_waiters),
            (vec![], vec![(Kind::PutReady, None)], 1),
            "{report:?}"
        );
    });
}

/// How the hold of a first upload that waits for a run ends.
#[derive(Debug, Clone, Copy)]
enum HoldEnd {
    Cancelled,
    WindowRests,
    RunForms,
}

/// A filler's units come back as no run that holds the first upload, so that one now waits for a run and holds the
/// later one, which waits for room. Turns in which nothing changes visit the first alone, and the end of its hold
/// brings the later one its grant. The wrong form asks for a further pass in each turn of the hold, and each such pass
/// walks the live uploads and visits the later one as well.
#[test]
fn turns_under_a_first_waiter_s_hold_visit_no_upload_that_waits_for_room_and_the_hold_s_end_does() {
    for end in [HoldEnd::Cancelled, HoldEnd::WindowRests, HoldEnd::RunForms] {
        over_fillers_short_of_units(|scene, pins, first, began| {
            pins.remove(0).cancel().unwrap();
            scene.polls(2);
            let domain = scene.storage.domain_report().expect("a live storage");
            let report = scene.owner.put_report();
            assert!(
                domain.claimable_units >= u64::from(UNITS) && domain.longest_run < u64::from(UNITS),
                "premise: the units are there and no run of them: {domain:?}"
            );
            assert_eq!(
                (
                    answers(scene, 1),
                    answers(scene, 0),
                    (report.run_waiters, report.room_waiters)
                ),
                (vec![], vec![], (2, 1)),
                "premise: the first waits for a run and the later one for room: {report:?}"
            );
            assert_eq!(
                scene.owner.fills_waiting(),
                Some((1, began + SHORT_SPAN_US / 2 + 200)),
                "the one that waits for room is told since its own PREPARE"
            );
            take_progress_visits();
            scene.polls(5);
            assert_eq!(
                (
                    take_progress_visits(),
                    answers(scene, 1),
                    answers(scene, 0),
                    scene.owner.put_report().room_waiters
                ),
                (5, vec![], vec![], 1),
                "{end:?}"
            );
            let first_reads = match end {
                HoldEnd::Cancelled => {
                    let stop = super::put_tests::cancel(first);
                    let header = scene.frame(1, Kind::PutCancel, request(1, 1), 10, stop);
                    scene.inject(1, &header);
                    vec![(Kind::PutError, Some(Status::Cancelled))]
                }
                HoldEnd::WindowRests => {
                    scene.owner.put_window_rests(true);
                    vec![]
                }
                HoldEnd::RunForms => {
                    pins.remove(0).cancel().unwrap();
                    vec![(Kind::PutReady, None)]
                }
            };
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (answers(scene, 1), answers(scene, 0), report.room_waiters),
                (first_reads, vec![(Kind::PutReady, None)], 0),
                "{end:?}: {report:?}"
            );
        });
    }
}

/// Three uploads in the order of their BEGINs, over a volume with two free holes of 40 units. One waits for a run and
/// holds a later one, which fits a hole and waits for room. Its hold ends with itself, though the last upload waits
/// for a run past its own half, and it ends at the PREPARE of an upload that began ahead of it. The wrong form asks
/// whether any run waiter is past its half, or whether the holder still waits.
#[test]
fn a_hold_ends_with_its_own_holder_and_at_the_prepare_of_an_upload_that_began_ahead_of_it() {
    for ahead in [false, true] {
        let shape = crate::storage::owner_fixture::Shape {
            units: 768,
            slots: 32,
        };
        let cap = UNITS as usize * IO_UNIT;
        let storage =
            crate::storage::owner_fixture::sequence_storage_for_puts(cap, shape, (8, 4, 4));
        run_wait_scene(storage, four_puts(SHORT_SPAN_US), |mut scene| {
            let storage = scene.storage;
            let direct = |units: usize| {
                let body = Some(units * IO_UNIT - 2048);
                (storage.reserve(Some(0), body, &mut WorkBudget::new(1 << 20))).expect("free units")
            };
            let free = || {
                let domain = storage.domain_report().expect("a live storage");
                (domain.claimable_units, domain.longest_run)
            };
            let (hole, pin, other, last) = (direct(40), direct(1), direct(40), direct(1));
            let mut pins = vec![pin, last];
            while free().0 > 8 {
                pins.push(direct(free().1.min(40) as usize));
            }
            other.cancel().unwrap();
            settle(&mut scene);
            let puts = [(1, 1, 10), (0, 1, 11), (1, 2, 12)];
            let serials = puts.map(|(peer, slot, name)| scene.begin(peer, request(slot, 1), name));
            let frame = |scene: &mut Scene<'_, '_>, put: usize, units: Option<u32>| {
                let ((peer, slot, name), serial) = (puts[put], serials[put]);
                let at = request(slot, 1);
                let header = match units {
                    Some(units) => {
                        let shape = prepare(serial, units * IO_UNIT as u32 - 2048, 60_000);
                        scene.frame(peer, Kind::PutPrepare, at, name, shape)
                    }
                    None => scene.frame(
                        peer,
                        Kind::PutCancel,
                        at,
                        name,
                        super::put_tests::cancel(serial),
                    ),
                };
                scene.inject(peer, &header);
                scene.polls(2);
            };
            let (holder, held) = if ahead { (1, 2) } else { (0, 1) };
            let began = scene.turn * 100;
            hole.cancel().unwrap();
            frame(&mut scene, holder, Some(UNITS));
            if !ahead {
                frame(&mut scene, 2, Some(UNITS));
            }
            let taken = [direct(40), direct(30)];
            frame(&mut scene, held, Some(LATER));
            while scene.turn * 100 < began + SHORT_SPAN_US / 2 + 600 {
                scene.polls(1);
            }
            taken.into_iter().for_each(|one| one.cancel().unwrap());
            scene.polls(2);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    answers(&mut scene, 0),
                    (report.run_waiters, report.room_waiters)
                ),
                (vec![], vec![], (3 - u32::from(ahead), 1)),
                "ahead {ahead}: premise: the holder keeps the one that fits from its hole, {:?}: {report:?}",
                free()
            );
            frame(&mut scene, 0, ahead.then_some(UNITS));
            let report = scene.owner.put_report();
            let reads = answers(&mut scene, puts[held].0);
            assert_eq!(
                (reads, report.room_waiters),
                (vec![(Kind::PutReady, None)], 0),
                "ahead {ahead}: {report:?}"
            );
            drop(pins);
        });
    }
}

/// Two small uploads fit the free units that a large one waits for past half of its span. One of them began ahead of
/// the large one and sent its PREPARE behind that half: it is asked in its first turn, as it is beside a waiter that
/// holds for a run. The other began behind the large one, which holds it still, and the units that come back go to the
/// large one first. The wrong form asks neither until room returns.
#[test]
fn an_upload_that_began_ahead_of_the_one_that_holds_the_room_is_asked_in_its_first_turn() {
    const AHEAD: u32 = 20;
    const BEHIND: u32 = 4;
    let shape = crate::storage::owner_fixture::Shape {
        units: 512,
        slots: 32,
    };
    let cap = UNITS as usize * IO_UNIT;
    let storage = crate::storage::owner_fixture::sequence_storage_for_puts(cap, shape, (8, 4, 4));
    run_wait_scene(storage, four_puts(SHORT_SPAN_US), |mut scene| {
        let direct = |units: usize| {
            let body = Some(units * IO_UNIT - 2048);
            (scene
                .storage
                .reserve(Some(0), body, &mut WorkBudget::new(1 << 20)))
            .expect("free units")
        };
        let free = || {
            let domain = scene.storage.domain_report().expect("a live storage");
            (domain.claimable_units, domain.longest_run)
        };
        let mut pins = vec![direct(40), direct(40)];
        while free().0 >= u64::from(UNITS) {
            pins.push(direct(free().1.min(40) as usize));
        }
        assert!(
            free().0.min(free().1) >= u64::from(AHEAD + BEHIND),
            "premise: the free units hold both small uploads and not the large one: {:?}",
            free()
        );
        settle(&mut scene);
        let puts = [(0, 1, 11), (1, 1, 10), (0, 2, 12)];
        let serials = puts.map(|(peer, slot, name)| scene.begin(peer, request(slot, 1), name));
        let frame = |scene: &mut Scene<'_, '_>, put: usize, units: u32| {
            let (peer, slot, name) = puts[put];
            let shape = prepare(serials[put], units * IO_UNIT as u32 - 2048, 60_000);
            let header = scene.frame(peer, Kind::PutPrepare, request(slot, 1), name, shape);
            scene.inject(peer, &header);
            scene.polls(2);
        };
        let began = scene.turn * 100;
        frame(&mut scene, 1, UNITS);
        while scene.turn * 100 < began + SHORT_SPAN_US / 2 + 200 {
            scene.polls(1);
        }
        let ready = vec![(Kind::PutReady, None)];
        for (put, units, reads) in [(2, BEHIND, vec![]), (0, AHEAD, ready.clone())] {
            frame(&mut scene, put, units);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 0),
                    answers(&mut scene, 1),
                    report.room_waiters
                ),
                (reads, vec![], 2),
                "upload {put}: {report:?}"
            );
        }
        pins.drain(..2).for_each(|pin| pin.cancel().unwrap());
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                answers(&mut scene, 1),
                answers(&mut scene, 0),
                report.room_waiters
            ),
            (ready.clone(), ready, 0),
            "{report:?}"
        );
        drop(pins);
    });
}

/// Two large uploads wait for units past half of their spans, and the one that began later sent its PREPARE first. Units
/// that come back are too few for either. The pass that asks the first refuses it past its half, and still takes the
/// time of the other, which has waited longest: the owner tells that time, and an upload that began between the two is
/// asked in its first turn. Room for one goes to the one that began first. The wrong form reads no later waiter behind
/// that refusal, tells the younger wait, and holds the upload between them.
#[test]
fn a_return_of_room_for_neither_leaves_the_longest_wait_told_and_an_upload_that_began_ahead_of_it_asked()
 {
    const BETWEEN: u32 = 4;
    const FEW: u32 = 2;
    let shape = crate::storage::owner_fixture::Shape {
        units: 512,
        slots: 32,
    };
    let cap = UNITS as usize * IO_UNIT;
    let storage = crate::storage::owner_fixture::sequence_storage_for_puts(cap, shape, (8, 4, 4));
    run_wait_scene(storage, four_puts(SHORT_SPAN_US), |mut scene| {
        let direct = |units: u32| {
            let body = Some(units as usize * IO_UNIT - 2048);
            let mut budget = WorkBudget::new(1 << 20);
            (scene.storage.reserve(Some(0), body, &mut budget)).expect("free units")
        };
        let free = || {
            let domain = scene.storage.domain_report().expect("a live storage");
            (domain.claimable_units, domain.longest_run)
        };
        let (one, few) = (direct(UNITS), direct(FEW));
        let mut pins = Vec::new();
        while free().0 >= u64::from(UNITS - FEW) {
            pins.push(direct(free().1.min(40) as u32));
        }
        assert!(
            free().0.min(free().1) >= u64::from(BETWEEN),
            "premise: the free units hold the upload between the two: {:?}",
            free()
        );
        settle(&mut scene);
        let puts = [(0, 1, 11), (0, 2, 12), (1, 1, 10)];
        let serials = puts.map(|(peer, slot, name)| scene.begin(peer, request(slot, 1), name));
        let frame = |scene: &mut Scene<'_, '_>, put: usize, units: u32| {
            let (peer, slot, name) = puts[put];
            let shape = prepare(serials[put], units * IO_UNIT as u32 - 2048, 60_000);
            let header = scene.frame(peer, Kind::PutPrepare, request(slot, 1), name, shape);
            let at = scene.turn * 100;
            scene.inject(peer, &header);
            scene.polls(2);
            at
        };
        let longest = frame(&mut scene, 2, UNITS);
        scene.polls(4);
        let younger = frame(&mut scene, 0, UNITS);
        while scene.turn * 100 < younger + SHORT_SPAN_US / 2 + 200 {
            scene.polls(1);
        }
        let seen = |scene: &mut Scene<'_, '_>| {
            let read = [0, 1].map(|peer| answers(scene, peer));
            (read, scene.owner.fills_waiting())
        };
        assert_eq!(
            seen(&mut scene),
            ([vec![], vec![]], Some((2, longest))),
            "premise: both wait for units"
        );
        few.cancel().unwrap();
        scene.polls(2);
        assert_eq!(seen(&mut scene), ([vec![], vec![]], Some((2, longest))));
        let ready = vec![(Kind::PutReady, None)];
        frame(&mut scene, 1, BETWEEN);
        assert_eq!(
            seen(&mut scene),
            ([ready.clone(), vec![]], Some((2, longest)))
        );
        one.cancel().unwrap();
        scene.polls(1);
        assert_eq!(seen(&mut scene), ([ready, vec![]], Some((1, longest))));
        drop(pins);
    });
}

/// The ends of a storage's fills, none of which returns room: its close, its withdrawal, and a read that loses the
/// device.
#[derive(Debug, Clone, Copy)]
enum StorageEnd {
    Closed,
    Withdrawn,
    Lost,
}

fn end_storage(scene: &mut Scene<'_, '_>, end: StorageEnd) {
    match end {
        StorageEnd::Closed => scene.storage.close(),
        StorageEnd::Withdrawn => assert_eq!(scene.storage.withdraw(), Readiness::Withheld),
        StorageEnd::Lost => {
            scene.control.refuse_next(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            });
            let get = scene.get(0, request(2, 1), 1);
            scene.inject(0, &get);
            scene.polls(1);
        }
    }
}

/// Two uploads wait for a slot, outside the set that each pass visits, when the storage stops taking fills. The
/// wrong form visits them for a return of room alone: each then ends `StoragePressure` at its span and holds its
/// place until there.
#[test]
fn uploads_that_wait_for_room_end_closed_in_the_turn_behind_the_end_of_the_storage_s_fills() {
    for end in [StorageEnd::Closed, StorageEnd::Withdrawn, StorageEnd::Lost] {
        full_table(four_puts(OWNER.put.run_wait_us), true, |mut scene, pins| {
            let before = scene.owner.put_report();
            prepare_empty(&mut scene, 1, request(1, 1), 11);
            prepare_empty(&mut scene, 0, request(1, 1), 12);
            scene.polls(2);
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    answers(&mut scene, 0),
                    scene.owner.put_report().room_waiters
                ),
                (vec![], vec![], 2),
                "{end:?}: premise: both uploads wait for a slot"
            );
            end_storage(&mut scene, end);
            scene.polls(1);
            let report = scene.owner.put_report();
            let closed = (Kind::PutError, Some(Status::Closed));
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    answers(&mut scene, 0).contains(&closed),
                    room(&report),
                    scene.live()
                ),
                (
                    vec![closed],
                    true,
                    (
                        0,
                        0,
                        before.reserve_refused + 2,
                        before.reserve_refused_slots
                    ),
                    0
                ),
                "{end:?}: {report:?}"
            );
            drop(pins);
        });
    }
}

/// An upload of one extent and one of several wait for a run of units when the storage stops taking fills. The
/// wrong form leaves the answer to the claim, which a pass makes for no wait that the run bound proves: each upload
/// then ends `StoragePressure` at its span.
#[test]
fn an_upload_that_waits_for_a_run_ends_closed_in_the_turn_behind_the_end_of_the_storage_s_fills() {
    for (several, end) in [
        (false, StorageEnd::Closed),
        (false, StorageEnd::Withdrawn),
        (true, StorageEnd::Closed),
        (true, StorageEnd::Withdrawn),
    ] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let pins = pin_holes(scene.storage, 8);
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
            let header = if several {
                scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial))
            } else {
                scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, UNITS))
            };
            scene.inject(1, &header);
            scene.polls(3);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    report.run_waiters,
                    report.room_waiters
                ),
                (vec![], 1, 0),
                "several {several}, {end:?}: premise: the upload waits for a run: {report:?}"
            );
            end_storage(&mut scene, end);
            scene.polls(1);
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    report.run_waiters,
                    scene.live(),
                    escrow(&scene)
                ),
                (vec![(Kind::PutError, Some(Status::Closed))], 0, 0, 0),
                "several {several}, {end:?}: {report:?}"
            );
            drop(pins);
        });
    }
}

/// One upload waits for a run and another, whose body is written, for its record's room, when the storage stops taking
/// fills. The first ends with that cause. A withdrawal cancels no fill in flight: the written one keeps its place, and
/// is published once the room comes. A close and a lost device end it with the publication's own word. The wrong form
/// ends each upload that waits for anything, and refuses a body that the owner has written and may publish.
#[test]
fn behind_the_storage_s_end_an_upload_that_waits_for_a_run_ends_and_a_written_one_as_its_publication_says()
 {
    for (end, written_reads) in [
        (StorageEnd::Withdrawn, None),
        (StorageEnd::Closed, Some(Status::Closed)),
        (StorageEnd::Lost, Some(Status::OwnerUnavailable)),
    ] {
        run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
            let pins = pin_holes(scene.storage, 8);
            settle(&mut scene);
            let at = request(1, 1);
            let waiting = scene.begin(1, at, 10);
            let header = scene.frame(1, Kind::PutPrepare, at, 10, one_extent(waiting, UNITS));
            scene.inject(1, &header);
            scene.polls(2);
            let written = scene.begin(0, at, 11);
            let header = scene.frame(0, Kind::PutPrepare, at, 11, prepare(written, 100, 60_000));
            scene.inject(0, &header);
            scene.polls(2);
            assert_eq!(answers(&mut scene, 0), [(Kind::PutReady, None)]);
            open_log(&scene, 0);
            supplied(&mut scene, 0, 11, (at, written));
            let report = scene.owner.put_report();
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    ended(&mut scene, 0),
                    (report.run_waiters, report.room_waiters),
                    (report.record_waiters, report.journal_waits)
                ),
                (vec![], vec![], (1, 0), (1, 0)),
                "{end:?}: premise: one waits for a run and the written one for its record: {report:?}"
            );
            match end {
                StorageEnd::Lost => scene.control.set_gone(),
                end => end_storage(&mut scene, end),
            }
            scene.polls(1);
            let report = scene.owner.put_report();
            let written_reads = Vec::from_iter(written_reads.map(|s| (Kind::PutError, Some(s))));
            let waits = u32::from(written_reads.is_empty());
            assert_eq!(
                (
                    answers(&mut scene, 1),
                    ended(&mut scene, 0),
                    (report.run_waiters, report.record_waiters),
                    report.published
                ),
                (
                    vec![(Kind::PutError, Some(Status::Closed))],
                    written_reads,
                    (0, waits),
                    0
                ),
                "{end:?}: {report:?}"
            );
            (scene.storage.with_suffix(|log| log.extend(16))).expect("the capture mutex is free");
            scene.turns(3);
            let published = Vec::from_iter((waits != 0).then_some((Kind::PutResult, None)));
            assert_eq!(
                (answers(&mut scene, 1), ended(&mut scene, 0), scene.live()),
                (vec![], published, 0),
                "{end:?}"
            );
            drop(pins);
        });
    }
}

/// A reader holds an invalidated object, whose units are the whole retired allowance, when an upload comes that the
/// free units hold: it waits. Once the object's anchor is gone, service moves the units to the charge apart, which
/// opens the allowance and frees no unit. The wrong form tells the upload of a freed unit alone, so it ends
/// `StoragePressure` at its span while a fresh claim of its size passes.
#[test]
fn an_upload_that_waits_at_the_retired_allowance_is_granted_once_a_reader_s_object_is_charged_apart()
 {
    let shape = crate::storage::owner_fixture::FIXTURE;
    let body = crate::storage::owner_fixture::BODY_CAP;
    let storage =
        crate::storage::owner_fixture::storage_apart(shape, 4, body as usize, (1, 2, 0), 8);
    let idle = OwnerConfig {
        maintain_work: 0,
        caller_maintains: true,
        ..OWNER
    };
    scene_over(storage, idle, &PRINCIPALS, |mut scene| {
        let object = super::owner_tests::payload(body as usize, 31);
        let serial = scene.begin(1, request(1, 1), 10);
        let header = scene.frame(
            1,
            Kind::PutPrepare,
            request(1, 1),
            10,
            prepare(serial, body, 60_000),
        );
        scene.inject(1, &header);
        scene.turns(4);
        for index in 0..super::geometry::FragmentGeometry::fragments(u64::from(body)) as u32 {
            let (data, piece) = scene.fragment_from(1, request(1, 1), serial, 10, &object, index);
            scene.inject_edited(1, &data, &piece, |_| {});
            scene.turns(2);
        }
        scene.turns(10);
        assert_eq!(
            answers(&mut scene, 1).last(),
            Some(&(Kind::PutResult, None))
        );
        let mut reader = scene.storage.register().unwrap();
        let lease = reader
            .lookup(&key(10), 4, &mut WorkBudget::new(1 << 16))
            .expect("a reader");
        let removal = (scene.owner).invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12));
        assert!(removal.is_ok_and(|done| done.removed.is_some()));
        let charges = |scene: &Scene<'_, '_>| {
            let domain = scene.storage.domain_report().expect("a live storage");
            (
                domain.retired_units,
                domain.apart_units,
                domain.free_units,
                domain.free_slots,
            )
        };
        let domain = scene.storage.domain_report().unwrap();
        let (retired, free, slots) = (domain.retired_limit, domain.free_units, domain.free_slots);
        assert_eq!(
            charges(&scene),
            (retired, 0, free, slots),
            "premise: the allowance is spent"
        );
        prepare_empty(&mut scene, 0, request(1, 1), 11);
        scene.polls(3);
        assert_eq!(
            (
                answers(&mut scene, 0),
                scene.owner.put_report().room_waiters
            ),
            (vec![], 1),
            "premise: the upload waits at the retired allowance"
        );
        for _ in 0..8 {
            let _ = scene
                .storage
                .certify(&mut WorkBudget::new(1 << 10))
                .unwrap();
            scene
                .storage
                .service(&mut WorkBudget::new(1 << 10))
                .unwrap();
        }
        assert_eq!(
            charges(&scene),
            (0, retired, free, slots),
            "premise: the units changed their charge and none came back"
        );
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (answers(&mut scene, 0), report.room_waiters),
            (vec![(Kind::PutReady, None)], 0),
            "{report:?}"
        );
        drop(lease);
    });
}

/// Two uploads wait for a run of units over a journal whose six reserved blocks hold one widest record. Neither
/// began to wait for the journal, and neither counts as a grant in the other's PREPARE. Once both runs stand, the
/// claim asks the journal whatever the wait began for, so one upload is granted and the other waits for the end of
/// the first. The wrong form asks at the claim of a wait that began for the journal alone: both clients then send
/// their bytes and the owner refuses one body.
#[test]
fn of_two_uploads_that_wait_for_runs_over_one_record_s_room_one_is_granted_and_the_other_behind_its_end()
 {
    run_wait_scene(fragmentable_storage(), OWNER, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        open_log(&scene, 6);
        assert_eq!(
            (
                scene.storage.suffix_admits(1),
                scene.storage.suffix_admits(2)
            ),
            (Some(Ok(())), Some(Err(SuffixShort::Room))),
            "premise: the journal has room for one record"
        );
        let at = request(1, 1);
        let serials = [(1, 10), (0, 11)].map(|(peer, name)| {
            let serial = scene.begin(peer, at, name);
            let header = scene.frame(peer, Kind::PutPrepare, at, name, one_extent(serial, UNITS));
            scene.inject(peer, &header);
            scene.polls(1);
            serial
        });
        scene.polls(2);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                answers(&mut scene, 1),
                answers(&mut scene, 0),
                report.run_waiters,
                report.journal_waits
            ),
            (vec![], vec![], 2, 0),
            "premise: both wait for a run and neither for the journal: {report:?}"
        );
        for pin in pins.drain(..) {
            pin.cancel().unwrap();
        }
        scene.polls(4);
        let domain = scene.storage.domain_report().unwrap();
        assert!(
            domain.longest_run >= u64::from(UNITS) && domain.claimable_units >= u64::from(UNITS),
            "premise: a second run stands: {domain:?}"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                answers(&mut scene, 1),
                answers(&mut scene, 0),
                report.run_waiters
            ),
            (vec![(Kind::PutReady, None)], vec![], 1),
            "one READY over one record's room: {report:?}"
        );
        let stop = super::put_tests::cancel(serials[0]);
        let header = scene.frame(1, Kind::PutCancel, at, 10, stop);
        scene.inject(1, &header);
        scene.polls(4);
        assert_eq!(
            (answers(&mut scene, 1), answers(&mut scene, 0)),
            (
                vec![(Kind::PutError, Some(Status::Cancelled))],
                vec![(Kind::PutReady, None)]
            ),
            "the end of the granted upload gives the other its room"
        );
    });
}

const NAMED: u8 = 10;

fn body_at(version: u64) -> Vec<u8> {
    super::owner_tests::payload(100, 40 + version)
}

fn resident(scene: &Scene<'_, '_>) -> Option<u64> {
    let mut reader = scene.storage.register().unwrap();
    let lease = reader
        .lookup(&key(NAMED), 4, &mut WorkBudget::new(1 << 16))
        .ok()?;
    let mut facts = Vec::new();
    scene.storage.slot_facts_into(&mut facts).unwrap();
    Some(facts[lease.id().slot_index()].version)
}

fn frames(scene: &mut Scene<'_, '_>, peer: usize) -> (Vec<(Kind, Option<Status>)>, Vec<u64>) {
    let sent = scene.sent(peer);
    let puts = (sent.iter().filter(|frame| frame.kind.is_put()))
        .map(|frame| (frame.kind, error(frame)))
        .collect();
    let invalidated = (sent.iter().filter(|frame| frame.kind == Kind::Invalidated))
        .map(|frame| frame.request)
        .collect();
    (puts, invalidated)
}

fn prepare_at(scene: &mut Scene<'_, '_>, peer: usize, at: u64, version: u64) -> u64 {
    let begin = scene.frame(peer, Kind::PutBegin, at, NAMED, |header| {
        header.remaining_ms = 10_000;
        header.offset = version;
    });
    let authority = scene.one(peer, &begin);
    assert_eq!(
        (authority.kind, error(&authority)),
        (Kind::PutAuthority, None),
        "premise: a BEGIN at version {version} is admitted"
    );
    let lengths = prepare(authority.allocation, 100, 60_000);
    let header = scene.frame(peer, Kind::PutPrepare, at, NAMED, lengths);
    scene.inject(peer, &header);
    authority.allocation
}

fn send_body(scene: &mut Scene<'_, '_>, peer: usize, at: u64, serial: u64, version: u64) {
    let (data, bytes) = scene.fragment_from(peer, at, serial, NAMED, &body_at(version), 0);
    scene.inject_edited(peer, &data, &bytes, |_| {});
}

fn purge_copy(scene: &mut Scene<'_, '_>, at: u64, (low, high): (u64, u64)) {
    let frame = scene.frame(1, Kind::Invalidate, at, NAMED, |header| {
        header.allocation = low;
        header.offset = high;
    });
    scene.inject(1, &frame);
}

fn acknowledged(scene: &mut Scene<'_, '_>, lane: &mut Lane) -> Vec<u64> {
    let mut entries = Vec::new();
    (scene.owner)
        .cover_pending(lane, &mut entries, 0)
        .expect("the coverage page write");
    scene.polls(2);
    frames(scene, 1).1
}

fn behind_a_log_with_no_room(body: impl FnOnce(&mut Scene<'_, '_>, &mut Lane, &Shared, u64)) {
    const SPAN_US: u64 = 63_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    run_wait_scene(fragmentable_storage(), config, |mut scene| {
        let (store, mut lane) = fenced(&mut scene);
        let first = request(0, 1);
        let serial = prepare_at(&mut scene, 0, first, 2);
        scene.polls(2);
        send_body(&mut scene, 0, first, serial, 2);
        scene.turns(10);
        let _ = scene.sent(0);
        assert_eq!(resident(&scene), Some(2), "premise: version 2 is resident");
        open_log(&scene, 0);
        let waiting = prepare_at(&mut scene, 1, request(1, 1), 8);
        scene.polls(3);
        assert_eq!(
            (frames(&mut scene, 1), scene.owner.put_report().run_waiters),
            ((vec![], vec![]), 1),
            "premise: the log's reserved end stands at its head, and the upload of version 8 waits at the \
             journal's door"
        );
        body(&mut scene, &mut lane, &store, waiting);
    });
}

#[test]
fn no_version_that_an_invalidate_names_is_published_behind_its_first_copy_where_the_log_refused_its_removal()
 {
    for (interval, named) in [((1, 8), true), ((3, 5), false)] {
        behind_a_log_with_no_room(|scene, lane, store, waiting| {
            let case = format!("an INVALIDATE of versions {interval:?}");
            let pages = commits(store, NAMED);
            purge_copy(scene, request(2, 1), interval);
            scene.polls(1);
            let behind = frames(scene, 1);
            assert_eq!(
                (
                    resident(scene),
                    scene.owner.held_invalidations(),
                    commits(store, NAMED)
                ),
                (Some(2), 0, pages),
                "{case}: the log refuses the removal's record, so version 2 stays resident, the owner holds no \
                 pair and the store sees no page write"
            );
            assert_eq!(
                scene.fetch(NAMED),
                body_at(2),
                "{case}: a GET is served version 2"
            );
            (scene.storage.with_suffix(|log| log.extend(16))).expect("the capture mutex is free");
            scene.polls(2);
            let mut after = frames(scene, 1).0;
            if after == [(Kind::PutReady, None)] {
                send_body(scene, 1, request(1, 1), waiting, 8);
            }
            scene.turns(10);
            after.extend(frames(scene, 1).0);
            let published = after.iter().any(|(kind, _)| *kind == Kind::PutResult);
            assert_eq!(
                (published, resident(scene)),
                (!named, Some(if named { 2 } else { 8 })),
                "{case}: the store's room comes ahead of the INVALIDATE's next copy. No version that the \
                 INVALIDATE names is published behind its first copy, and a version above its high end is; the \
                 wrong form publishes version 8 behind the first copy of an INVALIDATE of versions 1 to 8: \
                 {after:?}"
            );
            let ended = match named {
                true => vec![(Kind::PutError, Some(Status::Contended))],
                false => vec![],
            };
            assert_eq!(
                behind,
                (ended, vec![]),
                "{case}: the pass behind the first copy ends the waiting upload that the interval names, and \
                 the refused copy draws no INVALIDATED"
            );
            purge_copy(scene, request(2, 2), interval);
            scene.polls(2);
            assert_eq!(
                scene.owner.held_invalidations(),
                1,
                "{case}: the next copy finds room for its record and is held"
            );
            assert_eq!(
                (
                    acknowledged(scene, lane),
                    resident(scene),
                    scene.owner.put_report().run_waiters
                ),
                (vec![request(2, 2)], (!named).then_some(8), 0),
                "{case}: the next copy is acknowledged and removes what it names"
            );
        });
    }
}

#[test]
fn an_upload_begun_behind_a_refused_invalidate_at_a_version_that_it_names_is_ended_by_the_next_copy()
 {
    behind_a_log_with_no_room(|scene, lane, _, _| {
        purge_copy(scene, request(2, 1), (1, 8));
        scene.polls(1);
        assert_eq!(
            frames(scene, 1),
            (vec![(Kind::PutError, Some(Status::Contended))], vec![]),
            "the pass behind the refused copy ends the waiting upload of version 8; the wrong form leaves it at \
             the door"
        );
        prepare_at(scene, 0, request(1, 1), 8);
        scene.polls(3);
        assert_eq!(
            (frames(scene, 0), scene.owner.put_report().run_waiters),
            ((vec![], vec![]), 1),
            "a BEGIN of version 8 ahead of the next copy is admitted, since the refused copy holds no coverage, \
             and its upload waits at the door"
        );
        (scene.storage.with_suffix(|log| log.extend(1))).expect("the capture mutex is free");
        assert_eq!(
            scene.storage.suffix_admits(1),
            Some(Err(SuffixShort::Room)),
            "premise: one block more holds a removal's record and no upload's"
        );
        purge_copy(scene, request(2, 2), (1, 8));
        scene.polls(1);
        assert_eq!(
            (
                frames(scene, 0),
                resident(scene),
                scene.owner.held_invalidations()
            ),
            (
                (vec![(Kind::PutError, Some(Status::Contended))], vec![]),
                None,
                1
            ),
            "the next copy removes the resident and ends the upload of version 8 that began behind the first copy"
        );
        assert_eq!(
            acknowledged(scene, lane),
            [request(2, 2)],
            "the next copy is acknowledged"
        );
        (scene.storage.with_suffix(|log| log.extend(16))).expect("the capture mutex is free");
        scene.turns(10);
        assert_eq!(
            (
                frames(scene, 0).0,
                frames(scene, 1).0,
                resident(scene),
                scene.owner.put_report().run_waiters
            ),
            (vec![], vec![], None, 0),
            "the door opens on no upload, and nothing is published"
        );
        let above = request(0, 1);
        let serial = prepare_at(scene, 1, above, 9);
        scene.polls(2);
        send_body(scene, 1, above, serial, 9);
        scene.turns(10);
        assert_eq!(
            resident(scene),
            Some(9),
            "an upload above the interval publishes behind them: each ended upload gave its record, its place \
             and its index right back once"
        );
    });
}

#[test]
fn a_drain_ends_an_upload_that_waits_at_the_journal_s_door_in_its_own_call() {
    const SPAN_US: u64 = 63_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    for stage in [DrainStage::Fills, DrainStage::Mutations] {
        run_wait_scene(fragmentable_storage(), config, |mut scene| {
            open_log(&scene, 5);
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
            let header = scene.frame(1, Kind::PutPrepare, at, 10, prepare(serial, 100, 60_000));
            scene.inject(1, &header);
            scene.polls(3);
            assert_eq!(
                (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
                (vec![], 1),
                "premise: the upload waits at the journal's door"
            );
            scene.owner.drain(stage, scene.turn * 100);
            assert_eq!(
                (scene.live(), scene.owner.put_report().run_waiters),
                (0, 0),
                "{stage:?}: the drain's own call ends the waiting upload; the wrong form leaves it at the door to \
                 the end of its span"
            );
            scene.polls(1);
            assert_eq!(
                answers(&mut scene, 1),
                [(Kind::PutError, Some(Status::OwnerUnavailable))],
                "{stage:?}: its client reads OwnerUnavailable in the drain's turn"
            );
            (scene.storage.with_suffix(|log| log.extend(16))).expect("the capture mutex is free");
            scene.turns(10);
            assert_eq!(
                (answers(&mut scene, 1), scene.visible(10)),
                (vec![], false),
                "{stage:?}: the door opens on no upload, and nothing is published"
            );
        });
    }
}
