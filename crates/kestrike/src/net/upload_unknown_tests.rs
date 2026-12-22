//! An upload that ends `Unknown` frees its source slots.
//!
//! A source slot's retransmission retention ends only after the receipt base passes the fragment its take
//! named, the client's local outcome (`Unknown` included) or the tenure's cancel.
//!
//! The module documentation of `net::upload` states the contract these tests hold the client to. Its entry
//! on source custody and shutdown: a source slot stays held until the receipt passes its fragment and no
//! device reads it, and a decided upload frees every slot it held except those a device still reads. Its
//! entry on outcomes: a PUT RESULT in the same session still settles an upload that ended `Unknown`.
//!
//! Every test runs one client against one owner over the scene's links. The client's upload fills every
//! source slot, and from then on each PUT ACK and PUT RESULT toward the client is taken off the wire, so the
//! receipt base stays at fragment 0 and no reply decides the upload. The tests differ in the upload's
//! deadline alone: a short one passes during the silence and ends the upload `Unknown`; a long one leaves it
//! undecided.
//!
//! Each test decides what it saw into plain values while the scene is alive, lets the scene go, and asserts
//! last, so a failed check ends in the test's own result line.

use crate::storage::{CacheVersion, Crc32c};

use super::adapters::{FRAGMENT, drive, drive_then};
use super::frame::{Kind, parse};
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_tests::{SOURCES, Scene, scene};
use super::requests::RequestId;
use super::upload::{PrepareRefused, SupplyRefused, UploadOutcome};

const TTL_MS: u32 = 60_000;

/// A deadline that passes within [`SILENT_TURNS`] turns of 100 microseconds.
const SHORT_US: u64 = 20_000;
/// A deadline no test reaches.
const LONG_US: u64 = 30_000_000;
/// Turns the first upload's replies stay lost before the test counts its slots: past [`SHORT_US`], and
/// below the turns the client's 20 resends of 3,000 microseconds take to run out.
const SILENT_TURNS: u64 = 400;
/// Turns after the silence in which a datagram still in flight is delivered and its device reference
/// returns to the client.
const SETTLE_TURNS: u64 = 8;

#[unit_fixture]
/// The object every upload carries: one fragment for each source slot of the client.
fn object(seed: u64) -> Vec<u8> {
    payload(SOURCES as usize * FRAGMENT, seed)
}

/// Source slots of client 0 that hold a piece.
fn held(scene: &Scene<'_, '_>) -> usize {
    scene.clients[0]
        .sources()
        .iter()
        .filter(|slot| slot.piece().is_some())
        .count()
}

#[unit_fixture]
/// Source slots of client 0 a device reference holds.
fn device_held(scene: &Scene<'_, '_>) -> usize {
    scene.clients[0]
        .sources()
        .iter()
        .filter(|slot| slot.device_held())
        .count()
}

fn kind_of(bytes: &[u8]) -> Option<Kind> {
    parse(Crc32c::detect(), bytes, false)
        .ok()
        .map(|frame| frame.header().kind)
}

/// Turns the scene `turns` times. Each turn's owner action takes every PUT ACK and PUT RESULT toward
/// client 0 off the wire right after the owner's poll sent it, and keeps the RESULTs in `results`.
fn drive_unanswered(scene: &mut Scene<'_, '_>, turns: u64, results: &mut Vec<Vec<u8>>) {
    drive_then(scene, turns, &mut |_, nets| {
        nets[0]
            .borrow_mut()
            .retain(0, |bytes| match kind_of(bytes) {
                Some(Kind::PutResult) => {
                    results.push(bytes.to_vec());
                    false
                }
                Some(Kind::PutAck) => false,
                _ => true,
            });
    });
}

/// Starts a PUT of key `name` for `object` that waits `wait_us`, prepares it once the owner's authority
/// arrived, and waits for the owner's READY; `None` when the client refused the PUT or its PREPARE.
fn begin(
    scene: &mut Scene<'_, '_>,
    name: u8,
    object: &[u8],
    wait_us: u64,
    results: &mut Vec<Vec<u8>>,
) -> Option<RequestId> {
    let now = scene.turn * 100;
    let id = scene.clients[0]
        .put(key(name), CacheVersion(0), now, wait_us)
        .ok()?;
    let mut prepared = Err(PrepareRefused::Phase);
    for _ in 0..400 {
        drive_unanswered(scene, 1, results);
        prepared = scene.clients[0].prepare(id, 0, object.len() as u32, TTL_MS);
        if prepared != Err(PrepareRefused::Phase) {
            break;
        }
    }
    drive_unanswered(scene, 4, results);
    prepared.is_ok().then_some(id)
}

