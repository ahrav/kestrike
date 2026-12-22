//! The oracle's rule "a released checkpoint left a publication's visibility open". Mapping:
//! a publication stays observable to a reader that pinned its era before the removal until that reader's
//! interval ends (`storage::grace`), so capacity the ledgers show returned while such an interval is open is
//! a released checkpoint with the publication's visibility open.
//!
//! The scenario publishes one object through the device fixture, lets a reader enter a protected interval
//! (`Registration::enter`) and invalidates the object. While the interval is open it runs three rounds of one
//! certification call and one service call, then the reader exits and a fourth round runs. The rows are
//! built from what production answered: the publication, the grace custody at the invalidation, the
//! visibility end (`GraceEnd`) at the reader's exit, the slot's and extent's returns in the round whose
//! service left the slot `Free`, the ledgers after every round, and a `Checkpoint::Released` in the first
//! round after which the pool and lease ledgers read empty. A return the ledgers show before the reader's
//! exit is recorded as it happened, the slot leaving grace custody with no visibility end, so the released
//! checkpoint that follows it is judged with the publication's visibility open.
//!
//! The judgment is the oracle's verdict over those rows, Custody and Resources. The scenario also keeps its
//! own log of each round, the slot's state, its count, the certified era and the service report, and compares
//! it with the retirement's era. The sibling runs the same steps with the reader registered but never inside
//! an interval: the first round returns the slot and its extent, and the oracle passes.

use super::grace_tests::{certified, certify, pinned, refs, retire_era, service};
use super::oracle_custody_tests::{META, Watch, generated};
use super::owner_fixture::{Device, arena, invalidate, publish, storage};
use super::publish_tests::key;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::{SlotIndex, Storage};
use crate::oracle::{
    Checkpoint, Custodian, KeyId, Label, Obligation, Outcome, ResourceKind, Verdict,
    VisibilityCause, check,
};

const OWNER: (KeyId, Label) = (KeyId(0), Label(1));
/// Rounds of one certification call and one service call before the reader's exit; one more follows it.
const ROUNDS_BEFORE_EXIT: usize = 3;

/// What one round of a certification call and a service call left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Round {
    before_exit: bool,
    state: SlotState,
    refs: usize,
    pin: Option<u64>,
    certified: u64,
    held: usize,
    released: usize,
    serviced: usize,
}

struct Run {
    verdict: Verdict,
    /// The reader's pinned era when the object was invalidated.
    pin_at_retirement: Option<u64>,
    /// The era the slot's retirement recorded.
    retired_in: u64,
    /// The slot's state and count after the invalidation, before any round.
    retired: (SlotState, usize),
    rounds: Vec<Round>,
    /// The round after which the scenario recorded `Checkpoint::Released`.
    released_after: Option<usize>,
}

/// Whether the pool's slot and extent ledgers and the lease ledger read empty.
fn ledgers_empty(storage: &Storage<TestPlatform>) -> bool {
    let Some(Some(ledger)) = storage.pool_report().map(|report| report.ledger) else {
        return false;
    };
    let (slots, raw) = (ledger.slots, ledger.raw);
    slots.filling + slots.resident + slots.retired == 0
        && raw.reserved + raw.resident + raw.retired + raw.waste == 0
        && storage
            .lease_report()
            .is_some_and(|report| report.reserved == 0)
}

/// Publishes one object, invalidates it with the reader inside a protected interval when `pin`, and runs the
/// rounds, recording the rows from what production answered.
fn run(pin: bool) -> Run {
    let storage = storage(8);
    let arena = arena(4);
    let mut device = Device::new(&storage, &arena);
    let mut w = Watch::in_episode(&storage, 1);
    let object = key(1);
    let payload = generated(OWNER.0, OWNER.1, 3000);
    publish(&storage, &mut device, &object, META, &payload);
    let at = w.published((&storage, &device), &object, OWNER, &payload);
    w.reports(&storage, &arena, &device.volume);
    let slot = at.0 as usize;
    let slot_row = (ResourceKind::Slot, at.0, at.1);
    let extent_row = (ResourceKind::Extent, at.0, at.1);
    let state_of = |storage: &Storage<TestPlatform>| {
        storage
            .slot_state(SlotIndex(slot))
            .expect("a live pool and the slot")
            .0
    };

    let mut reader = storage.register().expect("a registration");
    let index = reader.index();
    let mut interval = pin.then(|| reader.enter().expect("a protected interval"));
    let pin_at_retirement = pinned(&storage, index);

    invalidate(&storage, &object).expect("invalidated");
    w.rec.invalidate(OWNER.0, Outcome::Acknowledged);
    w.retired(at);
    device.persist_journal();
    w.reports(&storage, &arena, &device.volume);
    let retired_in = retire_era(&storage, slot);
    let retired = (state_of(&storage), refs(&storage, slot));

    // No reader is inside an interval that began before the retirement: the visibility ends with it.
    let mut visible = true;
    if interval.is_none() {
        w.rec
            .end_visibility(slot_row, Custodian::Grace, OWNER, VisibilityCause::GraceEnd);
        visible = false;
    }
    let mut returned = false;
    let mut released_after = None;
    let mut rounds = Vec::new();
    for round in 0..=ROUNDS_BEFORE_EXIT {
        let before_exit = round < ROUNDS_BEFORE_EXIT;
        if !before_exit && let Some(interval) = interval.take() {
            interval.exit();
            // The reader's exit ends the visibility, unless production returned the slot before it.
            if !returned {
                w.rec
                    .end_visibility(slot_row, Custodian::Grace, OWNER, VisibilityCause::GraceEnd);
                visible = false;
            }
        }
        let _ = certify(&storage);
        let report = service(&storage);
        let state = state_of(&storage);
        if state == SlotState::Free && !returned {
            if visible {
                w.rec.release(slot_row, Custodian::Grace);
            }
            w.rec.release(extent_row, Custodian::Storage);
            returned = true;
        }
        w.reports(&storage, &arena, &device.volume);
        if returned && released_after.is_none() && ledgers_empty(&storage) {
            w.rec.checkpoint(Checkpoint::Released);
            released_after = Some(round);
        }
        rounds.push(Round {
            before_exit,
            state,
            refs: refs(&storage, slot),
            pin: pinned(&storage, index),
            certified: certified(&storage),
            held: report.held,
            released: report.released,
            serviced: report.serviced,
        });
    }
    Run {
        verdict: check(&w.rec.finish()),
        pin_at_retirement,
        retired_in,
        retired,
        rounds,
        released_after,
    }
}

