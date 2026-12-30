use super::frame::Kind;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::PutConfig;
use super::put_tests::{Scene, prepare, request, scene_roomy, scene_with};
use super::put_turn_tests::{Held, Upload, piece, ready};

const PEER: usize = 1;
const NAME: u8 = 5;

fn send(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], index: u32) {
    let (header, body) = piece(scene, upload, object, index);
    scene.inject_edited(upload.peer, &header, &body, |_| {});
}

fn receipts(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<(u32, u32, u64)> {
    let replies = scene.replies(peer);
    let acks = replies.iter().filter(|reply| reply.kind == Kind::PutAck);
    acks.map(|ack| (ack.index, ack.grant, ack.offset)).collect()
}

#[test]
fn fragments_at_the_drive_ahead_of_their_verdicts_draw_one_ack_with_the_verdicts() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4501);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), NAME, &object);
        assert_eq!(
            count, 6,
            "premise: two fragments stand past the window of 4"
        );
        let held = Held::hold();
        for index in 0..4 {
            send(&mut scene, upload, &object, index);
            scene.turns(2);
        }
        assert_eq!(receipts(&mut scene, PEER), []);
        drop(held);
        scene.turns(2);
        assert_eq!(receipts(&mut scene, PEER), [(4, 6, 0)]);
        for index in 4..6 {
            send(&mut scene, upload, &object, index);
            scene.turns(2);
        }
        scene.turns(8);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_client_that_asks_while_a_verdict_is_out_draws_its_ack_in_that_turn() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4502);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), NAME, &object);
        send(&mut scene, upload, &object, 0);
        scene.turns(2);
        assert_eq!(receipts(&mut scene, PEER), [(1, 5, 0)]);
        let _held = Held::hold();
        send(&mut scene, upload, &object, 1);
        scene.turns(2);
        assert_eq!(receipts(&mut scene, PEER), []);
        let len = object.len() as u32;
        let again = prepare(upload.serial, len, 60_000);
        let again = scene.frame(PEER, Kind::PutPrepare, upload.at, NAME, again);
        scene.inject(PEER, &again);
        scene.polls(1);
        assert_eq!(receipts(&mut scene, PEER), [(1, 5, 0)]);
        scene.turns(4);
        assert_eq!(receipts(&mut scene, PEER), [], "one answer a request");
    });
}

#[test]
fn a_lost_ack_is_made_good_by_the_ack_of_the_verdicts_behind_it() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4503);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), NAME, &object);
        send(&mut scene, upload, &object, 0);
        scene.turns(2);
        assert_eq!(receipts(&mut scene, PEER), [(1, 5, 0)], "the link loses it");
        for (index, receipt) in [(1, (2, 6, 0)), (2, (3, 6, 0))] {
            let held = Held::hold();
            send(&mut scene, upload, &object, index);
            scene.turns(2);
            assert_eq!(receipts(&mut scene, PEER), [], "fragment {index}");
            drop(held);
            scene.polls(1);
            assert_eq!(receipts(&mut scene, PEER), [receipt], "fragment {index}");
        }
    });
}

#[test]
fn a_gap_is_named_again_in_the_turn_of_each_fragment_above_it_while_a_verdict_is_out() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4504);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), NAME, &object);
        send(&mut scene, upload, &object, 1);
        scene.polls(1);
        assert_eq!(receipts(&mut scene, PEER), [(0, 4, 0b01)]);
        send(&mut scene, upload, &object, 3);
        scene.polls(1);
        assert_eq!(receipts(&mut scene, PEER), [(0, 4, 0b101)]);
        let _held = Held::hold();
        send(&mut scene, upload, &object, 0);
        scene.turns(1);
        assert_eq!(
            receipts(&mut scene, PEER),
            [(0, 4, 0b100)],
            "fragments 0 and 1 are at the drive, 2 is missing and 3 waits"
        );
    });
}

#[test]
fn an_ack_repeated_with_no_verdict_out_leaves_and_makes_a_lost_one_good() {
    let config = OwnerConfig {
        put: PutConfig {
            commands: 1,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload(6 * 8_192, 4505);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), NAME, &object);
        assert_eq!(count, 6);
        for index in 0..2 {
            send(&mut scene, upload, &object, index);
        }
        scene.turns(6);
        assert_eq!(receipts(&mut scene, PEER).last(), Some(&(2, 6, 0)));
        for index in 2..5 {
            send(&mut scene, upload, &object, index);
        }
        let told: Vec<_> = (0..3)
            .map(|_| {
                scene.turns(1);
                receipts(&mut scene, PEER)
            })
            .collect();
        assert_eq!(told, [vec![(5, 6, 0)], vec![(5, 6, 0)], vec![]]);
    });
}
