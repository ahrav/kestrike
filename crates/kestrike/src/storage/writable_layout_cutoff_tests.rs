//! Layout refusals of a fill reservation after admission closed.
//!
//! A reservation refuses a drained storage `TornDown` and lengths that do not lay out under the storage's
//! caps `Layout` before the cutoff read, its read of the closed flag, so both refusals are possible after
//! close, as they are for the decision itself. A decision made for other lengths is refused `Superseded`
//! next, and `Closed` follows. `FillAttempt::reserve_storage` and `FillAttempt::promise_storage` run these
//! checks in this order; on a storage without a sequence arena `promise_storage` refuses
//! `Layout(MultipleExtents)` after the cutoff read.
//!
//! Every case builds its own storage, takes the admission decision and begins its fill attempt while the
//! storage is open, and reserves with a budget of zero steps. Every case closes admission with
//! `Storage::close` before it reserves, except the open premise of
//! `a_promise_after_close_refuses_closed_before_multiple_extents`.
//!
//! - `a_reservation_after_close_refuses_layout_before_closed`: a (4, 20) object on the one-extent storage
//!   whose caps are 16 metadata bytes and 200 body bytes, through `reserve_storage`. An unknown metadata
//!   length, an unknown body length, a metadata length over the cap and a body length over the cap are each
//!   refused `Layout` with the layout's own error, and the admitted lengths are refused `Closed`. No case
//!   spends a step.
//! - `a_promise_after_close_refuses_layout_before_closed`: an object of three extents on a storage with a
//!   sequence arena, through `promise_storage`. An unknown body length and a body length over the cap are
//!   refused `Layout`, and the admitted lengths are refused `Closed`; no case spends a step.
//!
//! - `a_promise_after_close_refuses_closed_before_multiple_extents`: the same object on a storage without
//!   a sequence arena. With admission open the promise is refused `Layout(MultipleExtents)`; after close it
//!   is refused `Closed`, so that refusal follows the cutoff read. Neither spends a step.
//!
//! Each test gathers its answers into values, lets every storage go, and asserts last.

use super::attempt_tests::{begin, ready};
use super::layout::LayoutError;
use super::owner::Storage;
use super::publish_tests::{TRIES, key};
use super::sequence_write_tests::{payload, storage as sequence_storage, storage_with};
use super::test_platform::TestPlatform;
use super::writable_tests::admit;
use super::{FillReserveError, WorkBudget, WorkCounters};

/// What one reservation on a closed storage answered: whether the storage was open at the decision and
/// closed at the reservation, the refusal (`None` for a granted reservation), and whether the budget of
/// zero steps was left untouched.
#[derive(Debug, PartialEq)]
struct Answer {
    closed_after_decision: bool,
    refusal: Option<FillReserveError>,
    untouched: bool,
}

/// The answer a closed storage is expected to give: `refusal`, with no step spent.
fn refused(refusal: FillReserveError) -> Answer {
    Answer {
        closed_after_decision: true,
        refusal: Some(refusal),
        untouched: true,
    }
}

#[unit_fixture]
/// Admits a (4, 20) object on a fresh one-extent storage, begins its attempt, closes admission, and
/// reserves with the lengths `metadata` and `body`.
fn reserved_after_close(metadata: Option<usize>, body: Option<usize>) -> Answer {
    let storage = ready(3);
    let admitted = admit(&storage, 4, 20);
    let attempt = begin(&storage, &key(1)).unwrap();
    let open = !storage.is_closed();
    storage.close();
    let mut zero = WorkBudget::new(0);
    let refusal = attempt
        .reserve_storage(admitted, metadata, body, TRIES, &mut zero)
        .err();
    Answer {
        closed_after_decision: open && storage.is_closed(),
        refusal,
        untouched: zero.counters() == WorkCounters::default(),
    }
}

/// The metadata bytes of the three-extent object.
const METADATA: usize = 24;

#[unit_fixture]
/// Admits an object of three extents on a fresh storage with a sequence arena, begins its attempt, closes
/// admission, and promises with the body length `body(admitted body length)`.
fn promised_after_close(body: impl Fn(usize) -> Option<usize>) -> Answer {
    promised(sequence_storage(), true, body)
}

