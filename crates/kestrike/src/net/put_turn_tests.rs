//! These tests check the owner's turn order for fills.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::body_check::Held as HeldPacket;
use super::datagram::{HEADER_LEN, HEADER_TAG_LEN};
use super::frame::{FLAGS_AT, Header, Kind, PUT_AHEAD, Status};
use super::geometry::{FRAGMENT_LEN, FragmentGeometry};
use super::owner::{
    DrainStage, DropReason, HAND_OVER_AT, HOLD_VERDICTS, MAINTAIN_BODY_US, MAINTAIN_PASS_PREPARES,
    MAINTAIN_PASS_TURNS, MAINTAIN_PASS_US, MAINTAIN_REST_US, OPENED_RUNS, OwnerConfig, SHORT_MOVED,
    Step, TURN_STEPS, VERDICTS_A_TURN,
};
use super::owner_hit_checks_tests::wrongly_tagged;
use super::owner_tests::{CAPS, OWNER, PRINCIPALS, RECLAIM_UNWINDS, TestOwner, key, payload};
use super::packet::PacketUse;
use super::put::{
    GRANTS_AT, OFFERED_PIECES, OFFERS, Offers, PutConfig, offered_pieces, take_fill_reads,
    take_granted,
};
use super::put_ahead_tests::set_of;
use super::put_ebs_checks_tests::{JOINING, check_on, checked};
use super::put_tests::{
    Scene, cancel, copied_in_turn, fenced_coverage, lending_storage, prepare, replay_window,
    request, scene_roomy, scene_roomy_capped, scene_roomy_on, scene_roomy_over, scene_with,
    versions,
};
use super::put_window_tests::LENT;
use super::serve::ServeConfig;
use super::session::Caps;
use super::window_tests::inject_packed;
use crate::storage::Operation;
use crate::storage::device::sim::{Captured, Event};
use crate::storage::maintain_tests::start_at_headroom;
use crate::storage::owner_fixture::{
    Shape, TestPlatform, ask_sweep, sequence_storage_changed, sequence_storage_for_puts,
    sequence_storage_retiring, set_clock, storage_filling_allowed, storage_filling_watched,
    sweep_from_a_resident, sweep_owed, with_pool_held,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::{ENDED_AT, ENDED_SETS, WorkBudget};

const PEER: usize = 1;
const OTHER: usize = 0;

#[derive(Clone, Copy)]
pub(super) struct Upload {
    pub(super) peer: usize,
    pub(super) at: u64,
    pub(super) serial: u64,
    pub(super) name: u8,
    pub(super) first: usize,
}

pub(super) fn ready(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    at: u64,
    name: u8,
    object: &[u8],
) -> (Upload, u32) {
    let serial = scene.begin(peer, at, name);
    let len = object.len() as u32;
    let header = scene.frame(
        peer,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, len, 60_000),
    );
    let ready = scene.one(peer, &header);
    assert_eq!(ready.kind, Kind::PutReady, "{ready:?}");
    let first = 8192 - ready.offset as usize;
    let upload = Upload {
        peer,
        at,
        serial,
        name,
        first,
    };
    (upload, ready.count)
}

pub(super) fn piece(
    scene: &mut Scene<'_, '_>,
    upload: Upload,
    object: &[u8],
    index: u32,
) -> (Header, Vec<u8>) {
    let (total, first) = (object.len(), upload.first);
    let (start, len) = match index as usize {
        0 => (0, first.min(total)),
        later => {
            let start = first + (later - 1) * 8192;
            (start, 8192.min(total - start))
        }
    };
    let count = match total.checked_sub(first) {
        Some(rest) if rest > 0 => 1 + rest.div_ceil(8192),
        _ => 1,
    };
    let header = scene.frame(
        upload.peer,
        Kind::PutData,
        upload.at,
        upload.name,
        |header| {
            header.allocation = upload.serial;
            header.metadata_len = 0;
            header.body_len = total as u32;
            header.total = total as u64;
            header.count = count as u32;
            header.index = index;
            header.offset = start as u64 | (8192 - first as u64) << 48;
            header.datagram_len = len as u32;
        },
    );
    (header, object[start..start + len].to_vec())
}

fn upload_held(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], count: u32) {
    for index in 0..count {
        let (header, body) = piece(scene, upload, object, index);
        scene.inject_edited(upload.peer, &header, &body, |_| {});
        scene.polls(2);
    }
}

fn writes_out(scene: &Scene<'_, '_>) -> u64 {
    let report = scene.owner.volume_report();
    report.writes_submitted - report.writes_done
}

pub(super) fn results(replies: &[Header]) -> usize {
    let published = replies.iter().filter(|reply| reply.kind == Kind::PutResult);
    published.count()
}

fn record() {
    TURN_STEPS.with(|steps| *steps.borrow_mut() = Some(Vec::new()));
}

fn recorded() -> Vec<Step> {
    TURN_STEPS.with(|steps| steps.borrow_mut().take().unwrap_or_default())
}

#[test]
fn a_full_log_of_ended_writes_moves_no_publication_to_a_later_step() {
    let steps = [ENDED_SETS, 1, 0].map(|room| {
        let mut seen = Vec::new();
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            let object = payload(45_000, 4201);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            upload_held(&mut scene, upload, &object, count);
            assert!(writes_out(&scene) > 0, "premise: a write at the device");
            assert_eq!(scene.owner.put_report().published, 0, "premise");
            ENDED_AT.set(room);
            record();
            scene.turns(1);
            seen = recorded();
            ENDED_AT.set(ENDED_SETS);
            assert_eq!(scene.owner.put_report().published, 1, "room {room}");
            assert_eq!(scene.fetch(5), object);
        });
        seen
    });
    let received = steps[0].iter().position(|step| *step == Step::Received);
    let published = steps[0].iter().rposition(|step| *step == Step::Published);
    assert!(published < received, "premise: {:?}", steps[0]);
    assert_eq!(steps[1], steps[0], "a log of one tag");
    assert_eq!(steps[2], steps[0], "a log of none");
}

#[test]
fn a_fill_whose_last_write_ended_publishes_ahead_of_the_receive_step_and_the_hits_check() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4201);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        assert_eq!(scene.owner.put_report().published, 0);
        assert_eq!(results(&scene.replies(PEER)), 0);
        record();
        scene.turns(1);
        let steps = recorded();
        assert_eq!(
            steps,
            [
                Step::Turn,
                Step::Published,
                Step::Received,
                Step::Answered,
                Step::Hits,
                Step::Progress
            ],
            "the turn that polls the last terminal publishes first and sends the result ahead of its batch"
        );
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(results(&scene.replies(PEER)), 1);
        scene.turns(4);
        assert_eq!(scene.fetch(5), object);
    });
}

/// The owner tells the volume of a publication to come in the turn that takes the last fragment, with a write of the upload still out, and in no turn ahead of it.
#[test]
fn the_turn_that_takes_an_upload_s_last_fragment_reads_the_provider_ahead_of_the_publication() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4210);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let send = |scene: &mut Scene<'_, '_>, index| {
            let (header, body) = piece(scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.polls(2);
        };
        (0..count - 1).for_each(|index| send(&mut scene, index));
        assert_eq!(
            scene.owner.expected_at(),
            None,
            "a fragment is still to come"
        );
        send(&mut scene, count - 1);
        assert!(scene.owner.expected_at().is_some());
        assert!(writes_out(&scene) > 0, "a write stays at the device");
        assert_eq!(scene.owner.put_report().published, 0);
    });
}

#[test]
fn a_fragment_checked_in_one_turn_and_copied_in_the_next_draws_one_ack() {
    let narrow = OwnerConfig {
        put: PutConfig {
            commands: 1,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_with(narrow, &PRINCIPALS, |mut scene| {
        let object = payload(1_000, 4209);
        let uploads = [(PEER, 5), (OTHER, 6)]
            .map(|(peer, name)| ready(&mut scene, peer, request(1, 1), name, &object).0);
        for upload in uploads {
            let (header, body) = piece(&mut scene, upload, &object, 0);
            scene.inject_edited(upload.peer, &header, &body, |_| {});
        }
        let waits = scene.owner.put_report().command_waits;
        scene.polls(1);
        assert_eq!(
            scene.owner.put_report().command_waits - waits,
            1,
            "premise: one checked fragment waits for the next turn's command"
        );
        scene.turns(8);
        for upload in uploads {
            let kinds: Vec<Kind> = (scene.replies(upload.peer).iter())
                .map(|reply| reply.kind)
                .collect();
            assert_eq!(kinds, [Kind::PutAck, Kind::PutResult]);
        }
    });
}

pub(super) const THREE: OwnerConfig = OwnerConfig {
    request_slots: 6,
    peer_requests: 3,
    serve: ServeConfig {
        slots: 6,
        ..OWNER.serve
    },
    put: PutConfig {
        puts: 4,
        peer_puts: 2,
        ..OWNER.put
    },
    ..OWNER
};

#[test]
fn two_fills_that_end_in_one_poll_take_a_look_for_offers_between_their_publishes() {
    for (offers, asks) in [(PEER, OTHER), (OTHER, PEER)] {
        scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |mut scene| {
            let (first, second, third) = (
                payload(12_000, 4202),
                payload(12_000, 4203),
                payload(12_000, 4204),
            );
            let (late, _) = ready(&mut scene, offers, request(0, 1), 7, &third);
            let (one, count) = ready(&mut scene, PEER, request(1, 1), 5, &first);
            let (two, _) = ready(&mut scene, OTHER, request(1, 1), 6, &second);
            upload_held(&mut scene, one, &first, count);
            upload_held(&mut scene, two, &second, count);
            assert_eq!(writes_out(&scene), 2, "one write of each fill stays out");
            scene.replies(PEER);
            scene.replies(OTHER);
            let (header, body) = piece(&mut scene, late, &third, 0);
            scene.inject_edited(offers, &header, &body, |_| {});
            let get = scene.get(asks, request(0, 1), 9);
            scene.inject(asks, &get);
            let before = (
                scene.owner.serve_report().requests,
                scene.owner.report().dropped,
            );
            record();
            scene.turns(1);
            let steps = recorded();
            assert_eq!(
                steps,
                [
                    Step::Turn,
                    Step::Published,
                    Step::Looked,
                    Step::Offered,
                    Step::Handed,
                    Step::Published,
                    Step::Received,
                    Step::Verdicts,
                    Step::Hits,
                    Step::Progress
                ],
                "the look between the two publishes takes the offer and leaves the GET to the receive step"
            );
            assert_eq!(scene.owner.put_report().published, 2);
            assert_eq!(
                scene.owner.serve_report().requests - before.0,
                1,
                "the receive step takes the GET the look left"
            );
            assert_eq!(scene.owner.report().dropped, before.1);
            let (header, body) = piece(&mut scene, late, &third, 1);
            scene.inject_edited(offers, &header, &body, |_| {});
            scene.turns(6);
            assert_eq!(scene.owner.put_report().published, 3);
            assert!(scene.visible(7), "the offer the look took publishes");
        });
    }
}

fn look_at_a_prepare_and_its_fragment(named: bool) {
    let acting = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ..THREE.put
        },
        ..THREE
    };
    scene_roomy_over(
        lending_storage(6, 4, 6),
        acting,
        &PRINCIPALS,
        |mut scene| {
            let (first, second, third) = (
                payload(12_000, 4206),
                payload(12_000, 4207),
                payload(1_000, 4208),
            );
            let at = request(0, 1);
            let serial = if named { scene.begin(PEER, at, 7) } else { 0 };
            let (one, count) = ready(&mut scene, PEER, request(1, 1), 5, &first);
            let (two, _) = ready(&mut scene, OTHER, request(1, 1), 6, &second);
            upload_held(&mut scene, one, &first, count);
            upload_held(&mut scene, two, &second, count);
            assert_eq!(writes_out(&scene), 2, "one write of each fill stays out");
            scene.replies(PEER);
            scene.replies(OTHER);
            if !named {
                let begin = scene.frame(PEER, Kind::PutBegin, at, 7, |_| {});
                scene.inject(PEER, &begin);
            }
            let flags = if named { 0 } else { PUT_AHEAD };
            let lengths = scene.frame(PEER, Kind::PutPrepare, at, 7, |header| {
                prepare(serial, third.len() as u32, 60_000)(header);
                header.flags = flags;
                header.grant = 1;
            });
            let (data, body) = scene.fragment_from(PEER, at, serial, 7, &third, 0);
            let data = Header { flags, ..data };
            scene.inject(PEER, &lengths);
            scene.inject_edited(PEER, &data, &body, |_| {});
            let dropped = scene.owner.report().dropped;
            record();
            scene.turns(1);
            let steps = recorded();
            assert!(
                steps.contains(&Step::Looked),
                "premise: the turn looks between its two publishes: {steps:?}"
            );
            scene.turns(8);
            let put = scene.owner.put_report();
            assert_eq!(
                (put.ahead_held, put.ahead_dropped, put.published),
                (0, 0, 3),
                "the fragment that came with its PREPARE is taken at that PREPARE's grant, with no second copy"
            );
            assert_eq!(scene.owner.report().dropped, dropped);
            assert!(
                scene.visible(7),
                "the upload whose fragment the look left publishes"
            );
        },
    );
}

#[test]
fn a_look_between_two_publishes_leaves_a_fragment_sent_ahead_to_the_batch_behind_its_prepare() {
    look_at_a_prepare_and_its_fragment(false);
}

#[test]
fn a_look_leaves_a_fragment_that_names_its_serial_behind_the_prepare_it_came_with() {
    look_at_a_prepare_and_its_fragment(true);
}

#[test]
fn a_look_leaves_an_offer_one_replay_window_above_a_frame_it_left_before() {
    let window = replay_window();
    for (distance, looked) in [(window - 1, true), (window, false)] {
        scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |mut scene| {
            let (first, second, third) = (
                payload(12_000, 4212),
                payload(12_000, 4213),
                payload(12_000, 4214),
            );
            let (late, _) = ready(&mut scene, PEER, request(0, 1), 7, &third);
            let (one, count) = ready(&mut scene, PEER, request(1, 1), 5, &first);
            let (two, _) = ready(&mut scene, OTHER, request(1, 1), 6, &second);
            upload_held(&mut scene, one, &first, count);
            upload_held(&mut scene, two, &second, count);
            assert_eq!(writes_out(&scene), 2, "one write of each fill stays out");
            scene.replies(PEER);
            scene.replies(OTHER);
            let again = scene.frame(
                PEER,
                Kind::PutPrepare,
                one.at,
                5,
                prepare(one.serial, first.len() as u32, 60_000),
            );
            let (data, body) = piece(&mut scene, late, &third, 0);
            let data = Header {
                sequence: again.sequence + distance,
                ..data
            };
            scene.inject(PEER, &again);
            scene.inject_edited(PEER, &data, &body, |_| {});
            let dropped = scene.owner.report().dropped;
            record();
            scene.turns(1);
            let steps = recorded();
            let at = |step| steps.iter().position(|taken| *taken == step);
            assert!(
                at(Step::Offered).is_some(),
                "the turn takes the offer: {steps:?}"
            );
            assert_eq!(
                at(Step::Offered) < at(Step::Received),
                looked,
                "{distance} above the PREPARE the look left: {steps:?}"
            );
            assert_eq!(
                scene.owner.report().dropped,
                dropped,
                "neither frame ages the other out"
            );
        });
    }
}

#[test]
fn a_look_leaves_a_fragment_whose_flag_was_set_behind_its_seal_to_the_receive_step_that_refuses_it()
{
    let acting = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ..THREE.put
        },
        ..THREE
    };
    scene_roomy_over(
        lending_storage(6, 4, 6),
        acting,
        &PRINCIPALS,
        |mut scene| {
            let (first, second, third) = (
                payload(12_000, 4209),
                payload(12_000, 4210),
                payload(12_000, 4211),
            );
            let (late, _) = ready(&mut scene, PEER, request(0, 1), 7, &third);
            let (one, count) = ready(&mut scene, PEER, request(1, 1), 5, &first);
            let (two, _) = ready(&mut scene, OTHER, request(1, 1), 6, &second);
            upload_held(&mut scene, one, &first, count);
            upload_held(&mut scene, two, &second, count);
            assert_eq!(writes_out(&scene), 2, "one write of each fill stays out");
            scene.replies(PEER);
            scene.replies(OTHER);
            let (header, body) = piece(&mut scene, late, &third, 0);
            scene.inject_edited(PEER, &header, &body, |bytes| bytes[FLAGS_AT] |= PUT_AHEAD);
            let dropped = scene.owner.report().dropped;
            record();
            scene.turns(1);
            let steps = recorded();
            assert!(
                steps.contains(&Step::Looked) && !steps.contains(&Step::Offered),
                "the look makes no offer of the frame: {steps:?}"
            );
            assert_eq!(
                scene.owner.report().dropped - dropped,
                1,
                "the receive step refuses the frame"
            );
            assert_eq!(scene.owner.put_report().ahead_held, 0);
            for index in 0..2 {
                let (header, body) = piece(&mut scene, late, &third, index);
                scene.inject_edited(PEER, &header, &body, |_| {});
                scene.turns(4);
            }
            scene.turns(6);
            assert_eq!(scene.owner.put_report().published, 3);
            assert!(
                scene.visible(7),
                "the upload publishes from its own fragments"
            );
        },
    );
}

#[test]
fn both_answers_of_lends_ahead_publish_the_same_object_with_the_same_writes() {
    let mut ends = Vec::new();
    for ahead in [false, true] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(ahead);
            let object = payload(45_000, 4205);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let before = scene.owner.volume_report().writes_submitted;
            let mut published = 0;
            for index in 0..count {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.inject_edited(PEER, &header, &body, |_| {});
                scene.turns(4);
                published += results(&scene.replies(PEER));
            }
            scene.turns(10);
            published += results(&scene.replies(PEER));
            let writes = scene.owner.volume_report().writes_submitted - before;
            let put = scene.owner.put_report();
            let stored = scene.fetch(5);
            assert_eq!(stored, object, "lends ahead: {ahead}");
            ends.push((published, put.published, put.failed_other, writes, stored));
        });
    }
    assert_eq!(ends[0].0, 1, "the held road publishes once");
    assert_eq!(ends[0], ends[1], "both roads end alike");
}

#[test]
fn an_owner_on_a_joining_ebs_volume_cuts_a_lending_fragment_for_a_record_over_half_the_join_alone()
{
    let join = 4 * crate::storage::IO_UNIT as u32;
    let rows = [
        (2_000, false, 1),
        (7_000, false, 1),
        (9_000, true, 1),
        (45_000, true, 3),
    ];
    for (len, over_half, commands) in rows {
        for ahead in [false, true] {
            let storage = crate::storage::owner_fixture::storage_joining(join);
            scene_roomy_over(storage, OWNER, &PRINCIPALS, |mut scene| {
                let what = format!("{len} bytes, lends ahead {ahead}");
                scene.owner.lend_ahead(ahead);
                let object = payload(len, 4300 + len as u64);
                let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
                assert_eq!(
                    upload.first < 8192,
                    over_half,
                    "{what}: the READY cuts a lending first fragment"
                );
                let before = scene.owner.volume_report().writes_submitted;
                let mut published = 0;
                for index in 0..count {
                    let (header, body) = piece(&mut scene, upload, &object, index);
                    scene.inject_edited(PEER, &header, &body, |_| {});
                    scene.turns(4);
                    published += results(&scene.replies(PEER));
                }
                scene.turns(10);
                published += results(&scene.replies(PEER));
                let writes = scene.owner.volume_report().writes_submitted - before;
                assert_eq!(
                    (published, writes),
                    (1, commands),
                    "{what}: the publications and the write commands"
                );
                assert_eq!(scene.fetch(5), object, "{what}");
            });
        }
    }
}

#[test]
fn a_turn_with_no_fill_at_work_runs_no_fill_step_and_reads_no_fill() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(4096, 4206);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        for index in 0..count {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(4);
        }
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.live(), 0, "no upload is live");
        take_fill_reads();
        record();
        let stored = scene.fetch(5);
        let steps = recorded();
        assert_eq!(stored, object);
        assert!(steps.len() >= 4, "the hit took a turn: {steps:?}");
        assert!(
            steps.iter().all(|step| matches!(
                step,
                Step::Turn | Step::Received | Step::Hits | Step::Progress
            )),
            "{steps:?}"
        );
        assert_eq!(take_fill_reads(), 0, "a turn with no fill reads none");
    });
}

pub(super) struct Held;

impl Held {
    pub(super) fn hold() -> Self {
        HOLD_VERDICTS.set(true);
        Self
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        HOLD_VERDICTS.set(false);
    }
}

/// Takes one verdict in each of `turns` turns, each of a fragment under a wrong tag, which the owner drops with no
/// answer, and turns as often again with nothing to do. `each` learns behind every turn whether it took a verdict.
pub(crate) fn taking_one_verdict_each(
    turns: u64,
    mut each: impl FnMut(&TestOwner<'_, '_, '_>, bool),
) {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4230);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let (header, body) = piece(&mut scene, upload, &object, 1);
        let sealed = scene.sealed(PEER, &header, &body, |_| {});
        let wrong = wrongly_tagged(&scene, PEER, &sealed);
        let moved = |scene: &Scene<'_, '_>| {
            let report = scene.owner.report();
            (report.received, report.sent)
        };
        for _ in 0..turns {
            let held = Held::hold();
            scene.nets[PEER].borrow_mut().inject(1, &wrong);
            for _ in 0..2 {
                scene.turns(1);
                each(&scene.owner, false);
            }
            drop(held);
            let before = (moved(&scene), scene.owner.body_verdicts() + 1);
            scene.turns(1);
            assert_eq!((moved(&scene), scene.owner.body_verdicts()), before);
            each(&scene.owner, true);
        }
        for _ in 0..turns {
            scene.turns(1);
            each(&scene.owner, false);
        }
    });
}

pub(super) fn free(scene: &Scene<'_, '_>) -> u32 {
    scene.owner.receive_pool().report().free
}

fn acks(replies: &[Header]) -> Vec<u32> {
    let acks = replies.iter().filter(|reply| reply.kind == Kind::PutAck);
    acks.map(|ack| ack.index).collect()
}

#[test]
fn a_piece_lent_ahead_of_its_verdict_is_settled_from_the_kept_packet() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4207);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let before = scene.owner.volume_report().writes_submitted;
        let held = Held::hold();
        for index in 0..4 {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(2);
        }
        let early = acks(&scene.replies(PEER));
        assert!(
            early.iter().all(|base| *base == 0),
            "no check passed yet: {early:?}"
        );
        drop(held);
        scene.turns(2);
        assert_eq!(
            acks(&scene.replies(PEER)).last(),
            Some(&4),
            "the four verdicts settle the four lent pieces"
        );
        for index in 4..count {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(2);
        }
        scene.turns(8);
        assert!(scene.owner.volume_report().writes_submitted > before);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn an_ack_with_pieces_lent_past_the_receipt_base_names_the_base() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4208);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let first = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &first.0, &first.1, |_| {});
        scene.turns(2);
        assert_eq!(acks(&scene.replies(PEER)), [1]);
        let _held = Held::hold();
        for index in 1..3 {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(2);
        }
        let again = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &again.0, &again.1, |_| {});
        scene.turns(2);
        let bases = acks(&scene.replies(PEER));
        assert!(
            !bases.is_empty() && bases.iter().all(|base| *base == 1),
            "each ACK names the base below the two lent pieces: {bases:?}"
        );
        assert_eq!(scene.owner.put_report().failed_other, 0);
    });
}

fn send(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], pieces: std::ops::Range<u32>) {
    for index in pieces {
        let (header, body) = piece(scene, upload, object, index);
        scene.inject_edited(upload.peer, &header, &body, |_| {});
        scene.polls(2);
    }
}

fn written(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.volume_report().writes_submitted
}

