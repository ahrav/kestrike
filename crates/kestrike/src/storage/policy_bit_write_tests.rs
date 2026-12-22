//! The policy's bit writes on the production record change exactly their bits of a word that carries a
//! count, the visited bit and a flag; a set and a clear are idempotent.
//!
//! Every test runs on one thread on production `slot::Record`s. The lifetime word of each record is stored whole
//! before the writes, with an incarnation, the `Resident` state, a count of three, the visited bit and the
//! `ABANDONED` flag, and is read back through `PolicySlot::word`. The first test writes through
//! `PolicySlot::set_bits`, `clear_bits` and `move_bits` on words that hold more than one policy bit. The second
//! test shows the same through `Queue`. The sibling makes the same writes on words that hold one policy bit or
//! none, where a clear that names the word's only policy bit cannot show a clear of another one.

use std::sync::atomic::Ordering;

use super::policy::{Domain, POLICY_NONE, PolicySlot, Queue};
use super::slot::Record;
use super::word::{
    ABANDONED, DETACHED, EVICTED, LINKED, POLICY, REF, SlotState, VISITED, incarnation, refs,
};

/// The three policy bits, one at a time.
const BITS: [u64; 3] = [LINKED, DETACHED, EVICTED];

/// A word outside the policy bits: incarnation 7, `Resident`, a count of three, the visited bit and a flag.
fn base() -> u64 {
    let base = 7 | SlotState::Resident.bits() | (3 * REF) | VISITED | ABANDONED;
    assert_eq!(
        (base & POLICY, incarnation(base), refs(base)),
        (0, 7, 3),
        "premise: the base word holds no policy bit, incarnation 7 and a count of three"
    );
    base
}

/// A production record whose lifetime word is `word`.
fn record(word: u64) -> Record {
    let record = Record::free();
    record.ident.store(word, Ordering::Relaxed);
    assert_eq!(record.word(), word, "premise: the record holds the word");
    record
}

#[unit_fixture]
/// Every subset of the policy bits whose number of bits `count` accepts.
fn subsets(count: impl Fn(u32) -> bool) -> Vec<u64> {
    (0..8u64)
        .map(|pick| {
            (0..3)
                .filter(|at| pick >> at & 1 == 1)
                .fold(0, |held, at| held | BITS[at])
        })
        .filter(|held| count(held.count_ones()))
        .collect()
}

#[unit_fixture]
/// The words `PolicySlot::word` reads after each write of one bit to a record that holds `base() | held`: after
/// `set_bits(bit)`, after a second `set_bits(bit)`, after `clear_bits(bit)` and after a second `clear_bits(bit)`.
fn set_then_clear(held: u64, bit: u64) -> [u64; 4] {
    let record = record(base() | held);
    record.set_bits(bit);
    let set = record.word();
    record.set_bits(bit);
    let set_again = record.word();
    record.clear_bits(bit);
    let cleared = record.word();
    record.clear_bits(bit);
    [set, set_again, cleared, record.word()]
}

/// The words the writes of `set_then_clear` must leave, from the bit arithmetic alone.
fn expected(held: u64, bit: u64) -> [u64; 4] {
    let set = base() | held | bit;
    let cleared = base() | (held & !bit);
    [set, set, cleared, cleared]
}

/// On a word that holds more than one policy bit beside the count, the visited bit and the flag,
/// a set and a clear of one policy bit change that bit alone and a repeat changes nothing; a move replaces
/// exactly its bits; and a clear of `EVICTED` on a word that holds `DETACHED | EVICTED` leaves `DETACHED`.
#[test]
fn a_bit_write_on_a_word_of_several_policy_bits_changes_only_its_bits() {
    let several = subsets(|count| count >= 2);
    assert_eq!(
        several.len(),
        4,
        "premise: four subsets of two or three policy bits"
    );
    let mut seen = vec![];
    let mut want = vec![];
    for &held in &several {
        for bit in BITS {
            seen.push((held, bit, set_then_clear(held, bit)));
            want.push((held, bit, expected(held, bit)));
        }
    }
    assert_eq!(
        seen, want,
        "(policy bits held, bit written, words after set, set, clear, clear)"
    );

    let record = record(base() | LINKED);
    record.move_bits(LINKED, DETACHED | EVICTED);
    let moved = record.word();
    record.clear_bits(EVICTED);
    let released = record.word();
    record.set_bits(EVICTED);
    record.clear_bits(DETACHED);
    let undetached = record.word();
    assert_eq!(
        [moved, released, undetached],
        [
            base() | DETACHED | EVICTED,
            base() | DETACHED,
            base() | EVICTED
        ],
        "words after move_bits(LINKED, DETACHED | EVICTED), clear_bits(EVICTED), set_bits(EVICTED) and clear_bits(DETACHED)"
    );
}

