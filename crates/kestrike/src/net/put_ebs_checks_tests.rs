use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::frame::{Header, Kind, PUT_AHEAD, Status, encode_with_body_crc};
use super::owner::{HELD_PLACES, HOLD_VERDICTS, OwnerConfig};
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::packet::{PacketLease, PacketUse};
use super::put::PutConfig;
use super::put_tests::{PATIENCE, Scene, prepare, request, scene_roomy, scene_roomy_on};
use super::put_turn_tests::{Upload, errors, forged, piece, ready, results};
use crate::storage::{AttachShape, CpuSet, Crc32c, EngineBudget, IO_UNIT};

const PEER: usize = 1;
const NAME: u8 = 5;
const LARGE: usize = 241_011;

pub(super) const JOINING: AttachShape = AttachShape {
    write_join: 262_144,
    ..AttachShape::EBS
};

pub(super) fn seated(threads: usize) -> Vec<usize> {
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let permitted: Vec<usize> = permitted.cpus().collect();
    static SEATED: AtomicUsize = AtomicUsize::new(0);
    let first = std::process::id() as usize + SEATED.fetch_add(threads, Ordering::Relaxed);
    (0..threads.min(permitted.len()))
        .map(|at| permitted[(first + at) % permitted.len()])
        .collect()
}

pub(super) fn check_on(scene: &mut Scene<'_, '_>, threads: usize) {
    let cpus = seated(threads);
    let mut budget = EngineBudget::new(1 << 24);
    let started = scene.owner.check_bodies_on(&cpus, &mut budget);
    started.expect("the checks start");
    assert_eq!(scene.owner.body_check_threads(), cpus.len());
}

pub(super) fn checked(scene: &Scene<'_, '_>) {
    let begun = Instant::now();
    while !scene.owner.checks_answered() {
        assert!(
            begun.elapsed() < PATIENCE,
            "the checking threads left a fragment unanswered"
        );
        std::thread::sleep(Duration::from_micros(50));
    }
}

fn until(scene: &mut Scene<'_, '_>, what: &str, mut holds: impl FnMut(&Scene<'_, '_>) -> bool) {
    for _ in 0..100_000 {
        if holds(scene) {
            return;
        }
        checked(scene);
        scene.turns(1);
    }
    panic!("{what}");
}

fn settled(scene: &Scene<'_, '_>) -> Vec<u32> {
    let (validations, overflow) = scene.owner.put_validated();
    assert!(!overflow, "the record of validations holds every fragment");
    validations.iter().map(|taken| taken.index).collect()
}

fn free(scene: &Scene<'_, '_>) -> u32 {
    scene.owner.receive_pool().report().free
}

fn free_units(scene: &Scene<'_, '_>) -> u64 {
    let domain = scene.storage.domain_report();
    domain.expect("a live storage").free_units
}

fn started(scene: &mut Scene<'_, '_>, generation: u64, object: &[u8]) -> (Upload, u32) {
    let (upload, _) = ready(scene, PEER, request(1, generation), NAME, object);
    let rest = object.len().saturating_sub(upload.first);
    (upload, 1 + rest.div_ceil(8192) as u32)
}

fn send(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], index: u32) {
    let (header, body) = piece(scene, upload, object, index);
    scene.inject_edited(PEER, &header, &body, |_| {});
}

fn send_checked(
    scene: &mut Scene<'_, '_>,
    upload: Upload,
    object: &[u8],
    pieces: std::ops::Range<u32>,
) {
    for index in pieces {
        let taken = settled(scene).len();
        send(scene, upload, object, index);
        until(scene, "the fragment's verdict is taken", |scene| {
            settled(scene).len() > taken
        });
    }
}

struct Held;

impl Held {
    fn hold() -> Self {
        HOLD_VERDICTS.set(true);
        Self
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        HOLD_VERDICTS.set(false);
    }
}

#[test]
fn each_class_of_body_is_checked_once_and_publishes_with_a_thread_and_with_none() {
    for threads in [1, 0] {
        for len in [1_000, 16_000, 45_000, LARGE] {
            scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
                check_on(&mut scene, threads);
                scene.owner.track_put_validation();
                let object = payload(len, 4401);
                let before = free(&scene);
                let (upload, count) = started(&mut scene, 1, &object);
                send_checked(&mut scene, upload, &object, 0..count);
                until(&mut scene, "the object publishes", |scene| {
                    scene.owner.put_report().published == 1
                });
                let every: Vec<u32> = (0..count).collect();
                assert_eq!(settled(&scene), every, "{len} bytes, {threads} threads");
                let jobs = if count > 1 { count } else { 0 };
                assert_eq!(
                    scene.owner.body_verdicts(),
                    jobs,
                    "{len} bytes, {threads} threads: a body of one fragment is no job"
                );
                check_on(&mut scene, 0);
                assert_eq!(scene.fetch(NAME), object, "{len} bytes, {threads} threads");
                assert_eq!(free(&scene), before, "{len} bytes, {threads} threads");
            });
        }
    }
}