#[test]
fn a_held_tenure_sends_no_write_ahead_of_a_count_and_both_roads_publish_the_same_object() {
    let mut ends = Vec::new();
    for ahead in [false, true] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(ahead);
            let object = payload(45_000, 4209);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let before = written(&scene);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..4);
            assert_eq!(
                written(&scene) - before,
                u64::from(ahead),
                "lends ahead {ahead}: the first segment's four pieces are lent and none is counted"
            );
            drop(held);
            scene.turns(2);
            send(&mut scene, upload, &object, 4..count);
            scene.turns(8);
            let put = scene.owner.put_report();
            let writes = written(&scene) - before;
            let stored = scene.fetch(5);
            assert_eq!(stored, object, "lends ahead {ahead}");
            ends.push((put.published, put.failed_other, writes, stored));
        });
    }
    assert_eq!(ends[0].0, 1, "the held road publishes once");
    assert_eq!(ends[0], ends[1], "both roads end alike");
}

#[test]
fn a_fill_answers_its_client_behind_its_last_verdict_and_its_last_terminal() {
    for terminal_first in [true, false] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let object = payload(12_000, 4210);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let before = written(&scene);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..count);
            assert_eq!(
                (written(&scene) - before, writes_out(&scene)),
                (1, 1),
                "terminal first {terminal_first}: the header's page leaves with the last piece"
            );
            if terminal_first {
                scene.turns(6);
                assert_eq!(writes_out(&scene), 0, "the terminal came");
                assert_eq!(results(&scene.replies(PEER)), 0, "a verdict is out");
                drop(held);
                scene.polls(3);
            } else {
                drop(held);
                scene.polls(3);
                assert_eq!(writes_out(&scene), 1, "the verdicts came");
                assert_eq!(results(&scene.replies(PEER)), 0, "the write is out");
                assert_eq!(scene.owner.put_report().published, 0);
                scene.turns(2);
            }
            assert_eq!(
                results(&scene.replies(PEER)),
                1,
                "terminal first {terminal_first}"
            );
            assert_eq!(written(&scene) - before, 1, "one command wrote the object");
            assert_eq!(scene.fetch(5), object);
        });
    }
}

fn last_verdict_out(
    scene: &mut Scene<'_, '_>,
    wait_ms: Option<u32>,
    changed: bool,
) -> (Vec<u8>, Held) {
    scene.owner.lend_ahead(true);
    let object = payload(45_000, 4221);
    let at = request(1, 1);
    let begin = scene.frame(PEER, Kind::PutBegin, at, 5, |header| {
        if let Some(wait_ms) = wait_ms {
            header.remaining_ms = wait_ms;
        }
    });
    let serial = scene.one(PEER, &begin).allocation;
    let header = scene.frame(
        PEER,
        Kind::PutPrepare,
        at,
        5,
        prepare(serial, 45_000, 60_000),
    );
    let ready = scene.one(PEER, &header);
    assert_eq!(ready.kind, Kind::PutReady, "{ready:?}");
    let upload = Upload {
        peer: PEER,
        at,
        serial,
        name: 5,
        first: 8192 - ready.offset as usize,
    };
    let last = ready.count - 1;
    send(scene, upload, &object, 0..last);
    assert_eq!(
        acks(&scene.replies(PEER)).last(),
        Some(&last),
        "premise: the verdict of each piece but the last is counted"
    );
    let held = Held::hold();
    let (header, body) = piece(scene, upload, &object, last);
    let frame = scene.sealed(PEER, &header, &body, |_| {});
    let frame = if changed { forged(&frame) } else { frame };
    scene.nets[PEER].borrow_mut().inject(1, &frame);
    scene.polls(2);
    assert!(
        writes_out(scene) > 0,
        "premise: the fill took the last piece and its writes are out"
    );
    scene.turns(6);
    assert_eq!(writes_out(scene), 0, "premise: every write ended");
    (object, held)
}

fn answers(scene: &mut Scene<'_, '_>) -> (usize, Vec<u16>) {
    let replies = scene.replies(PEER);
    (results(&replies), errors(&replies))
}

#[test]
fn a_fill_whose_writes_end_ahead_of_its_last_verdict_publishes_once_with_that_verdict() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let (object, held) = last_verdict_out(&mut scene, None, false);
        assert_eq!(answers(&mut scene), (0, vec![]), "a verdict is out");
        take_fill_reads();
        scene.polls(1);
        assert_eq!(
            take_fill_reads(),
            1,
            "premise: the progress pass reads the fill whose writes ended"
        );
        assert_eq!(answers(&mut scene), (0, vec![]), "a verdict is out");
        drop(held);
        scene.polls(3);
        assert_eq!(answers(&mut scene), (1, vec![]), "the verdict publishes");
        let put = scene.owner.put_report();
        assert_eq!((put.published, put.failed_publish), (1, 0));
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_fill_whose_writes_end_ahead_of_a_refuting_verdict_ends_as_a_changed_body_does() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let (_, held) = last_verdict_out(&mut scene, None, true);
        scene.polls(1);
        assert_eq!(answers(&mut scene), (0, vec![]), "a verdict is out");
        drop(held);
        scene.polls(3);
        assert_eq!(
            answers(&mut scene),
            (0, vec![Status::IntegrityError as u16]),
            "the changed body's verdict refuses the upload"
        );
        let put = scene.owner.put_report();
        assert_eq!((put.published, put.failed_publish), (0, 0));
        assert_eq!(scene.live(), 0, "the upload ended");
        scene.turns(4);
        assert_eq!(answers(&mut scene), (0, vec![]), "one answer");
        assert!(!scene.visible(5), "nothing is published");
    });
}

#[test]
fn a_fill_whose_writes_ended_with_a_verdict_out_ends_unpublished_at_a_drain_and_at_its_deadline() {
    let rows = [
        (None, Status::OwnerUnavailable),
        (Some(20), Status::TimedOut),
    ];
    for (wait_ms, status) in rows {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            let (_, held) = last_verdict_out(&mut scene, wait_ms, false);
            scene.polls(1);
            assert_eq!(
                answers(&mut scene),
                (0, vec![]),
                "{status:?}: a verdict is out"
            );
            match wait_ms {
                None => scene.owner.drain(DrainStage::Fills, scene.turn * 100),
                Some(_) => {
                    while scene.owner.put_report().failed_timed_out == 0 {
                        scene.polls(1);
                        assert!(scene.turn < 10_000, "the deadline ends the upload");
                    }
                }
            }
            scene.polls(2);
            assert_eq!(
                answers(&mut scene),
                (0, vec![status as u16]),
                "the end's own status"
            );
            drop(held);
            scene.turns(4);
            assert_eq!(
                answers(&mut scene),
                (0, vec![]),
                "{status:?}: the late verdict answers nothing"
            );
            let put = scene.owner.put_report();
            assert_eq!((put.published, put.failed_publish), (0, 0), "{status:?}");
            assert!(!scene.visible(5), "{status:?}: nothing is published");
        });
    }
}

#[derive(Debug, Clone, Copy)]
enum End {
    Cancel,
    Expiry,
    Close,
}

#[test]
fn an_upload_that_ends_with_pieces_at_the_drive_and_at_the_checker_gets_its_packets_back_behind_both()
 {
    let ends = [End::Cancel, End::Expiry, End::Close];
    let orders = [true, false];
    for (end, terminal_first) in (ends.into_iter()).flat_map(|end| orders.map(|first| (end, first)))
    {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let idle = free(&scene);
            let object = payload(45_000, 4211);
            let at = request(1, 1);
            let begin = scene.frame(PEER, Kind::PutBegin, at, 5, |header| {
                if matches!(end, End::Expiry) {
                    header.remaining_ms = 20;
                }
            });
            let serial = scene.one(PEER, &begin).allocation;
            let header = scene.frame(
                PEER,
                Kind::PutPrepare,
                at,
                5,
                prepare(serial, 45_000, 60_000),
            );
            let ready = scene.one(PEER, &header);
            assert_eq!(ready.kind, Kind::PutReady, "{end:?}: {ready:?}");
            let upload = Upload {
                peer: PEER,
                at,
                serial,
                name: 5,
                first: 8192 - ready.offset as usize,
            };
            let before = written(&scene);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..4);
            assert_eq!(written(&scene) - before, 1, "{end:?}: a command left ahead");
            assert_eq!(writes_out(&scene), 1, "{end:?}");
            let volume = scene.owner.volume_report();
            assert_eq!(
                (volume.write_lists, volume.write_lists_copied),
                (1, 0),
                "{end:?}: the command that is out lists the four packets"
            );
            match end {
                End::Cancel => {
                    let stop = scene.frame(PEER, Kind::PutCancel, at, 5, cancel(serial));
                    scene.inject(PEER, &stop);
                    scene.polls(2);
                }
                End::Expiry => {
                    while scene.owner.put_report().failed_timed_out == 0 {
                        scene.polls(1);
                        assert!(scene.turn < 10_000);
                    }
                }
                End::Close => {
                    scene.owner.close(scene.turn * 100);
                    scene.polls(2);
                }
            }
            assert_eq!(writes_out(&scene), 1, "{end:?}: the write is still out");
            assert_eq!(free(&scene), idle - 4, "{end:?}: the packets stay out");
            if terminal_first {
                scene.turns(3);
                assert_eq!(writes_out(&scene), 0, "{end:?}: the terminal came");
                assert_eq!(
                    free(&scene),
                    idle - 4,
                    "{end:?}: the checker still holds the packets behind the terminal"
                );
                drop(held);
            } else {
                drop(held);
                scene.polls(3);
                assert_eq!(writes_out(&scene), 1, "{end:?}: the verdicts came");
                assert_eq!(
                    free(&scene),
                    idle - 4,
                    "{end:?}: the drive still reads the packets behind the verdicts"
                );
            }
            scene.turns(3);
            assert_eq!(free(&scene), idle, "{end:?}: every packet is back");
            assert_eq!(scene.owner.put_report().published, 0, "{end:?}");
            assert!(!scene.visible(5), "{end:?}: nothing is stored");
            assert_eq!(
                written(&scene) - before,
                1,
                "{end:?}: no command behind the end"
            );
        });
    }
}

#[test]
fn a_verdict_of_a_later_turn_is_settled_behind_that_turn_s_reading_of_the_authority() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let time = std::rc::Rc::new(std::cell::Cell::new(0));
        scene
            .owner
            .set_serving_clock(Box::new(crate::storage::volume_fixture::ServingTime(
                std::rc::Rc::clone(&time),
            )));
        scene.owner.lend_ahead(true);
        let object = payload(12_000, 4212);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let before = written(&scene);
        let failed = scene.owner.put_report().failed_other;
        let held = Held::hold();
        send(&mut scene, upload, &object, 0..count);
        assert_eq!(
            (written(&scene) - before, writes_out(&scene)),
            (1, 1),
            "the header's page leaves with the last piece"
        );
        scene.replies(PEER);
        time.set(u64::MAX);
        drop(held);
        record();
        scene.polls(1);
        assert_eq!(
            recorded(),
            [
                Step::Turn,
                Step::Received,
                Step::Verdicts,
                Step::Hits,
                Step::Progress
            ],
            "the verdicts are taken behind the turn's reading of the authority"
        );
        assert_eq!(
            written(&scene) - before,
            1,
            "the turn reads the authority ahead of the verdicts, so the counts cause no command"
        );
        scene.turns(4);
        let replies = scene.replies(PEER);
        assert_eq!(results(&replies), 0, "{replies:?}");
        assert_eq!(scene.owner.put_report().published, 0);
        assert_eq!(scene.owner.put_report().failed_other, failed + 1);
        assert!(!scene.visible(5));
    });
}

#[test]
fn a_session_that_ended_between_a_claim_and_its_verdict_publishes_nothing() {
    for ends in [false, true] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let object = payload(12_000, 4214);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..count);
            if ends {
                scene.reopen(PEER);
            }
            drop(held);
            scene.turns(8);
            let published = scene.owner.put_report().published;
            assert_eq!(published, u64::from(!ends), "ends {ends}");
            assert_eq!(scene.visible(5), !ends, "ends {ends}");
        });
    }
}

#[test]
fn an_altered_header_tag_a_replay_and_a_repeat_of_an_owed_place_cause_no_command() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4213);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let before = written(&scene);
        let _held = Held::hold();
        let frames: Vec<_> = (0..4)
            .map(|index| {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.sealed(PEER, &header, &body, |_| {})
            })
            .collect();
        let mut altered = frames[3].clone();
        altered[200] ^= 1;
        for frame in frames[..3].iter().chain([&altered]) {
            scene.nets[PEER].borrow_mut().inject(1, frame);
            scene.polls(2);
        }
        let dropped = scene.owner.report().dropped;
        assert_eq!(
            (written(&scene) - before, free(&scene)),
            (0, scene.owner.receive_pool().report().count - 3),
            "three pieces are lent and the frame with the altered header tag claims no place"
        );
        scene.nets[PEER].borrow_mut().inject(1, &frames[1]);
        let (header, body) = piece(&mut scene, upload, &object, 2);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.polls(2);
        assert_eq!(
            scene.owner.report().dropped - dropped,
            2,
            "the replay and the repeat"
        );
        assert_eq!(written(&scene) - before, 0, "neither causes a command");
        scene.nets[PEER].borrow_mut().inject(1, &frames[3]);
        scene.polls(2);
        assert_eq!(
            written(&scene) - before,
            1,
            "the fourth piece under its true header tag fills the segment"
        );
    });
}

#[test]
fn the_fragments_of_one_burst_behind_the_first_are_lent_in_one_offer() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4214);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        OFFERED_PIECES.set(Some(Vec::new()));
        for index in 0..4 {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
        }
        scene.turns(2);
        assert_eq!(
            OFFERED_PIECES.take().expect("the burst's record"),
            [3],
            "the first fragment is lent alone and the three behind it in one offer"
        );
        assert_eq!(acks(&scene.replies(PEER)).last(), Some(&4));
    });
}

pub(super) fn forged(frame: &[u8]) -> Vec<u8> {
    let mut copy = frame.to_vec();
    let last = copy.len() - 1;
    copy[last] ^= 1;
    copy
}

#[test]
fn a_copy_with_a_changed_body_ahead_of_the_genuine_frame_leaves_the_upload_to_end_well() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4215);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let frames: Vec<_> = (0..count)
            .map(|index| {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.sealed(PEER, &header, &body, |_| {})
            })
            .collect();
        let inject = |scene: &mut Scene<'_, '_>, frame: &[u8]| {
            scene.nets[PEER].borrow_mut().inject(1, frame);
        };
        inject(&mut scene, &frames[0]);
        scene.turns(2);
        // The copy of fragment 2 arrives a turn ahead of its frame, and the copy of fragment 3 in its frame's batch.
        inject(&mut scene, &forged(&frames[2]));
        scene.turns(2);
        inject(&mut scene, &frames[2]);
        inject(&mut scene, &forged(&frames[3]));
        inject(&mut scene, &frames[3]);
        scene.turns(2);
        for frame in frames[1..2].iter().chain(&frames[4..]) {
            inject(&mut scene, frame);
            scene.turns(2);
        }
        scene.turns(8);
        let replies = scene.replies(PEER);
        assert_eq!(results(&replies), 1, "{replies:?}");
        assert!(
            replies.iter().all(|reply| reply.kind != Kind::PutError),
            "{replies:?}"
        );
        assert_eq!(
            acks(&replies).last(),
            Some(&count),
            "each frame was sent once and the receipt base covers the upload"
        );
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

pub(super) fn errors(replies: &[Header]) -> Vec<u16> {
    let errors = replies.iter().filter(|reply| reply.kind == Kind::PutError);
    errors.map(|reply| reply.status).collect()
}

fn unauthenticated(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.report().dropped_by[DropReason::Unauthenticated as usize]
}

#[test]
fn a_changed_body_under_a_true_header_ends_the_upload_whose_fill_took_it() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4216);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let (header, body) = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.turns(2);
        assert_eq!(acks(&scene.replies(PEER)), [1], "premise: fragment 0");
        let (before, refused) = (written(&scene), unauthenticated(&scene));
        let (header, body) = piece(&mut scene, upload, &object, 1);
        let changed = forged(&scene.sealed(PEER, &header, &body, |_| {}));
        scene.nets[PEER].borrow_mut().inject(1, &changed);
        scene.turns(20);
        let replies = scene.replies(PEER);
        assert_eq!(
            errors(&replies),
            [Status::IntegrityError as u16],
            "{replies:?}"
        );
        assert_eq!(replies.len(), 1, "no ACK and no RESULT: {replies:?}");
        assert_eq!(unauthenticated(&scene) - refused, 1);
        assert_eq!(written(&scene), before, "no command for the changed body");
        assert_eq!(scene.live(), 0, "the upload ended");
        assert!(!scene.visible(5), "nothing is published");
        let (again, count) = ready(&mut scene, PEER, request(0, 1), 5, &object);
        send(&mut scene, again, &object, 0..count);
        scene.turns(20);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_changed_frame_in_a_batch_of_three_or_four_ends_the_upload_whose_fill_took_it() {
    for frames in [3_u32, 4] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let object = payload(45_000, 4218);
            let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let (dropped, refused) = (scene.owner.report().dropped, unauthenticated(&scene));
            for index in 0..frames {
                let (header, body) = piece(&mut scene, upload, &object, index);
                let frame = scene.sealed(PEER, &header, &body, |_| {});
                let frame = if index == 1 { forged(&frame) } else { frame };
                scene.nets[PEER].borrow_mut().inject(1, &frame);
            }
            scene.turns(14);
            assert_eq!(
                scene.owner.report().dropped - dropped,
                2,
                "a batch of {frames}: the changed frame and the first fragment, whose verdict follows it and finds its upload ended"
            );
            assert_eq!(unauthenticated(&scene) - refused, 1, "a batch of {frames}");
            let replies = scene.replies(PEER);
            assert_eq!(
                errors(&replies),
                [Status::IntegrityError as u16],
                "a batch of {frames}: {replies:?}"
            );
            assert_eq!(results(&replies), 0, "a batch of {frames}");
            assert_eq!(scene.live(), 0, "a batch of {frames}");
            assert!(!scene.visible(5), "a batch of {frames}");
        });
    }
}

fn roomy() -> crate::storage::Storage<crate::storage::owner_fixture::TestPlatform> {
    storage_filling_watched(6, 16, 8)
}

fn turn_at(scene: &mut Scene<'_, '_>, now_us: u64) {
    for net in &scene.nets {
        net.borrow_mut().advance(scene.turn);
    }
    scene.control.tick(64);
    scene.owner.poll(now_us);
    scene.owner.assert_writes_counted();
    scene.turn += 1;
}

#[test]
fn a_turn_that_publishes_an_ended_fill_leaves_the_maintenance_call_to_the_next_turn() {
    scene_roomy_over(roomy(), OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4219);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        let start = scene.turn * 100;
        scene.owner.poll(start);
        assert_eq!(
            scene.owner.maintain_passed(),
            0,
            "a turn with no end and no BEGIN reaches the stage"
        );
        let calls = scene.owner.report().maintained;
        turn_at(&mut scene, start + 3);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(
            scene.owner.report().maintained,
            calls,
            "the turn that publishes makes no maintenance call"
        );
        assert_eq!(scene.owner.maintain_spent(), (0, false));
        assert_eq!(scene.owner.maintain_passed(), 1);
        turn_at(&mut scene, start + 6);
        assert_eq!(
            scene.owner.report().maintained,
            calls + 1,
            "the turn behind it makes the call"
        );
        assert_eq!(scene.owner.maintain_passed(), 0);
        scene.turns(4);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_begin_in_every_turn_defers_the_maintenance_stage_four_turns_or_fifteen_microseconds_at_most() {
    for (step, turns, us) in [(1_u64, MAINTAIN_PASS_TURNS, 5), (5, 2, MAINTAIN_PASS_US)] {
        scene_roomy_over(roomy(), OWNER, &PRINCIPALS, |mut scene| {
            scene.begin(OTHER, request(1, 1), 9);
            let mut now = scene.turn * 100;
            scene.owner.poll(now);
            assert_eq!(scene.owner.maintain_passed(), 0);
            let mut reached = now;
            let (mut most, mut longest) = (0, 0);
            let handled = scene.owner.report().handled;
            for _ in 0..400 {
                now += step;
                let begin = scene.frame(OTHER, Kind::PutBegin, request(1, 1), 9, |_| {});
                scene.inject(OTHER, &begin);
                turn_at(&mut scene, now);
                most = most.max(scene.owner.maintain_passed());
                if scene.owner.maintain_passed() == 0 {
                    longest = longest.max(now - reached);
                    reached = now;
                }
            }
            let replayed = scene.replies(OTHER);
            assert!(
                replayed
                    .iter()
                    .all(|reply| reply.kind == Kind::PutAuthority),
                "each BEGIN replays its authority: {replayed:?}"
            );
            assert!(
                scene.owner.report().handled - handled >= 399,
                "each turn takes one BEGIN"
            );
            assert_eq!(
                (most, longest),
                (turns, us),
                "turns of {step} us: the most turns in a row that deferred the stage, and the longest time between two turns that reached it"
            );
        });
    }
}

const FLOOD_TURN_US: u64 = 5;
const FLOOD_TURNS: u64 = 1_000_000 / FLOOD_TURN_US;

fn left(scene: &Scene<'_, '_>) -> Option<u64> {
    use crate::storage::{FillHold, HeldCause};
    scene.owner.fills_held().map(|FillHold { cause, units }| {
        assert_eq!(cause, HeldCause::LeftOut);
        units
    })
}

#[test]
fn a_turn_whose_begin_defers_the_maintenance_stage_returns_no_left_run_and_the_turn_that_reaches_it_returns()
 {
    scene_roomy_over(roomy(), OWNER, &PRINCIPALS, |mut scene| {
        scene.begin(OTHER, request(1, 1), 9);
        let mut now = scene.turn * 100;
        let mut begun_turn = |scene: &mut Scene<'_, '_>| {
            now += 1;
            let begin = scene.frame(OTHER, Kind::PutBegin, request(1, 1), 9, |_| {});
            scene.inject(OTHER, &begin);
            turn_at(scene, now);
            scene.owner.maintain_passed()
        };
        let mut passed = (0, 0);
        for _ in 0..400 {
            passed = (passed.1, begun_turn(&mut scene));
            if passed == (MAINTAIN_PASS_TURNS, 0) {
                break;
            }
        }
        assert_eq!(
            passed,
            (MAINTAIN_PASS_TURNS, 0),
            "premise: a turn reaches the stage behind four that deferred it"
        );
        scene.owner.lay_left(3, 3);
        assert_eq!(left(&scene), Some(3));
        for turn in 1..=MAINTAIN_PASS_TURNS {
            assert_eq!(
                (begun_turn(&mut scene), left(&scene)),
                (turn, Some(3)),
                "turn {turn} takes a BEGIN and returns no run"
            );
        }
        assert_eq!(
            (begun_turn(&mut scene), left(&scene)),
            (0, None),
            "the turn that reaches the stage returns the runs"
        );
    });
}

fn flooded(mut scene: Scene<'_, '_>) -> u32 {
    scene.begin(OTHER, request(1, 1), 9);
    let object = payload(900, 4220);
    let mut now = scene.turn * 100;
    let (mut generation, mut serial, mut wait) = (1, 0, Kind::PutBegin);
    let (mut published, mut most, mut idle) = (0_u64, 0, 0_u64);
    for _ in 0..FLOOD_TURNS {
        now += FLOOD_TURN_US;
        let replay = scene.frame(OTHER, Kind::PutBegin, request(1, 1), 9, |_| {});
        scene.inject(OTHER, &replay);
        let name = 10 + (generation % 12) as u8;
        let at = request(1, generation);
        if wait == Kind::PutBegin {
            let begin = scene.frame(PEER, Kind::PutBegin, at, name, |_| {});
            scene.inject(PEER, &begin);
            wait = Kind::PutAuthority;
        }
        let handled = scene.owner.report().handled;
        turn_at(&mut scene, now);
        idle += u64::from(scene.owner.report().handled == handled);
        most = most.max(scene.owner.maintain_passed());
        scene.replies(OTHER);
        for reply in scene.replies(PEER) {
            match reply.kind {
                Kind::PutAuthority if wait == Kind::PutAuthority => {
                    serial = reply.allocation;
                    let len = object.len() as u32;
                    let header = scene.frame(
                        PEER,
                        Kind::PutPrepare,
                        at,
                        name,
                        prepare(serial, len, 60_000),
                    );
                    scene.inject(PEER, &header);
                    wait = Kind::PutReady;
                }
                Kind::PutReady if wait == Kind::PutReady => {
                    let upload = Upload {
                        peer: PEER,
                        at,
                        serial,
                        name,
                        first: 8192 - reply.offset as usize,
                    };
                    let (header, body) = piece(&mut scene, upload, &object, 0);
                    scene.inject_edited(PEER, &header, &body, |_| {});
                    wait = Kind::PutResult;
                }
                Kind::PutResult if wait == Kind::PutResult => {
                    published += 1;
                    generation += 1;
                    wait = Kind::PutBegin;
                }
                Kind::PutAck | Kind::PutAuthority | Kind::PutReady | Kind::PutResult => {}
                _ => panic!(
                    "fill {generation} waiting for {wait:?} drew {reply:?}: {:?} {:?}",
                    scene.owner.put_report(),
                    scene.storage.domain_report()
                ),
            }
        }
    }
    let report = scene.owner.put_report();
    let totals = scene.storage.maintain_totals();
    assert_eq!(idle, 0, "every turn takes a BEGIN");
    assert!(
        published > 10_000 && report.published == published,
        "{published} fills published: {report:?}"
    );
    assert!(
        totals.evicted > 0,
        "the fills outgrow the volume: {totals:?}"
    );
    assert_eq!(
        (
            report.run_waits,
            report.run_wait_refused,
            report.reserve_refused,
            report.refused_fill_slots
        ),
        (0, 0, 0, 0),
        "no fill waits for a free run and none is refused for units or slots: {report:?}"
    );
    most
}

#[test]
fn a_second_of_begins_and_ends_in_every_turn_leaves_no_fill_short_of_free_units() {
    let roomy = roomy();
    scene_roomy_over(roomy, OWNER, &PRINCIPALS, |scene| {
        assert_eq!(
            flooded(scene),
            2,
            "the stage waits two turns of five microseconds"
        );
    });
}

#[test]
fn the_flood_on_a_volume_whose_slot_mark_is_its_floor_draws_no_refusal() {
    scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |scene| {
        flooded(scene);
    });
}