/// What the queue shows of slot 0: its word and the domain's counts of members, detached slots, slots in flight
/// and units in flight.
#[derive(Debug, PartialEq, Eq)]
struct Queued {
    word: u64,
    members: u32,
    detached: u32,
    in_flight: u32,
    in_flight_units: u64,
}

/// The same through the queue: a linked slot marked evicted is detached and in flight, `Queue::release_evicted`
/// clears `EVICTED` alone, so the slot stays counted in `Domain::detached` and still carries `DETACHED`, and the
/// return of its extent uncounts it.
#[test]
fn release_evicted_leaves_a_detached_slot_counted_until_its_extent_returns() {
    const UNITS: u32 = 4;
    let slots = [record(base()), record(base())];
    let mut next = [POLICY_NONE; 2];
    let mut domain = Domain::EMPTY;
    let queued = |slots: &[Record; 2], domain: &Domain| Queued {
        word: slots[0].word(),
        members: domain.members,
        detached: domain.detached,
        in_flight: domain.in_flight,
        in_flight_units: domain.in_flight_units,
    };

    Queue::new(&slots, &mut next, &mut domain).link(0);
    Queue::new(&slots, &mut next, &mut domain).link(1);
    let linked = queued(&slots, &domain);
    let was_member = Queue::new(&slots, &mut next, &mut domain).mark_evicted(0, UNITS);
    assert!(was_member, "premise: the mark found slot 0 linked");
    let marked = queued(&slots, &domain);
    Queue::new(&slots, &mut next, &mut domain).release_evicted(0, UNITS);
    let released = queued(&slots, &domain);
    Queue::new(&slots, &mut next, &mut domain).release_evicted(0, UNITS);
    let released_again = queued(&slots, &domain);
    let previous = slots[0].ident.fetch_and(!POLICY, Ordering::Relaxed);
    Queue::new(&slots, &mut next, &mut domain).clear(0, 0, previous);
    let returned = queued(&slots, &domain);

    let at =
        |word: u64, members: u32, detached: u32, in_flight: u32, in_flight_units: u64| Queued {
            word,
            members,
            detached,
            in_flight,
            in_flight_units,
        };
    assert_eq!(
        [linked, marked, released, released_again, returned],
        [
            at(base() | LINKED, 2, 0, 0, 0),
            at(base() | DETACHED | EVICTED, 1, 1, 1, u64::from(UNITS)),
            at(base() | DETACHED, 1, 1, 0, 0),
            at(base() | DETACHED, 1, 1, 0, 0),
            at(base(), 1, 0, 0, 0),
        ],
        "slot 0 after link, mark_evicted, release_evicted, a second release_evicted and its extent's return"
    );
    assert_eq!(slots[1].word(), base() | LINKED, "slot 1 keeps its word");
}

/// The sibling without the several policy bits: the same writes on a word that holds one policy bit or none
/// change only the bit written, and a repeat changes nothing.
#[test]
fn a_bit_write_on_a_word_of_at_most_one_policy_bit_changes_only_its_bit() {
    let few = subsets(|count| count <= 1);
    assert_eq!(
        few.len(),
        4,
        "premise: the empty subset and the three single bits"
    );
    let mut seen = vec![];
    let mut want = vec![];
    for &held in &few {
        for bit in BITS {
            if held & !bit == 0 {
                seen.push((held, bit, set_then_clear(held, bit)));
                want.push((held, bit, expected(held, bit)));
            }
        }
    }
    assert_eq!(
        seen.len(),
        6,
        "premise: three writes on no policy bit and three on the bit itself"
    );
    assert_eq!(
        seen, want,
        "(policy bits held, bit written, words after set, set, clear, clear)"
    );
}
