//! A PUT's error or cancel may precede its serial, so its allocation field is free (net/frame.rs,
//! `check_kind`). Through `encode` and `parse`, a PUT ERROR and a PUT CANCEL round-trip with allocation 0 and
//! with a nonzero serial, while a PUT READY with allocation 0 is refused with `Field::Allocation`. Through
//! the two endpoints, a BEGIN from a peer whose principal holds no PUT right and a BEGIN for a key whose fill
//! another peer holds are each answered by one PUT ERROR whose allocation field is 0, a client upload begun
//! under the refused principal ends `Failed(PermissionDenied)`, and a PUT ERROR that ends a PUT after its
//! AUTHORITY carries that PUT's serial.
//!
//! Each test reads what the frames and the endpoints did into values, lets its scene go, and asserts
//! afterwards, so a failure ends in the test's own result line.

use crate::storage::owner_fixture::{BODY_CAP, set_clock};
use crate::storage::{CacheVersion, Crc32c};

use super::adapters::drive;
use super::datagram::HEADER_LEN;
use super::frame::{Field, FrameError, Header, Kind, Status, encode, parse};
use super::frame_tests::put_frame;
use super::owner_tests::{PRINCIPALS, key};
use super::put_tests::{Scene, prepare, request, scene};
use super::serve::header;
use super::upload::UploadOutcome;

/// A header's kind, allocation field and status.
type Answer = (Kind, u64, Option<Status>);

fn answer(header: &Header) -> Answer {
    (
        header.kind,
        header.allocation,
        Status::from_wire(header.status),
    )
}

/// The canonical PUT frame of `kind` that [`put_frame`] recasts, with `allocation` in its allocation field,
/// encoded and parsed back: the parsed header's answer, or the codec's refusal at either step.
fn through_the_codec(kind: Kind, allocation: u64) -> Result<Answer, FrameError> {
    let base = Header {
        principal: PRINCIPALS[0],
        key_epoch: 1,
        owner_nonce: [0xA1; 16],
        client_nonce: [0xC2; 16],
        sequence: 3,
        epoch: 1,
        ..header(kind, request(1, 1), key(5))
    };
    let (recast, body) = put_frame(kind, &base);
    let sent = Header {
        allocation,
        ..recast
    };
    let crc = Crc32c::detect();
    let mut bytes = [0_u8; HEADER_LEN];
    encode(crc, &sent, [&body, &[]], &mut bytes)?;
    let mut datagram = bytes.to_vec();
    datagram.extend_from_slice(&body);
    parse(crc, &datagram, false).map(|frame| answer(&frame.header()))
}

/// Sends `frame` from `peer` and returns the answer of every PUT frame the owner sent that peer for it.
fn answers(scene: &mut Scene<'_, '_>, peer: usize, frame: &Header) -> Vec<Answer> {
    scene.inject(peer, frame);
    scene.turns(4);
    scene.replies(peer).iter().map(answer).collect()
}

/// Five frames through the codec: a PUT ERROR and a PUT CANCEL are canonical with allocation 0 and with the
/// serial 5, and a PUT READY, which follows its serial, is refused with `Field::Allocation` at 0.
#[test]
fn a_put_error_and_a_put_cancel_are_canonical_with_allocation_zero() {
    let cancelled = Some(Status::Cancelled);
    let observed = [
        (Kind::PutError, 0),
        (Kind::PutError, 5),
        (Kind::PutCancel, 0),
        (Kind::PutCancel, 5),
        (Kind::PutReady, 0),
    ]
    .map(|(kind, allocation)| through_the_codec(kind, allocation));
    assert_eq!(
        observed,
        [
            Ok((Kind::PutError, 0, cancelled)),
            Ok((Kind::PutError, 5, cancelled)),
            Ok((Kind::PutCancel, 0, cancelled)),
            Ok((Kind::PutCancel, 5, cancelled)),
            Err(FrameError::Field {
                kind: Kind::PutReady,
                field: Field::Allocation,
            }),
        ]
    );
}

/// The owner refuses a BEGIN before any serial exists twice: for a peer whose principal holds no PUT right,
/// and for a key whose fill another peer holds. Each refusal reaches the peer as one PUT ERROR whose
/// allocation field is 0. The control after the serial: a PREPARE past the body cap ends the PUT that holds
/// an AUTHORITY, and its PUT ERROR carries that PUT's serial.
#[test]
fn a_begin_refused_before_a_serial_is_answered_with_allocation_zero() {
    let mut denied = Vec::new();
    scene(&PRINCIPALS[1..], |mut scene| {
        let begin = scene.frame(0, Kind::PutBegin, request(1, 1), 5, |_| {});
        denied = answers(&mut scene, 0, &begin);
    });
    let mut held = Vec::new();
    let mut ended = (0, Vec::new());
    scene(&PRINCIPALS, |mut scene| {
        let serial = scene.begin(1, request(1, 1), 5);
        let other = scene.frame(0, Kind::PutBegin, request(2, 1), 5, |_| {});
        held = answers(&mut scene, 0, &other);
        set_clock(scene.storage, &[Some(1)]);
        let over = prepare(serial, BODY_CAP + 1, 1_000);
        let too_large = scene.frame(1, Kind::PutPrepare, request(1, 1), 5, over);
        ended = (serial, answers(&mut scene, 1, &too_large));
    });
    assert_eq!(
        (denied, held),
        (
            vec![(Kind::PutError, 0, Some(Status::PermissionDenied))],
            vec![(Kind::PutError, 0, Some(Status::InProgress))],
        )
    );
    let (serial, ended) = ended;
    assert_ne!(serial, 0, "premise: the AUTHORITY named a serial");
    assert_eq!(
        ended,
        vec![(Kind::PutError, serial, Some(Status::TooLarge))]
    );
}

/// A client upload begun under the principal that holds no PUT right learns the refusal from that PUT ERROR:
/// it ends `Failed(PermissionDenied)`.
#[test]
fn a_client_upload_under_the_refused_principal_ends_permission_denied() {
    let mut outcome = None;
    scene(&PRINCIPALS[1..], |mut scene| {
        let now = scene.turn * 100;
        let id = scene.clients[0]
            .put(key(6), CacheVersion(0), now, 30_000_000)
            .unwrap();
        drive(&mut scene, 6);
        outcome = scene.clients[0].put_outcome(id);
    });
    assert_eq!(
        outcome,
        Some(UploadOutcome::Failed(Status::PermissionDenied))
    );
}
