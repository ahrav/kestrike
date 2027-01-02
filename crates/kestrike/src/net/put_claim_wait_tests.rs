//! Single- and multi-extent PUTs both wait when the requested extent exceeds the longest free run.
//!
//! The fragmented volume's longest free run is at most 41 units. The PUT keeps its request slot and fill record
//! while its reply remains pending.

use super::frame::{Kind, Status};
use super::geometry::FRAGMENT_LEN;
use super::owner::{DrainStage, OwnerConfig};
use super::owner_drain_tests::{commits, fenced};
use super::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS, client_config, key};
use super::parked_tests::drive;
use super::put::{PutConfig, PutReport, take_progress_visits};
use super::put_tests::{
    Scene, error, escrow, fragmentable_storage, one_extent, pin_holes, prepare, request,
    run_wait_scene, scene_over, three_extents,
};
use super::put_waiter_bound_tests::settle;
use super::upload::UploadOutcome;
use crate::failover::records::{Layout, Suffix};
use crate::storage::checkpoint::SuffixLimits;
use crate::storage::owner_fixture::{Shape, sequence_storage_for_puts};
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    CacheVersion, ExtentReservation, IO_UNIT, ReserveError, Storage, SuffixShort, WorkBudget,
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

#[test]
fn an_invalidation_of_a_waiting_claim_s_key_wins_when_its_run_forms() {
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
        let invalidation = scene
            .owner
            .invalidate(&key(10), 4, &mut WorkBudget::new(1 << 12))
            .expect("the invalidation is acknowledged while the claim waits");
        assert_eq!(
            (invalidation.removed, invalidation.revoked.is_some()),
            (None, true),
            "premise: the key has no object, and the invalidation revokes the waiter's attempt"
        );
        scene.polls(3);
        assert_eq!(
            (answers(&mut scene, 1), scene.owner.put_report().run_waiters),
            (vec![], 1),
            "with no run the revoked waiter waits on, to its deadline"
        );
        let before = scene.owner.put_report();
        pins.remove(0).cancel().unwrap();
        scene.polls(4);
        assert_eq!(
            answers(&mut scene, 1),
            [(Kind::PutError, Some(Status::Contended))],
            "the revoked waiter's claim is refused at its revalidation; the wrong form reaches READY"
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
        assert!(!scene.visible(10), "the invalidated key has no object");
        scene.polls(8);
        assert_eq!(
            held(&scene),
            (rest.0 + 1, rest.1 - 1),
            "the refused claim gave its extent and its slot back: one pin returned, nothing claimed"
        );
        drop(pins);
    });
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
    full_table_over(storage, config, removed, body);
}