#[unit_fixture]
/// Supplies `object`'s fragments from index `from` on to upload `id`, in index order, until the client
/// refuses one. Returns the index after the last fragment taken, and the refusal.
fn supply_from(
    scene: &mut Scene<'_, '_>,
    id: RequestId,
    object: &[u8],
    from: usize,
) -> (usize, Option<SupplyRefused>) {
    for (index, piece) in object.chunks(FRAGMENT).enumerate().skip(from) {
        if let Err(refused) = scene.clients[0].supply(id, index as u32, piece) {
            return (index, Some(refused));
        }
    }
    (object.len().div_ceil(FRAGMENT), None)
}

#[unit_fixture]
/// Runs the silence: the turns in which the first upload's replies are lost, ended early by its outcome,
/// then the turns that let device references return.
fn silence(scene: &mut Scene<'_, '_>, id: RequestId, results: &mut Vec<Vec<u8>>) {
    for _ in 0..SILENT_TURNS {
        drive_unanswered(scene, 1, results);
        if scene.clients[0].put_outcome(id).is_some() {
            break;
        }
    }
    drive_unanswered(scene, SETTLE_TURNS, results);
}

/// What the slot run saw.
#[derive(Debug)]
struct Slots {
    /// Whether the first upload reached READY.
    ready: bool,
    /// Fragments the first upload supplied before the silence, and the slots that then held a piece.
    supplied: (usize, usize),
    /// The first upload's receipt base after the silence.
    base: Option<u32>,
    /// The first upload's outcome after the silence.
    outcome: Option<UploadOutcome>,
    /// Slots a device reference held after the silence.
    device_held: usize,
    /// Slots that held a piece after the silence.
    held: usize,
    /// Whether the second upload reached READY.
    second_ready: bool,
    /// Fragments the second upload supplied while the first stood as the silence left it, with the
    /// refusal that stopped it, and the slots that then held a piece.
    second: (usize, Option<SupplyRefused>, usize),
    /// The first upload's outcome when it was looked at again after the second upload's supply.
    still: Option<UploadOutcome>,
    /// The two uploads' outcomes once the first's RESULT was delivered and the wire carried every reply,
    /// and the slots that then held a piece.
    ended: (Option<UploadOutcome>, Option<UploadOutcome>, usize),
}

#[unit_fixture]
/// The slot run. An upload whose deadline is `wait_us` fills every source slot and loses every reply
/// from then on. After the silence a second upload of another key supplies as many fragments as the client
/// takes. Then the first upload's RESULT arrives, the wire carries every reply again, and the second
/// upload supplies the rest.
fn slots_after_silence(wait_us: u64) -> Slots {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let mut results = Vec::new();
        let (first_object, second_object) = (object(47), object(48));
        let first = begin(&mut scene, 6, &first_object, wait_us, &mut results);
        let mut slots = Slots {
            ready: first.is_some(),
            supplied: (0, 0),
            base: None,
            outcome: None,
            device_held: 0,
            held: 0,
            second_ready: false,
            second: (0, None, 0),
            still: None,
            ended: (None, None, 0),
        };
        if let Some(first) = first {
            let (supplied, _) = supply_from(&mut scene, first, &first_object, 0);
            slots.supplied = (supplied, held(&scene));
            silence(&mut scene, first, &mut results);
            slots.base = scene.clients[0].put_receipt(first).map(|(_, base, _)| base);
            slots.outcome = scene.clients[0].put_outcome(first);
            slots.device_held = device_held(&scene);
            slots.held = held(&scene);

            let second = begin(&mut scene, 7, &second_object, LONG_US, &mut results);
            slots.second_ready = second.is_some();
            if let Some(second) = second {
                let (taken, refused) = supply_from(&mut scene, second, &second_object, 0);
                slots.second = (taken, refused, held(&scene));
                slots.still = scene.clients[0].put_outcome(first);

                // The owner published the first upload and answered with RESULTs, all taken off the
                // wire. One of them now reaches the client, and the second upload runs to its end.
                if let Some(result) = results.first() {
                    scene.nets[0].borrow_mut().inject(0, result);
                }
                let mut next = taken;
                for _ in 0..400 {
                    next = supply_from(&mut scene, second, &second_object, next).0;
                    drive(&mut scene, 1);
                    if scene.clients[0].put_outcome(second).is_some() {
                        break;
                    }
                }
                drive(&mut scene, SETTLE_TURNS);
                slots.ended = (
                    scene.clients[0].put_outcome(first),
                    scene.clients[0].put_outcome(second),
                    held(&scene),
                );
            }
        }
        seen = Some(slots);
        drop(scene);
    });
    seen.expect("the scene ran its closure")
}