const EIGHT: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 4,
        ..OWNER.caps
    },
    request_slots: 10,
    peer_requests: 5,
    serve: ServeConfig {
        slots: 10,
        replies: 16,
        ..OWNER.serve
    },
    put: PutConfig {
        puts: 8,
        peer_puts: 4,
        run_waiters: 8,
        ..OWNER.put
    },
    ..OWNER
};

const CALLER_TURNS: u64 = 16;

struct Closed {
    peer: usize,
    slot: u16,
    generation: u64,
    serial: u64,
    wait: Kind,
}

impl Closed {
    fn at(&self) -> u64 {
        request(self.slot, self.generation)
    }

    fn name(&self, per_peer: u16) -> u8 {
        let lane = self.peer as u64 * u64::from(per_peer) + u64::from(self.slot);
        (10 + lane * 3 + self.generation % 3) as u8
    }
}

fn closed_uploads(mut scene: Scene<'_, '_>, per_peer: u16, begins: u64) {
    let cap = 2 * u32::from(per_peer);
    let object = payload(900, 4223);
    let mut uploads: Vec<Closed> = (0..2)
        .flat_map(|peer| (0..per_peer).map(move |slot| (peer, slot)))
        .map(|(peer, slot)| Closed {
            peer,
            slot,
            generation: 1,
            serial: 0,
            wait: Kind::PutBegin,
        })
        .collect();
    let mut now = scene.turn * 100;
    let (mut begun, mut published, mut refused) = (0_u64, 0_u64, Vec::new());
    let last = scene.turn + 40 * begins;
    while published + (refused.len() as u64) < begins {
        assert!(scene.turn < last, "{published} of {begins} uploads ended");
        now += FLOOD_TURN_US;
        for (lane, upload) in uploads.iter_mut().enumerate() {
            if upload.wait == Kind::PutBegin && begun < begins && begun >= lane as u64 {
                let name = upload.name(per_peer);
                let begin = scene.frame(upload.peer, Kind::PutBegin, upload.at(), name, |_| {});
                scene.inject(upload.peer, &begin);
                upload.wait = Kind::PutAuthority;
                begun += 1;
            }
        }
        turn_at(&mut scene, now);
        if scene.turn.is_multiple_of(CALLER_TURNS) {
            let maintained = scene.storage.maintain(&mut WorkBudget::new(1 << 16));
            assert!(maintained.is_ok(), "{maintained:?}");
        }
        for peer in 0..2 {
            for reply in scene.replies(peer) {
                let slot = (reply.request >> 48) as usize;
                let upload = &mut uploads[peer * usize::from(per_peer) + slot];
                if reply.request != upload.at() {
                    continue;
                }
                let name = upload.name(per_peer);
                match reply.kind {
                    Kind::PutAuthority if upload.wait == Kind::PutAuthority => {
                        upload.serial = reply.allocation;
                        let prepare = prepare(upload.serial, object.len() as u32, 60_000);
                        let header =
                            scene.frame(peer, Kind::PutPrepare, upload.at(), name, prepare);
                        scene.inject(peer, &header);
                        upload.wait = Kind::PutReady;
                    }
                    Kind::PutReady if upload.wait == Kind::PutReady => {
                        let sent = Upload {
                            peer,
                            at: upload.at(),
                            serial: upload.serial,
                            name,
                            first: 8192 - reply.offset as usize,
                        };
                        let (header, body) = piece(&mut scene, sent, &object, 0);
                        scene.inject_edited(peer, &header, &body, |_| {});
                        upload.wait = Kind::PutResult;
                    }
                    Kind::PutResult if upload.wait == Kind::PutResult => {
                        published += 1;
                        upload.generation += 1;
                        upload.wait = Kind::PutBegin;
                    }
                    Kind::PutError => {
                        refused.push((upload.wait, reply.status));
                        upload.generation += 1;
                        upload.wait = Kind::PutBegin;
                    }
                    _ => {}
                }
            }
        }
    }
    let report = scene.owner.put_report();
    assert_eq!(
        report.live_peak, cap,
        "premise: the uploads hold the owner at its cap: {report:?}"
    );
    assert_eq!(
        scene.storage.maintain_totals().evicted,
        0,
        "premise: the volume stays short of its marks"
    );
    assert_eq!(
        refused.len(),
        0,
        "the first refusals of {begins} uploads: {:?}, {report:?}",
        &refused[..refused.len().min(4)]
    );
    assert_eq!(
        (published, report.published, report.refused_fill_slots),
        (begins, begins, 0),
        "{report:?}"
    );
}

fn closed_on_a_fresh_volume(per_peer: u16, config: OwnerConfig, shape: Shape) {
    let puts = 2 * u32::from(per_peer);
    let storage = sequence_storage_retiring(
        2 * FRAGMENT_LEN as usize,
        shape,
        (6, puts, puts as usize),
        (u64::from(puts) + 4, 1),
    );
    let config = OwnerConfig {
        maintain_work: 0,
        caller_maintains: true,
        ..config
    };
    scene_roomy_over(storage, config, &PRINCIPALS, |scene| {
        closed_uploads(scene, per_peer, 60_000);
    });
}

#[test]
fn four_uploads_that_begin_behind_each_answer_find_a_fill_record_on_a_fresh_volume() {
    let shape = Shape {
        units: 512,
        slots: 64,
    };
    closed_on_a_fresh_volume(2, THREE, shape);
}

#[test]
fn eight_uploads_that_begin_behind_each_answer_find_a_fill_record_on_a_fresh_volume() {
    let shape = Shape {
        units: 1000,
        slots: 128,
    };
    closed_on_a_fresh_volume(4, EIGHT, shape);
}

fn authorities(scene: &mut Scene<'_, '_>) -> usize {
    let (peer, other) = (scene.replies(PEER), scene.replies(OTHER));
    let authorities = peer.iter().chain(&other);
    authorities
        .filter(|reply| reply.kind == Kind::PutAuthority)
        .count()
}

#[test]
fn a_turn_that_publishes_sends_the_result_ahead_of_the_begin_its_batch_holds() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4221);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        scene.replies(PEER);
        let begin = scene.frame(OTHER, Kind::PutBegin, request(1, 1), 6, |_| {});
        scene.inject(OTHER, &begin);
        let sent = scene.owner.report().sent;
        record();
        scene.turns(1);
        let steps = recorded();
        assert_eq!(
            steps,
            [
                Step::Turn,
                Step::Published,
                Step::Received,
                Step::Answered,
                Step::Hits,
                Step::Progress
            ],
            "the reply round stands between the batch's receive and its handling"
        );
        assert_eq!(
            scene.owner.report().sent - sent,
            2,
            "the result ahead of the batch and the BEGIN's answer in the turn's last round"
        );
        assert_eq!(results(&scene.replies(PEER)), 1);
        assert_eq!(authorities(&mut scene), 1);
    });
}

#[test]
fn a_turn_whose_batch_holds_a_get_sends_the_result_in_its_last_round() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4222);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        scene.replies(PEER);
        let get = scene.get(OTHER, request(0, 1), 9);
        scene.inject(OTHER, &get);
        record();
        scene.turns(1);
        let steps = recorded();
        let ahead = steps.iter().position(|step| *step == Step::Hits);
        assert_eq!(
            steps[..ahead.expect("the turn's storage step")],
            [Step::Turn, Step::Published, Step::Received],
            "a hit's read has the parts ahead of it that it has without the reply round"
        );
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(results(&scene.replies(PEER)), 1);
    });
}

fn fill_published(scene: &mut Scene<'_, '_>, generation: u64, name: u8, object: &[u8]) {
    let (upload, count) = ready(scene, PEER, request(1, generation), name, object);
    for index in 0..count {
        let (header, body) = piece(scene, upload, object, index);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.turns(4);
    }
    scene.turns(20);
    scene.replies(PEER);
}

#[test]
fn a_fill_at_the_volume_s_slot_mark_gets_the_maintenance_call_in_the_turn_that_publishes_it() {
    scene_roomy_over(roomy(), OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(900, 4223);
        for generation in 1..=6 {
            fill_published(&mut scene, generation, 20 + generation as u8, &object);
        }
        let domain = scene.storage.domain_report().expect("the volume's domain");
        assert_eq!(
            domain.free_slots + domain.filling_slots + domain.in_flight,
            domain.min_free_slots + 1,
            "seven members leave one slot above the mark: {domain:?}"
        );
        let (upload, count) = ready(&mut scene, PEER, request(1, 7), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        let start = scene.turn * 100;
        scene.owner.poll(start);
        let calls = scene.owner.report().maintained;
        turn_at(&mut scene, start + 3);
        assert_eq!(scene.owner.put_report().published, 7);
        assert_eq!(
            (
                scene.owner.report().maintained,
                scene.owner.maintain_passed()
            ),
            (calls + 1, 0),
            "the turn that publishes at the mark makes the maintenance call"
        );
    });
}

#[test]
fn a_turn_whose_last_datagram_is_refused_settles_the_fragment_handed_over_ahead_of_it() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4311);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let (header, body) = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &header, &body, |_| {});
        let (mut foreign, body) = piece(&mut scene, upload, &object, 1);
        foreign.allocation += 1;
        scene.inject_edited(PEER, &foreign, &body, |_| {});
        let dropped = scene.owner.report().dropped;
        scene.turns(4);
        assert_eq!(scene.owner.report().dropped, dropped + 1);
        assert_eq!(
            acks(&scene.replies(PEER)).last(),
            Some(&1),
            "the first fragment's verdict settles it"
        );
    });
}

#[test]
fn an_owner_that_closes_behind_a_hand_over_takes_the_verdict_and_frees_the_packet() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4312);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let before = free(&scene);
        let held = Held::hold();
        let (header, body) = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.turns(4);
        assert_eq!(free(&scene), before - 1, "the fragment's packet is out");
        let _ = scene.owner.close(scene.turn * 100);
        drop(held);
        scene.turns(4);
        assert_eq!(free(&scene), before, "the verdict returned the packet");
    });
}

#[test]
fn each_datagram_that_a_look_put_off_counts_as_dropped_at_a_close_ahead_of_its_turn() {
    for unwinds in [false, true] {
        scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let object = payload(12_000, 4528);
            let uploads = [(PEER, 5), (OTHER, 6)]
                .map(|(peer, name)| ready(&mut scene, peer, request(1, 1), name, &object));
            let held = Held::hold();
            for (upload, count) in uploads {
                fragments(&mut scene, upload, &object, 0..count);
            }
            scene.turns(8);
            assert_eq!(writes_out(&scene), 0, "premise: verdicts alone are out");
            drop(held);
            let (again, _) = uploads[0];
            for _ in 0..=THREE.batch {
                let lengths = prepare(again.serial, 12_000, 60_000);
                let resent = scene.frame(PEER, Kind::PutPrepare, again.at, again.name, lengths);
                scene.inject(PEER, &resent);
            }
            scene.polls(1);
            let put_off = scene.owner.held_receive_leases() as u64;
            assert!(
                scene.owner.put_report().published == 2 && put_off > 0,
                "premise: the look between the two publications puts off what the turn's batch left: {put_off}"
            );
            let before = scene.owner.report();
            assert_eq!(before.received, before.handled + before.dropped + put_off);
            let now = scene.turn * 100;
            if unwinds {
                RECLAIM_UNWINDS.set(true);
                let turn = catch_unwind(AssertUnwindSafe(|| scene.owner.poll(now)));
                assert!(
                    turn.is_err(),
                    "premise: the turn unwinds ahead of its receive"
                );
            }
            let _ = scene.owner.close(now);
            let _ = scene.owner.close(now);
            let report = scene.owner.report();
            assert_eq!(
                (
                    report.received - before.received,
                    report.handled - before.handled,
                    report.dropped_by[DropReason::Declined as usize]
                        - before.dropped_by[DropReason::Declined as usize],
                    report.dropped - before.dropped,
                    scene.owner.held_receive_leases()
                ),
                (0, 0, put_off, put_off, 0),
                "unwinds {unwinds}: each packet is back and counted once, with no whole poll behind the look"
            );
        });
    }
}

#[test]
fn every_call_that_keeps_a_place_stands_in_a_loop_that_hands_over_at_its_end() {
    let source = include_str!("owner.rs");
    let method = |name: &str| {
        let opening = ['(', '<'].map(|behind| format!("\n    fn {name}{behind}"));
        let from = opening.iter().find_map(|opening| source.find(opening));
        let from = from.expect("the method");
        let to = source[from..].find("\n    }\n").expect("the method's end");
        &source[from..from + to]
    };
    let count = |text: &str, call: &str| text.matches(call).count();
    let (receive, look) = (method("receive_batch"), method("look"));
    let (next, hand) = (method("next_handed"), method("hand_over"));
    let ends = method("end_takes");
    let behind = method("take_behind_hits");
    let groups = ["take_aged", "take_set_aside"].map(method);
    let groups = [receive, look, groups[0], groups[1]];
    let groups = groups.map(|body| count(body, "self.take_group("));
    for (call, within) in [
        ("self.checks.push(", count(hand, "self.checks.push(")),
        ("self.checks.publish(", count(hand, "self.checks.publish(")),
        (
            "self.hand_over(",
            1 + count(ends, "self.hand_over(") + count(next, "self.hand_over("),
        ),
        (
            "self.handing[",
            ["accept_data", "take_run", "settle_ahead", "hand_over"]
                .map(|name| count(method(name), "self.handing["))
                .iter()
                .sum(),
        ),
        (
            "self.take_run(",
            [receive, method("take_set_aside")]
                .map(|body| count(body, "self.take_run("))
                .iter()
                .sum(),
        ),
        (
            "self.next_handed(",
            ["accept_data", "take_run", "settle_ahead"]
                .map(|name| count(method(name), "self.next_handed("))
                .iter()
                .sum(),
        ),
        (
            "self.accept_data(",
            count(method("take_group"), "self.accept_data("),
        ),
        ("self.take_aged(", count(receive, "self.take_aged(")),
        ("self.take_group(", groups.iter().sum()),
    ] {
        assert_eq!(
            count(source, call),
            within,
            "`{call}` outside the four takes"
        );
    }
    for body in [receive, look, behind, method("take_granted_ahead")] {
        assert!(body.ends_with("\n        self.end_takes(now_us);"));
    }
    assert!(hand.ends_with("\n        self.checks.publish();"));
}

#[test]
fn a_burst_s_offers_stand_ahead_of_its_one_hand_over() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4313);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        for index in 0..count {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
        }
        record();
        scene.turns(1);
        let steps = recorded();
        let at = |step: Step| -> Vec<usize> {
            let found = (0..steps.len()).filter(|at| steps[*at] == step);
            found.collect()
        };
        let (offers, handed) = (at(Step::Offered), at(Step::Handed));
        assert_eq!(handed.len(), 1, "{steps:?}");
        assert!(!offers.is_empty(), "{steps:?}");
        assert!(offers.iter().all(|offer| *offer < handed[0]), "{steps:?}");
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

fn offered(
    scene: &mut Scene<'_, '_>,
    upload: Upload,
    object: &[u8],
    index: u32,
) -> (Header, Vec<u8>) {
    let (mut header, body) = piece(scene, upload, object, index);
    if upload.serial == 0 {
        header.flags = PUT_AHEAD;
    }
    (header, body)
}

/// Sends `pieces` with no owner turn between them.
fn inject(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], pieces: std::ops::Range<u32>) {
    for index in pieces {
        let (header, body) = offered(scene, upload, object, index);
        scene.inject_edited(upload.peer, &header, &body, |_| {});
    }
}

/// The owner receives `copies` byte-identical repetitions of the sealed datagram pair in one turn.
fn inject_copies(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], copies: usize) {
    let frames = [0, 1].map(|index| {
        let (header, body) = piece(scene, upload, object, index);
        scene.sealed(upload.peer, &header, &body, |_| {})
    });
    for frame in frames.iter().cycle().take(copies * frames.len()) {
        scene.nets[upload.peer].borrow_mut().inject(1, frame);
    }
}

const WIDER: OwnerConfig = OwnerConfig { batch: 16, ..THREE };

const SIXTEEN: OwnerConfig = OwnerConfig {
    batch: 32,
    held_uploads: 4,
    caps: super::session::Caps {
        window: 16,
        ..THREE.caps
    },
    put: PutConfig {
        window: 16,
        copy_bytes: 33 * super::geometry::FRAGMENT_LEN as usize,
        ..THREE.put
    },
    ..THREE
};

/// The owner of [`SIXTEEN`] with a window that holds every fragment of the largest body.
const THIRTY_TWO: OwnerConfig = OwnerConfig {
    caps: super::session::Caps {
        window: 32,
        ..SIXTEEN.caps
    },
    put: PutConfig {
        window: 32,
        ..SIXTEEN.put
    },
    ..SIXTEEN
};

fn scene_of_sixteen(body: impl FnOnce(Scene<'_, '_>)) {
    scene_of_window(SIXTEEN, body);
}

fn scene_of_window(config: OwnerConfig, body: impl FnOnce(Scene<'_, '_>)) {
    let shape = Shape {
        units: 960,
        slots: 8,
    };
    let largest = 33 * super::geometry::FRAGMENT_LEN as usize;
    let storage = sequence_storage_for_puts(largest, shape, (6, config.put.puts, 6));
    scene_roomy_capped(storage, config, None, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        body(scene);
    });
}

fn ask_too(scene: &mut Scene<'_, '_>, asks: bool) {
    if asks {
        let get = scene.get(PEER, request(0, 1), 9);
        scene.inject(PEER, &get);
    }
}

/// Lengths of the write commands submitted since `mark`, in order.
fn write_lens(scene: &Scene<'_, '_>, mark: u64) -> Vec<u32> {
    let events = scene.control.events();
    let evicted = scene.control.logged() - events.len() as u64;
    (events.iter().skip((mark - evicted) as usize))
        .filter_map(|event| match *event {
            Event::Submitted(token, Operation::Write) => scene.control.submitted_write_len(token),
            _ => None,
        })
        .collect()
}

/// The device offsets at which the writes submitted behind event `mark` begin.
fn write_starts(scene: &Scene<'_, '_>, mark: u64) -> Vec<u64> {
    let events = scene.control.events();
    let evicted = scene.control.logged() - events.len() as u64;
    let behind: Vec<_> = (events.into_iter().skip((mark - evicted) as usize))
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Write) => Some(token),
            _ => None,
        })
        .collect();
    let captured = scene.control.capture().events;
    (captured.iter())
        .filter_map(|event| match event {
            Captured::Submitted { token, device, .. } if behind.contains(token) => {
                Some(device.start())
            }
            _ => None,
        })
        .collect()
}

/// Asserts that the checks hold one packet for each frame of `sent`, whole and as sent. Where the volume `fronted` the first body with its record's header, the pad of that frame, which no check reads, holds the bytes that the record begins with on the media.
fn holds_as_sent(scene: &Scene<'_, '_>, sent: &[Vec<u8>], fronted: Option<u64>, case: &str) {
    let mut held = scene.owner.held_by_checks();
    assert_eq!(held.len(), sent.len(), "{case}");
    for (index, frame) in sent.iter().enumerate() {
        let at = held.iter().position(|hold| frame.ends_with(hold.bytes()));
        let hold = held.swap_remove(at.unwrap_or_else(|| panic!("{case}: fragment {index}")));
        let lead = frame.len() - hold.bytes().len();
        let packet = HeldPacket::ahead(hold, lead as u32).expect("the frame's header");
        // SAFETY: the hold keeps the packet, whose frame starts `lead` bytes ahead of the body, and the owner's one thread runs this case.
        let ahead = unsafe { std::slice::from_raw_parts(packet.as_ptr(), lead) };
        let tagged = HEADER_LEN + HEADER_TAG_LEN;
        let pad = match fronted.filter(|_| index == 0) {
            Some(record) => scene.control.device(record as usize, lead - tagged),
            None => frame[tagged..lead].to_vec(),
        };
        assert_eq!(
            (&ahead[..tagged], &ahead[tagged..]),
            (&frame[..tagged], &pad[..]),
            "{case}: fragment {index}"
        );
    }
}

/// With `ahead`, the volume takes and writes every fragment while its check is out. Without it, every fragment waits in its lane, and a frame sent again takes the place of the one whose check is owed. A second datagram of the first fragment and of the last, each under a header of its own, arrives in both. The checks then hold the packets they were given, as those came. A lane that wrote the second datagram over the first would change what the checking thread reads.
#[test]
fn a_fragment_sent_again_leaves_the_packet_that_the_checks_hold_as_it_came() {
    for ((len, fragments), ahead) in [(8_193, 2), (16_385, 3), (253_888, 32)]
        .into_iter()
        .flat_map(|body| [(body, true), (body, false)])
    {
        scene_of_window(THIRTY_TWO, |mut scene| {
            let case = format!("{len} bytes, lent ahead {ahead}");
            scene.owner.lend_ahead(ahead);
            let object = payload(len, 4320);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert_eq!(count, fragments, "{case}");
            let mark = scene.control.logged();
            let verdicts = Held::hold();
            let send = |scene: &mut Scene<'_, '_>, index: u32| {
                let (header, body) = piece(scene, upload, &object, index);
                let frame = scene.sealed(OTHER, &header, &body, |_| {});
                scene.nets[OTHER].borrow_mut().inject(1, &frame);
                scene.turns(1);
                frame
            };
            let sent: Vec<_> = (0..count).map(|index| send(&mut scene, index)).collect();
            scene.turns(4);
            let fronted = write_starts(&scene, mark).into_iter().min();
            holds_as_sent(&scene, &sent, fronted, &case);
            let written: u32 = write_lens(&scene, mark).iter().sum();
            assert_eq!(
                written as usize >= len,
                ahead,
                "{case}: {written} bytes written"
            );
            for index in [0, count - 1] {
                let again = send(&mut scene, index);
                scene.turns(3);
                assert_ne!(again[..HEADER_LEN], sent[index as usize][..HEADER_LEN]);
            }
            holds_as_sent(&scene, &sent, fronted, &case);
            drop(verdicts);
            scene.turns(20);
            assert_eq!(scene.owner.put_report().published, 1, "{case}");
            scene.reopen(OTHER);
            assert_eq!(scene.fetch(5), object, "{case}");
        });
    }
}

