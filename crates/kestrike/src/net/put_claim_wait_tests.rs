//! Single- and multi-extent PUTs both wait when the requested extent exceeds the longest free run.
//!
//! The fragmented volume's longest free run is at most 41 units. The PUT keeps its request slot and fill record
//! while its reply remains pending.

use super::frame::{Kind, Status};
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, client_config, key};
use super::parked_tests::drive;
use super::put::{PutConfig, PutReport};
use super::put_tests::{
    Scene, error, escrow, fragmentable_storage, one_extent, pin_holes, request, run_wait_scene,
    three_extents,
};
use super::put_waiter_bound_tests::settle;
use super::upload::UploadOutcome;
use crate::storage::{CacheVersion, IO_UNIT, WorkBudget};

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
            assert_eq!(
                answers(&mut scene, 1),
                [],
                "poll {poll}: the waiter gets no reply"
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
fn open_log(scene: &Scene<'_, '_>, end: u64) {
    use crate::failover::records::Suffix;
    use crate::storage::checkpoint::SuffixLimits;
    let tenure = scene.owner.tenure();
    let identity = (crate::storage::Crc32c::detect(), tenure.shard());
    let own = Suffix {
        session: tenure.get(),
        start: 0,
        certified: 0,
        end,
    };
    let limits = SuffixLimits {
        flush_ns: 1 << 40,
        queue_blocks: 8,
        oldest_ns: 1 << 41,
        uncertified: 16,
    };
    let layout = crate::failover::sim::layout();
    let opened = (scene.storage).with_suffix(|log| log.open(identity, (limits, &layout), own, 0));
    assert_eq!(
        opened,
        Ok(true),
        "premise: the log opens under the owner's tenure"
    );
}

/// The wrong form grants the PREPARE at once: the client then sends its bytes, the fill writes them, and the
/// publication's record is refused at the reserved end, so the PUT ends `ObjectPressure` behind its bytes.
#[test]
fn a_prepare_short_of_journal_room_waits_for_it_ahead_of_its_grant_and_ends_object_pressure_at_its_span()
 {
    const SPAN_US: u64 = 63_000;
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
            assert_eq!(scene.storage.suffix_admits(1), Some(false), "{case}");
            let object = super::owner_tests::payload(100, 23);
            let at = request(1, 1);
            let serial = scene.begin(1, at, 10);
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
                    (Some(true), Some(false)),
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
            while scene.turn * 100 < began + SPAN_US + 1_000 {
                scene.polls(1);
            }
            let report = scene.owner.put_report();
            assert_eq!(
                answers(&mut scene, 1),
                [(Kind::PutError, Some(Status::ObjectPressure))],
                "{case}: the wait ends at the run wait's span with the journal's status: {report:?}"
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
