//! Receives offered to a fill that an invalidation revoked.
//!
//! Revocation forbids publication and further receives: the revoking invalidation refunds the place, and a
//! revoked owner keeps its extent, its record and its credits and disposes of them when it ends.
//!
//! These tests take the receive's refusal. Every test reserves a (4, 20) fill for one key on a storage of two fill
//! records, attaches a simulated volume, and receives the payload's first two bytes. The scenario then invalidates
//! the key and offers the fill more receives; the counterpart offers the same receives without the invalidation. The
//! volume is live, open, attached and bootstrapped, so no earlier refusal of the receive's order can answer.

use super::ReceiveError;
use super::attempt_tests::{departed, invalidate, live, ready, records, revoked};
use super::device::PoolKind;
use super::fill::Record;
use super::publish_tests::key;
use super::volume_fixture::{Device, ample_io, arena, settle, writes};
use super::writable_tests::{partition, reserve};

/// Metadata bytes of the reserved object.
const METADATA: usize = 4;
/// Body bytes of the reserved object.
const BODY: usize = 20;
/// Payload bytes the fill takes in all.
const PAYLOAD: usize = METADATA + BODY;
/// The bytes received before the invalidation.
const HEAD: [u8; 2] = [0xA1, 0xB2];
/// Payload bytes still owed after `HEAD`.
const REST: usize = PAYLOAD - HEAD.len();

/// What one run showed, read before the fixtures drop.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The receive of `HEAD`, before any invalidation.
    head: Result<usize, ReceiveError>,
    /// The serial the invalidation revoked; `None` in a run without one.
    revoked: Option<u64>,
    /// Each later receive's answer, in order.
    later: Vec<Result<usize, ReceiveError>>,
    /// `received()` after the later receives.
    received: u64,
    /// The volume's count of write commands it submitted.
    writes_submitted: u64,
    /// Write commands the simulated device accepted.
    device_writes: usize,
    /// Reserved bytes of the raw ledger before the reservation, while the owner holds the fill after the
    /// later receives, and after the owner's abort.
    reserved: [usize; 3],
    /// The shard's fill records while the owner holds the fill after the later receives.
    held: Vec<Record>,
    /// The shard's fill records after the owner's abort.
    ended: Vec<Record>,
}

/// Reserves the fill, receives `HEAD`, invalidates the key when `revoke` is set, offers each input of `later`
/// in order, and aborts the fill. Returns what the run showed and the bytes of the receive buffer the arena
/// hands out next, which is the buffer returned to the arena last, the one the fill staged its bytes in: the
/// abort returns it, and in a run that submitted the record's write that write's terminal returns it before
/// the abort.
fn run(revoke: bool, later: &[&[u8]]) -> (Seen, Vec<u8>) {
    let storage = ready(2);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let before = partition(&storage).0.reserved;
    let mut fill = reserve(&storage, &k, METADATA, BODY).unwrap();
    let head = fill.receive(&mut dev.volume, &HEAD, &mut ample_io());
    let revoked = revoke
        .then(|| invalidate(&storage, &k).unwrap().revoked)
        .flatten();
    let later = later
        .iter()
        .map(|input| fill.receive(&mut dev.volume, input, &mut ample_io()))
        .collect();
    let received = fill.received();
    let writes_submitted = dev.volume.report().writes_submitted;
    let device_writes = writes(&dev.control);
    let holding = partition(&storage).0.reserved;
    let held = records(&storage);
    // A run that submitted a write lets it reach its terminal before the owner ends.
    settle(&mut dev.volume, &dev.control);
    fill.abort();
    let ended = records(&storage);
    let after = partition(&storage).0.reserved;
    let staged = buffers
        .acquire(PoolKind::ReceiveWrite)
        .expect("the fill's buffer is back in the arena")
        .bytes()
        .to_vec();
    let seen = Seen {
        head,
        revoked,
        later,
        received,
        writes_submitted,
        device_writes,
        reserved: [before, holding, after],
        held,
        ended,
    };
    (seen, staged)
}

