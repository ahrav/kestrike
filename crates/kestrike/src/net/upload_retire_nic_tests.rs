//! Retirement of a replaced upload whose source the NIC still holds.
//!
//! After a session replacement that follows a DATA send the NIC still references, the
//! upload ends Unknown, its device-held source keeps its bytes and its slot through the replacement and a
//! successor upload, the old slot frees only when the NIC returns it, and the old request retires only
//! after abandon and that return.
//!
//! Both tests run one scene of `net::put_tests` with the link withholding device returns
//! (`TxRelease::Withheld`). A two-fragment upload of key 6 sends its first PUT DATA, and the client's
//! session is replaced. The link then returns references at delivery again, and a successor upload of key
//! 7 publishes one fragment on the new session.
//!
//! - `retire_after_abandon_refuses_until_the_nic_returns_the_source`: the old upload is abandoned while the
//!   link still holds the reference of its first DATA. `retire` refuses. The link then returns the
//!   reference, the client runs two turns, no slot holds a piece and `retire` succeeds.
//! - `once_the_nic_returned_the_source_retire_after_abandon_succeeds`: the sibling. The link returns the
//!   reference before the abandon, so the first `retire` after the abandon succeeds.
//!
//! Each test records what it saw in a `Seen`, lets the scene go, and asserts afterwards, so a failing
//! assertion unwinds through no fixture. A scene whose `retire` succeeded beside a held slot stops there:
//! the request is gone, and what the client does with its slot afterwards is not this file's question. The
//! premises (the first DATA send leaves one slot with a piece and a reference at the link; the link still
//! holds a reference when `retire` is asked) are asserted first and say `premise`.

use super::adapters::{drive, upload};
use super::fetch::Outcome;
use super::link::TxRelease;
use super::owner_tests::{PRINCIPALS, payload};
use super::put_tests::{Scene, scene};
use super::requests::RequestId;
use super::upload::UploadOutcome;

/// Octets of one fragment of the scene's uploads.
const FRAGMENT_LEN: usize = 8192;

/// Source slots that hold a piece, and the bytes of the device-held one.
type Slots = (usize, Option<Vec<u8>>);

/// What one scene showed, read while it ran and judged after it ended.
#[derive(Debug, Default)]
struct Seen {
    /// The old upload's first fragment and the successor's object.
    old_first: Vec<u8>,
    new: Vec<u8>,
    /// After the first DATA send: the source slots, and the references the link holds.
    sent: Slots,
    nic_sent: usize,
    /// After the session replacement: the old upload's outcome, the source slots, and `retire`.
    outcome_replaced: Option<UploadOutcome>,
    replaced: Slots,
    retire_unknown: bool,
    /// After the successor upload: its outcome and the source slots.
    successor: Option<UploadOutcome>,
    after_successor: Slots,
    /// `abandon` of the old upload.
    abandoned: bool,
    /// Asked while the link holds the reference: the references held, the source slots, and `retire`.
    /// `None` in the sibling, which asks only after the return.
    retire_held: Option<(usize, Slots, bool)>,
    /// After the link's return and two turns: the source slots, and `retire`.
    returned: Option<Slots>,
    retire_returned: Option<bool>,
    /// The successor's key read back, and the old key read by the other client.
    read_new: Option<(Option<Outcome>, Vec<u8>)>,
    read_old: Option<Option<Outcome>>,
}

fn slots(scene: &Scene<'_, '_>) -> Slots {
    let sources = scene.clients[0].sources();
    let held = sources.iter().filter(|slot| slot.piece().is_some()).count();
    let device_held = sources.iter().find(|slot| slot.device_held());
    (held, device_held.map(|slot| slot.bytes().to_vec()))
}

/// Supplies every fragment of `object` and drives the client until the upload has an outcome.
fn supply_all(scene: &mut Scene<'_, '_>, id: RequestId, object: &[u8]) {
    let mut pieces = object.chunks(FRAGMENT_LEN).enumerate().peekable();
    for _ in 0..400 {
        while let Some(&(index, piece)) = pieces.peek() {
            if scene.clients[0].supply(id, index as u32, piece).is_err() {
                break;
            }
            pieces.next();
        }
        drive(scene, 1);
        if scene.clients[0].put_outcome(id).is_some() {
            break;
        }
    }
}

