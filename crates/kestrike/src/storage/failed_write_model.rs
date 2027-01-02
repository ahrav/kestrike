//! Loom kernel for the failed-write mark against a service return, over every schedule of the two threads' accesses to the slot's word. A writer ends the last outstanding command of a fill's write set, which the device failed, through the production [`write_ended`]: the mark, then the release of the set's write right. Service sights the word with an acquire load and, when the production [`reusable`] admits the count it read, returns the slot's extent with the read-modify-write `return_extent` makes. In production the volume's owner makes the writer's two writes in `end_member`, through `end_write`, and `Storage::service` makes the sighting and the return under the pool gate.
//!
//! Model substitutions:
//!
//! - The slot's word is a loom atomic laid out as the `word` module states. It starts as the word of a fill whose owner's end parked the slot while one write command was outstanding: incarnation one, `Filling`, the park's flag and the write set's one right.
//! - The writer is the model's main thread. Its one step is the production body, called with the command failed and last.
//! - Service is a model-local thread for its visit beside the writer. When that visit held the slot, the main thread makes one more behind the join, as a later service call does. Loom keeps one last access of a word: a store of a thread that loaded the word itself is not held against an earlier load of another thread, so the writer, whose mark loads the word ahead of its exchange, runs first and service's load is held against its stores. A visit is the production decision reduced to one slot: the acquire load, [`reusable`] over the sighted count with no journal position to wait for, and the return's one read-modify-write over the bits `return_extent` clears, whose replaced word decides where the extent goes. No other participant takes the pool gate, so the kernel leaves it out.
//! - The hold set has room, so the return hands the extent of a marked word to it and the extent of every other word to the free set. Where the extent went is a value only service writes.
//! - The `Dropped` writer sets [`WRITE_MARKS`] to represent a failed command whose range was dropped. When the replaced word contains both bits, the return sends the extent to the hold set.
//!
//! At the end of every execution the slot returned once, its word is the `Free` value of incarnation one, which holds no mark, and its extent is in the hold set. The kernel counts, outside the model, the executions in which the visit beside the writer returned the slot, and asserts the count is nonzero.
//!
//! Negative control: a writer that releases the right ahead of the mark lets that visit read the zero count and return an unmarked word, so the extent rejoins the free set and the mark lands on the `Free` word.
//!
//! Negative control for the dropped-range bit: a writer that sets [`RANGE_DROPPED`] after the release lets that visit return a word with the mark alone, so the extent rejoins the free set and the bit lands on the `Free` word.
//!
//! Run with
//! `RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_LTO=false cargo test -p kestrike --lib --release failed_write_model`.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize as StdUsize, Ordering as StdOrdering};

use loom::sync::Mutex;
use loom::sync::atomic::{AtomicU64, Ordering};
use loom::thread;

use super::lease::write_ended;
use super::recovery::{NO_RECORD, reusable};
use super::word::{
    self, ABANDONED, FLAGS, MARKER, POLICY, RANGE_DROPPED, REF, STATE, SlotState, VISITED,
    WRITE_FAILED, WRITE_MARKS,
};

/// The incarnation of the fill whose write the device failed.
const INCARNATION: u64 = 1;

/// The bits the return's read-modify-write clears, as `return_extent` does.
const RETURNED: u64 = FLAGS | VISITED | STATE | POLICY | MARKER | WRITE_MARKS;

/// The order of the writer's two writes.
#[derive(Clone, Copy)]
enum Writer {
    /// The production body: the mark, then the release.
    Production,
    /// The release, then the mark.
    ReleaseFirst,
    /// `WRITE_FAILED` and `RANGE_DROPPED` together represent a failed command whose range was dropped.
    Dropped,
    /// A visitor between the release and `RANGE_DROPPED` can free the extent, leaving the writer to mark a free word.
    DropBehindRelease,
}

impl Writer {
    fn holds(self) -> u64 {
        match self {
            Self::Production | Self::ReleaseFirst => WRITE_FAILED,
            Self::Dropped | Self::DropBehindRelease => WRITE_MARKS,
        }
    }