#[test]
fn a_body_s_fragments_of_one_batch_are_lent_in_one_offer() {
    scene_of_sixteen(|mut scene| {
        let object = payload(253_888, 4315);
        let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        assert_eq!(count, 32, "premise: the body is two windows of sixteen");
        for (batch, pieces) in [(0..10, 9), (10..20, 10), (20..32, 12)] {
            OFFERED_PIECES.set(Some(Vec::new()));
            inject(&mut scene, upload, &object, batch);
            record();
            scene.turns(1);
            let steps = recorded();
            let offers = steps.iter().filter(|step| **step == Step::Offered).count();
            assert_eq!((offers, offered_pieces()), (1, pieces), "{steps:?}");
            scene.turns(2);
        }
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert_eq!(scene.fetch(5), object);
    });
}

type Sent = (usize, u32, bool);

/// `lent` counts fragments after each body's first fragment that the batch's turn lends. `declined` counts datagrams the scene drops as declined by its end.
struct Run {
    what: &'static str,
    uploads: &'static [usize],
    sent: Vec<Sent>,
    lent: usize,
    declined: u64,
}

#[test]
fn a_batch_lends_the_fragments_that_follow_one_another_and_leaves_the_others_to_their_own_checks() {
    let genuine = |from: u32, to: u32| (from..to).map(|index| (0, index, false));
    let turns = (0..8).flat_map(|index| [(0, index, false), (1, index, false)]);
    let rows = [
        Run {
            what: "a whole run",
            uploads: &[82_000],
            sent: genuine(0, 11).collect(),
            lent: 10,
            declined: 0,
        },
        Run {
            what: "a run with a hole",
            uploads: &[82_000],
            sent: genuine(0, 5).chain(genuine(6, 11)).collect(),
            lent: 4,
            declined: 0,
        },
        Run {
            what: "a fragment twice in one group",
            uploads: &[82_000],
            sent: genuine(0, 6).chain(genuine(5, 11)).collect(),
            lent: 10,
            declined: 1,
        },
        Run {
            what: "a fragment of another attempt in its own one's place",
            uploads: &[82_000],
            sent: (genuine(0, 5).chain([(0, 5, true)]))
                .chain(genuine(6, 11))
                .collect(),
            lent: 4,
            declined: 1,
        },
        Run {
            what: "the short last fragment ahead of the run",
            uploads: &[82_000],
            sent: genuine(10, 11).chain(genuine(0, 10)).collect(),
            lent: 10,
            declined: 0,
        },
        Run {
            what: "two bodies by turns",
            uploads: &[65_000, 64_000],
            sent: turns.collect(),
            lent: 14,
            declined: 0,
        },
    ];
    for (row, beside_a_get) in rows.iter().flat_map(|row| [(row, false), (row, true)]) {
        let what = format!("{}, beside a GET {beside_a_get}", row.what);
        scene_of_sixteen(|mut scene| {
            let (packets, dropped) = (free(&scene), scene.owner.report().dropped);
            let declined = |scene: &Scene<'_, '_>| {
                scene.owner.report().dropped_by[DropReason::Declined as usize]
            };
            let before = declined(&scene);
            let bodies: Vec<_> = (row.uploads.iter().zip(5..))
                .map(|(len, name)| (payload(*len, 4_330 + u64::from(name)), name))
                .collect();
            let uploads: Vec<_> = (bodies.iter().zip(0..))
                .map(|((body, name), slot)| ready(&mut scene, OTHER, request(slot, 1), *name, body))
                .collect();
            let handled = scene.owner.report().handled;
            OFFERED_PIECES.set(Some(Vec::new()));
            ask_too(&mut scene, beside_a_get);
            for (of, index, other) in &row.sent {
                let (upload, object) = (uploads[*of].0, &bodies[*of].0);
                let (mut header, body) = piece(&mut scene, upload, object, *index);
                header.allocation += u64::from(*other);
                scene.inject_edited(OTHER, &header, &body, |_| {});
            }
            scene.turns(1);
            assert_eq!(offered_pieces(), row.lent, "{what}");
            let handled = scene.owner.report().handled - handled;
            let taken = row.sent.len() as u64 - row.declined + u64::from(beside_a_get);
            assert_eq!(handled, taken, "{what}: each datagram counts once");
            scene.turns(3);
            for (of, (upload, count)) in uploads.iter().enumerate() {
                for index in (0..*count).filter(|index| !row.sent.contains(&(of, *index, false))) {
                    inject(&mut scene, *upload, &bodies[of].0, index..index + 1);
                }
            }
            scene.turns(10);
            assert_eq!(
                scene.owner.put_report().published,
                row.uploads.len() as u64,
                "{what}"
            );
            assert_eq!(
                (
                    declined(&scene) - before,
                    scene.owner.report().dropped - dropped
                ),
                (row.declined, row.declined),
                "{what}"
            );
            assert_eq!(free(&scene), packets, "{what}: every packet is back");
            scene.reopen(OTHER);
            for (body, name) in &bodies {
                assert!(scene.fetch(*name) == *body, "{what}: the stored bytes");
            }
        });
    }
}

#[derive(Clone, Copy)]
enum Fault {
    HeaderTag,
    Replayed,
    OtherPeer,
    /// The edit takes the sequence of a datagram the owner accepted before.
    Edit(fn(&mut Header, u64)),
}

#[test]
fn a_run_judges_each_of_its_fragments_by_its_own_header() {
    let faults: [(&str, DropReason, Fault); 13] = [
        (
            "a forged tag",
            DropReason::Unauthenticated,
            Fault::HeaderTag,
        ),
        (
            "another peer",
            DropReason::Unauthenticated,
            Fault::OtherPeer,
        ),
        ("a replay", DropReason::Session, Fault::Replayed),
        (
            "a taken sequence",
            DropReason::Session,
            Fault::Edit(|header, taken| header.sequence = taken),
        ),
        (
            "another epoch",
            DropReason::Session,
            Fault::Edit(|header, _| header.epoch += 1),
        ),
        (
            "another owner nonce",
            DropReason::Session,
            Fault::Edit(|header, _| header.owner_nonce[3] ^= 1),
        ),
        (
            "another client nonce",
            DropReason::Session,
            Fault::Edit(|header, _| header.client_nonce[3] ^= 1),
        ),
        (
            "another principal",
            DropReason::Unauthenticated,
            Fault::Edit(|header, _| header.principal ^= 1),
        ),
        (
            "another key epoch",
            DropReason::Unauthenticated,
            Fault::Edit(|header, _| header.key_epoch += 1),
        ),
        (
            "another request",
            DropReason::Declined,
            Fault::Edit(|header, _| header.request += 1 << 40),
        ),
        (
            "another attempt",
            DropReason::Declined,
            Fault::Edit(|header, _| header.allocation += 1),
        ),
        (
            "another key",
            DropReason::Declined,
            Fault::Edit(|header, _| header.key[31] ^= 1),
        ),
        (
            "other lengths of the same sum",
            DropReason::Declined,
            Fault::Edit(|header, _| {
                header.metadata_len += 1;
                header.body_len -= 1;
            }),
        ),
    ];
    let rows = [(false, false), (true, false), (false, true), (true, true)].map(|row| {
        let named = move |fault: &(&str, DropReason, Fault)| !row.1 || fault.0 != "another attempt";
        faults
            .into_iter()
            .filter(named)
            .map(move |fault| (row, fault))
    });
    for ((beside_a_get, ahead), (what, reason, fault)) in rows.into_iter().flatten() {
        let what = format!("{what}, beside a GET {beside_a_get}, sent ahead of READY {ahead},");
        for at in [4..5, 5..6, 6..7, 7..8, 4..8] {
            scene_of_window(taking_ahead(8), |mut scene| {
                let object = payload(82_000, 4_340);
                let packets = free(&scene);
                let (upload, count) = match ahead {
                    true => asked_ahead(&mut scene, &object, 8),
                    false => ready(&mut scene, OTHER, request(1, 1), 5, &object),
                };
                assert_eq!(count, 11, "premise");
                inject(&mut scene, upload, &object, 0..3);
                let (accepted, body) = offered(&mut scene, upload, &object, 3);
                let sent = scene.sealed(OTHER, &accepted, &body, |_| {});
                scene.nets[OTHER].borrow_mut().inject(1, &sent);
                scene.turns(6);
                let before = scene.owner.report();
                ask_too(&mut scene, beside_a_get);
                for index in 4..8 {
                    let (mut header, body) = offered(&mut scene, upload, &object, index);
                    let (faulty, mut link) = (at.contains(&index), OTHER);
                    if let (true, Fault::Edit(edit)) = (faulty, fault) {
                        edit(&mut header, accepted.sequence);
                    }
                    let mut datagram = scene.sealed(OTHER, &header, &body, |_| {});
                    match fault {
                        Fault::HeaderTag if faulty => datagram[HEADER_LEN] ^= 1,
                        Fault::Replayed if faulty => datagram.clone_from(&sent),
                        Fault::OtherPeer if faulty => link = PEER,
                        _ => {}
                    }
                    scene.nets[link].borrow_mut().inject(1, &datagram);
                }
                scene.turns(1);
                let mut dropped = before.dropped_by;
                dropped[reason as usize] += u64::from(at.end - at.start);
                let after = scene.owner.report();
                assert_eq!(after.dropped_by, dropped, "{what} at {at:?}");
                let handled = after.handled - before.handled + after.dropped - before.dropped;
                let sent = 4 + u64::from(beside_a_get);
                assert_eq!(handled, sent, "{what} at {at:?}: each datagram counts once");
                inject(&mut scene, upload, &object, at.clone());
                let rest = match ahead {
                    true => named(&mut scene, upload),
                    false => upload,
                };
                inject(&mut scene, rest, &object, 8..11);
                scene.turns(10);
                assert_eq!(scene.owner.put_report().published, 1, "{what} at {at:?}");
                assert_eq!(scene.owner.report().dropped_by, dropped, "{what} at {at:?}");
                assert_eq!(
                    free(&scene),
                    packets,
                    "{what} at {at:?}: every packet is back"
                );
                scene.reopen(OTHER);
                assert!(
                    scene.fetch(5) == object,
                    "{what} at {at:?}: the stored bytes"
                );
            });
        }
    }
}

fn taking_ahead(most: u32) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ahead_large: most,
            ..SIXTEEN.put
        },
        ..SIXTEEN
    }
}

fn asked_ahead(scene: &mut Scene<'_, '_>, object: &[u8], most: u32) -> (Upload, u32) {
    let (at, name, len) = (request(1, 1), 5, object.len() as u32);
    let first = FragmentGeometry::ahead_first(LENT, u64::from(len)).expect("a cut");
    let count = FragmentGeometry::cut_fragments(first, u64::from(len)) as u32;
    let begin = scene.frame(OTHER, Kind::PutBegin, at, name, |_| {});
    let asks = scene.frame(OTHER, Kind::PutPrepare, at, name, |header| {
        prepare(0, len, 60_000)(header);
        (header.flags, header.grant) = (PUT_AHEAD, most);
        (header.count, header.offset) = (count, u64::from(8192 - first));
    });
    scene.inject(OTHER, &begin);
    scene.inject(OTHER, &asks);
    let upload = Upload {
        peer: OTHER,
        at,
        serial: 0,
        name,
        first: first as usize,
    };
    (upload, count)
}

fn named(scene: &mut Scene<'_, '_>, upload: Upload) -> Upload {
    let replies = scene.replies(upload.peer);
    let serial = replies.iter().map(|reply| reply.allocation).max();
    Upload {
        serial: serial.filter(|serial| *serial != 0).expect("the attempt"),
        ..upload
    }
}

#[test]
fn a_run_sent_ahead_of_ready_claims_no_fragment_past_the_count_the_owner_takes_so() {
    scene_of_window(taking_ahead(6), |mut scene| {
        let object = payload(82_000, 4_342);
        let (upload, count) = asked_ahead(&mut scene, &object, 6);
        assert_eq!(count, 11, "premise");
        let before = scene.owner.report();
        inject(&mut scene, upload, &object, 0..8);
        scene.turns(1);
        let after = scene.owner.report();
        let declined = DropReason::Declined as usize;
        assert_eq!(
            (
                after.handled - before.handled,
                after.dropped_by[declined] - before.dropped_by[declined]
            ),
            (2 + 6, 2),
            "the BEGIN, the PREPARE and six fragments, and the two past the count"
        );
        let by_run = after.run_fragments - before.run_fragments;
        assert_eq!(
            by_run, 6,
            "a run of four, and the two of the next below the count"
        );
        scene.turns(4);
        let rest = named(&mut scene, upload);
        inject(&mut scene, rest, &object, 6..11);
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert!(scene.fetch(5) == object);
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Early {
    handled: u64,
    declined: u64,
    held: u64,
    by_run: u64,
}

fn early(scene: &mut Scene<'_, '_>, act: impl FnOnce(&mut Scene<'_, '_>)) -> Early {
    let count = |scene: &Scene<'_, '_>| {
        let report = scene.owner.report();
        let declined = report.dropped_by[DropReason::Declined as usize];
        assert_eq!(report.dropped, declined, "no other reason");
        let held = scene.owner.put_report().ahead_held;
        [report.handled, declined, held, report.run_fragments]
    };
    let before = count(scene);
    act(scene);
    let after = count(scene);
    Early {
        handled: after[0] - before[0],
        declined: after[1] - before[1],
        held: after[2] - before[2],
        by_run: after[3] - before[3],
    }
}

fn taken(handled: u64, declined: u64, held: u64, by_run: u64) -> Early {
    Early {
        handled,
        declined,
        held,
        by_run,
    }
}

#[test]
fn a_run_sent_ahead_waits_for_its_upload_s_grant_and_each_fragment_and_copy_counts_once() {
    scene_of_window(taking_ahead(8), |mut scene| {
        let object = payload(82_000, 4_343);
        scene.owner.bound_open_writes(0);
        let (upload, count) = asked_ahead(&mut scene, &object, 8);
        assert_eq!(count, 11, "premise");
        scene.turns(1);
        let writes = scene.owner.volume_report().writes_submitted;
        let mut sent = |pieces: Range<u32>| {
            early(&mut scene, |scene| {
                inject(scene, upload, &object, pieces);
                scene.turns(1);
            })
        };
        assert_eq!(sent(0..4), taken(4, 0, 4, 0), "the upload waits");
        assert_eq!(sent(0..4), taken(0, 4, 0, 0), "a copy of each");
        assert_eq!(sent(4..8), taken(4, 0, 4, 0));
        assert_eq!(
            sent(7..11),
            taken(0, 4, 0, 0),
            "a copy, and three past the count"
        );
        let answers: Vec<_> = scene
            .replies(OTHER)
            .iter()
            .map(|reply| reply.kind)
            .collect();
        assert_eq!(answers, [Kind::PutAuthority]);
        assert_eq!(scene.owner.volume_report().writes_submitted, writes);
        scene.owner.bound_open_writes(u32::MAX);
        let opened = early(&mut scene, |scene| scene.turns(2));
        assert_eq!(
            opened,
            taken(0, 0, 0, 0),
            "the held fragments count no second time"
        );
        let replies = scene.replies(OTHER);
        assert_eq!(acks(&replies).last(), Some(&8), "{replies:?}");
        let serial = replies[0].allocation;
        inject(&mut scene, Upload { serial, ..upload }, &object, 8..11);
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert!(scene.fetch(5) == object);
    });
}

#[test]
fn a_run_sent_ahead_ends_at_a_copy_and_is_declined_whole_behind_the_end_of_its_hold() {
    scene_of_window(taking_ahead(8), |mut scene| {
        let object = payload(82_000, 4_344);
        let packets = free(&scene);
        let (upload, _) = asked_ahead(&mut scene, &object, 8);
        scene.turns(1);
        let copied = early(&mut scene, |scene| {
            for index in [0, 1, 0, 2] {
                inject(scene, upload, &object, index..index + 1);
            }
            scene.turns(3);
        });
        assert_eq!(
            copied,
            taken(3, 1, 0, 2),
            "a run of two, and the copy between"
        );
        let rest = named(&mut scene, upload);
        inject(&mut scene, rest, &object, 3..11);
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert!(scene.fetch(5) == object);
        assert_eq!(free(&scene), packets);
    });
    let mut config = taking_ahead(8);
    config.put.run_wait_us = 1_000;
    scene_of_window(config, |mut scene| {
        let object = payload(82_000, 4_345);
        scene.owner.bound_open_writes(0);
        let (upload, _) = asked_ahead(&mut scene, &object, 8);
        scene.turns(12);
        let mut sent = |pieces: Range<u32>| {
            early(&mut scene, |scene| {
                inject(scene, upload, &object, pieces);
                scene.turns(1);
            })
        };
        assert_eq!(
            sent(0..4),
            taken(0, 4, 0, 0),
            "the hold ended, the upload waits"
        );
        scene.owner.bound_open_writes(u32::MAX);
        scene.turns(2);
        let shut = early(&mut scene, |scene| {
            inject(scene, upload, &object, 0..4);
            scene.turns(1);
        });
        assert_eq!(
            shut,
            taken(0, 4, 0, 0),
            "the upload is ready, its hold ended"
        );
        let rest = named(&mut scene, upload);
        inject(&mut scene, rest, &object, 0..11);
        scene.turns(12);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert!(scene.fetch(5) == object);
    });
}

#[test]
fn one_batch_opens_a_body_s_run_once_for_its_fragments_ahead_and_once_for_those_behind() {
    let config = OwnerConfig {
        batch: 32,
        ..taking_ahead(4)
    };
    scene_of_window(config, |mut scene| {
        let object = payload(98_000, 4_344);
        let (upload, count) = asked_ahead(&mut scene, &object, 4);
        assert_eq!(count, 12, "premise");
        scene.turns(8);
        let rest = named(&mut scene, upload);
        OPENED_RUNS.set(0);
        inject(&mut scene, upload, &object, 0..4);
        inject(&mut scene, rest, &object, 4..12);
        let before = scene.owner.report().run_fragments;
        scene.turns(1);
        let by_run = scene.owner.report().run_fragments - before;
        assert_eq!((OPENED_RUNS.get(), by_run), (2, 12));
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
    });
}

#[test]
fn a_run_claims_no_fragment_past_the_grant_the_owner_stated() {
    scene_of_sixteen(|mut scene| {
        let (object, at) = (payload(253_888, 4_341), request(1, 1));
        let serial = scene.begin(OTHER, at, 5);
        let asked = prepare(serial, object.len() as u32, 60_000);
        let asked = scene.frame(OTHER, Kind::PutPrepare, at, 5, asked);
        let ready = scene.one(OTHER, &asked);
        let stated = (ready.kind, ready.count, ready.grant);
        assert_eq!(stated, (Kind::PutReady, 32, 16), "premise");
        let upload = Upload {
            peer: OTHER,
            at,
            serial,
            name: 5,
            first: 8192 - ready.offset as usize,
        };
        let held = Held::hold();
        inject(&mut scene, upload, &object, 0..12);
        scene.turns(1);
        let before = scene.owner.report();
        inject(&mut scene, upload, &object, 12..20);
        scene.turns(1);
        let after = scene.owner.report();
        let declined = after.dropped_by[DropReason::Declined as usize];
        let past = declined - before.dropped_by[DropReason::Declined as usize];
        let handled = after.handled - before.handled;
        assert_eq!((handled, past), (4, 4), "the grant waits for the verdicts");
        drop(held);
        scene.turns(6);
        inject(&mut scene, upload, &object, 16..32);
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert!(scene.fetch(5) == object);
    });
}

#[test]
fn a_run_ends_where_the_pool_has_no_more_room_for_data() {
    for beside_a_get in [false, true] {
        scene_of_sixteen(|mut scene| {
            let object = payload(82_000, 4_342);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert_eq!(count, 11, "premise");
            let pool = scene.owner.receive_pool();
            let room = pool.report().data_cap - pool.report().data;
            let held: Vec<_> = (2..room)
                .map(|_| pool.acquire(PacketUse::Data).unwrap())
                .collect();
            let before = scene.owner.report();
            ask_too(&mut scene, beside_a_get);
            inject(&mut scene, upload, &object, 0..4);
            scene.turns(1);
            let after = scene.owner.report();
            let by_run = after.run_fragments - before.run_fragments;
            assert_eq!(by_run, 2, "beside a GET {beside_a_get}");
            let declined = after.dropped_by[DropReason::Declined as usize];
            let refused = declined - before.dropped_by[DropReason::Declined as usize];
            let handled = after.handled - before.handled - u64::from(beside_a_get);
            assert_eq!((handled, refused), (2, 2), "beside a GET {beside_a_get}");
            drop(held);
            inject(&mut scene, upload, &object, 2..11);
            scene.turns(10);
            assert_eq!(scene.owner.put_report().published, 1);
            scene.reopen(OTHER);
            assert!(scene.fetch(5) == object);
        });
    }
}

#[test]
fn a_body_of_one_fragment_leaves_ahead_of_a_longer_body_whose_fragments_surround_it() {
    scene_of_sixteen(|mut scene| {
        let (long, short) = (payload(45_000, 4316), payload(4_096, 4317));
        let (one, count) = ready(&mut scene, OTHER, request(1, 1), 5, &long);
        let (two, alone) = ready(&mut scene, OTHER, request(0, 1), 6, &short);
        assert_eq!((count, alone), (6, 1));
        let mark = scene.control.logged();
        inject(&mut scene, one, &long, 0..2);
        inject(&mut scene, two, &short, 0..1);
        inject(&mut scene, one, &long, 2..6);
        scene.turns(1);
        assert_eq!(write_lens(&scene, mark), [8_192, 16_384, 16_384, 16_384]);
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 2);
        scene.reopen(OTHER);
        assert_eq!((scene.fetch(5), scene.fetch(6)), (long, short));
    });
}

#[test]
fn sixty_four_short_datagrams_of_one_client_hold_no_fragment_of_another_client_past_its_own_batch()
{
    scene_of_sixteen(|mut scene| {
        let (long, short) = (payload(253_888, 4318), payload(4_096, 4319));
        let (one, count) = ready(&mut scene, OTHER, request(1, 1), 5, &long);
        let (two, _) = ready(&mut scene, PEER, request(1, 1), 6, &short);
        for _ in 0..64 {
            inject(&mut scene, two, &short, 0..1);
        }
        inject(&mut scene, one, &long, 0..16);
        OFFERS.set(Some(Offers::default()));
        scene.turns(1);
        let offers = OFFERS.take().expect("the turn's record").offered;
        assert_eq!(
            offers[..2],
            [(PEER as u16, 1), (OTHER as u16, 17)],
            "the turn takes the sixteen fragments of its batch behind the sixteen short datagrams beside them"
        );
        inject(&mut scene, one, &long, 16..count);
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 2);
        scene.reopen(OTHER);
        assert_eq!((scene.fetch(5), scene.fetch(6)), (long, short));
    });
}

struct CutAt;

impl CutAt {
    fn kept(fragments: usize) -> Self {
        HAND_OVER_AT.set(fragments);
        Self
    }
}

impl Drop for CutAt {
    fn drop(&mut self) {
        HAND_OVER_AT.set(usize::MAX);
    }
}

#[test]
fn a_loop_that_keeps_more_than_the_array_holds_hands_over_at_the_cut_and_again_at_its_end() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4314);
        let before = free(&scene);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let dropped = scene.owner.report().dropped;
        let cut = CutAt::kept(3);
        for index in 0..4 {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
        }
        record();
        scene.turns(1);
        let steps = recorded();
        let handed = steps.iter().filter(|step| **step == Step::Handed);
        assert_eq!(
            handed.count(),
            2,
            "three at the cut, one at the end: {steps:?}"
        );
        scene.turns(3);
        assert_eq!(
            acks(&scene.replies(PEER)).last(),
            Some(&4),
            "each of the four verdicts is taken"
        );
        assert_eq!(scene.owner.report().dropped, dropped);
        drop(cut);
        for index in 4..count {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(2);
        }
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
        assert_eq!(free(&scene), before, "every packet is back");
    });
}

fn settled(scene: &Scene<'_, '_>) -> Vec<u32> {
    let (validations, overflow) = scene.owner.put_validated();
    assert!(!overflow, "the record of validations holds every fragment");
    validations.iter().map(|taken| taken.index).collect()
}