#[unit_fixture]
/// The oracle passes Custody and Resources over the rows of `run`.
fn judge(run: &Run) {
    assert_eq!(
        run.verdict.violated(),
        None,
        "the oracle judges the recorded history: {:?}",
        run.rounds
    );
    assert!(
        run.verdict
            .satisfies(&[Obligation::Custody, Obligation::Resources]),
        "the oracle passes Custody and Resources: {:?}",
        run.verdict
    );
}

/// A reader inside an interval that began before the retirement holds the slot's anchor and extent through
/// three rounds; after its exit one certification and one service return them.
#[test]
fn a_reader_pinned_before_the_retirement_holds_the_anchor_until_it_exits() {
    let run = run(true);
    let pin = run.pin_at_retirement;
    assert!(
        pin.is_some_and(|pin| pin <= run.retired_in),
        "premise: the reader pinned an era no later than the retirement's: {pin:?}, {}",
        run.retired_in
    );
    assert!(
        run.retired.0 == SlotState::Retired && run.retired.1 > 0,
        "premise: the invalidation retired the slot with its anchor held: {:?}",
        run.retired
    );
    judge(&run);
    let (last, before) = run.rounds.split_last().expect("four rounds");
    assert_eq!(before.len(), ROUNDS_BEFORE_EXIT);
    for (at, round) in before.iter().enumerate() {
        assert_eq!(
            (round.before_exit, round.state, round.refs, round.pin),
            (true, SlotState::Retired, run.retired.1, pin),
            "round {at}, the interval open: the slot stays retired with its count, the reader pinned"
        );
        assert_eq!(
            (round.held, round.released, round.serviced),
            (1, 0, 0),
            "round {at}, the interval open: the service holds the slot and releases no anchor"
        );
        assert!(
            round.certified <= run.retired_in,
            "round {at}, the interval open: no certificate passes the retirement's era: {round:?}"
        );
    }
    assert_eq!(
        (last.before_exit, last.state, last.refs, last.pin),
        (false, SlotState::Free, 0, None),
        "after the reader's exit one round returns the slot"
    );
    assert_eq!(
        (last.held, last.released, last.serviced),
        (0, 1, 1),
        "after the reader's exit the service releases the one anchor and returns the slot whole"
    );
    assert!(
        last.certified > run.retired_in,
        "the certificate passed the retirement's era only after the exit: {last:?}"
    );
    assert_eq!(
        run.released_after,
        Some(ROUNDS_BEFORE_EXIT),
        "the ledgers read empty first in the round after the reader's exit"
    );
}

/// The sibling: the same steps with the reader registered and never inside an interval. The first round
/// returns the slot and its extent, and the later rounds find nothing.
#[test]
fn with_no_reader_pinned_the_first_round_returns_the_anchor() {
    let run = run(false);
    assert_eq!(
        run.pin_at_retirement, None,
        "premise: the reader holds no pin"
    );
    assert!(
        run.retired.0 == SlotState::Retired && run.retired.1 > 0,
        "premise: the invalidation retired the slot with its anchor held: {:?}",
        run.retired
    );
    judge(&run);
    let (first, later) = run.rounds.split_first().expect("four rounds");
    assert_eq!(
        (first.state, first.refs, first.pin),
        (SlotState::Free, 0, None),
        "the first round returns the slot"
    );
    assert_eq!(
        (first.held, first.released, first.serviced),
        (0, 1, 1),
        "the first service releases the one anchor and returns the slot whole"
    );
    assert!(
        first.certified > run.retired_in,
        "the first certificate passes the retirement's era: {first:?}"
    );
    for (at, round) in later.iter().enumerate() {
        assert_eq!(
            (
                round.state,
                round.refs,
                round.held,
                round.released,
                round.serviced
            ),
            (SlotState::Free, 0, 0, 0, 0),
            "later round {at} finds nothing to return"
        );
    }
    assert_eq!(
        run.released_after,
        Some(0),
        "the ledgers read empty after the first round"
    );
}