#[test]
fn a_body_of_one_fragment_with_a_wrong_checksum_ends_its_upload_on_both_roads_and_is_no_job() {
    let config = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ..OWNER.put
        },
        ..OWNER
    };
    for (threads, ahead) in [(1, true), (1, false), (0, true), (0, false)] {
        scene_roomy_on(JOINING, config, &PRINCIPALS, |mut scene| {
            check_on(&mut scene, threads);
            let row = format!("{threads} threads, ahead {ahead}");
            let object = payload(1_000, 4403);
            let at = request(1, 1);
            let (data, body) = if ahead {
                let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |_| {});
                let lengths = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
                    prepare(0, 1_000, 60_000)(header);
                    (header.flags, header.grant) = (PUT_AHEAD, 1);
                });
                scene.inject(PEER, &begin);
                scene.inject(PEER, &lengths);
                let (data, body) = scene.fragment_from(PEER, at, 0, NAME, &object, 0);
                let flags = PUT_AHEAD;
                (Header { flags, ..data }, body)
            } else {
                let (upload, _) = ready(&mut scene, PEER, at, NAME, &object);
                piece(&mut scene, upload, &object, 0)
            };
            let crc = Crc32c::detect();
            let wrong = crc.checksum(&body) ^ 1;
            scene.inject_edited(PEER, &data, &body, |encoded| {
                let encoded = encoded.try_into().expect("a header");
                encode_with_body_crc(crc, &data, [&body, &[]], wrong, encoded)
                    .expect("a canonical frame");
            });
            scene.turns(20);
            assert_eq!(scene.live(), 0, "{row}");
            let replies = scene.replies(PEER);
            let ended = (errors(&replies), results(&replies));
            assert_eq!(ended, (vec![Status::IntegrityError as u16], 0), "{row}");
            assert!(!scene.visible(NAME), "{row}");
            assert_eq!(scene.owner.body_verdicts(), 0, "{row}");
            check_on(&mut scene, 0);
        });
    }
}

#[test]
fn a_large_body_with_a_wrong_piece_publishes_nothing_and_gives_its_units_back() {
    for ahead in [true, false] {
        scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
            check_on(&mut scene, 1);
            scene.owner.lend_ahead(ahead);
            scene.owner.track_put_validation();
            let object = payload(LARGE, 4402);
            let (packets, units) = (free(&scene), free_units(&scene));
            let (upload, count) = started(&mut scene, 1, &object);
            send_checked(&mut scene, upload, &object, 0..count - 2);
            scene.replies(PEER);
            let before = scene.owner.volume_report();
            let held = Held::hold();
            let (header, body) = piece(&mut scene, upload, &object, count - 2);
            let wrong = forged(&scene.sealed(PEER, &header, &body, |_| {}));
            scene.nets[PEER].borrow_mut().inject(1, &wrong);
            send(&mut scene, upload, &object, count - 1);
            scene.turns(20);
            let owed = scene.owner.volume_report();
            assert_eq!(
                (
                    owed.writes_submitted - before.writes_submitted,
                    owed.writes_done - before.writes_done
                ),
                if ahead { (1, 1) } else { (0, 0) },
                "ahead {ahead}: the record's one command, with two verdicts owed"
            );
            assert_eq!(results(&scene.replies(PEER)), 0, "ahead {ahead}");
            assert!(!scene.visible(NAME), "ahead {ahead}: its terminal alone");
            drop(held);
            until(&mut scene, "the wrong body ends its upload", |scene| {
                scene.live() == 0
            });
            let replies = scene.replies(PEER);
            assert_eq!(errors(&replies), [Status::IntegrityError as u16]);
            assert_eq!(results(&replies), 0, "ahead {ahead}");
            assert!(!scene.visible(NAME), "ahead {ahead}");
            assert_eq!(
                scene.owner.volume_report().writes_submitted,
                owed.writes_submitted,
                "ahead {ahead}: no command behind the refusal"
            );
            until(&mut scene, "the fill's units come back", |scene| {
                (free(scene), free_units(scene)) == (packets, units)
            });
        });
    }
}