#[test]
fn a_burst_s_last_fragment_is_checked_first_and_each_verdict_is_taken_once() {
    for (cut, order) in [(usize::MAX, [3, 2, 1, 0]), (3, [2, 1, 0, 3])] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.track_put_validation();
            let object = payload(45_000, 4315);
            let before = free(&scene);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let dropped = scene.owner.report().dropped;
            let kept = CutAt::kept(cut);
            for index in 0..4 {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.inject_edited(PEER, &header, &body, |_| {});
            }
            scene.turns(4);
            assert_eq!(
                settled(&scene),
                order,
                "with the array cut at {cut}, each hand-over's last fragment has the first verdict"
            );
            assert_eq!(acks(&scene.replies(PEER)).last(), Some(&4));
            assert_eq!(scene.owner.report().dropped, dropped);
            drop(kept);
            for index in 4..count {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.inject_edited(PEER, &header, &body, |_| {});
                scene.turns(2);
            }
            scene.turns(10);
            assert_eq!(scene.owner.put_report().published, 1);
            assert_eq!(scene.fetch(5), object);
            assert_eq!(free(&scene), before, "every packet is back");
        });
    }
}

/// The first two segments of two fragments each stand whole and unchecked. The header's segment waits for the body, and the turn that takes the four verdicts sends the second.
#[test]
fn the_turn_that_checks_a_segment_s_last_fragment_sends_that_segment() {
    scene_of_sixteen(|mut scene| {
        scene.owner.lend_ahead(false);
        let object = payload(45_000, 4321);
        let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let before = written(&scene);
        let held = Held::hold();
        send(&mut scene, upload, &object, 0..4);
        assert_eq!(written(&scene), before, "premise: no fragment is checked");
        drop(held);
        scene.polls(1);
        assert_eq!(written(&scene) - before, 1, "one turn behind the verdicts");
    });
}

/// The fifth fragment stands in the ring behind a segment whose check is out. The turn that takes the verdicts sends the segment and lends the fragment.
#[test]
fn the_turn_that_checks_a_segment_takes_the_fragment_that_waited_behind_it() {
    scene_of_sixteen(|mut scene| {
        scene.owner.lend_ahead(false);
        let object = payload(45_000, 4322);
        let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let before = written(&scene);
        OFFERED_PIECES.set(Some(Vec::new()));
        let held = Held::hold();
        send(&mut scene, upload, &object, 0..5);
        assert_eq!(
            offered_pieces(),
            3,
            "premise: the fragments behind the first are lent up to the segment's end, and the fifth waits"
        );
        drop(held);
        scene.polls(1);
        assert_eq!(
            (offered_pieces(), written(&scene) - before),
            (4, 1),
            "one turn behind the verdicts"
        );
    });
}

/// The last two of six fragments stand unchecked. The turn that takes their verdicts sends the last segment and the header's behind it.
#[test]
fn the_turn_that_checks_a_body_s_last_fragment_sends_every_segment_left() {
    scene_of_sixteen(|mut scene| {
        scene.owner.lend_ahead(false);
        let object = payload(45_000, 4323);
        let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        assert_eq!(count, 6, "premise: three segments of two fragments");
        let before = written(&scene);
        send(&mut scene, upload, &object, 0..4);
        assert_eq!(written(&scene) - before, 1, "premise: the second segment");
        let held = Held::hold();
        send(&mut scene, upload, &object, 4..6);
        assert_eq!(written(&scene) - before, 1, "premise: two checks are out");
        drop(held);
        scene.polls(1);
        assert_eq!(written(&scene) - before, 3, "one turn behind the verdicts");
    });
}

#[test]
fn uploads_that_wait_for_a_write_command_count_toward_a_turn_s_grants_and_the_first_admitted_goes_first()
 {
    scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |mut scene| {
        let commands = scene.owner.volume_write_room() as u32;
        scene.owner.bound_open_writes(0);
        for (peer, at, name) in [
            (PEER, request(0, 1), 5),
            (PEER, request(1, 1), 6),
            (OTHER, request(0, 1), 7),
            (OTHER, request(1, 1), 8),
        ] {
            let serial = scene.begin(peer, at, name);
            let shape = prepare(serial, 900, 60_000);
            let header = scene.frame(peer, Kind::PutPrepare, at, name, shape);
            scene.inject(peer, &header);
            scene.polls(4);
        }
        let ready = |scene: &mut Scene<'_, '_>| {
            [PEER, OTHER].map(|peer| {
                let replies = scene.replies(peer);
                let ready = replies.iter().filter(|reply| reply.kind == Kind::PutReady);
                ready.count()
            })
        };
        assert_eq!(
            ready(&mut scene),
            [0, 0],
            "premise: each waits for a command"
        );
        assert_eq!(scene.owner.put_report().live_peak, 4);
        scene.owner.bound_open_writes(commands);
        take_granted();
        GRANTS_AT.set(Some(2));
        let granted = [(); 2].map(|()| {
            scene.polls(1);
            (take_granted(), ready(&mut scene))
        });
        GRANTS_AT.set(None);
        assert_eq!(
            granted,
            [(2, [2, 0]), (2, [0, 2])],
            "at two grants a turn: the grants, and the READYs of the first client and the second"
        );
    });
}

fn fragments(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], indexes: Range<u32>) {
    for index in indexes {
        let (header, body) = piece(scene, upload, object, index);
        scene.inject_edited(upload.peer, &header, &body, |_| {});
    }
}

fn accounts(scene: &Scene<'_, '_>) -> (u64, u64) {
    let report = scene.owner.report();
    (report.received - report.handled, report.dropped)
}

#[test]
fn a_hit_s_read_leaves_ahead_of_the_long_body_s_fragments_in_its_batch() {
    for (get_leads, sent) in [(false, 3), (true, 3), (false, 4), (true, 4)] {
        scene_roomy_over(lending_storage(6, 4, 6), WIDER, &PRINCIPALS, |mut scene| {
            let (small, object) = (payload(1_000, 4320), payload(45_000, 4321));
            let (seed, count) = ready(&mut scene, PEER, request(0, 1), 8, &small);
            fragments(&mut scene, seed, &small, 0..count);
            scene.turns(8);
            assert!(scene.visible(8), "premise: the object of the hit");
            scene.replies(PEER);
            let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let before = accounts(&scene);
            let get = scene.get(PEER, request(0, 2), 8);
            if get_leads {
                scene.inject(PEER, &get);
            }
            fragments(&mut scene, upload, &object, 0..sent);
            if !get_leads {
                scene.inject(PEER, &get);
            }
            let received = scene.owner.report().received;
            record();
            scene.polls(1);
            let taken = scene.owner.report().received - received;
            assert_eq!(
                taken,
                1 + u64::from(sent),
                "premise: one batch holds the GET and the fragments"
            );
            assert_eq!(
                recorded(),
                [
                    Step::Turn,
                    Step::Received,
                    Step::Hits,
                    Step::Offered,
                    Step::Handed,
                    Step::Verdicts,
                    Step::Progress
                ],
                "the GET leads {get_leads}, {sent} fragments: the tick sends the read, and then the turn takes the fragments"
            );
            assert_eq!(accounts(&scene), before, "the turn handles its whole batch");
            assert_eq!(acks(&scene.replies(PEER)), [sent], "and acknowledges it");
            fragments(&mut scene, upload, &object, sent..6);
            scene.turns(10);
            assert_eq!(scene.owner.put_report().published, 2);
            assert_eq!(accounts(&scene), before);
            assert_eq!(scene.fetch(5), object);
        });
    }
}

#[test]
fn a_batch_with_a_get_takes_a_body_of_three_fragments_ahead_of_the_tick_and_one_of_four_behind_it()
{
    for (len, count, behind) in [(20_000, 3, false), (28_000, 4, true)] {
        scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |mut scene| {
            let object = payload(len, 4322);
            let (upload, cut) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            assert_eq!(cut, count, "premise: the fragments of {len} bytes");
            fragments(&mut scene, upload, &object, 0..3);
            let get = scene.get(PEER, request(0, 1), 9);
            scene.inject(PEER, &get);
            record();
            scene.polls(1);
            let steps = recorded();
            let at = |step| steps.iter().position(|taken| *taken == step);
            assert!(at(Step::Offered).is_some(), "{len} bytes: {steps:?}");
            assert_eq!(
                at(Step::Offered) > at(Step::Hits),
                behind,
                "{len} bytes: {steps:?}"
            );
            fragments(&mut scene, upload, &object, 3..count);
            scene.turns(10);
            assert_eq!(scene.fetch(5), object);
        });
    }
}

#[test]
fn a_long_body_s_fragment_goes_ahead_of_a_frame_one_replay_window_above_it() {
    let window = replay_window();
    let acting = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ..THREE.put
        },
        ..THREE
    };
    for (distance, behind) in [(window - 1, true), (window, false)] {
        for later_is_get in [true, false] {
            let storage = lending_storage(6, 4, 6);
            scene_roomy_over(storage, acting, &PRINCIPALS, |mut scene| {
                let (object, whole) = (payload(45_000, 4323), payload(1_000, 4324));
                let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
                let before = accounts(&scene);
                let get = scene.get(OTHER, request(0, 1), 9);
                scene.inject(OTHER, &get);
                let (first, body) = piece(&mut scene, upload, &object, 0);
                scene.inject_edited(PEER, &first, &body, |_| {});
                let sequence = first.sequence + distance;
                if later_is_get {
                    let get = scene.get(PEER, request(0, 1), 9);
                    scene.inject(PEER, &Header { sequence, ..get });
                } else {
                    let (begin, lengths, data, body) =
                        set_of(&mut scene, (PEER, 7), request(0, 1), &whole);
                    let data = Header { sequence, ..data };
                    scene.inject(PEER, &begin);
                    scene.inject(PEER, &lengths);
                    scene.inject_edited(PEER, &data, &body, |_| {});
                }
                record();
                scene.polls(1);
                let steps = recorded();
                let last = steps.iter().rposition(|taken| *taken == Step::Offered);
                let tick = steps.iter().position(|taken| *taken == Step::Hits);
                assert_eq!(
                    last > tick,
                    behind,
                    "{distance} above the fragment, a GET {later_is_get}: {steps:?}"
                );
                scene.polls(3);
                assert_eq!(
                    accounts(&scene),
                    before,
                    "{distance} above the fragment, a GET {later_is_get}: neither ages out"
                );
            });
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Passed {
    Invalidate,
    Long,
    Get,
    /// Three GETs of one datagram, the oldest at the place `oldest`: the wire contract orders the sequences of one datagram in no way, so it can stand at each. Four sequences and more part it from the others, so each of the four copies can stand inside the replay window of both newer ones and above the oldest one's.
    Packed {
        oldest: usize,
    },
}

/// One batch: a fragment of another client's long body where `long` holds, then one frame `passed` beside four copies of a short body's fragment that the owner holds already, all five of one client. A full group of copies settles at once and moves that client's replay window. The copies' sequences stand `distance` and more above the frame's, the oldest one's of three, where `leads` holds, and below it otherwise, in the order of arrival. Returns the copies that went ahead of the batch, once each frame of it was admitted and each GET reached the serving core.
fn copies_beside(passed: Passed, long: bool, leads: bool, distance: u64) -> usize {
    let told = format!("{passed:?}, a long fragment {long}, ahead {leads}, {distance} apart");
    let caps = CAPS;
    let wide = OwnerConfig { caps, ..WIDER };
    let mut moved = 0;
    scene_roomy_over(lending_storage(6, 4, 6), wide, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let (body, short) = (payload(45_000, 4331), payload(12_000, 4332));
        let (front, _) = ready(&mut scene, OTHER, request(0, 1), 6, &body);
        let own =
            (passed == Passed::Long).then(|| ready(&mut scene, PEER, request(0, 1), 8, &body).0);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &short);
        assert_eq!(count, 2, "premise: a short body");
        fragments(&mut scene, upload, &short, 0..1);
        scene.turns(4);
        let before = accounts(&scene);
        let asked = scene.owner.serve_report().requests;
        if long {
            fragments(&mut scene, front, &body, 0..1);
        }
        let (frame, bytes) = match (passed, own) {
            (Passed::Long, Some(own)) => piece(&mut scene, own, &body, 0),
            (Passed::Get | Passed::Packed { .. }, _) => {
                (scene.get(PEER, request(0, 1), 9), Vec::new())
            }
            _ => {
                let interval = |header: &mut Header| (header.allocation, header.offset) = (0, 9);
                let asks = scene.frame(PEER, Kind::Invalidate, request(0, 1), 7, interval);
                (asks, Vec::new())
            }
        };
        let (first, above) = match leads {
            true => (frame.sequence + distance, 0),
            false => (frame.sequence, 3 + distance),
        };
        let sequence = frame.sequence + above;
        let sent = |scene: &mut Scene<'_, '_>| {
            let frame = Header { sequence, ..frame };
            let Passed::Packed { oldest } = passed else {
                return scene.inject_edited(PEER, &frame, &bytes, |_| {});
            };
            let newer = [2, 3].map(|slot| Header {
                request: request(slot, 1),
                sequence: sequence + 2 + u64::from(slot),
                ..frame
            });
            let mut gets = newer.to_vec();
            gets.insert(oldest, frame);
            let gets: Vec<_> = (gets.iter())
                .map(|get| scene.sealed(PEER, get, &[], |_| {}))
                .collect();
            inject_packed(scene, PEER, &gets);
        };
        if leads {
            sent(&mut scene);
        }
        for sequence in first..first + 4 {
            let (copy, bytes) = piece(&mut scene, upload, &short, 0);
            scene.inject_edited(PEER, &Header { sequence, ..copy }, &bytes, |_| {});
        }
        if !leads {
            sent(&mut scene);
        }
        SHORT_MOVED.set(0);
        scene.polls(2);
        moved = SHORT_MOVED.get();
        assert_eq!(accounts(&scene), before, "{told}: a frame was dropped");
        let gets = match passed {
            Passed::Packed { .. } => 3,
            _ => u64::from(passed == Passed::Get),
        };
        let asked = scene.owner.serve_report().requests - asked;
        assert_eq!(asked, gets, "{told}: the GETs the serving core took");
        if passed == Passed::Invalidate {
            let mut acknowledged = Vec::new();
            let covered = scene.owner.cover_pending(&mut client, &mut acknowledged, 0);
            assert_eq!(covered, Ok(()));
            assert_eq!(acknowledged, [(key(7), versions(0, 9))], "{told}");
            scene.polls(4);
            assert_eq!(scene.sent_of(PEER, Kind::Invalidated).len(), 1, "{told}");
        }
    });
    moved
}

/// The owner answers no stale frame, so an INVALIDATE that its own client's later fragments made stale would end at its caller's deadline.
#[test]
fn an_invalidate_beside_its_client_s_short_copies_is_acknowledged_in_either_order() {
    let window = replay_window();
    for long in [true, false] {
        for leads in [true, false] {
            let moved = copies_beside(Passed::Invalidate, long, leads, window);
            let free = long && !leads;
            assert_eq!(
                moved,
                if free { 4 } else { 0 },
                "long {long}, ahead {leads}"
            );
        }
    }
}

#[test]
fn a_short_body_s_fragment_passes_a_frame_of_its_client_inside_the_replay_window_alone() {
    let window = replay_window();
    for passed in [
        Passed::Invalidate,
        Passed::Long,
        Passed::Get,
        Passed::Packed { oldest: 0 },
        Passed::Packed { oldest: 1 },
        Passed::Packed { oldest: 2 },
    ] {
        for (distance, moved) in [(window, 0), (window - 1, 1), (window - 4, 4)] {
            let told = format!("{passed:?}, {distance} apart");
            assert_eq!(copies_beside(passed, true, true, distance), moved, "{told}");
        }
    }
}

#[test]
fn gets_and_the_fragments_of_two_long_bodies_in_any_order_are_each_handled_in_their_turn() {
    for seed in 0..64 {
        scene_roomy_over(lending_storage(6, 4, 6), WIDER, &PRINCIPALS, |mut scene| {
            let mut drawn = SplitMix64::new(seed);
            let objects = [payload(45_000, 4325), payload(45_000, 4326)];
            let uploads = [OTHER, PEER].map(|peer| {
                let at = request(1, 1);
                ready(&mut scene, peer, at, 5 + peer as u8, &objects[peer]).0
            });
            let before = accounts(&scene);
            let gets = scene.owner.serve_report().requests;
            let (mut next, mut granted) = ([0_u32; 2], [4_u32; 2]);
            let mut asked = [0_u64; 2];
            while next != [6; 2] {
                for _ in 0..drawn.below(7) {
                    let peer = drawn.below(2) as usize;
                    if drawn.below(3) == 0 {
                        asked[peer] += 1;
                        let get = scene.get(peer, request(0, asked[peer]), 9);
                        scene.inject(peer, &get);
                    } else if next[peer] < granted[peer] {
                        let sent = 1 + drawn.below(4) as u32;
                        let indexes = next[peer]..granted[peer].min(next[peer] + sent);
                        next[peer] = indexes.end;
                        fragments(&mut scene, uploads[peer], &objects[peer], indexes);
                    }
                }
                scene.polls(1);
                assert_eq!(accounts(&scene), before, "seed {seed}: the turn's batch");
                assert_eq!(scene.owner.held_receive_leases(), 0, "seed {seed}");
                for (peer, granted) in granted.iter_mut().enumerate() {
                    let replies = scene.replies(peer);
                    *granted = (replies.iter().map(|reply| reply.grant)).fold(*granted, u32::max);
                }
            }
            scene.turns(12);
            assert_eq!(scene.owner.put_report().published, 2, "seed {seed}");
            assert!(scene.visible(5) && scene.visible(6), "seed {seed}");
            assert_eq!(
                scene.owner.serve_report().requests - gets,
                asked.iter().sum::<u64>(),
                "seed {seed}"
            );
        });
    }
}
/// One poll at `now_us` behind the arrival of piece `index`, with the counts of the poll: the write commands it sent, the verdicts it took and the maintenance calls it made.
fn poll_with(
    scene: &mut Scene<'_, '_>,
    piece: Option<(Upload, &[u8], u32)>,
    now_us: u64,
) -> (u64, u32, u64) {
    if let Some((upload, object, index)) = piece {
        inject(scene, upload, object, index..index + 1);
    }
    let before = (
        written(scene),
        scene.owner.body_verdicts(),
        scene.owner.report().maintained,
    );
    turn_at(scene, now_us);
    (
        written(scene) - before.0,
        scene.owner.body_verdicts() - before.1,
        scene.owner.report().maintained - before.2,
    )
}

/// Longer than the rest of the maintenance stage, so a call is due in each turn.
const DUE_US: u64 = 2_000;

/// [`scene_of_sixteen`] on a volume whose slots and retired allowance hold twice as many of the largest objects as the owner admits PUTs.
fn scene_of_sixteen_with_room(threads: usize, body: impl FnOnce(Scene<'_, '_>)) {
    scene_of_sixteen_with_commands(threads, SIXTEEN.put.commands, body);
}

/// [`scene_of_sixteen_with_room`] with `commands` payload commands a turn.
fn scene_of_sixteen_with_commands(
    threads: usize,
    commands: usize,
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_of_sixteen_with_slots(16, (threads, commands), body);
}

fn scene_of_sixteen_with_slots(
    slots: usize,
    (threads, commands): (usize, usize),
    body: impl FnOnce(Scene<'_, '_>),
) {
    let shape = Shape { units: 960, slots };
    let largest = 33 * super::geometry::FRAGMENT_LEN as usize;
    let puts = SIXTEEN.put.puts;
    let storage = sequence_storage_retiring(largest, shape, (6, puts, 6), (u64::from(2 * puts), 1));
    let config = OwnerConfig {
        put: PutConfig {
            commands,
            ahead: 1,
            ..SIXTEEN.put
        },
        ..SIXTEEN
    };
    scene_roomy_capped(storage, config, None, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        check_on(&mut scene, threads);
        body(scene);
    });
}

#[test]
fn a_fragment_s_command_leaves_ahead_of_eight_verdicts_and_a_due_maintenance_call() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let (object, short) = (payload(253_888, 4501), payload(12_000, 4504));
        let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let (small, count) = ready(&mut scene, OTHER, request(0, 1), 6, &short);
        assert_eq!(count, 2, "premise: the short body is two fragments");
        let held = Held::hold();
        inject(&mut scene, upload, &object, 0..7);
        inject(&mut scene, small, &short, 0..1);
        scene.turns(8);
        assert_eq!(writes_out(&scene), 0, "premise: the writes ended");
        assert_eq!(
            scene.owner.body_verdicts(),
            0,
            "premise: eight verdicts wait"
        );
        checked(&scene);
        drop(held);
        let mut now = scene.turn * 100;
        let mut turns = Vec::new();
        for piece in [Some((upload, &object[..], 7)), None] {
            now += DUE_US;
            turns.push(poll_with(&mut scene, piece, now));
            checked(&scene);
        }
        assert_eq!(
            turns,
            [(1, 0, 0), (0, 9, 1)],
            "commands sent, verdicts taken and maintenance calls of the turn with the fragment and of the one behind it"
        );
    });
}

#[test]
fn a_fragment_in_every_turn_leaves_the_verdicts_and_the_maintenance_call_four_turns_at_most() {
    for threads in [1, 0] {
        scene_of_sixteen_with_room(threads, |mut scene| {
            let object = payload(253_888, 4502);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert_eq!(count, 32, "premise: the body has a fragment for each turn");
            scene.turns(4);
            let mut now = scene.turn * 100;
            let (mut verdicts, mut calls) = (Vec::new(), Vec::new());
            for index in 0..count {
                now += DUE_US;
                record();
                let (_, _, maintained) = poll_with(&mut scene, Some((upload, &object, index)), now);
                if recorded().contains(&Step::Verdicts) {
                    verdicts.push(index + 1);
                }
                if maintained > 0 {
                    calls.push(index + 1);
                }
                checked(&scene);
            }
            let left: Vec<u32> = match threads {
                0 => (1..=count).collect(),
                _ => vec![5, 10, 15, 20, 25, 30],
            };
            assert_eq!(calls, left, "{threads} threads: the turns with a call");
            assert_eq!(
                verdicts, left,
                "{threads} threads: the turns that take verdicts"
            );
            answered_turns(&mut scene, 200);
            assert_eq!(scene.owner.put_report().published, 1);
            scene.reopen(OTHER);
            assert_eq!(scene.fetch(5), object);
        });
    }
}

#[test]
fn an_owner_that_drains_or_closes_behind_a_fragment_takes_the_verdicts_and_makes_the_call() {
    for close in [false, true] {
        scene_of_sixteen_with_room(1, |mut scene| {
            let object = payload(253_888, 4503);
            let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            let mut now = scene.turn * 100 + DUE_US;
            let taken = poll_with(&mut scene, Some((upload, &object, 0)), now);
            assert_eq!(taken, (0, 0, 0), "premise: the turn leaves both");
            match close {
                true => drop(scene.owner.close(now)),
                false => scene.owner.drain(DrainStage::Fills, now),
            }
            checked(&scene);
            now += DUE_US;
            assert_eq!(
                poll_with(&mut scene, None, now),
                (0, 1, 1),
                "close {close}: the next turn"
            );
        });
    }
}

#[test]
fn a_verdict_left_beside_a_stream_holds_a_fill_only_where_its_write_ends_within_four_turns() {
    let held = |len: usize, fragments: u32| -> Vec<u64> {
        let behind = |write_turns| {
            let mut held = None;
            scene_of_sixteen_with_room(1, |mut scene| {
                let (object, short) = (payload(253_888, 4505), payload(len, 4506));
                let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
                let (small, count) = ready(&mut scene, PEER, request(1, 1), 6, &short);
                assert_eq!(count, fragments, "premise: {len} bytes");
                scene.polls(1);
                for turn in 0..12 {
                    if turn == 0 {
                        inject(&mut scene, small, &short, 0..count);
                    }
                    inject(&mut scene, stream, &object, turn..turn + 1);
                    match u64::from(turn) < write_turns {
                        true => scene.polls(1),
                        false => {
                            let now = scene.turn * 100;
                            turn_at(&mut scene, now);
                        }
                    }
                    if scene.owner.put_report().published == 1 {
                        held = Some(u64::from(turn) - write_turns);
                        break;
                    }
                    checked(&scene);
                }
            });
            held.expect("the small body is published beside the stream")
        };
        (1..=6).map(behind).collect()
    };
    assert_eq!(
        (held(12_000, 2), held(4_096, 1)),
        (vec![3, 2, 1, 0, 0, 0], vec![0; 6]),
        "turns from a write's end to its fill's publication, for writes of one to six turns: a body of one fragment is checked in the turn that takes it"
    );
}

