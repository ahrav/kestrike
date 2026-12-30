//! Uploads that find no write command join the open write that ends at their place.

use super::owner::OwnerConfig;
use super::owner_tests::{CAPS, OWNER, PRINCIPALS, payload};
use super::put::PutConfig;
use super::put_tests::{Scene, request, scene_roomy_over};
use super::put_turn_tests::{Upload, piece, ready};
use super::serve::ServeConfig;
use crate::storage::IO_UNIT;
use crate::storage::owner_fixture::{Shape, sequence_storage_changed};

const PEER: usize = 0;
const OTHER: usize = 1;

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

fn send(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8]) {
    let (header, body) = piece(scene, upload, object, 0);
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
fn behind_two_writes(
    line: &[(usize, u16, u8)],
    body: impl FnOnce(&mut Scene<'_, '_>, &[Upload], &[u8]),
) {
    joining(|mut scene| {
        let object = payload(1_000, 4_601);
        let mut begun =
            |peer, slot, name| ready(&mut scene, peer, request(slot, 1), name, &object).0;
        let ahead = [begun(OTHER, 3, 5), begun(PEER, 3, 8)];
        let line: Vec<_> = (line.iter())
            .map(|&(peer, slot, name)| begun(peer, slot, name))
            .collect();
        scene.owner.bound_open_writes(2);
        for upload in ahead.into_iter().rev() {
            send(&mut scene, upload, &object);
            assert_eq!(sent(&mut scene), (1, 1), "premise: the write is out");
        }
        for &upload in &line {
            send(&mut scene, upload, &object);
        }
        assert_eq!(sent(&mut scene), (0, 0), "premise: no command is free");
        body(&mut scene, &line, &object);
    });
}

#[test]
fn an_upload_behind_its_ready_that_found_no_command_joins_the_write_of_the_one_ahead_of_it() {
    behind_two_writes(&[(PEER, 0, 6), (OTHER, 0, 7)], |scene, _, object| {
        scene.owner.bound_open_writes(3);
        assert_eq!(sent(scene), (1, 2), "one command takes both");
        scene.turns(20);
        for name in [6, 7] {
            assert!(scene.fetch(name) == object, "upload {name}");
        }
    });
}