#[unit_fixture]
/// The premises both slot tests share: the first upload held every source slot when its replies stopped,
/// and no receipt reached it.
fn assert_premises(slots: &Slots) {
    let every = SOURCES as usize;
    assert!(
        slots.ready,
        "premise: the first upload reached READY: {slots:?}"
    );
    assert_eq!(
        slots.supplied,
        (every, every),
        "premise: the first upload supplied a fragment into every source slot: {slots:?}"
    );
    assert_eq!(
        slots.base,
        Some(0),
        "premise: no receipt reached the first upload, so its base passed no fragment: {slots:?}"
    );
    assert!(
        slots.second_ready,
        "premise: the second upload reached READY: {slots:?}"
    );
}

/// The upload's deadline passes while every reply is lost, so it ends `Unknown` with
/// its receipt base at fragment 0 and no device reference on its sources. That outcome ends the retention
/// of every slot it held: none holds a piece, and a second upload supplies into every slot while the first
/// still stands `Unknown`.
#[test]
fn an_unknown_upload_holds_no_source_slot_and_a_second_upload_fills_every_slot() {
    let slots = slots_after_silence(SHORT_US);
    let every = SOURCES as usize;
    assert_premises(&slots);
    assert_eq!(
        slots.outcome,
        Some(UploadOutcome::Unknown),
        "premise: the deadline passed with every reply lost: {slots:?}"
    );
    assert_eq!(
        slots.device_held, 0,
        "premise: every device reference returned before the count: {slots:?}"
    );
    assert_eq!(
        slots.held, 0,
        "an upload that ended `Unknown` holds no source slot for a resend: {slots:?}"
    );
    assert_eq!(
        slots.second,
        (every, None, every),
        "a second upload supplies into every slot the `Unknown` upload held: {slots:?}"
    );
    assert_eq!(
        slots.still,
        Some(UploadOutcome::Unknown),
        "the first upload stood `Unknown` while the second took its slots: {slots:?}"
    );
    assert_eq!(
        slots.ended,
        (
            Some(UploadOutcome::Published),
            Some(UploadOutcome::Published),
            0
        ),
        "the `Unknown` upload's RESULT published it, and the second upload published from the freed slots: {slots:?}"
    );
}

/// The control: the same steps under a deadline the silence does not reach. The upload stays undecided with
/// its receipt base at fragment 0, so every slot keeps its fragment for a resend and the second upload gets
/// none. The slots come back only when the first upload's RESULT decides it.
#[test]
fn an_undecided_upload_keeps_every_unreceipted_source_slot() {
    let slots = slots_after_silence(LONG_US);
    let every = SOURCES as usize;
    assert_premises(&slots);
    assert_eq!(
        slots.outcome, None,
        "premise: the upload was undecided after the silence: {slots:?}"
    );
    assert_eq!(
        slots.held, every,
        "an undecided upload keeps every fragment the receipt base has not passed: {slots:?}"
    );
    assert_eq!(
        slots.second,
        (0, Some(SupplyRefused::Slots), every),
        "no slot is free for a second upload while the first retains them: {slots:?}"
    );
    assert_eq!(slots.still, None, "{slots:?}");
    assert_eq!(
        slots.ended,
        (
            Some(UploadOutcome::Published),
            Some(UploadOutcome::Published),
            0
        ),
        "the first upload's RESULT decided it and freed its slots for the second: {slots:?}"
    );
}