#[test]
fn a_copied_fragment_s_write_leaves_in_the_turn_behind_its_check_beside_a_stream() {
    scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        check_on(&mut scene, 1);
        let (object, short) = (payload(45_000, 4507), payload(12_000, 4508));
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let (small, count) = ready(&mut scene, PEER, request(1, 1), 6, &short);
        assert_eq!(count, 2, "premise: the small body is two fragments");
        inject(&mut scene, small, &short, 0..count);
        let now = scene.turn * 100;
        let sent = poll_with(&mut scene, None, now).0;
        assert_eq!(
            sent, 0,
            "premise: the owner copies this body, so its write waits for its check"
        );
        checked(&scene);
        let sent = poll_with(&mut scene, Some((stream, &object[..], 0)), now + 1).0;
        assert_eq!(
            sent, 1,
            "the turn takes a fragment of the stream and sends the copied body"
        );
    });
}

#[test]
fn a_lone_fragment_with_a_wrong_tag_is_dropped_and_the_right_one_publishes() {
    for threads in [1, 0] {
        scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |mut scene| {
            check_on(&mut scene, threads);
            let object = payload(4_000, 4519);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            assert_eq!(count, 1, "premise: the body is one fragment");
            let (header, body) = piece(&mut scene, upload, &object, 0);
            let right = scene.sealed(PEER, &header, &body, |_| {});
            let wrong = wrongly_tagged(&scene, PEER, &right);
            let dropped = scene.owner.report().dropped;
            scene.nets[PEER].borrow_mut().inject(1, &wrong);
            scene.turns(8);
            assert_eq!(scene.replies(PEER), [], "{threads} threads");
            assert_eq!(scene.owner.report().dropped - dropped, 1);
            fragments(&mut scene, upload, &object, 0..1);
            scene.turns(8);
            assert_eq!(results(&scene.replies(PEER)), 1, "{threads} threads");
            assert_eq!(scene.fetch(5), object, "{threads} threads");
        });
    }
}

#[test]
fn a_stream_of_bodies_of_one_fragment_leaves_nothing_for_a_later_turn() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let short = payload(4_096, 4511);
        let uploads = [
            (PEER, request(0, 1), 5),
            (PEER, request(1, 1), 6),
            (OTHER, request(0, 1), 7),
            (OTHER, request(1, 1), 8),
        ]
        .map(|(peer, at, name)| ready(&mut scene, peer, at, name, &short).0);
        let mut now = scene.turn * 100;
        let turns = uploads.map(|upload| {
            now += DUE_US;
            record();
            let (sent, _, calls) = poll_with(&mut scene, Some((upload, &short[..], 0)), now);
            (sent, recorded().contains(&Step::Verdicts), calls)
        });
        assert_eq!(
            turns,
            [(1, false, 1); 4],
            "each turn sends its body's write and makes the due call, and the owner looks for a verdict only while a check is out"
        );
    });
}

#[test]
fn a_stream_of_bodies_of_8_192_bytes_leaves_nothing_for_a_later_turn() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let short = payload(8_192, 4514);
        let uploads = [
            (PEER, request(0, 1), 5),
            (PEER, request(1, 1), 6),
            (OTHER, request(0, 1), 7),
            (OTHER, request(1, 1), 8),
        ]
        .map(|(peer, at, name)| {
            let (upload, count) = ready(&mut scene, peer, at, name, &short);
            assert_eq!(count, 2, "premise: a body of 8,192 bytes is two fragments");
            upload
        });
        let mut now = scene.turn * 100;
        let (uploads, doubled) = uploads.split_at(2);
        for upload in uploads {
            let turns = [0, 1].map(|index| {
                now += DUE_US;
                record();
                let (_, _, calls) = poll_with(&mut scene, Some((*upload, &short[..], index)), now);
                (recorded().contains(&Step::Verdicts), calls)
            });
            assert_eq!(
                turns,
                [(true, 1); 2],
                "each turn takes the verdicts and makes the due call. The wrong form takes a body of two \
                 fragments for a longer one and leaves both to a later turn"
            );
        }
        for upload in doubled {
            now += DUE_US;
            let by_run = scene.owner.report().run_fragments;
            inject_copies(&mut scene, *upload, &short, 2);
            record();
            let (_, _, calls) = poll_with(&mut scene, None, now);
            let steps = recorded();
            assert_eq!(
                (steps.contains(&Step::Verdicts), calls),
                (true, 1),
                "so does the turn that takes both fragments and a copy of each"
            );
            let by_run = scene.owner.report().run_fragments - by_run;
            assert_eq!(by_run, 2, "premise: as a run");
        }
    });
}

#[test]
fn a_fragment_leaves_no_call_once_the_uploads_behind_the_last_one_took_a_largest_record() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let object = payload(253_888, 4512);
        let (first, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let begun = [(request(0, 1), 6), (request(1, 1), 7)]
            .map(|(at, name)| (at, name, scene.begin(PEER, at, name)));
        let mut now = scene.turn * 100 + DUE_US;
        assert_eq!(
            poll_with(&mut scene, None, now).2,
            1,
            "premise: the call behind the first upload's READY"
        );
        let mut taken = Vec::new();
        for (at, name, serial) in begun {
            let shape = prepare(serial, 253_888, 60_000);
            let header = scene.frame(PEER, Kind::PutPrepare, at, name, shape);
            scene.inject(PEER, &header);
            now += DUE_US;
            let index = taken.len() as u32;
            taken.push(poll_with(&mut scene, Some((first, &object[..], index)), now).2);
        }
        assert_eq!(
            taken,
            [0, 1],
            "one largest record taken leaves the call, and a second makes it due"
        );
    });
}

#[test]
fn an_upload_counts_toward_the_next_call_from_its_prepare_while_it_waits_for_a_write_command() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let object = payload(253_888, 4523);
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let begun = [(request(0, 1), 6), (request(1, 1), 7)]
            .map(|(at, name)| (at, name, scene.begin(PEER, at, name)));
        inject(&mut scene, stream, &object, 0..16);
        for _ in 0..4 {
            scene.polls(1);
            checked(&scene);
        }
        assert_eq!(calls_of_a_due_poll(&mut scene), 1, "premise: a call");
        let calls = [0, 1].map(|index| {
            let (at, name, serial) = begun[index];
            let shape = prepare(serial, 253_888, 60_000);
            let header = scene.frame(PEER, Kind::PutPrepare, at, name, shape);
            scene.inject(PEER, &header);
            inject(
                &mut scene,
                stream,
                &object,
                16 + index as u32..17 + index as u32,
            );
            calls_of_a_due_poll(&mut scene)
        });
        assert_eq!(
            scene.replies(PEER),
            [],
            "premise: with every write command out, neither PREPARE draws a PUT READY"
        );
        assert_eq!(
            calls,
            [0, 1],
            "one largest record claimed leaves the call, and a second makes it due"
        );
    });
}

#[test]
fn a_call_that_finds_the_pool_gate_busy_leaves_the_units_taken_ahead_of_it_counted() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let object = payload(253_888, 4524);
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let begun = [(request(0, 1), 6), (request(1, 1), 7)]
            .map(|(at, name)| (at, name, scene.begin(PEER, at, name)));
        assert_eq!(calls_of_a_due_poll(&mut scene), 1, "premise: a call");
        let calls = [0, 1].map(|index| {
            let contended = scene.owner.report().maintenance_contended;
            if index == 1 {
                let storage = scene.storage;
                let busy = with_pool_held(storage, || calls_of_a_due_poll(&mut scene));
                let contended = scene.owner.report().maintenance_contended - contended;
                assert!(
                    busy == 1 && contended > 0,
                    "premise: a call that reads nothing"
                );
            }
            let (at, name, serial) = begun[index];
            let shape = prepare(serial, 253_888, 60_000);
            let header = scene.frame(PEER, Kind::PutPrepare, at, name, shape);
            scene.inject(PEER, &header);
            inject(&mut scene, stream, &object, index as u32..1 + index as u32);
            calls_of_a_due_poll(&mut scene)
        });
        assert_eq!(calls, [0, 1]);
    });
}

fn calls_of_a_due_poll(scene: &mut Scene<'_, '_>) -> u64 {
    let calls = scene.owner.report().maintained;
    scene.turn += DUE_US / 100;
    scene.polls(1);
    scene.owner.report().maintained - calls
}

#[test]
fn a_fragment_leaves_no_call_on_a_volume_further_under_its_mark_than_a_largest_record() {
    for held in [false, true] {
        scene_of_sixteen_with_room(1, |mut scene| {
            let object = payload(253_888, 4513);
            let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            let mut claims = Vec::new();
            while held
                && let Ok(claim) = scene.storage.reserve(
                    Some(4),
                    Some(object.len()),
                    &mut WorkBudget::new(1 << 16),
                )
            {
                claims.push(claim);
            }
            let mut now = scene.turn * 100 + DUE_US;
            assert_eq!(poll_with(&mut scene, None, now).2, 1, "premise: a call");
            let domain = scene.storage.domain_report().expect("a live storage");
            let largest = scene.storage.floor_terms().expect("live").record_units;
            assert_eq!(
                domain.free_units + domain.in_flight_units + largest
                    < domain.low_units + domain.escrow_units,
                held,
                "premise: {domain:?}"
            );
            now += DUE_US;
            let calls = poll_with(&mut scene, Some((upload, &object[..], 0)), now).2;
            assert_eq!(calls, u64::from(held), "held {held}: the turn's calls");
            drop(claims);
        });
    }
}

#[test]
fn four_fragments_taken_as_a_run_leave_the_verdicts_and_the_due_call() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let object = payload(253_888, 4514);
        let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let mut now = scene.turn * 100;
        let left = [0..4, 4..8].map(|run| {
            inject(&mut scene, upload, &object, run);
            now += DUE_US;
            let (_, verdicts, calls) = poll_with(&mut scene, None, now);
            checked(&scene);
            (verdicts, calls)
        });
        assert_eq!(left, [(0, 0), (0, 0)]);
        assert_eq!(poll_with(&mut scene, None, now + DUE_US), (0, 8, 1));
    });
}

#[test]
fn a_batch_of_two_fragments_sent_twice_leaves_a_turn_s_work_only_where_the_body_has_more() {
    for (len, fragments, left) in [(8_192, 2, false), (253_888, 32, true)] {
        scene_of_sixteen_with_room(1, |mut scene| {
            let object = payload(len, 4525);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert_eq!(count, fragments, "premise");
            let (other, _) = ready(&mut scene, PEER, request(1, 1), 6, &payload(8_192, 4529));
            let held = Held::hold();
            inject(&mut scene, other, &payload(8_192, 4529), 0..1);
            scene.turns(1);
            drop(held);
            checked(&scene);
            for index in [0, 1, 0, 1] {
                inject(&mut scene, upload, &object, index..index + 1);
            }
            let now = scene.turn * 100 + DUE_US;
            record();
            let (_, _, calls) = poll_with(&mut scene, None, now);
            assert_eq!(
                (recorded().contains(&Step::Verdicts), calls),
                (!left, u64::from(!left)),
                "a body of {fragments} fragments: the look for verdicts and the due call. The wrong form takes \
                 the four datagrams for the fragments of a longer body"
            );
            for index in 2..count {
                inject(&mut scene, upload, &object, index..index + 1);
                scene.turns(1);
                checked(&scene);
            }
            answered_turns(&mut scene, 12);
            scene.reopen(OTHER);
            assert_eq!(scene.fetch(5), object, "{fragments} fragments");
        });
    }
}

#[test]
fn a_lent_segment_whose_write_waits_for_its_checks_leaves_in_the_turn_behind_them_beside_fragments()
{
    for behind in [false, true] {
        scene_of_sixteen_with_room(1, |mut scene| {
            scene.owner.lend_ahead(false);
            let object = payload(45_000, 4526);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert_eq!(count, 6, "premise: three segments of two fragments");
            let turns = [(0..4, true), (4..5, false), (5..6, true), (6..6, false)];
            let sent = turns.map(|(pieces, checks_out)| {
                let before = written(&scene);
                inject(&mut scene, upload, &object, pieces);
                let held = checks_out.then(Held::hold);
                scene.turns(1);
                drop(held);
                scene.owner.lend_ahead(behind);
                checked(&scene);
                written(&scene) - before
            });
            assert_eq!(
                sent,
                [0, 1, 0, 2],
                "the volume sends ahead behind the first turn: {behind}. The second segment leaves in the turn behind \
                 its two checks, and the last one with the header's in the turn behind the last check. A form that \
                 asks the volume alone forgets that the fill decided at its first fragment"
            );
        });
    }
}

#[test]
fn a_write_that_ends_in_a_turn_that_leaves_its_verdict_is_published_in_the_next_turn_with_nothing_arriving()
 {
    scene_of_sixteen_with_room(1, |mut scene| {
        let (object, short) = (payload(253_888, 4515), payload(12_000, 4516));
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let (small, count) = ready(&mut scene, PEER, request(1, 1), 6, &short);
        assert_eq!(count, 2, "premise: the small body is two fragments");
        let held = Held::hold();
        inject(&mut scene, small, &short, 0..count);
        scene.polls(1);
        assert_eq!(writes_out(&scene), 1, "premise: the small body's write");
        drop(held);
        checked(&scene);
        let mut now = scene.turn * 100;
        let turns = [Some((stream, &object[..], 0)), None].map(|piece| {
            now += DUE_US;
            let (_, verdicts, calls) = poll_with(&mut scene, piece, now);
            checked(&scene);
            let published = scene.owner.put_report().published;
            (writes_out(&scene), verdicts, calls, published)
        });
        assert_eq!(
            turns,
            [(0, 0, 0, 0), (0, 3, 1, 1)],
            "writes out, verdicts taken, maintenance calls and bodies published. The first turn takes a \
             fragment, and the write's buffer comes back in it"
        );
    });
}

#[test]
fn a_put_that_waits_for_room_beside_a_stream_has_a_call_in_each_turn_and_is_granted_behind_the_one_that_returns_it()
 {
    scene_of_sixteen_with_room(1, |mut scene| {
        let object = payload(253_888, 4517);
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let serial = scene.begin(PEER, request(1, 1), 6);
        let mut claims = Vec::new();
        while let Ok(claim) =
            scene
                .storage
                .reserve(Some(4), Some(object.len()), &mut WorkBudget::new(1 << 16))
        {
            claims.push(claim);
        }
        let shape = prepare(serial, 253_888, 60_000);
        let header = scene.frame(PEER, Kind::PutPrepare, request(1, 1), 6, shape);
        scene.inject(PEER, &header);
        let mut now = scene.turn * 100;
        let turns = [0, 1, 2, 3, 4].map(|index| {
            if index == 3 {
                claims.clear();
            }
            now += DUE_US;
            let calls = poll_with(&mut scene, Some((stream, &object[..], index)), now).2;
            let report = scene.owner.put_report();
            (calls, report.run_waiters)
        });
        assert_eq!(
            turns,
            [(1, 1), (1, 1), (1, 1), (1, 1), (0, 0)],
            "maintenance calls and waiting PUTs, a fragment of the stream in each turn. The claims end \
             ahead of the fourth turn, whose call returns their room. The wrong form leaves the call beside \
             the waiting PUT"
        );
    });
}

#[test]
fn a_put_that_finds_no_run_beside_a_stream_has_a_call_in_the_turn_of_its_prepare() {
    scene_of_sixteen_with_slots(48, (1, SIXTEEN.put.commands), |mut scene| {
        let object = payload(253_888, 4522);
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let serial = scene.begin(PEER, request(1, 1), 6);
        let mut work = WorkBudget::new(1 << 16);
        let mut claim = |bytes| {
            let claimed = scene.storage.reserve(Some(4), Some(bytes), &mut work);
            claimed.expect("premise: 14 runs of 62 units and a pin of one behind each")
        };
        let runs: Vec<_> = (0..14).map(|_| (claim(252_288), claim(1_000))).collect();
        let pins = runs.into_iter().map(|(run, pin)| {
            run.cancel().expect("premise: the run is free again");
            pin
        });
        let pins: Vec<_> = pins.collect();
        let mut now = scene.turn * 100 + DUE_US;
        assert_eq!(poll_with(&mut scene, None, now).2, 1, "premise: a call");
        let domain = scene.storage.domain_report().expect("a live storage");
        assert!(
            domain.claimable_units > 2 * domain.charge_units && domain.longest_run < 63,
            "premise: units for the PUT in runs shorter than its 63: {domain:?}"
        );
        let shape = prepare(serial, 253_888, 60_000);
        let header = scene.frame(PEER, Kind::PutPrepare, request(1, 1), 6, shape);
        scene.inject(PEER, &header);
        let turns = [0, 1, 2].map(|index| {
            now += DUE_US;
            let calls = poll_with(&mut scene, Some((stream, &object[..], index)), now).2;
            let report = scene.owner.put_report();
            (calls, report.run_waiters, report.room_waiters)
        });
        assert_eq!(
            turns,
            [(1, 1, 0); 3],
            "maintenance calls, PUTs that wait for a run and PUTs that wait for room. The wrong form reads the \
             waiter's mark alone, which comes with its retry, and leaves the first turn's call"
        );
        drop(pins);
    });
}

#[test]
fn a_put_that_waits_for_the_journal_alone_beside_a_stream_has_one_call_and_not_one_a_turn() {
    scene_of_sixteen_with_room(1, |mut scene| {
        let object = payload(253_888, 4529);
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let serial = scene.begin(PEER, request(1, 1), 6);
        let mut now = scene.turn * 100 + DUE_US;
        assert_eq!(poll_with(&mut scene, None, now).2, 1, "premise: a call");
        let domain = scene.storage.domain_report().expect("a live storage");
        assert!(
            domain.claimable_units > 2 * domain.charge_units && domain.longest_run >= 63,
            "premise: a run for the PUT's 63 units: {domain:?}"
        );
        (scene.storage.with_suffix(|log| log.require())).expect("premise: a free capture mutex");
        let shape = prepare(serial, 253_888, 60_000);
        let header = scene.frame(PEER, Kind::PutPrepare, request(1, 1), 6, shape);
        scene.inject(PEER, &header);
        let turns = [0, 1, 2, 3, 4].map(|index| {
            now += DUE_US;
            let calls = poll_with(&mut scene, Some((stream, &object[..], index)), now).2;
            let report = scene.owner.put_report();
            (calls, report.run_waiters, report.journal_waits)
        });
        assert_eq!(
            turns,
            [(1, 1, 1), (0, 1, 1), (0, 1, 1), (0, 1, 1), (0, 1, 1)],
            "maintenance calls, waiting PUTs and PUTs that began to wait for the journal. The wrong form reads \
             the count of waiting PUTs in the place of the marks of those that found no run, and makes a call \
             in each turn"
        );
    });
}

#[test]
fn a_turn_whose_one_command_is_spent_leaves_the_other_body_s_command_its_verdicts_and_its_call_to_the_next()
 {
    scene_of_sixteen_with_commands(1, 1, |mut scene| {
        let object = payload(20_000, 4518);
        let uploads = [(OTHER, 5), (PEER, 6)]
            .map(|(peer, name)| ready(&mut scene, peer, request(1, 1), name, &object).0);
        let held = Held::hold();
        for upload in uploads {
            inject(&mut scene, upload, &object, 0..2);
        }
        scene.turns(6);
        let called = scene.turn * 100 + DUE_US;
        let rested = called + MAINTAIN_REST_US;
        let calls = [called, rested - 10].map(|now| poll_with(&mut scene, None, now).2);
        assert_eq!(calls, [1, 0], "premise: a call, and a turn in its rest");
        drop(held);
        checked(&scene);
        for upload in uploads {
            inject(&mut scene, upload, &object, 2..3);
        }
        let turns = [10, DUE_US, 2 * DUE_US].map(|us| {
            let turn = poll_with(&mut scene, None, rested + us);
            checked(&scene);
            turn
        });
        assert_eq!(
            turns,
            [(1, 0, 0), (1, 4, 1), (1, 2, 1)],
            "commands sent, verdicts taken and maintenance calls. Both bodies' last fragments arrive with \
             the first turn, which leaves a command unsent, and the second hands them to the checking thread"
        );
    });
}

/// The slots of [`full`]'s volume and the free ones that its mark holds: 32 objects rest on it.
const FULL_SLOTS: usize = 64;
const FULL_FREE: usize = 32;

/// Runs `body` over a volume at its marks, whose retired allowance holds more than its passes can claim: uploads of one page publish until the owner has evicted three objects.
fn full(body: impl FnOnce(Scene<'_, '_>)) {
    let storage = storage_filling_allowed(6, FULL_SLOTS, FULL_FREE, 16);
    full_over(storage, OWNER, |_, _| {}, body);
}

fn full_over(
    storage: crate::storage::Storage<TestPlatform>,
    config: OwnerConfig,
    behind: impl Fn(&Scene<'_, '_>, u8),
    body: impl FnOnce(Scene<'_, '_>),
) {
    scene_roomy_over(storage, config, &PRINCIPALS, |mut scene| {
        for n in 1..=FULL_SLOTS as u8 {
            put_page(&mut scene, n.into(), 10 + n);
            behind(&scene, n);
            if scene.owner.report().maintenance_evicted >= 3 {
                return body(scene);
            }
        }
        panic!("{FULL_SLOTS} uploads evicted fewer than three objects");
    });
}

/// Publishes one page under `name` as the upload `generation`, each turn 100 us behind the one ahead.
fn put_page(scene: &mut Scene<'_, '_>, generation: u64, name: u8) {
    let object = payload(900, u64::from(name));
    let published = scene.owner.put_report().published;
    let (upload, count) = ready(scene, PEER, request(1, generation), name, &object);
    upload_held(scene, upload, &object, count);
    scene.turns(6);
    assert_eq!(scene.owner.put_report().published, published + 1);
    scene.replies(PEER);
}

/// Runs turns of `step` microseconds, each with `prepares` replays of the PREPARE that `replay` makes, behind a turn
/// that made its maintenance call, and returns when the next `count` turns reached the stage, in microseconds.
fn reached(
    scene: &mut Scene<'_, '_>,
    now: &mut u64,
    (step, prepares, count): (u64, usize, usize),
    replay: &impl Fn(&mut Scene<'_, '_>) -> Header,
) -> Vec<u64> {
    *now += MAINTAIN_REST_US;
    turn_at(scene, *now);
    assert_eq!(scene.owner.maintain_passed(), 0, "a rest behind the last");
    let from = *now;
    let mut reached = Vec::new();
    while reached.len() < count {
        *now += step;
        for _ in 0..prepares {
            let prepare = replay(scene);
            scene.inject(OTHER, &prepare);
        }
        turn_at(scene, *now);
        if scene.owner.maintain_passed() == 0 {
            reached.push(*now - from);
        }
        scene.replies(OTHER);
        assert!(*now - from < 200, "{reached:?}");
    }
    reached
}