/// Plays the scene. With `return_first` the link returns the old reference before the abandon;
/// without it the abandon and a `retire` come first, beside the held reference.
fn play(scene: &mut Scene<'_, '_>, seen: &mut Seen, return_first: bool) {
    let old = payload(2 * FRAGMENT_LEN, 53);
    seen.old_first = old[..FRAGMENT_LEN].to_vec();
    scene.nets[0]
        .borrow_mut()
        .set_tx_release(TxRelease::Withheld);
    let id = upload(scene, 6, &old, 30_000_000);
    let supplied = scene.clients[0].supply(id, 0, &old[..FRAGMENT_LEN]);
    drive(scene, 1);
    seen.sent = slots(scene);
    seen.nic_sent = scene.nets[0].borrow().nic_held();
    if supplied.is_err() {
        seen.sent.0 = usize::MAX;
        return;
    }

    scene.reopen(0);
    seen.outcome_replaced = scene.clients[0].put_outcome(id);
    seen.replaced = slots(scene);
    seen.retire_unknown = scene.clients[0].retire(id);
    if seen.retire_unknown {
        return;
    }

    scene.nets[0]
        .borrow_mut()
        .set_tx_release(TxRelease::AtDelivery);
    seen.new = payload(FRAGMENT_LEN, 54);
    let new = seen.new.clone();
    let successor = upload(scene, 7, &new, 30_000_000);
    supply_all(scene, successor, &new);
    seen.successor = scene.clients[0].put_outcome(successor);
    seen.after_successor = slots(scene);

    if return_first {
        scene.nets[0].borrow_mut().release_tx();
        drive(scene, 2);
        seen.returned = Some(slots(scene));
        seen.abandoned = scene.clients[0].abandon(id);
    } else {
        seen.abandoned = scene.clients[0].abandon(id);
        let nic = scene.nets[0].borrow().nic_held();
        let before = slots(scene);
        let retired = scene.clients[0].retire(id);
        seen.retire_held = Some((nic, before, retired));
        if retired {
            return;
        }
        scene.nets[0].borrow_mut().release_tx();
        drive(scene, 2);
        seen.returned = Some(slots(scene));
    }
    seen.retire_returned = Some(scene.clients[0].retire(id));
    seen.read_new = Some(scene.read(0, 7, 0));
    seen.read_old = Some(scene.read(1, 6, 0).0);
}

fn run(return_first: bool) -> Seen {
    let mut seen = Seen::default();
    scene(&PRINCIPALS, |mut scene| {
        play(&mut scene, &mut seen, return_first)
    });
    seen
}

#[unit_fixture]
/// The judgments both tests share: everything up to the abandon.
fn judge_until_abandon(seen: &Seen) {
    let old = Some(seen.old_first.clone());
    assert_eq!(
        seen.sent.0, 1,
        "premise: the first DATA send leaves one source slot with a piece: {seen:?}"
    );
    assert!(
        seen.nic_sent >= 1,
        "premise: the link holds a device reference after the first DATA send: {seen:?}"
    );
    assert_eq!(
        seen.outcome_replaced,
        Some(UploadOutcome::Unknown),
        "a session replacement after a DATA send ends the upload Unknown"
    );
    assert_eq!(
        seen.replaced,
        (1, old.clone()),
        "the device-held source keeps its slot and its bytes through the replacement"
    );
    assert!(
        !seen.retire_unknown,
        "an Unknown upload does not retire before its abandon"
    );
    assert_eq!(
        seen.successor,
        Some(UploadOutcome::Published),
        "the successor upload publishes from the free slots"
    );
    assert_eq!(
        seen.after_successor,
        (1, old),
        "the old source keeps its slot and its bytes through the successor upload"
    );
    assert!(seen.abandoned, "the Unknown upload takes its abandon");
}

#[unit_fixture]
/// The judgments both tests share after the link's return.
fn judge_after_return(seen: &Seen) {
    assert_eq!(
        seen.returned,
        Some((0, None)),
        "the link's return frees the old slot"
    );
    assert_eq!(
        seen.retire_returned,
        Some(true),
        "the old request retires after its abandon and the link's return"
    );
    assert_eq!(
        seen.read_new,
        Some((Some(Outcome::Complete), seen.new.clone())),
        "the successor published its own bytes"
    );
    assert_eq!(
        seen.read_old,
        Some(Some(Outcome::Missing)),
        "the replaced upload published nothing"
    );
}

#[test]
fn retire_after_abandon_refuses_until_the_nic_returns_the_source() {
    let seen = run(false);
    judge_until_abandon(&seen);
    let Some((nic, before, retired)) = seen.retire_held.clone() else {
        panic!("premise: the scene asked retire beside the held reference: {seen:?}");
    };
    assert!(
        nic >= 1,
        "premise: the link still holds a device reference when retire is asked: {seen:?}"
    );
    assert_eq!(
        before,
        (1, Some(seen.old_first.clone())),
        "the old source keeps its slot and its bytes through the abandon"
    );
    assert!(
        !retired,
        "the old request retires only after abandon and the NIC's return; retire succeeded \
         after the abandon while the link held {nic} device reference(s) and the old slot held its piece"
    );
    judge_after_return(&seen);
}

#[test]
fn once_the_nic_returned_the_source_retire_after_abandon_succeeds() {
    let seen = run(true);
    judge_until_abandon(&seen);
    assert_eq!(
        seen.retire_held, None,
        "premise: the sibling asks retire only after the link's return"
    );
    judge_after_return(&seen);
}
