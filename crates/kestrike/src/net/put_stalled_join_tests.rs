//! Uploads that find no write command join the open write that ends at their place.

use super::owner::OwnerConfig;
use super::owner_tests::{CAPS, OWNER, PRINCIPALS, payload};
use super::put::{GRANTS_AT, PutConfig};
use super::put_ahead_tests::set_of;
use super::put_tests::{Scene, request, scene_roomy_over};
use super::put_turn_tests::{Upload, piece, ready};
use super::serve::ServeConfig;
use crate::storage::IO_UNIT;
use crate::storage::owner_fixture::{Shape, sequence_storage_changed};

const PEER: usize = 0;
const OTHER: usize = 1;
/// The upload of this name sends no byte, so its place parts those on its two sides.
const SILENT: u8 = 4;

const EIGHT: OwnerConfig = OwnerConfig {
    caps: CAPS,
    request_slots: 12,
    peer_requests: 6,
    serve: ServeConfig {
        slots: 12,
        ..OWNER.serve
    },
    put: PutConfig {
        puts: 8,
        peer_puts: 4,
        ahead: 1,
        joins_stalled: true,
        ..OWNER.put
    },
    ..OWNER
};

fn joining(body: impl FnOnce(Scene<'_, '_>)) {
    let shape = Shape {
        units: 512,
        slots: 16,
    };
    let storage = sequence_storage_changed(20_000, shape, (6, 8, 10), (2, 1), |volume| {
        (volume.write_join, volume.hold_full) = (4 * IO_UNIT as u32, true);
    });
    scene_roomy_over(storage, EIGHT, &PRINCIPALS, body);
}

fn object(name: u8) -> Vec<u8> {
    payload(1_000, 4_600 + u64::from(name))
}

fn send(scene: &mut Scene<'_, '_>, upload: Upload) {
    let (header, body) = piece(scene, upload, &object(upload.name), 0);
    scene.inject_edited(upload.peer, &header, &body, |_| {});
}

/// The write commands that one poll sent, with no device tick, and the uploads in them.
fn sent(scene: &mut Scene<'_, '_>) -> (u64, u64) {
    let before = scene.owner.volume_report();
    scene.polls(1);
    let after = scene.owner.volume_report();
    (
        after.writes_submitted - before.writes_submitted,
        after.write_members - before.write_members,
    )
}

/// Uploads 5 and 8 hold both write commands. The uploads of `line`, each `(peer, slot, name)`, got their READY in this
/// order, one place behind another, and their bytes came while no command was free.
fn behind_two_writes(line: &[(usize, u16, u8)], body: impl FnOnce(&mut Scene<'_, '_>)) {
    joining(|mut scene| {
        let mut begun =
            |peer, slot, name| ready(&mut scene, peer, request(slot, 1), name, &object(name)).0;
        let ahead = [begun(OTHER, 3, 5), begun(PEER, 3, 8)];
        let line: Vec<_> = (line.iter())
            .map(|&(peer, slot, name)| begun(peer, slot, name))
            .collect();
        scene.owner.bound_open_writes(2);
        for upload in ahead.into_iter().rev() {
            send(&mut scene, upload);
            assert_eq!(sent(&mut scene), (1, 1), "premise: the write is out");
        }
        for &upload in line.iter().filter(|upload| upload.name != SILENT) {
            send(&mut scene, upload);
        }
        assert_eq!(sent(&mut scene), (0, 0), "premise: no command is free");
        body(&mut scene);
    });
}

#[test]
fn an_upload_behind_its_ready_that_found_no_command_joins_the_write_of_the_one_ahead_of_it() {
    behind_two_writes(&[(PEER, 0, 6), (OTHER, 0, 7)], |scene| {
        scene.owner.bound_open_writes(3);
        assert_eq!(sent(scene), (1, 2), "one command takes both");
        scene.turns(20);
        for name in [6, 7] {
            assert!(scene.fetch(name) == object(name), "upload {name}");
        }
    });
}

/// Three uploads begin in `order` and take places one behind another, their bytes ahead of READY, while no command is
/// free. Then one command is free: what each of three polls sent.
fn three_sent_ahead(order: [usize; 3]) -> [(u64, u64); 3] {
    let mut polls = [(0, 0); 3];
    behind_two_writes(&[], |scene| {
        let sets = [(PEER, 0, 6), (OTHER, 0, 7), (PEER, 1, 9)].map(|(peer, slot, name)| {
            let set = set_of(scene, (peer, name), request(slot, 1), &object(name));
            (peer, set)
        });
        for at in order {
            let (peer, (begin, ..)) = &sets[at];
            scene.inject(*peer, begin);
            assert_eq!(sent(scene), (0, 0), "premise: no command is free");
        }
        for (peer, (_, lengths, data, body)) in &sets {
            scene.inject(*peer, lengths);
            scene.inject_edited(*peer, data, body, |_| {});
            assert_eq!(sent(scene), (0, 0), "premise: no command is free");
        }
        scene.owner.bound_open_writes(3);
        polls = [(); 3].map(|()| sent(scene));
        scene.turns(20);
        for name in [6, 7, 9] {
            assert!(scene.visible(name), "upload {name}");
        }
    });
    polls
}

/// The third of three places is handed over ahead of the second, and finds the write that ends at its place in that turn.
#[test]
fn an_upload_handed_over_ahead_of_its_neighbour_joins_behind_it_in_that_turn() {
    assert_eq!(three_sent_ahead([0, 2, 1]), [(1, 3), (0, 0), (0, 0)]);
}

#[test]
fn an_open_write_takes_no_more_waiting_uploads_in_a_turn_than_the_turn_grants() {
    GRANTS_AT.set(Some(1));
    let polls = three_sent_ahead([0, 1, 2]);
    GRANTS_AT.set(None);
    assert_eq!(polls, [(0, 0), (0, 0), (1, 3)]);
}

/// Three uploads fill three of an open write's four blocks. The one that waits behind them has two, so it does not fit,
/// and the owner grants it nothing while no command is free.
#[test]
fn a_waiting_upload_that_does_not_fit_behind_an_open_write_gets_no_grant() {
    behind_two_writes(&[(PEER, 0, 6), (OTHER, 0, 7), (PEER, 1, 9)], |scene| {
        let two = payload(5_000, 4_610);
        let (begin, lengths, data, body) = set_of(scene, (OTHER, 10), request(1, 1), &two);
        for header in [&begin, &lengths] {
            scene.inject(OTHER, header);
        }
        scene.inject_edited(OTHER, &data, &body, |_| {});
        assert_eq!(sent(scene), (0, 0), "premise: no command is free");
        let waited = |scene: &Scene<'_, '_>| scene.owner.put_report().begin_to_ready_us;
        let before = waited(scene);
        scene.owner.bound_open_writes(3);
        let polls = [(); 12].map(|()| sent(scene));
        let open = polls.iter().filter(|&&sent| sent != (0, 0));
        assert_eq!(
            open.collect::<Vec<_>>(),
            [&(1, 3)],
            "one command takes the three"
        );
        assert_eq!(waited(scene), before, "no upload was granted");
        scene.turns(20);
        assert!(scene.visible(10));
    });
}