/// The pages of the volume that name `key`.
fn pages_naming(scene: &Scene<'_, '_>, key: u8) -> usize {
    let (media, named) = (scene.control.shared_media(), super::owner_tests::key(key));
    let media = media.borrow();
    let names = |page: &&[u8]| page.windows(32).any(|bytes| bytes == named);
    media.chunks(IO_UNIT).filter(names).count()
}

/// A piece of a newer version lies in a write that the device has not ended when its check fails, on the owner's thread
/// and on a checking thread. The upload ends in that turn, the record's first page is written neither ahead of it nor
/// behind it, and the older version answers as before.
#[test]
fn a_check_that_fails_while_its_write_is_out_ends_the_upload_and_leaves_its_first_page_unwritten() {
    for threads in [0, 1] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            check_on(&mut scene, threads);
            scene.owner.lend_ahead(true);
            scene.owner.track_put_validation();
            let (older, newer) = (payload(1_000, 4_405), payload(45_000, 4_406));
            let (upload, count) = started(&mut scene, 1, &older);
            send_checked(&mut scene, upload, &older, 0..count);
            until(&mut scene, "the older version publishes", |scene| {
                scene.owner.put_report().published == 1
            });
            assert_eq!(pages_naming(&scene, NAME), 1, "premise");
            scene.replies(PEER);
            let at = request(1, 2);
            let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |header| header.offset = 7);
            let serial = scene.one(PEER, &begin).allocation;
            let lengths = prepare(serial, 45_000, 60_000);
            let lengths = scene.frame(PEER, Kind::PutPrepare, at, NAME, lengths);
            let first = 8192 - scene.one(PEER, &lengths).offset as usize;
            let upload = Upload {
                peer: PEER,
                at,
                serial,
                name: NAME,
                first,
            };
            send_checked(&mut scene, upload, &newer, 0..1);
            scene.replies(PEER);
            let before = scene.owner.volume_report();
            let out = |scene: &Scene<'_, '_>| {
                let now = scene.owner.volume_report();
                (
                    now.writes_submitted - before.writes_submitted,
                    now.writes_done - before.writes_done,
                )
            };
            let held = Held::hold();
            for index in 1..4 {
                let (header, body) = piece(&mut scene, upload, &newer, index);
                let frame = scene.sealed(PEER, &header, &body, |_| {});
                let frame = if index == 2 { forged(&frame) } else { frame };
                scene.nets[PEER].borrow_mut().inject(1, &frame);
                scene.polls(2);
            }
            checked(&scene);
            scene.polls(2);
            assert_eq!(out(&scene), (1, 0), "premise: the pieces' write is out");
            assert_eq!(scene.replies(PEER), [], "premise: a check is out");
            drop(held);
            scene.polls(3);
            let replies = scene.replies(PEER);
            assert_eq!(errors(&replies), [Status::IntegrityError as u16]);
            assert!(scene.owner.body_verdicts() > 0, "premise: a check ran");
            let acks = replies.iter().filter(|reply| reply.kind == Kind::PutAck);
            assert!(
                acks.map(|ack| ack.index).all(|base| base <= 2),
                "{replies:?}"
            );
            assert_eq!(
                out(&scene),
                (1, 0),
                "{threads} threads: its write is still out"
            );
            let count = 1 + (newer.len() - first).div_ceil(8192) as u32;
            for index in 4..count {
                send(&mut scene, upload, &newer, index);
                scene.polls(2);
            }
            scene.turns(20);
            assert_eq!(out(&scene), (1, 1), "{threads} threads: no write behind it");
            assert_eq!(scene.replies(PEER), [], "{threads} threads: one answer");
            assert_eq!(pages_naming(&scene, NAME), 1, "{threads} threads");
            assert_eq!((scene.live(), scene.owner.put_report().published), (0, 1));
            assert!(scene.fetch(NAME) == older, "{threads} threads");
        });
    }
}