fn full_table_over(
    storage: Storage<TestPlatform>,
    config: OwnerConfig,
    removed: bool,
    body: impl FnOnce(Scene<'_, '_>, Pins<'_>),
) {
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
                (2, vec![(Kind::PutReady, None)], vec![], 2),
                "one slot came back: the first to come claims it, the second's claim is refused, and the third, \
             which that refusal proves refused, is not visited; the wrong form grants a later one first or \
             claims for all three: {report:?}"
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

/// Three uploads wait under a span of 4,000 us. The first waits for a run of units since 10,000 us and is past half of
/// its span. The other two, in the order in which they began, wait for a slot, each since its time in `since_us`.
/// `body` runs as a slot has come back, ahead of the poll that sees it.
fn behind_a_hold_as_a_slot_comes_back(since_us: [u64; 2], body: impl FnOnce(&mut Scene<'_, '_>)) {
    const HOLES: usize = 8;
    let shape = Shape {
        units: 512,
        slots: 32,
    };
    let storage = sequence_storage_for_puts(33 * FRAGMENT_LEN as usize, shape, (8, 4, 4));
    full_table_over(storage, four_puts(4_000), true, |mut scene, mut pins| {
        let storage = scene.storage;
        let claim = |bytes| storage.reserve(Some(0), Some(bytes), &mut WorkBudget::new(1 << 20));
        let direct = |bytes| claim(bytes).expect("premise: a slot and its units are free");
        // The pins claimed last lie beside the free run, so each wall lands behind its hole.
        for pin in pins.drain(pins.len() - 2 * HOLES..) {
            pin.cancel().unwrap();
        }
        let cut = [(); HOLES].map(|()| (direct(58 * IO_UNIT - 2048), direct(1_000)));
        let walls = cut.map(|(hole, wall)| {
            hole.cancel().unwrap();
            wall
        });
        assert_eq!(
            storage.domain_report().map(|domain| domain.longest_run),
            Some(58),
            "premise: no free run holds 60 units"
        );
        // With an object left to visit and none to evict, maintenance would rest and end the hold.
        let emptied = (scene.owner).invalidate(&key(1), 4, &mut WorkBudget::new(1 << 12));
        assert!(
            emptied.is_ok_and(|done| done.removed.is_some()),
            "premise: the volume holds no object"
        );
        let uploads = [(1, 1, 11), (0, 1, 12), (1, 2, 13)].map(|(peer, slot, name)| {
            let at = request(slot, 1);
            (peer, at, name, scene.begin(peer, at, name))
        });
        let prepare_at = |scene: &mut Scene<'_, '_>, now_us, upload, bytes| {
            let (peer, at, name, serial) = upload;
            assert!(scene.turn * 100 <= now_us, "premise: {} turns", scene.turn);
            while scene.turn * 100 < now_us {
                scene.polls(1);
            }
            let shape = prepare(serial, bytes, 60_000);
            let header = scene.frame(peer, Kind::PutPrepare, at, name, shape);
            scene.inject(peer, &header);
            scene.polls(2);
            let report = scene.owner.put_report();
            (report.room_waiters, report.run_waiters)
        };
        assert_eq!(
            prepare_at(&mut scene, 10_000, uploads[0], 60 * IO_UNIT as u32 - 2048),
            (0, 1),
            "premise: with a slot free, the first upload finds no run of 60 units and waits for one"
        );
        let mut filled: Vec<_> = std::iter::from_fn(|| claim(0).ok()).collect();
        let mut later = [(since_us[0], uploads[1]), (since_us[1], uploads[2])];
        later.sort_unstable();
        assert_eq!(
            later.map(|(now_us, upload)| prepare_at(&mut scene, now_us, upload, 0)),
            [(1, 2), (2, 3)],
            "premise: the later two find no slot and wait for one"
        );
        while scene.turn * 100 < 12_100 {
            scene.polls(1);
        }
        filled.pop().expect("a slot").cancel().unwrap();
        body(&mut scene);
        drop((pins, walls, filled));
    });
}

fn line(scene: &Scene<'_, '_>) -> String {
    let wait = crate::host::serve::fills_wait(&scene.owner);
    wait.expect("what the fills wait for").to_string()
}

/// The poll at turn `n` reads the clock at `n * 100` us, and an upload waits since the poll that takes its PREPARE. So
/// one of the two that wait for a slot has waited since poll 105, at 10,500 us, and the other since poll 108, at
/// 10,800 us. The line names the longest wait, 10,500 us, whichever of the two began first.
#[test]
fn the_line_on_waiting_uploads_names_the_longest_wait_while_the_first_waiter_holds_the_later_ones()
{
    for since_us in [[10_500, 10_800], [10_800, 10_500]] {
        behind_a_hold_as_a_slot_comes_back(since_us, |scene| {
            let mut visits = [0; 3];
            let lines = [0, 1, 2].map(|poll| {
                take_progress_visits();
                scene.polls(1);
                visits[poll] = take_progress_visits();
                line(scene)
            });
            assert_eq!(
                lines,
                ["fills: 2 uploads wait for room behind a removal that waits for the certified end, the first \
                  since 10500 us"; 3],
                "{since_us:?}: the wrong forms leave the time unset for the uploads that the hold passes over, or \
                 take it from the first of them alone"
            );
            assert_eq!(
                (answers(scene, 0), answers(scene, 1)),
                (vec![], vec![]),
                "{since_us:?}: the hold stands, so no upload takes the slot"
            );
            assert_eq!(
                visits, [3; 3],
                "{since_us:?}: each poll reads the first waiter and each of the two that it passes over once"
            );
        });
    }
}

/// The upload that began first of the two takes the slot, and the line names the time of the one that waits on.
#[test]
fn the_line_on_waiting_uploads_names_the_one_that_waits_on_once_the_first_waiter_s_hold_has_ended()
{
    for (since_us, waits_on) in [([10_500, 10_800], 10_800), ([10_800, 10_500], 10_500)] {
        behind_a_hold_as_a_slot_comes_back(since_us, |scene| {
            scene.polls(1);
            scene.owner.put_window_rests(true);
            scene.polls(1);
            assert_eq!(
                (line(scene), answers(scene, 0), answers(scene, 1)),
                (
                    format!(
                        "fills: 1 uploads wait for room behind a removal that waits for the certified end, the \
                         first since {waits_on} us"
                    ),
                    vec![(Kind::PutReady, None)],
                    vec![]
                ),
                "{since_us:?}"
            );
        });
    }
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