/// The turn whose PREPARE is the eighth reaches the maintenance stage of a full volume, or the first turn 15 us
/// behind the last that reached it, with no frame in it. A form without the count of PREPAREs reaches it at 15 us in
/// each row, one without the time not at all in the rows with no PREPARE, and one that never passes in every turn.
/// Where the volume stands under half of its mark of free slots, each turn reaches it.
#[test]
fn a_full_volume_reaches_the_maintenance_stage_at_the_eighth_prepare_or_at_15_us_and_in_each_turn_under_half_its_mark()
 {
    full(|mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(OTHER, at, 200);
        let replay = |scene: &mut Scene<'_, '_>| {
            scene.frame(
                OTHER,
                Kind::PutPrepare,
                at,
                200,
                prepare(serial, 900, 60_000),
            )
        };
        let mut now = scene.turn * 100;
        let rows: [((u64, usize), [u64; 2]); 6] = [
            ((1, 1), [8, 16]),
            ((1, 2), [4, 8]),
            ((1, 3), [3, 6]),
            ((1, 0), [15, 30]),
            ((5, 1), [15, 30]),
            ((20, 0), [20, 40]),
        ];
        for ((step, prepares), expected) in rows {
            assert_eq!(
                reached(&mut scene, &mut now, (step, prepares, 2), &replay),
                expected,
                "turns of {step} us with {prepares} PREPAREs each"
            );
        }
        let taken: Vec<_> = (0..=FULL_FREE / 2)
            .map(|_| {
                scene
                    .storage
                    .reserve(Some(0), Some(900), &mut WorkBudget::new(1 << 12))
            })
            .collect();
        assert!(taken.iter().all(Result::is_ok), "premise: {taken:?}");
        assert_eq!(
            reached(&mut scene, &mut now, (1, 0, 4), &replay),
            [1, 2, 3, 4],
            "fifteen free slots of a mark of 32"
        );
    });
}

/// Each event has the stage reached in its own turn, one microsecond behind a turn that passed it. The control turn
/// has none and passes. An upload is under way for the cancel alone, so a drain and a withdrawal that ask for the call
/// only through the upload they end have none to ask with.
#[test]
fn an_invalidate_a_cancel_a_drain_and_a_withdrawal_each_reach_a_full_volume_s_maintenance_stage_in_their_own_turn()
 {
    #[derive(Debug, Clone, Copy)]
    enum Of {
        Nothing,
        Invalidate,
        Cancel,
        Drain,
        Withdrawal,
    }
    let rows = [
        (Of::Nothing, 2),
        (Of::Invalidate, 0),
        (Of::Cancel, 0),
        (Of::Drain, 0),
        (Of::Withdrawal, 0),
    ];
    for (of, passed) in rows {
        full(|mut scene| {
            let at = request(1, 1);
            let serial = match of {
                Of::Cancel => scene.begin(OTHER, at, 200),
                _ => 0,
            };
            let mut now = scene.turn * 100;
            turn_at(&mut scene, now);
            assert_eq!(scene.owner.maintain_passed(), 0, "premise, {of:?}");
            now += 1;
            turn_at(&mut scene, now);
            assert_eq!(scene.owner.maintain_passed(), 1, "premise, {of:?}");
            now += 1;
            match of {
                Of::Nothing => {}
                Of::Invalidate => {
                    let newest =
                        super::owner_tests::key(10 + scene.owner.put_report().published as u8);
                    let removed =
                        (scene.owner).invalidate(&newest, 4, &mut WorkBudget::new(1 << 12));
                    assert!(removed.is_ok_and(|removed| removed.removed.is_some()));
                }
                Of::Cancel => {
                    let end = scene.frame(OTHER, Kind::PutCancel, at, 200, cancel(serial));
                    scene.inject(OTHER, &end);
                }
                Of::Drain => scene.owner.drain(DrainStage::Fills, now),
                Of::Withdrawal => {
                    use crate::failover::serving::{Cause, Event};
                    let withdraw = Event::Withdraw(Cause::Planned);
                    scene.owner.authority_event(withdraw, now);
                }
            }
            turn_at(&mut scene, now);
            assert_eq!(scene.owner.maintain_passed(), passed, "{of:?}");
        });
    }
}

#[test]
fn the_turn_behind_a_full_volume_s_call_that_removed_an_expired_object_or_left_its_sweep_unfinished_calls_again()
 {
    const SECOND: u64 = 1_000_000_000;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Sweep {
        NotAsked,
        Unfinished,
        Removes,
    }
    let rows = [
        (Sweep::NotAsked, (0, false), 1),
        (Sweep::Unfinished, (0, true), 0),
        (Sweep::Removes, (1, false), 0),
    ];
    for (sweep, ended, passed) in rows {
        let storage = storage_filling_allowed(6, 160, 128, 16);
        let config = OwnerConfig {
            maintain_work: storage.maintain_minimum() + 40,
            ..OWNER
        };
        set_clock(&storage, &[Some(SECOND)]);
        let behind = |scene: &Scene<'_, '_>, n: u8| {
            if n == 3 {
                set_clock(scene.storage, &[Some(31 * SECOND)]);
            }
        };
        full_over(storage, config, behind, |mut scene| {
            for first in 11..=13 {
                let named = super::owner_tests::key(first);
                let budget = &mut WorkBudget::new(1 << 12);
                assert!(scene.storage.invalidate(&named, 4, budget).is_ok());
            }
            let seconds = if sweep == Sweep::Removes { 92 } else { 62 };
            set_clock(scene.storage, &[Some(seconds * SECOND)]);
            sweep_from_a_resident(scene.storage);
            if sweep != Sweep::NotAsked {
                ask_sweep(scene.storage);
            }
            start_at_headroom(scene.storage);
            let mut now = scene.turn * 100 + MAINTAIN_REST_US;
            let expired = scene.storage.maintain_totals().expired;
            turn_at(&mut scene, now);
            assert_eq!(scene.owner.maintain_passed(), 0, "premise, {sweep:?}");
            let removed = scene.storage.maintain_totals().expired - expired;
            let owes = sweep_owed(scene.storage) != 0;
            assert_eq!((removed, owes), ended, "premise, {sweep:?}");
            now += 1;
            turn_at(&mut scene, now);
            assert_eq!(scene.owner.maintain_passed(), passed, "{sweep:?}");
        });
    }
}

/// Uploads of one page follow each other on a full volume in turns of one microsecond, 60 of them. Between two calls
/// lie at most 15 us and at most eight PREPAREs, and at each turn's end the certified era stands at most that many
/// retirements behind the era: each is certified in the next call. The slots under way
/// are at most those of two passes and the upload's own, so the free ones stay above 14 of a mark of 32. The volume
/// evicts one object an upload and makes at most one call for each 15 us and each eight PREPAREs, where a call in
/// each turn makes some 300.
#[test]
fn a_full_volume_certifies_and_evicts_within_its_passes_under_uploads_in_every_turn() {
    const UPLOADS: u64 = 60;
    full(|mut scene| {
        let mut now = scene.turn * 100;
        let start = (
            now,
            scene.owner.report(),
            scene.owner.put_report().published,
        );
        let (mut last, mut longest, mut behind) = (now, 0, 0);
        let mut least = FULL_SLOTS;
        let mut step = |scene: &mut Scene<'_, '_>| {
            now += 1;
            turn_at(scene, now);
            if scene.owner.maintain_passed() == 0 {
                last = now;
            }
            longest = longest.max(now - last);
            let eras = scene.storage.era_report().unwrap();
            behind = behind.max(eras.era - eras.certified);
            let domain = scene.storage.domain_report().unwrap();
            least = least.min(domain.free_slots);
            scene.replies(PEER)
        };
        for n in 0..UPLOADS {
            let (at, name) = (request(1, 100 + n), 100 + n as u8);
            let object = payload(900, n);
            let mut until = |scene: &mut Scene<'_, '_>, header: &Header, body: &[u8], kind| {
                scene.inject_edited(PEER, header, body, |_| {});
                (0..12)
                    .find_map(|_| step(scene).into_iter().find(|reply| reply.kind == kind))
                    .unwrap_or_else(|| panic!("no {kind:?} for upload {n}"))
            };
            let begin = scene.frame(PEER, Kind::PutBegin, at, name, |_| {});
            let serial = until(&mut scene, &begin, &[], Kind::PutAuthority).allocation;
            let asked = scene.frame(
                PEER,
                Kind::PutPrepare,
                at,
                name,
                prepare(serial, 900, 60_000),
            );
            let first = 8192 - until(&mut scene, &asked, &[], Kind::PutReady).offset as usize;
            let upload = Upload {
                peer: PEER,
                at,
                serial,
                name,
                first,
            };
            let (header, body) = piece(&mut scene, upload, &object, 0);
            until(&mut scene, &header, &body, Kind::PutResult);
        }
        let (report, took) = (scene.owner.report(), now - start.0);
        assert_eq!(scene.owner.put_report().published - start.2, UPLOADS);
        let evicted = report.maintenance_evicted - start.1.maintenance_evicted;
        assert!(
            evicted.abs_diff(UPLOADS) <= 8,
            "{evicted} evicted for {UPLOADS} uploads"
        );
        assert!(
            longest < MAINTAIN_PASS_US,
            "{longest} us behind a turn that reached the stage"
        );
        assert!(
            behind <= u64::from(MAINTAIN_PASS_PREPARES),
            "{behind} retirements uncertified"
        );
        let under_way = 2 * MAINTAIN_PASS_PREPARES as usize + 1;
        assert!(least >= FULL_FREE - under_way, "{least} free slots");
        let made = report.maintained - start.1.maintained;
        let most = took / MAINTAIN_PASS_US + UPLOADS / u64::from(MAINTAIN_PASS_PREPARES) + 1;
        assert!(
            made <= most,
            "{made} calls in {took} us, for at most {most}"
        );
    });
}

struct Few;

impl Few {
    fn a_turn(verdicts: usize) -> Self {
        VERDICTS_A_TURN.set(verdicts);
        Self
    }
}

impl Drop for Few {
    fn drop(&mut self) {
        VERDICTS_A_TURN.set(usize::MAX);
    }
}

/// The holes that a client sends again at once: fragments left out below one that the receipt names and that left from the same port, eight or a multiple of eight above.
fn shown_lost(ack: &Header) -> Vec<u32> {
    let (base, mask) = (ack.index, ack.offset);
    let named =
        |index: u32| index > base && index <= base + 64 && mask >> (index - base - 1) & 1 == 1;
    (base..base + 64)
        .filter(|&hole| !named(hole) && (hole + 8..base + 65).step_by(8).any(named))
        .collect()
}

/// Bursts the fragments `sent` of a body of thirty into an owner with one checking thread and takes `few` verdicts a turn. Returns the receipts of those turns.
fn receipts_of_a_burst(
    scene: &mut Scene<'_, '_>,
    (upload, object): (Upload, &[u8]),
    sent: impl Iterator<Item = u32>,
    few: usize,
) -> Vec<Header> {
    let held = Held::hold();
    for index in sent {
        let (header, body) = piece(scene, upload, object, index);
        scene.inject_edited(upload.peer, &header, &body, |_| {});
    }
    scene.turns(2);
    scene.replies(upload.peer);
    drop(held);
    let _few = Few::a_turn(few);
    let mut receipts = Vec::new();
    let mut turns = 0;
    let owes = |scene: &Scene<'_, '_>| scene.owner.uploads_and_hits_owed()[0].iter().sum::<u64>();
    assert!(
        owes(scene) > 0,
        "premise: a checker holds fragments of the burst"
    );
    while owes(scene) > 0 {
        turns += 1;
        assert!(turns < 10_000, "the checks of the burst end");
        scene.turns(1);
        let replies = scene.replies(upload.peer);
        receipts.extend(
            replies
                .into_iter()
                .filter(|reply| reply.kind == Kind::PutAck),
        );
    }
    receipts
}

#[test]
fn a_receipt_shows_no_loss_of_a_fragment_that_is_here_and_waits_for_its_check() {
    for ahead in [false, true] {
        for few in [1, 2, 3, 5] {
            scene_of_window(THIRTY_TWO, |mut scene| {
                scene.owner.lend_ahead(ahead);
                let object = payload(30 * 8_192, 4330);
                let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
                let burst = (upload, &object[..]);
                let receipts = receipts_of_a_burst(&mut scene, burst, 0..count, few);
                let row = format!("lent ahead {ahead}, {few} verdicts a turn");
                for ack in &receipts {
                    assert_eq!(shown_lost(ack), Vec::<u32>::new(), "{row}: {ack:?}");
                }
                scene.turns(20);
                assert_eq!(scene.owner.put_report().published, 1, "{row}");
                scene.reopen(OTHER);
                assert_eq!(scene.fetch(5), object, "{row}");
            });
        }
    }
}

#[test]
fn a_receipt_shows_a_lost_fragment_once_a_later_one_of_its_port_is_checked() {
    const LOST: u32 = 9;
    for ahead in [false, true] {
        scene_of_window(THIRTY_TWO, |mut scene| {
            scene.owner.lend_ahead(ahead);
            let object = payload(30 * 8_192, 4331);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            let burst = (upload, &object[..]);
            let sent = (0..count).filter(|index| *index != LOST);
            let receipts = receipts_of_a_burst(&mut scene, burst, sent, 2);
            let shown: Vec<_> = receipts.iter().map(shown_lost).collect();
            assert!(
                shown
                    .iter()
                    .all(|lost| lost.iter().all(|index| *index == LOST)),
                "{shown:?}"
            );
            assert_eq!(
                shown.last(),
                Some(&vec![LOST]),
                "lent ahead {ahead}: {shown:?}"
            );
            let (header, body) = piece(&mut scene, upload, &object, LOST);
            scene.inject_edited(OTHER, &header, &body, |_| {});
            scene.turns(20);
            assert_eq!(scene.owner.put_report().published, 1);
            scene.reopen(OTHER);
            assert_eq!(scene.fetch(5), object);
        });
    }
}