#[test]
fn a_body_that_takes_the_pool_s_last_packet_is_checked_and_publishes() {
    scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
        check_on(&mut scene, 1);
        scene.owner.track_put_validation();
        let object = payload(LARGE, 4403);
        let (upload, count) = started(&mut scene, 1, &object);
        send_checked(&mut scene, upload, &object, 0..count - 1);
        let pool = scene.owner.receive_pool();
        let mut kept: Vec<PacketLease<'_>> = Vec::new();
        while free(&scene) > 1 {
            kept.push(pool.acquire(PacketUse::Control).expect("a free packet"));
        }
        let held = Held::hold();
        send(&mut scene, upload, &object, count - 1);
        scene.turns(4);
        assert_eq!(free(&scene), 0, "the last fragment took the last packet");
        assert_eq!(scene.owner.put_report().published, 0);
        drop(held);
        until(&mut scene, "the object publishes", |scene| {
            scene.owner.put_report().published == 1
        });
        assert_eq!(settled(&scene).len(), count as usize);
        assert_eq!(free(&scene), count, "each packet of the body is back");
        drop(kept);
        check_on(&mut scene, 0);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn an_owner_that_closes_with_verdicts_owed_takes_each_and_frees_its_packets() {
    scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
        check_on(&mut scene, 1);
        let object = payload(LARGE, 4404);
        let before = free(&scene);
        let (upload, _) = started(&mut scene, 1, &object);
        let held = Held::hold();
        for index in 0..4 {
            send(&mut scene, upload, &object, index);
        }
        scene.turns(4);
        assert_eq!(free(&scene), before - 4, "four fragments are out");
        let _ = scene.owner.close(scene.turn * 100);
        drop(held);
        until(&mut scene, "each verdict returns its packet", |scene| {
            free(scene) == before
        });
        assert!(!scene.visible(NAME));
        assert_eq!(scene.owner.put_report().published, 0);
    });
}

#[test]
fn a_record_whose_command_ended_waits_for_its_last_verdict_on_the_waiting_uploads_road_too() {
    for (wrong, full) in [(false, false), (true, false), (false, true), (true, true)] {
        scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            scene.owner.track_put_validation();
            let object = payload(LARGE, 4405);
            let (packets, units) = (free(&scene), free_units(&scene));
            let (upload, count) = started(&mut scene, 1, &object);
            send_checked(&mut scene, upload, &object, 0..count - 2);
            scene.replies(PEER);
            let done = scene.owner.volume_report().writes_done;
            HELD_PLACES.with(|held| *held.borrow_mut() = Some(Vec::new()));
            let (header, body) = piece(&mut scene, upload, &object, count - 2);
            let mut owed = scene.sealed(PEER, &header, &body, |_| {});
            if wrong {
                owed = forged(&owed);
            }
            scene.nets[PEER].borrow_mut().inject(1, &owed);
            send(&mut scene, upload, &object, count - 1);
            scene.turns(10);
            assert_eq!(scene.owner.volume_report().writes_done, done + 1);
            let taken =
                HELD_PLACES.with(|held| held.borrow_mut().as_mut().map(|held| held.remove(0)));
            let settled = scene.owner.settle_held(scene.turn * 100);
            assert_eq!(
                settled,
                [Some(Ok(()))],
                "the last piece, whose verdict comes first"
            );
            scene.turns(4);
            let replies = scene.replies(PEER);
            assert_eq!(
                (errors(&replies), results(&replies), scene.live()),
                (vec![], 0, 1),
                "wrong {wrong}: the ended command alone ends no upload"
            );
            assert!(!scene.visible(NAME), "wrong {wrong}");
            if full {
                scene.owner.bound_open_writes(0);
            }
            HELD_PLACES.with(|held| {
                let mut held = held.borrow_mut();
                held.as_mut().expect("the hold").extend(taken);
            });
            scene.owner.settle_held(scene.turn * 100);
            HELD_PLACES.with(|held| *held.borrow_mut() = None);
            scene.turns(10);
            let replies = scene.replies(PEER);
            assert_eq!(scene.live(), 0, "wrong {wrong}, no command free {full}");
            assert_eq!(scene.visible(NAME), !wrong);
            if wrong {
                assert_eq!(errors(&replies), [Status::IntegrityError as u16]);
                assert_eq!((free(&scene), free_units(&scene)), (packets, units));
            } else {
                assert_eq!((errors(&replies), results(&replies)), (vec![], 1));
                assert_eq!(scene.fetch(NAME), object);
            }
        });
    }
}