    fn end(self, slot_word: &AtomicU64) {
        match self {
            Self::Production => write_ended(slot_word, WRITE_FAILED, true),
            Self::ReleaseFirst => {
                slot_word.fetch_sub(REF, Ordering::Release);
                slot_word.fetch_or(WRITE_FAILED, Ordering::Relaxed);
            }
            Self::Dropped => write_ended(slot_word, WRITE_MARKS, true),
            Self::DropBehindRelease => {
                slot_word.fetch_or(WRITE_FAILED, Ordering::Relaxed);
                slot_word.fetch_sub(REF, Ordering::Release);
                slot_word.fetch_or(RANGE_DROPPED, Ordering::Relaxed);
            }
        }
    }
}

/// Where a returned extent went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// The hold set took it.
    Held,
    /// It rejoined the free set.
    Freed,
}

/// One service visit of the slot: the acquire sighting, the production reuse decision over the sighted count and, where it admits, the return's read-modify-write, whose replaced word decides the extent's fate. `None` leaves the slot for a later visit.
fn visit(slot_word: &AtomicU64, holds: u64) -> Option<Fate> {
    let sighted = slot_word.load(Ordering::Acquire);
    if !reusable(word::refs(sighted) as u64, NO_RECORD, 0, false) {
        return None;
    }
    let previous = slot_word.fetch_and(!RETURNED, Ordering::Relaxed);
    assert!(
        word::refs(previous) == 0 && word::well_formed(previous),
        "an extent returned while a right is outstanding, or with a malformed word"
    );
    Some(if previous & holds == holds {
        Fate::Held
    } else {
        Fate::Freed
    })
}

/// The kernel with the writer's two writes in the order `writer` names, counting the executions in which the visit beside the writer returned the slot.
fn mark_model(writer: Writer) {
    let raced = Arc::new(StdUsize::new(0));
    let reached = Arc::clone(&raced);
    let mut builder = loom::model::Builder::new();
    builder.preemption_bound = None;
    builder.check(move || {
        let slot_word = Arc::new(AtomicU64::new(
            INCARNATION | ABANDONED | SlotState::Filling.bits() | REF,
        ));
        let visiting = {
            let slot_word = Arc::clone(&slot_word);
            thread::spawn(move || visit(&slot_word, writer.holds()))
        };
        writer.end(&slot_word);
        let beside = visiting.join().unwrap();
        if beside.is_some() {
            raced.fetch_add(1, StdOrdering::Relaxed);
        }
        let fate = beside.or_else(|| visit(&slot_word, writer.holds()));
        let free = slot_word.load(Ordering::Relaxed);
        assert_eq!(
            free & WRITE_FAILED,
            0,
            "a free word holds the failed-write mark"
        );
        assert_eq!(
            free & RANGE_DROPPED,
            0,
            "a free word holds the dropped-range bit"
        );
        assert_eq!(
            free, INCARNATION,
            "a returned word keeps a flag, a state or a count"
        );
        assert_eq!(
            fate,
            Some(Fate::Held),
            "a marked slot's extent rejoined the free set"
        );
    });
    assert_ne!(
        reached.load(StdOrdering::Relaxed),
        0,
        "no schedule returned the slot beside its writer"
    );
}

#[test]
fn a_service_return_at_a_zero_count_reads_the_failed_write_mark_and_holds_the_extent() {
    mark_model(Writer::Production);
}

#[test]
#[should_panic(expected = "a free word holds the failed-write mark")]
fn negative_control_a_release_ahead_of_the_mark_frees_the_extent_and_marks_a_free_word() {
    mark_model(Writer::ReleaseFirst);
}

#[test]
fn a_service_return_at_a_zero_count_reads_the_dropped_range_bit_with_the_mark_and_holds_the_extent()
{
    mark_model(Writer::Dropped);
}

