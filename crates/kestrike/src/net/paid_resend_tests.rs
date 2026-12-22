//! Every owner turn "charges at most the configured copy bytes against the per-turn copy
//! budget, by that budget's own count of the payload copies and resend comparisons it funds", and the budget
//! "debits each comparison before it runs". The tests build a turn in which resends of fragments the lane
//! ring still holds outnumber what the budget can pay for.
//!
//! Every test runs the same steps over a live owner (`put_tests::scene_with`). Peer 1 brings an upload of
//! four full fragments to READY and delivers fragments 1, 2 and 3 without fragment 0, so the lane ring holds
//! the three unconsumed and the turn's copy budget has no copy to pay for. The test then delivers the three
//! again and polls the owner once, so one turn receives all three resends. It reads what that turn did from
//! the budget's own count (`Owner::put_turn_copy_bytes`, the bytes the turn's copy budget debited), the
//! owner's dropped-frame counter and the PUT ERRORs sent to the peer, then delivers fragment 0 and reads the
//! key back. The expected count comes from the test's inputs: a comparison debits its fragment's payload
//! bytes, so a budget of `copy_bytes` pays for `copy_bytes / FRAGMENT_LEN` of the three.
//!
//! - `a_turn_compares_the_held_resends_its_copy_budget_pays_for_and_drops_the_rest`: `copy_bytes` is the
//!   smallest the owner accepts, `2 * MAX_DATAGRAM`, which pays for two comparisons. The budget counts
//!   exactly two fragments' bytes, the third resend is dropped, no PUT ERROR is sent, and the upload
//!   publishes its exact bytes. An owner that compares a held resend without the debit counts nothing and
//!   drops nothing.
//! - `an_unpaid_held_resend_is_dropped_before_its_bytes_are_compared`: the same budget and steps, and the
//!   third resend carries a changed payload byte under a valid tag. The turn drops it and sends no PUT
//!   ERROR: its bytes were never compared, because the budget could not pay. The upload publishes the bytes
//!   it first received. An owner that compares before it debits ends the upload `ConflictingData` here.
//! - `a_paid_held_resend_that_differs_ends_the_upload_conflicting_data`: the control of the test above.
//!   The changed resend arrives first in the turn, where the budget pays for it, and the upload ends
//!   `ConflictingData`. So a compared difference is reported, and the silence of the test above means that
//!   no comparison ran.
//! - `a_turn_whose_copy_budget_pays_for_every_held_resend_compares_them_all`: the control without the
//!   shortage. With the fixture's `copy_bytes` of 64 KiB the budget counts three fragments' bytes, nothing
//!   is dropped and the upload publishes.
//!
//! Each test decides what it saw into plain values, lets the scene go, and asserts last.

use super::datagram::MAX_DATAGRAM;
use super::frame::Status;
use super::geometry::FRAGMENT_LEN;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::PutConfig;
use super::put_tests::{error, ready_upload, scene_with};

/// The key `Scene::fragment` uploads under.
const NAME: u8 = 5;
/// The fragments the lane ring holds unconsumed while fragment 0 is missing.
const HELD: [u32; 3] = [1, 2, 3];
/// Payload bytes of one full fragment, which one comparison debits.
const FRAGMENT: usize = FRAGMENT_LEN as usize;

/// What the turn that received the three resends did, and what the upload came to.
#[derive(Debug, PartialEq)]
struct Seen {
    /// Bytes the turn's copy budget debited, by its own count.
    copied: usize,
    /// Frames the turn dropped.
    dropped: u64,
    /// The statuses of the PUT ERRORs the turn sent to the uploading peer.
    errors: Vec<Status>,
    /// Whether the key reads back as the uploaded object once fragment 0 arrived; `None` when the key is
    /// not visible.
    published: Option<bool>,
}

/// What a turn with a budget of `copy_bytes` must do with three held resends that all match: compare the
/// ones the budget pays for and drop the rest, with no PUT ERROR, and the upload publishes its bytes.
fn expected(copy_bytes: usize) -> Seen {
    let paid = (copy_bytes / FRAGMENT).min(HELD.len());
    Seen {
        copied: paid * FRAGMENT,
        dropped: (HELD.len() - paid) as u64,
        errors: Vec::new(),
        published: Some(true),
    }
}