#[unit_fixture]
/// Admits an object of three extents on `storage`, begins its attempt, closes admission when `close`, and
/// promises with the body length `body(admitted body length)`.
fn promised(
    storage: Storage<TestPlatform>,
    close: bool,
    body: impl Fn(usize) -> Option<usize>,
) -> Answer {
    let admitted_body = payload(3, 5).len() - METADATA;
    let admitted = admit(&storage, METADATA, admitted_body);
    let several = admitted.extents() > 1;
    let attempt = begin(&storage, &key(1)).unwrap();
    let open = !storage.is_closed();
    if close {
        storage.close();
    }
    let mut zero = WorkBudget::new(0);
    let refusal = attempt
        .promise_storage(admitted, Some(METADATA), body(admitted_body), &mut zero)
        .err();
    Answer {
        closed_after_decision: several && open && storage.is_closed(),
        refusal,
        untouched: zero.counters() == WorkCounters::default(),
    }
}

/// `FillAttempt::reserve_storage`: after close, lengths that cannot be laid out are refused
/// `Layout`, and the admitted lengths are refused `Closed`.
#[test]
fn a_reservation_after_close_refuses_layout_before_closed() {
    let unknown_metadata = reserved_after_close(None, Some(20));
    let unknown_body = reserved_after_close(Some(4), None);
    let metadata_over_cap = reserved_after_close(Some(17), Some(20));
    let body_over_cap = reserved_after_close(Some(4), Some(201));
    let admitted = reserved_after_close(Some(4), Some(20));
    assert_eq!(
        unknown_metadata,
        refused(FillReserveError::Layout(LayoutError::UnknownLength)),
        "an unknown metadata length is refused Layout after close, with no step spent"
    );
    assert_eq!(
        unknown_body,
        refused(FillReserveError::Layout(LayoutError::UnknownLength)),
        "an unknown body length is refused Layout after close, with no step spent"
    );
    assert_eq!(
        metadata_over_cap,
        refused(FillReserveError::Layout(LayoutError::MetadataTooLarge {
            len: 17,
            cap: 16
        })),
        "a metadata length over the cap is refused Layout after close, with no step spent"
    );
    assert_eq!(
        body_over_cap,
        refused(FillReserveError::Layout(LayoutError::BodyTooLarge {
            len: 201,
            cap: 200
        })),
        "a body length over the cap is refused Layout after close, with no step spent"
    );
    assert_eq!(
        admitted,
        refused(FillReserveError::Closed),
        "lengths that lay out as the decision describes are refused Closed, with no step spent"
    );
}

/// `FillAttempt::promise_storage`: the same two refusals for an object of several extents on a
/// closed storage with a sequence arena.
#[test]
fn a_promise_after_close_refuses_layout_before_closed() {
    let unknown_body = promised_after_close(|_| None);
    let body_over_cap = promised_after_close(|_| Some(usize::MAX / 2));
    let admitted = promised_after_close(Some);
    assert_eq!(
        unknown_body,
        refused(FillReserveError::Layout(LayoutError::UnknownLength)),
        "an unknown body length is refused Layout after close, with no step spent"
    );
    assert!(
        body_over_cap.closed_after_decision
            && body_over_cap.untouched
            && matches!(
                body_over_cap.refusal,
                Some(FillReserveError::Layout(LayoutError::BodyTooLarge { .. }))
            ),
        "a body length over the cap is refused Layout after close, with no step spent: \
         {body_over_cap:?}"
    );
    assert_eq!(
        admitted,
        refused(FillReserveError::Closed),
        "lengths that lay out as the decision describes are refused Closed, with no step spent"
    );
}

/// `FillAttempt::promise_storage` on a storage without a sequence arena: the `MultipleExtents` refusal
/// of an object of several extents follows the cutoff read, so a closed storage answers `Closed`.
#[test]
fn a_promise_after_close_refuses_closed_before_multiple_extents() {
    let open = promised(storage_with(0), false, Some);
    let closed = promised(storage_with(0), true, Some);
    assert_eq!(
        open,
        Answer {
            closed_after_decision: false,
            refusal: Some(FillReserveError::Layout(LayoutError::MultipleExtents {
                extents: 3
            })),
            untouched: true,
        },
        "premise: with admission open, a storage without a sequence arena refuses the promise \
         MultipleExtents, with no step spent"
    );
    assert_eq!(
        closed,
        refused(FillReserveError::Closed),
        "after close the same promise is refused Closed, with no step spent"
    );
}