#[test]
#[should_panic(expected = "a free word holds the dropped-range bit")]
fn negative_control_a_dropped_range_bit_behind_the_release_frees_the_extent_and_lands_on_a_free_word()
 {
    mark_model(Writer::DropBehindRelease);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refused {
    Kept,
    Freed,
}

struct Gated {
    free: bool,
    returned: bool,
    taken: bool,
}

fn full_visit(slot_word: &AtomicU64, gate: &Mutex<Gated>, kept: &AtomicU64, refused: Refused) {
    let mut pool = gate.lock().unwrap();
    if pool.returned {
        return;
    }
    let Some(fate) = visit(slot_word, WRITE_FAILED) else {
        return;
    };
    pool.returned = true;
    match (fate, refused) {
        (Fate::Held, Refused::Kept) => kept.store(1, Ordering::Relaxed),
        (Fate::Held, Refused::Freed) | (Fate::Freed, _) => pool.free = true,
    }
}

fn claim(gate: &Mutex<Gated>, kept: &AtomicU64) -> bool {
    let mut pool = gate.lock().unwrap();
    if kept.load(Ordering::Relaxed) != 0 {
        return false;
    }
    pool.taken |= std::mem::take(&mut pool.free);
    true
}

/// The full hold set's kernel: the writer on the main thread, as in [`mark_model`], with service's visit and a claim beside it. It counts the executions in which that visit returned the slot, and those in which the claim beside it came behind the return and was refused.
fn full_hold_set_model(writer: Writer, refused: Refused) {
    let raced = Arc::new([StdUsize::new(0), StdUsize::new(0)]);
    let reached = Arc::clone(&raced);
    let mut builder = loom::model::Builder::new();
    builder.preemption_bound = None;
    builder.check(move || {
        let slot_word = Arc::new(AtomicU64::new(
            INCARNATION | ABANDONED | SlotState::Filling.bits() | REF,
        ));
        let gate = Arc::new(Mutex::new(Gated {
            free: false,
            returned: false,
            taken: false,
        }));
        let kept = Arc::new(AtomicU64::new(0));
        let visiting = {
            let (slot_word, gate, kept) =
                (Arc::clone(&slot_word), Arc::clone(&gate), Arc::clone(&kept));
            thread::spawn(move || full_visit(&slot_word, &gate, &kept, refused))
        };
        let claiming = {
            let (gate, kept) = (Arc::clone(&gate), Arc::clone(&kept));
            thread::spawn(move || claim(&gate, &kept))
        };
        writer.end(&slot_word);
        visiting.join().unwrap();
        let beside = claiming.join().unwrap();
        let returned = gate.lock().unwrap().returned;
        for (count, reached) in raced.iter().zip([returned, !beside]) {
            count.fetch_add(usize::from(reached), StdOrdering::Relaxed);
        }
        full_visit(&slot_word, &gate, &kept, refused);
        let granted = claim(&gate, &kept);
        let pool = gate.lock().unwrap();
        assert!(pool.returned, "service returned the slot");
        assert!(!pool.taken, "a claim took the place of a failed write");
        assert!(!granted, "a claim behind the return was not refused");
    });
    let [returned, met] = [0, 1].map(|at: usize| reached[at].load(StdOrdering::Relaxed));
    assert_ne!(
        returned, 0,
        "no schedule returned the slot beside its writer"
    );
    assert_ne!(met, 0, "no claim beside the return was refused");
}

#[test]
fn a_full_hold_set_keeps_the_extent_from_every_claim_beside_the_return_and_behind_it() {
    full_hold_set_model(Writer::Production, Refused::Kept);
}

#[test]
#[should_panic(expected = "a claim took the place of a failed write")]
fn negative_control_a_return_that_frees_a_refused_extent_hands_it_to_a_claim() {
    full_hold_set_model(Writer::Production, Refused::Freed);
}

#[test]
#[should_panic(expected = "a claim took the place of a failed write")]
fn negative_control_a_release_ahead_of_the_mark_hands_the_extent_to_a_claim_behind_a_full_hold_set()
{
    full_hold_set_model(Writer::ReleaseFirst, Refused::Kept);
}