#[unit_fixture]
/// Runs the steps of the file comment under a copy budget of `copy_bytes`. The resends arrive in `order`,
/// and the resend of fragment `changed`, if any, carries one flipped payload byte under a valid tag.
fn held_resends(copy_bytes: usize, order: [u32; 3], changed: Option<u32>) -> Result<Seen, String> {
    let config = OwnerConfig {
        put: PutConfig {
            copy_bytes,
            ..OWNER.put
        },
        ..OWNER
    };
    let mut seen = Err("the scene did not run".to_owned());
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload(4 * FRAGMENT, 23);
        let (at, serial) = ready_upload(&mut scene, &object);
        for index in HELD {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(4);
        let refused: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        if !refused.is_empty() || scene.visible(NAME) {
            seen = Err(format!(
                "premise: the ring holds fragments 1..=3 of an open upload, saw errors {refused:?}"
            ));
            return;
        }
        let dropped = scene.owner.report().dropped;
        for index in order {
            let (header, mut body) = scene.fragment(at, serial, &object, index);
            if changed == Some(index) {
                body[50] ^= 1;
            }
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(1);
        let copied = scene.owner.put_turn_copy_bytes();
        let dropped = scene.owner.report().dropped - dropped;
        let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
        // An upload a PUT ERROR ended takes no further fragment.
        if errors.is_empty() {
            let (header, body) = scene.fragment(at, serial, &object, 0);
            scene.inject_edited(1, &header, &body, |_| {});
            scene.turns(20);
        }
        let published = scene.visible(NAME).then(|| scene.fetch(NAME) == object);
        seen = Ok(Seen {
            copied,
            dropped,
            errors,
            published,
        });
    });
    seen
}

#[test]
fn a_turn_compares_the_held_resends_its_copy_budget_pays_for_and_drops_the_rest() {
    let copy_bytes = 2 * MAX_DATAGRAM;
    let seen = held_resends(copy_bytes, HELD, None);
    assert!(
        copy_bytes / FRAGMENT == 2,
        "premise: the smallest copy budget pays for two comparisons"
    );
    assert_eq!(
        seen,
        Ok(expected(copy_bytes)),
        "a turn's copy budget of {copy_bytes} bytes pays for two of three held resends: it \
         counts their bytes and the third is dropped"
    );
}

#[test]
fn an_unpaid_held_resend_is_dropped_before_its_bytes_are_compared() {
    let copy_bytes = 2 * MAX_DATAGRAM;
    let seen = held_resends(copy_bytes, HELD, Some(HELD[2]));
    assert_eq!(
        seen,
        Ok(expected(copy_bytes)),
        "the budget debits each comparison before it runs, so the third resend, which it cannot \
         pay for, is dropped with its changed byte unread"
    );
}

#[test]
fn a_paid_held_resend_that_differs_ends_the_upload_conflicting_data() {
    let seen = held_resends(2 * MAX_DATAGRAM, [HELD[2], HELD[0], HELD[1]], Some(HELD[2]));
    let ended = seen
        .as_ref()
        .map(|seen| (seen.errors.as_slice(), seen.published));
    assert_eq!(
        ended,
        Ok((&[Status::ConflictingData][..], None)),
        "a compared resend that differs ends the upload: {seen:?}"
    );
    let copied = seen.map(|seen| seen.copied);
    assert!(
        copied.as_ref().is_ok_and(|copied| *copied >= FRAGMENT),
        "the comparison that found the difference was paid for: {copied:?}"
    );
}

#[test]
fn a_turn_whose_copy_budget_pays_for_every_held_resend_compares_them_all() {
    let copy_bytes = OWNER.put.copy_bytes;
    let seen = held_resends(copy_bytes, HELD, None);
    assert!(
        copy_bytes / FRAGMENT >= HELD.len(),
        "premise: the fixture's copy budget pays for three comparisons"
    );
    assert_eq!(
        seen,
        Ok(expected(copy_bytes)),
        "a budget of {copy_bytes} bytes pays for all three held resends and counts their bytes"
    );
}