#[test]
fn a_fragment_whose_check_fails_is_a_loss_in_the_receipts_behind_it() {
    const WRONG: u32 = 9;
    scene_of_window(THIRTY_TWO, |mut scene| {
        scene.owner.lend_ahead(false);
        let object = payload(30 * 8_192, 4332);
        let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let (header, body) = piece(&mut scene, upload, &object, WRONG);
        let sealed = scene.sealed(OTHER, &header, &body, |_| {});
        let wrong = wrongly_tagged(&scene, OTHER, &sealed);
        scene.nets[OTHER].borrow_mut().inject(1, &wrong);
        let burst = (upload, &object[..]);
        let sent = (0..count).filter(|index| *index != WRONG);
        let receipts = receipts_of_a_burst(&mut scene, burst, sent, 2);
        scene.turns(4);
        let mut shown: Vec<_> = receipts.iter().map(shown_lost).collect();
        let late = scene.replies(OTHER);
        let late = late.iter().filter(|reply| reply.kind == Kind::PutAck);
        shown.extend(late.map(shown_lost));
        assert!(
            shown
                .iter()
                .all(|lost| lost.iter().all(|index| *index == WRONG)),
            "{shown:?}"
        );
        assert_eq!(shown.last(), Some(&vec![WRONG]), "{shown:?}");
        scene.inject_edited(OTHER, &header, &body, |_| {});
        scene.turns(20);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_receipt_shows_no_loss_of_a_fragment_that_the_drive_took_ahead_of_its_verdict() {
    const LATER: u32 = 8;
    scene_of_window(THIRTY_TWO, |mut scene| {
        let object = payload(30 * 8_192, 4333);
        let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        send(&mut scene, upload, &object, LATER..LATER + 1);
        let acks = |scene: &mut Scene<'_, '_>| {
            let replies = scene.replies(OTHER).into_iter();
            let acks = replies.filter(|reply| reply.kind == Kind::PutAck);
            acks.collect::<Vec<_>>()
        };
        let alone = acks(&mut scene);
        assert_eq!(
            alone.last().map(shown_lost),
            Some(vec![0]),
            "premise: fragment 0 has not arrived, and a later one of its port is named"
        );
        let before = written(&scene);
        let held = Held::hold();
        send(&mut scene, upload, &object, 0..1);
        for index in 1..LATER {
            send(&mut scene, upload, &object, index..index + 1);
        }
        assert!(written(&scene) > before, "premise: the drive took a piece");
        for ack in &acks(&mut scene) {
            assert_eq!(shown_lost(ack), Vec::<u32>::new(), "{ack:?}");
        }
        drop(held);
        send(&mut scene, upload, &object, LATER + 1..count);
        scene.turns(20);
        assert_eq!(scene.owner.put_report().published, 1);
        scene.reopen(OTHER);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_turn_behind_a_copied_fragment_s_verdict_leaves_the_verdicts_of_a_stream_again() {
    scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        check_on(&mut scene, 1);
        let (object, short) = (payload(253_888, 4520), payload(12_000, 4521));
        let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        let (small, count) = ready(&mut scene, PEER, request(1, 1), 6, &short);
        assert_eq!(count, 2, "premise: the small body is two fragments");
        inject(&mut scene, small, &short, 0..count);
        let now = scene.turn * 100;
        let sent = poll_with(&mut scene, None, now).0;
        assert_eq!(
            sent, 0,
            "premise: the owner copies this body, so its write waits for its checks"
        );
        checked(&scene);
        let (sent, taken, _) = poll_with(&mut scene, Some((stream, &object[..], 0)), now + 1);
        assert!(
            sent >= 1 && taken >= 2,
            "premise: the turn takes the copied fragments' verdicts and sends their write: {sent} {taken}"
        );
        let left = [1, 2].map(|index| {
            checked(&scene);
            let piece = Some((stream, &object[..], index));
            poll_with(&mut scene, piece, now + 1 + u64::from(index)).1
        });
        assert_eq!(
            left,
            [0, 0],
            "no copied fragment's verdict is out, so each turn that takes a fragment of the stream leaves the verdicts"
        );
    });
}

/// An owner of `config` with `threads` checking threads, on a volume whose retired allowance holds twice as many of the
/// largest objects, of `fragments` fragments, as the owner admits PUTs.
fn scene_granting(
    config: OwnerConfig,
    (fragments, threads): (usize, usize),
    body: impl FnOnce(Scene<'_, '_>),
) {
    let shape = Shape {
        units: 960,
        slots: 16,
    };
    let largest = (fragments + 1) * FRAGMENT_LEN as usize;
    let puts = config.put.puts;
    let retiring = (u64::from(2 * puts), 1);
    let fills = puts as usize + 2;
    let storage = sequence_storage_retiring(largest, shape, (6, puts, fills), retiring);
    scene_roomy_capped(storage, config, None, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        check_on(&mut scene, threads);
        body(scene);
    });
}

/// [`scene_granting`] whose window holds every fragment of the largest body.
fn scene_of_whole_grants(threads: usize, body: impl FnOnce(Scene<'_, '_>)) {
    scene_granting(THIRTY_TWO, (32, threads), body);
}

/// Runs a turn that reaches the maintenance stage, and one a microsecond later that answers the PREPARE of an upload
/// of `object` with its PUT READY. Returns the upload and the time of that turn.
fn readied_at(
    scene: &mut Scene<'_, '_>,
    (peer, at, name): (usize, u64, u8),
    object: &[u8],
) -> (Upload, u64) {
    let serial = scene.begin(peer, at, name);
    let called = scene.turn * 100 + DUE_US;
    turn_at(scene, called);
    assert_eq!(scene.owner.maintain_passed(), 0, "premise: a call");
    let first = ready_turn(scene, (peer, at, name, serial), object.len(), called + 1);
    let upload = Upload {
        peer,
        at,
        serial,
        name,
        first,
    };
    (upload, called + 1)
}

/// One turn at `now_us` that answers the PREPARE of a longer body with a PUT READY. Returns the length of its first
/// fragment.
fn ready_turn(
    scene: &mut Scene<'_, '_>,
    (peer, at, name, serial): (usize, u64, u8, u64),
    len: usize,
    now_us: u64,
) -> usize {
    let shape = prepare(serial, len as u32, 60_000);
    let header = scene.frame(peer, Kind::PutPrepare, at, name, shape);
    scene.inject(peer, &header);
    turn_at(scene, now_us);
    let ready = scene.replies(peer).pop().expect("a reply");
    assert_eq!(ready.kind, Kind::PutReady, "premise");
    assert!(ready.count > 2, "premise: a longer body");
    8192 - ready.offset as usize
}

/// The microseconds behind `from` at which a turn reached the maintenance stage, over turns of one microsecond up to
/// `until`, each behind what `arrives` sends.
fn stages(
    scene: &mut Scene<'_, '_>,
    (from, until): (u64, u64),
    mut arrives: impl FnMut(&mut Scene<'_, '_>, u64),
) -> Vec<u64> {
    let mut reached = Vec::new();
    for us in 1..=until {
        arrives(scene, us);
        turn_at(scene, from + us);
        if scene.owner.maintain_passed() == 0 {
            reached.push(us);
        }
    }
    reached
}

/// The stage waits for a longer body until 32 us behind its own last turn, whether no fragment came or half of them,
/// and every later turn reaches it. That turn is one microsecond ahead of the PUT READY. A form that waits for as long as
/// the body does reaches it only every 32 us. Every turn reaches it on an owner with no checking thread, and beside a body
/// of more than one window, which pauses for its acknowledgments.
#[test]
fn a_longer_body_that_stops_defers_the_maintenance_stage_for_32_us_from_its_ready() {
    for (config, threads, sent, first) in [
        (THIRTY_TWO, 1, 0, 31),
        (THIRTY_TWO, 1, 16, 31),
        (THIRTY_TWO, 0, 0, 1),
        (SIXTEEN, 1, 0, 1),
    ] {
        let window = config.put.window;
        scene_granting(config, (32, threads), |mut scene| {
            let object = payload(253_888, 4601);
            let (upload, from) = readied_at(&mut scene, (OTHER, request(1, 1), 5), &object);
            inject(&mut scene, upload, &object, 0..sent);
            let reached = stages(&mut scene, (from, 40), |_, _| {});
            let late: Vec<u64> = (first..=40).collect();
            assert_eq!(
                reached, late,
                "{threads} threads, a window of {window}, {sent} fragments came"
            );
        });
    }
}

/// The maintenance stage last ran 1 µs before PUT READY. Fragment turns pass the stage while fewer than 32 µs have elapsed since its last run; the first turn at or beyond 32 µs runs the stage and resets the interval.
#[test]
fn a_fragment_of_a_longer_body_passes_no_turn_32_us_behind_the_maintenance_stage_s_last() {
    let rows: [(&[u64], &[u64]); 2] = [
        (&[31, 32, 33, 34, 35, 36, 37], &[32, 37]),
        (&[11, 21, 31, 41, 51, 61, 71, 81], &[41, 81]),
    ];
    for (turns, expected) in rows {
        scene_of_whole_grants(1, |mut scene| {
            let object = payload(253_888, 4608);
            let (upload, from) = readied_at(&mut scene, (OTHER, request(1, 1), 5), &object);
            let stage = from - 1;
            let mut reached = Vec::new();
            for (index, us) in (0..).zip(turns) {
                inject(&mut scene, upload, &object, index..index + 1);
                turn_at(&mut scene, stage + us);
                if scene.owner.maintain_passed() == 0 {
                    reached.push(*us);
                }
            }
            assert_eq!(reached, expected, "a fragment in each turn of {turns:?}");
        });
    }
}

/// `turns` turns, each behind the checking threads' answers to all that earlier turns handed them, so the count of turns
/// holds however late the host runs those threads.
fn answered_turns(scene: &mut Scene<'_, '_>, turns: u32) {
    for _ in 0..turns {
        checked(scene);
        scene.turns(1);
    }
}

/// An owner follows a largest body from its PUT READY to its end and no further, with one checking thread and with
/// none. A form that lets go of a body only where it asks for its write commands follows it for good on the owner with
/// none, which asks for them in no turn.
#[test]
fn an_owner_follows_a_longer_body_no_further_than_its_end() {
    for threads in [0, 1] {
        scene_of_whole_grants(threads, |mut scene| {
            let object = payload(253_888, 4607);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert!(scene.owner.follows_body(), "{threads} threads: premise");
            for from in (0..count).step_by(4) {
                inject(&mut scene, upload, &object, from..from + 4);
                scene.turns(1);
            }
            answered_turns(&mut scene, 10);
            assert_eq!(scene.owner.put_report().published, 1, "{threads} threads");
            assert!(!scene.owner.follows_body(), "{threads} threads");
        });
    }
}

/// Four fragments a turn: the stage waits until the turn that sends the body's last write command, which is the
/// eighth. A form with the bound of four turns alone reaches it in the fourth.
#[test]
fn a_longer_body_defers_the_maintenance_stage_to_the_turn_of_its_last_write_command() {
    scene_of_whole_grants(1, |mut scene| {
        let object = payload(253_888, 4602);
        let (upload, from) = readied_at(&mut scene, (OTHER, request(1, 1), 5), &object);
        let mut writes = vec![written(&scene)];
        let mut last = 0;
        let reached = stages(&mut scene, (from, 10), |scene, us| {
            writes.push(written(scene));
            let next = 4 * us as u32;
            if next <= 32 {
                inject(scene, upload, &object, next - 4..next);
            }
        });
        for turn in 1..writes.len() - 1 {
            if writes[turn + 1] > writes[turn] {
                last = turn;
            }
        }
        assert_eq!(last, 8, "premise: {writes:?}");
        assert_eq!(reached, [8, 9, 10]);
    });
}

/// Longer bodies that follow one another with no pause defer the stage to 32 us behind its last turn, and so does the
/// newest one again. A form that counts from the newest PUT READY alone reaches it first at 72 us.
#[test]
fn longer_bodies_with_no_pause_between_them_defer_the_maintenance_stage_for_32_us_each_time() {
    scene_of_whole_grants(1, |mut scene| {
        let object = payload(20_000, 4603);
        let later = [(OTHER, request(0, 1), 6), (PEER, request(1, 1), 7)]
            .map(|(peer, at, name)| (peer, at, name, scene.begin(peer, at, name)));
        let (_, from) = readied_at(&mut scene, (OTHER, request(1, 1), 5), &object);
        let mut reached = Vec::new();
        for us in 1..=80 {
            match us {
                20 => drop(ready_turn(&mut scene, later[0], object.len(), from + us)),
                40 => drop(ready_turn(&mut scene, later[1], object.len(), from + us)),
                _ => turn_at(&mut scene, from + us),
            }
            if scene.owner.maintain_passed() == 0 {
                reached.push(us);
            }
        }
        // The stage's last turn is one microsecond ahead of `from`.
        assert_eq!(reached[..2], [31, 63], "{reached:?}");
    });
}

/// Beside a longer body that waits for its fragments, the turn whose PREPARE claims a second largest record reaches
/// the maintenance stage, and so does the turn whose PREPARE is the eighth behind the last call. A form without the
/// two limits reaches it at 32 us.
#[test]
fn a_second_largest_record_or_an_eighth_prepare_ends_the_deferral_of_a_longer_body_in_its_turn() {
    for (second, reached_at) in [(253_888, 5), (900, 7)] {
        scene_of_whole_grants(1, |mut scene| {
            let object = payload(253_888, 4604);
            let at = request(1, 1);
            let serial = scene.begin(PEER, at, 6);
            let (_, from) = readied_at(&mut scene, (OTHER, request(1, 1), 5), &object);
            let reached = stages(&mut scene, (from, 10), |scene, us| {
                if second == 900 || us == 5 {
                    let shape = prepare(serial, second, 60_000);
                    let header = scene.frame(PEER, Kind::PutPrepare, at, 6, shape);
                    scene.inject(PEER, &header);
                }
            });
            assert_eq!(reached.first(), Some(&reached_at), "{second}: {reached:?}");
        });
    }
}

#[test]
fn an_eighth_prepare_ends_the_deferral_that_a_fragment_in_each_turn_holds() {
    for (prepares, expected) in [(4, vec![2, 4]), (3, vec![3]), (0, vec![5])] {
        scene_of_sixteen_with_room(1, |mut scene| {
            let object = payload(253_888, 4527);
            let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            let at = request(1, 1);
            let serial = scene.begin(PEER, at, 6);
            let from = scene.turn * 100 + DUE_US;
            turn_at(&mut scene, from);
            assert_eq!(scene.owner.maintain_passed(), 0, "premise: a call");
            assert!(
                !scene.owner.follows_body(),
                "premise: a body of two windows"
            );
            let reached = stages(&mut scene, (from, 5), |scene, us| {
                inject(scene, stream, &object, us as u32 - 1..us as u32);
                for _ in 0..prepares {
                    let shape = prepare(serial, 900, 60_000);
                    let header = scene.frame(PEER, Kind::PutPrepare, at, 6, shape);
                    scene.inject(PEER, &header);
                }
            });
            assert_eq!(reached, expected, "{prepares} PREPAREs in each turn");
        });
    }
}

/// A largest body whose first two fragments came with its PREPARE, ahead of the grant, defers the stage as one that a
/// PUT READY asked for its fragments does. A form that follows only the second reaches the stage in every turn.
#[test]
fn a_longer_body_with_fragments_ahead_of_its_grant_defers_the_maintenance_stage_for_32_us() {
    let config = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ahead_large: 2,
            ..THIRTY_TWO.put
        },
        ..THIRTY_TWO
    };
    scene_granting(config, (32, 1), |mut scene| {
        let (object, at) = (payload(253_888, 4605), request(1, 1));
        let from = scene.turn * 100 + DUE_US;
        turn_at(&mut scene, from - 1);
        assert_eq!(scene.owner.maintain_passed(), 0, "premise: a call");
        let upload = Upload {
            peer: OTHER,
            at,
            serial: 0,
            name: 5,
            first: 7_956,
        };
        let begin = scene.frame(OTHER, Kind::PutBegin, at, 5, |_| {});
        let lengths = scene.frame(OTHER, Kind::PutPrepare, at, 5, |header| {
            prepare(0, object.len() as u32, 60_000)(header);
            (header.flags, header.grant) = (PUT_AHEAD, 2);
            (header.count, header.offset) = (32, 8_192 - upload.first as u64);
        });
        scene.inject(OTHER, &begin);
        scene.inject(OTHER, &lengths);
        for index in 0..2 {
            let (data, body) = piece(&mut scene, upload, &object, index);
            let flags = PUT_AHEAD;
            scene.inject_edited(OTHER, &Header { flags, ..data }, &body, |_| {});
        }
        turn_at(&mut scene, from);
        let ready = scene.replies(OTHER)[0];
        assert_eq!((ready.kind, ready.flags), (Kind::PutReady, PUT_AHEAD));
        let reached = stages(&mut scene, (from, 40), |_, _| {});
        assert_eq!(reached, Vec::from_iter(31..=40));
    });
}

/// Two clients send BEGINs, PREPAREs of four lengths, fragments, CANCELs and GETs at random, in turns of one microsecond.
/// No two turns that reach the maintenance stage lie more than 32 us apart. A form that counts from a body's PUT READY
/// alone lets them lie further apart.
#[test]
fn whatever_two_clients_send_the_maintenance_stage_is_reached_every_32_us() {
    #[derive(Clone, Copy)]
    enum At {
        Vacant,
        Begun,
        Asked(u64),
        Ready(Upload, u32, u32),
    }
    let lens = [900, 12_000, 20_000, 253_888];
    let bodies = lens.map(|len| payload(len, 4606));
    let mut longest = 0;
    for seed in 0..12 {
        scene_of_whole_grants(1, |mut scene| {
            let mut draw = SplitMix64::new(seed);
            let mut slots = [(OTHER, 0), (OTHER, 1), (PEER, 0), (PEER, 1)]
                .map(|(peer, slot)| (peer, slot, 1_u64, At::Vacant, 0));
            let mut now = scene.turn * 100 + DUE_US;
            turn_at(&mut scene, now);
            let mut reached = now;
            for _ in 0..3_000 {
                for (index, (peer, slot, generation, at, body)) in slots.iter_mut().enumerate() {
                    let (named, name) = (request(*slot, *generation), 20 + index as u8);
                    let chance = draw.next_u64() % 16;
                    match *at {
                        At::Vacant if chance < 2 => {
                            *body = (draw.next_u64() % 4) as usize;
                            let begin = scene.frame(*peer, Kind::PutBegin, named, name, |_| {});
                            scene.inject(*peer, &begin);
                            *at = At::Begun;
                        }
                        At::Asked(serial) if chance < 4 => {
                            let shape = prepare(serial, lens[*body] as u32, 60_000);
                            let asked = scene.frame(*peer, Kind::PutPrepare, named, name, shape);
                            scene.inject(*peer, &asked);
                        }
                        At::Ready(upload, count, sent) => {
                            let more = (sent + (draw.next_u64() % 4) as u32).min(count);
                            inject(&mut scene, upload, &bodies[*body], sent..more);
                            *at = At::Ready(upload, count, more);
                            if draw.next_u64().is_multiple_of(64) {
                                let end = cancel(upload.serial);
                                let end = scene.frame(*peer, Kind::PutCancel, named, name, end);
                                scene.inject(*peer, &end);
                            }
                        }
                        _ => {}
                    }
                }
                if draw.next_u64().is_multiple_of(4) {
                    let get = scene.get(PEER, request(2, now), 9);
                    scene.inject(PEER, &get);
                }
                now += 1;
                turn_at(&mut scene, now);
                checked(&scene);
                if scene.owner.maintain_passed() == 0 {
                    longest = longest.max(now - reached);
                    reached = now;
                }
                for peer in [OTHER, PEER] {
                    for reply in scene.replies(peer) {
                        let of = slots.iter_mut().enumerate().find(
                            |(_, (at_peer, slot, generation, ..))| {
                                *at_peer == peer && reply.request == request(*slot, *generation)
                            },
                        );
                        let Some((index, (_, slot, generation, at, _))) = of else {
                            continue;
                        };
                        match reply.kind {
                            Kind::PutAuthority => *at = At::Asked(reply.allocation),
                            Kind::PutReady if !matches!(at, At::Ready(..)) => {
                                let upload = Upload {
                                    peer,
                                    at: request(*slot, *generation),
                                    serial: reply.allocation,
                                    name: 20 + index as u8,
                                    first: 8_192 - reply.offset as usize,
                                };
                                *at = At::Ready(upload, reply.count, 0);
                            }
                            Kind::PutResult | Kind::PutError => {
                                *generation += 1;
                                *at = At::Vacant;
                            }
                            _ => {}
                        }
                    }
                }
            }
            assert!(
                scene.owner.put_report().published > 20,
                "premise, seed {seed}"
            );
        });
    }
    assert!(longest > MAINTAIN_PASS_US, "premise: {longest} us at most");
    assert!(longest <= MAINTAIN_BODY_US, "{longest} us");
}

/// The owner of [`THIRTY_TWO`] with room for eight uploads.
const EIGHT_WHOLE: OwnerConfig = OwnerConfig {
    batch: THIRTY_TWO.batch,
    caps: Caps {
        window: THIRTY_TWO.caps.window,
        ..EIGHT.caps
    },
    put: PutConfig {
        window: THIRTY_TWO.put.window,
        copy_bytes: THIRTY_TWO.put.copy_bytes,
        ..EIGHT.put
    },
    ..EIGHT
};

/// The turns, from the first, that hand fragments to the checking thread, each with whether it does so behind its
/// write commands, and the write commands of each turn. Each turn follows what `arrives` sends.
fn hand_overs(
    scene: &mut Scene<'_, '_>,
    turns: u32,
    mut arrives: impl FnMut(&mut Scene<'_, '_>, u32),
) -> (Vec<(u32, bool)>, Vec<u64>) {
    let (mut handed, mut sent) = (Vec::new(), Vec::new());
    for turn in 1..=turns {
        arrives(scene, turn);
        let before = written(scene);
        record();
        scene.turns(1);
        let steps = recorded();
        let at = |step: Step| steps.iter().position(|taken| *taken == step);
        if let Some(place) = at(Step::Handed) {
            handed.push((turn, Some(place) > at(Step::Progress)));
        }
        sent.push(written(scene) - before);
        checked(scene);
    }
    (handed, sent)
}

/// Four fragments of a largest body a turn. The checking thread gets all of them in the turn of the body's last write
/// command, behind it. Where the body stops half way, it gets them in the first turn that takes none, and the owner
/// acknowledges them. A form that hands over in each turn does so eight times ahead of the turn's commands, and one that
/// waits for a turn with no fragment does so in the ninth.
#[test]
fn a_longer_body_s_fragments_go_to_the_checking_thread_behind_its_last_write_command() {
    for (last, expected) in [(8, 8), (4, 5)] {
        scene_of_whole_grants(1, |mut scene| {
            let object = payload(253_888, 4611);
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert_eq!(count, 32, "premise");
            let (handed, sent) = hand_overs(&mut scene, 9, |scene, turn| {
                if turn <= last {
                    inject(scene, upload, &object, 4 * turn - 4..4 * turn);
                }
            });
            assert_eq!(handed, [(expected, true)], "{last} turns with fragments");
            assert_eq!(sent[8], 0, "premise: {sent:?}");
            assert_eq!(sent[7] > 0, last == 8, "premise: {sent:?}");
            if last == 8 {
                scene.turns(8);
                assert_eq!(scene.owner.put_report().published, 1);
                scene.reopen(OTHER);
                assert_eq!(scene.fetch(5), object);
            } else {
                assert_eq!(acks(&scene.replies(OTHER)).last(), Some(&16));
            }
        });
    }
}

/// Four fragments of a long body a turn beside uploads that have begun. With four uploads live, the checking thread
/// gets the fragments behind the body's last write command. With five, each turn hands its own over as it took them, so
/// a closed load of many bodies gets its acknowledgments as fast as its fragments are checked. So does each turn of an
/// owner whose kind holds none, with the body alone. A form without the count of uploads holds them in all three.
#[test]
fn a_fifth_upload_ends_the_hold_of_a_longer_body_s_fragments() {
    let at_once = || (1..=4).map(|turn| (turn, false)).collect();
    for (held_uploads, beside, expected) in [
        (4, 3, vec![(4, true)]),
        (4, 4, at_once()),
        (0, 0, at_once()),
    ] {
        let config = OwnerConfig {
            held_uploads,
            ..EIGHT_WHOLE
        };
        scene_granting(config, (16, 1), |mut scene| {
            let object = payload(125_000, 4612);
            for n in 0..beside {
                scene.begin(PEER, request(n, 1), 10 + n as u8);
            }
            let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            assert_eq!(count, 16, "premise");
            let (handed, _) = hand_overs(&mut scene, 5, |scene, turn| {
                if turn <= 4 {
                    inject(scene, upload, &object, 4 * turn - 4..4 * turn);
                }
            });
            assert_eq!(
                handed, expected,
                "{beside} uploads beside the body of an owner that holds beside {held_uploads}"
            );
        });
    }
}

/// A body of two fragments comes with the second turn of a largest body. That turn hands over at once, ahead of its
/// commands, so the short body's verdict waits for no stream. A form that holds every fragment hands over once, in the
/// eighth turn.
#[test]
fn a_short_body_s_fragments_go_to_the_checking_thread_in_the_turn_that_takes_them() {
    for (copies, by_run) in [(1, 0), (2, 2)] {
        scene_of_whole_grants(1, |mut scene| {
            let (object, short) = (payload(253_888, 4613), payload(12_000, 4614));
            let (small, count) = ready(&mut scene, PEER, request(1, 1), 6, &short);
            assert_eq!(count, 2, "premise: the short body is two fragments");
            let (stream, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            let mut runs = Vec::new();
            let (handed, _) = hand_overs(&mut scene, 9, |scene, turn| {
                runs.push(scene.owner.report().run_fragments);
                if turn == 2 {
                    inject_copies(scene, small, &short, copies);
                }
                if turn <= 8 {
                    inject(scene, stream, &object, 4 * turn - 4..4 * turn);
                }
            });
            assert_eq!(runs[2] - runs[1], by_run, "premise: {copies} copies");
            assert_eq!(handed, [(2, false), (8, true)], "{copies} copies");
        });
    }
}

#[test]
fn a_short_or_copied_body_s_early_fragments_go_to_the_checking_thread_in_the_turn_of_the_grant() {
    let config = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ahead_large: 2,
            ..THIRTY_TWO.put
        },
        ..THIRTY_TWO
    };
    for (len, sends_ahead, premise, at_once) in [
        (12_000, true, (2, false), true),
        (20_000, true, (3, false), false),
        (20_000, false, (3, false), true),
        (262_144, true, (32, true), true),
    ] {
        scene_granting(config, (32, 1), |mut scene| {
            let (object, early) = (payload(253_888, 4619), payload(len, 4620));
            let (stream, _) = ready(&mut scene, OTHER, request(0, 1), 6, &object);
            let to_ready = |scene: &Scene<'_, '_>| scene.owner.put_report().begin_to_ready_us;
            let (before, mut granted) = (to_ready(&scene), None);
            let (handed, _) = hand_overs(&mut scene, 7, |scene, turn| {
                if to_ready(scene) > before {
                    granted.get_or_insert((turn - 1, true));
                }
                let open = if turn == 2 { 0 } else { u32::MAX };
                scene.owner.bound_open_writes(open);
                if turn == 2 {
                    scene.owner.lend_ahead(sends_ahead);
                    let (upload, count) = asked_ahead(scene, &early, 2);
                    let copied = upload.first == FRAGMENT_LEN as usize;
                    assert_eq!((count, copied), premise, "premise: {len} bytes");
                    inject(scene, upload, &early, 0..2);
                }
                if turn <= 6 {
                    inject(scene, stream, &object, 4 * turn - 4..4 * turn);
                }
            });
            let granted = granted.expect("premise: a grant");
            assert!((3..7).contains(&granted.0), "premise: {granted:?}");
            let expected =
                Vec::from_iter(at_once.then_some(granted).into_iter().chain([(7, true)]));
            assert_eq!(
                handed, expected,
                "{len} bytes on a volume that sends ahead of a check: {sends_ahead}"
            );
        });
    }
}

/// An owner that closes or drains while it holds fragments from the checking thread gives their packets back.
#[test]
fn an_owner_that_closes_or_drains_over_held_fragments_gives_their_packets_back() {
    for close in [false, true] {
        scene_of_whole_grants(1, |mut scene| {
            let object = payload(253_888, 4615);
            let before = free(&scene);
            let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            let (handed, _) = hand_overs(&mut scene, 2, |scene, turn| {
                inject(scene, upload, &object, 4 * turn - 4..4 * turn);
            });
            assert_eq!(handed, [], "premise: the owner holds eight fragments");
            assert_eq!(free(&scene), before - 8, "premise: with their packets");
            let now = scene.turn * 100;
            match close {
                true => drop(scene.owner.close(now)),
                false => scene.owner.drain(DrainStage::Fills, now),
            }
            for _ in 0..4 {
                scene.turns(1);
                checked(&scene);
            }
            assert_eq!(free(&scene), before, "close {close}");
        });
    }
}

/// A body of four fragments that the owner copies, two a turn: each turn hands over at once, since the body's write
/// waits for the checks. A form that holds them for the write hands over in the third turn.
#[test]
fn a_copied_body_s_fragments_go_to_the_checking_thread_in_the_turn_that_takes_them() {
    scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        check_on(&mut scene, 1);
        let object = payload(28_000, 4616);
        let (upload, count) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
        assert_eq!(count, 4, "premise");
        let (handed, sent) = hand_overs(&mut scene, 4, |scene, turn| {
            if turn <= 2 {
                inject(scene, upload, &object, 2 * turn - 2..2 * turn);
            }
        });
        assert_eq!(sent[0], 0, "premise: the first write waits for a check");
        assert_eq!(handed, [(1, false), (2, false)]);
    });
}

/// A GET of a small object comes with the fragments of a largest body, in each of the body's last four turns. The turn
/// that takes both sends the GET's read, and the answer leaves in as many turns as with no body beside it. A form whose
/// receive step hands over what earlier turns held does so in the GET's turn, ahead of the GET's read.
#[test]
fn a_get_beside_held_fragments_is_read_and_answered_in_the_turns_of_a_get_alone() {
    let answered = |get_at: u32, beside: bool| {
        let mut found = (None, None);
        scene_of_whole_grants(1, |mut scene| {
            let (small, object) = (payload(1_000, 4617), payload(253_888, 4618));
            let (seed, count) = ready(&mut scene, PEER, request(0, 1), 8, &small);
            fragments(&mut scene, seed, &small, 0..count);
            scene.turns(8);
            assert!(scene.visible(8), "premise: the object of the hit");
            let (upload, _) = ready(&mut scene, OTHER, request(1, 1), 5, &object);
            scene.turns(4);
            scene.sent(PEER);
            let before = scene.owner.volume_report().reads_submitted;
            let (handed, _) = hand_overs(&mut scene, 12, |scene, turn| {
                let sent = scene.sent(PEER);
                if sent.iter().any(|frame| frame.kind == Kind::Data) {
                    found.1.get_or_insert(turn - 1 - get_at);
                }
                if scene.owner.volume_report().reads_submitted > before {
                    found.0.get_or_insert(turn - 1 - get_at);
                }
                if turn == get_at {
                    let get = scene.get(PEER, request(0, 2), 8);
                    scene.inject(PEER, &get);
                }
                if beside && turn <= 8 {
                    inject(scene, upload, &object, 4 * turn - 4..4 * turn);
                }
            });
            let held = beside.then_some((8, true));
            assert_eq!(handed, Vec::from_iter(held), "a GET in turn {get_at}");
        });
        found
    };
    for get_at in 5..=8 {
        let alone = answered(get_at, false);
        assert_eq!(alone.0, Some(0), "premise: a read in the GET's own turn");
        assert!(alone.1.is_some(), "premise: an answer");
        assert_eq!(answered(get_at, true), alone, "a GET in turn {get_at}");
    }
}

/// An owner with the batch, the window, the commands and the copy budget of a plan, over a volume of a rotating disk,
/// whose writes join and list no packet. Four uploads fill their windows while the volume has no write room: 64
/// fragments wait, and a turn's budget holds 17. Behind the stop the turns copy them all, each at most its budget. A
/// form that lends the fragments to such a volume debits the first one of each upload alone and copies the others past
/// the budget.
#[test]
fn a_turn_over_a_volume_that_lists_no_packet_copies_at_most_its_budget_behind_a_stop_of_its_writes()
{
    const WINDOW: u32 = 16;
    let planned = OwnerConfig {
        batch: 16,
        caps: Caps {
            window: WINDOW,
            ..EIGHT.caps
        },
        put: PutConfig {
            window: WINDOW,
            copy_bytes: 17 * FRAGMENT_LEN as usize,
            commands: 8,
            command_bytes: 1 << 20,
            ..EIGHT.put
        },
        ..EIGHT
    };
    let _kind = crate::storage::volume_fixture::OfKind::hold(|facts| {
        facts.kind = crate::bind::DeviceKind::Hdd;
    });
    let shape = Shape {
        units: 960,
        slots: 16,
    };
    let largest = 33 * FRAGMENT_LEN as usize;
    let storage = sequence_storage_changed(largest, shape, (10, 8, 10), (2, 1), |volume| {
        volume.write_join = crate::storage::volume_fixture::BUFFER;
    });
    scene_roomy_capped(storage, planned, None, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let objects: Vec<_> = (0..4).map(|n| payload(253_888, 4_701 + n)).collect();
        let uploads: Vec<_> = (0..4)
            .map(|n| {
                let name = 5 + n as u8;
                ready(
                    &mut scene,
                    OTHER,
                    request(n, 9),
                    name,
                    &objects[usize::from(n)],
                )
            })
            .collect();
        let turn = |scene: &mut Scene<'_, '_>| {
            let (before, _) = crate::storage::LENT.get();
            scene.turns(1);
            copied_in_turn(scene, before)
        };
        let send = |scene: &mut Scene<'_, '_>, pieces: Range<u32>| {
            for ((upload, count), object) in uploads.iter().zip(&objects) {
                inject(scene, *upload, object, pieces.start..pieces.end.min(*count));
            }
        };
        scene.owner.bound_open_writes(0);
        for at in 0..WINDOW / 4 {
            send(&mut scene, 4 * at..4 * at + 4);
            assert_eq!(turn(&mut scene), 0, "premise: no write room, no copy");
        }
        scene.owner.bound_open_writes(u32::MAX);
        let copied: Vec<_> = (0..8).map(|_| turn(&mut scene)).collect();
        let budget = planned.put.copy_bytes;
        assert!(copied.iter().all(|turn| *turn <= budget), "{copied:?}");
        let held = (4 * WINDOW * FRAGMENT_LEN) as usize;
        assert_eq!(copied.iter().sum::<usize>(), held, "{copied:?}");
        for at in WINDOW / 4..8 {
            send(&mut scene, 4 * at..4 * at + 4);
            assert!(turn(&mut scene) <= budget);
        }
        scene.turns(40);
        assert_eq!(scene.owner.put_report().published, 4);
    });
}