/// A turn that only takes back the verdict of a hit's check is busy. The GET is cancelled while its sums wait, so the
/// verdict that comes later moves no datagram and no command.
#[test]
fn a_turn_that_only_takes_back_a_hit_s_verdict_is_busy() {
    let config = OwnerConfig {
        maintain_work: 0,
        caller_maintains: true,
        ..OWNER
    };
    scene_roomy_on(JOINING, config, &PRINCIPALS, |mut scene| {
        let mut takers = scene.owner.withhold_hits(1);
        check_on(&mut scene, 1);
        scene.owner.track_put_validation();
        let object = payload(8_000, 4410);
        let (upload, count) = started(&mut scene, 1, &object);
        send_checked(&mut scene, upload, &object, 0..count);
        until(&mut scene, "the object publishes", |scene| {
            scene.owner.put_report().published == 1
        });
        scene.replies(PEER);
        scene.turns(20);
        let taken = scene.owner.verdicts_taken();
        let get = scene.get(PEER, request(1, 2), NAME);
        scene.inject(PEER, &get);
        let handed = (0..1_000).any(|_| {
            scene.turns(1);
            scene.owner.uploads_and_hits_owed()[1] == [8_000]
        });
        assert!(handed, "premise: the hit's sums wait with the thread");
        super::get_bytes_tests::cancel(&mut scene, PEER, &get);
        scene.turns(20);
        let counts = |scene: &Scene<'_, '_>| {
            let (report, volume) = (scene.owner.report(), scene.owner.volume_report());
            let reads = volume.reads_submitted + volume.reads_done + volume.reads_failed;
            (
                report.received,
                report.sent,
                reads,
                volume.metadata_submitted + volume.metadata_done,
            )
        };
        let busy = |scene: &Scene<'_, '_>| scene.owner.report().busy_us;
        let (before, idle) = (counts(&scene), busy(&scene));
        scene.turns(5);
        assert_eq!(
            (counts(&scene), busy(&scene)),
            (before, idle),
            "a wait for the sums"
        );
        assert!(
            takers[0].take_one(),
            "premise: the hit's sums stood to be made"
        );
        scene.turns(1);
        let now = scene.owner.verdicts_taken();
        assert_eq!(now, taken + 1, "premise: the turn took it");
        scene.turns(1);
        assert_eq!(counts(&scene), before, "premise: the verdict alone moved");
        assert_eq!(busy(&scene), idle + 100, "the turn of the verdict");
    });
}

#[test]
fn an_upload_s_fragment_beside_a_hit_whose_sums_wait_goes_to_the_thread_that_owes_no_byte() {
    scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
        let permitted = CpuSet::current().expect("the thread's affinity reads");
        if permitted.cpus().count() < 2 {
            return;
        }
        let _untaken = scene.owner.withhold_hits(2);
        check_on(&mut scene, 2);
        scene.owner.track_put_validation();
        let object = payload(8_000, 4404);
        let (upload, count) = started(&mut scene, 1, &object);
        send_checked(&mut scene, upload, &object, 0..count);
        until(&mut scene, "the object publishes", |scene| {
            scene.owner.put_report().published == 1
        });
        scene.replies(PEER);
        let other = payload(45_000, 4405);
        let (upload, _) = ready(&mut scene, PEER, request(0, 1), NAME + 1, &other);

        let (now, wait) = (scene.turn * 100, 30_000_000);
        let asked = scene.clients[0].get(super::owner_tests::key(NAME), 0, 1 << 20, now, wait);
        asked.expect("the client admits the GET");
        let handed = (0..1_000).any(|_| {
            scene.read_round(0);
            scene.owner.uploads_and_hits_owed()[1] == [8_000, 0]
        });
        assert!(
            handed,
            "premise: the hit's chunks lie with the first thread"
        );
        let held = Held::hold();
        send(&mut scene, upload, &other, 0);
        scene.polls(1);
        let [uploads, _] = scene.owner.uploads_and_hits_owed();
        assert_eq!(uploads, [0, upload.first as u64]);
        drop(held);
    });
}

#[test]
fn a_hit_beside_an_upload_whose_verdicts_wait_goes_to_the_thread_that_owes_no_byte() {
    scene_roomy_on(JOINING, OWNER, &PRINCIPALS, |mut scene| {
        let permitted = CpuSet::current().expect("the thread's affinity reads");
        if permitted.cpus().count() < 2 {
            return;
        }
        check_on(&mut scene, 2);
        scene.owner.track_put_validation();
        let object = payload(8_000, 4402);
        let (upload, count) = started(&mut scene, 1, &object);
        send_checked(&mut scene, upload, &object, 0..count);
        until(&mut scene, "the object publishes", |scene| {
            scene.owner.put_report().published == 1
        });
        assert_eq!(scene.fetch(NAME), object);
        assert_eq!(scene.owner.hits_hashed_by_thread(), [8_000, 0]);

        scene.replies(PEER);
        let other = payload(45_000, 4403);
        let (upload, _) = ready(&mut scene, PEER, request(0, 1), NAME + 1, &other);
        let held = Held::hold();
        send(&mut scene, upload, &other, 0);
        scene.turns(8);
        assert_eq!(scene.fetch(NAME), object);
        assert_eq!(scene.owner.hits_hashed_by_thread(), [8_000, 8_000]);
        drop(held);
    });
}