/// The scenario: after the invalidation revokes the fill, a receive with no input, a receive of the whole rest
/// of the payload and a receive of two more bytes each answer `Revoked`. No byte is copied, the volume submits no
/// write and the device accepts none, although the second receive would have completed the record. The owner
/// keeps its extent reserved and its record occupied and revoked until its abort disposes of both. The buffer
/// the fill staged `HEAD` in holds, after the three refusals, the bytes it holds when the revoked fill is
/// offered nothing.
#[test]
fn a_revoked_fill_refuses_every_receive_copies_nothing_and_submits_nothing() {
    let rest = [0xC3; REST];
    let (seen, staged) = run(true, &[&[], &rest, &[3, 4]]);
    let (_, offered_nothing) = run(true, &[]);
    let (_, unrevoked) = run(false, &[&[], &rest]);
    assert!(
        staged.windows(HEAD.len()).any(|window| window == HEAD),
        "premise: the returned buffer is the one the fill staged its head in"
    );
    let written = [&HEAD[..], &rest[..]].concat();
    assert!(
        unrevoked
            .windows(written.len())
            .any(|window| window == written),
        "premise: the same receives on an unrevoked fill leave the head and the rest in the staged buffer"
    );
    assert!(
        staged == offered_nothing,
        "a refused receive copied into the staged buffer"
    );
    assert_eq!(
        seen,
        Seen {
            head: Ok(HEAD.len()),
            revoked: Some(1),
            later: vec![Err(ReceiveError::Revoked); 3],
            received: HEAD.len() as u64,
            writes_submitted: 0,
            device_writes: 0,
            reserved: [0, PAYLOAD, 0],
            held: vec![revoked(1), Record::Free],
            ended: vec![departed(1, true), Record::Free],
        }
    );
}

/// The counterpart: the same steps without the invalidation. The empty receive takes nothing, the receive of the
/// rest completes the payload and submits the record's one write, and a receive past the payload is refused for
/// its length.
#[test]
fn an_unrevoked_fill_receives_the_rest_and_submits_its_record() {
    let rest = [0xC3; REST];
    let (seen, _) = run(false, &[&[], &rest, &[3, 4]]);
    assert_eq!(
        (
            seen.head,
            seen.revoked,
            seen.later,
            seen.received,
            seen.writes_submitted,
            seen.device_writes,
            seen.reserved[..2].to_vec(),
            seen.held,
        ),
        (
            Ok(HEAD.len()),
            None,
            vec![Ok(0), Ok(REST), Err(ReceiveError::LengthExceeded)],
            PAYLOAD as u64,
            1,
            1,
            vec![0, PAYLOAD],
            vec![live(1), Record::Free],
        )
    );
}

/// The revocation answers before the length check: an input that runs past the payload is refused `Revoked` on
/// the revoked fill and `LengthExceeded` on the unrevoked one. Neither run takes a byte or submits a write, the
/// device accepts none, and the buffer the fill staged `HEAD` in holds, after the refusal, the bytes it holds when
/// the same fill is offered nothing.
#[test]
fn revocation_answers_before_the_length_check() {
    let long = [0xD4; REST + 1];
    // Each run's answer, `received()`, the volume's submitted writes, the device's accepted writes, the premise
    // that the returned buffer is the one the fill staged its head in, and whether that buffer equals the one of
    // the same run offered nothing.
    let observed: Vec<_> = [true, false]
        .into_iter()
        .map(|revoke| {
            let (seen, staged) = run(revoke, &[&long]);
            let (_, offered_nothing) = run(revoke, &[]);
            (
                seen.later,
                seen.received,
                seen.writes_submitted,
                seen.device_writes,
                staged.windows(HEAD.len()).any(|window| window == HEAD),
                staged == offered_nothing,
            )
        })
        .collect();
    assert_eq!(
        observed,
        [
            (
                vec![Err(ReceiveError::Revoked)],
                HEAD.len() as u64,
                0,
                0,
                true,
                true
            ),
            (
                vec![Err(ReceiveError::LengthExceeded)],
                HEAD.len() as u64,
                0,
                0,
                true,
                true
            ),
        ]
    );
}
