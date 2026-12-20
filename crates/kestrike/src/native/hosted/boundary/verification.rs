//! The proofs of the boundary's checks, each over every value of the words and the address a C caller can pass.
//!
//! `one_size_and_one_version_are_admitted_the_library_s_own` holds the head words' check and the counters' size check to equalities: the library's own pair is admitted, and any two admitted pairs are one pair. `an_enumerator_word_numbers_one_member_or_nothing_and_zero_numbers_nothing` holds the three enumerations a caller passes in, both ways: a word that numbers a member is that member's own number, every member's number names it, zero numbers nothing, and a presence member is never zero. `a_list_is_read_from_a_placed_pointer_within_its_cap_and_an_empty_one_from_any` holds the count a list is read with: zero for a count of zero at any address, the stated count where it is within the cap and the address is neither null nor off the element's alignment, and no read otherwise.
//!
//! Bounds: none; each check is a function of at most three words. The proofs read no memory behind an address: the reads the checks admit are the interpreter lane's cases.
//!
//! The proofs of the token tables run a history against a shadow model. `a_loan_s_token_names_its_loan_until_it_is_spent_and_nothing_after` holds a handle's loans: a loan is held in a free place under a generation that is never zero and that no earlier loan of the place carried; a token takes its loan out, puts it back and spends it exactly while it names the place's own generation, a loan that is out is neither taken out nor spent again, and a spent token names nothing, also once its place holds a later loan. `a_kept_value_is_released_once_by_its_own_ticket_and_by_no_other` holds the kept completions: a value is kept in the empty place of its ticket's entry, is handed back for an entry outside the table or a place that holds one, and is released once, by the generation it was kept under and by no other.
//!
//! Bounds of the two: two places and [`STEPS`] symbolic steps, so each runs at an unwinding of `STEPS + 1`; a token's slot and a ticket's entry range one past the table, and a loan's generation over 0 through 3, so a history reaches a place's second loan and a stale token of its first. The record array the loans stand on has proofs of its own, of its generations and its retirement; a loan's place is not retired within these bounds.

use super::abi::{self, Config, CountersRecord, Pool, VERSION};
use super::checks::{counted, head_words, placed, sized};
use super::tables::{Kept, Loans};
use crate::storage::{HugepageSize, PoolKind};

/// Steps of one symbolic history of a table.
const STEPS: usize = 4;

/// Places of a table.
const PLACES: usize = 2;

/// One place of a handle's loans as the shadow model holds it.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Free,
    Held(u8),
    Out,
}

#[kani::proof]
fn one_size_and_one_version_are_admitted_the_library_s_own() {
    let (size, version, other_size, other_version): (u32, u32, u32, u32) = kani::any();
    assert!(head_words(size_of::<Config>() as u32, VERSION));
    assert!(sized::<CountersRecord>(size_of::<CountersRecord>() as u32));
    if head_words(size, version) && head_words(other_size, other_version) {
        assert!(size == other_size && version == other_version);
    }
    if sized::<CountersRecord>(size) && sized::<CountersRecord>(other_size) {
        assert!(size == other_size);
    }
    kani::cover!(!head_words(size, VERSION), "another size is refused");
    kani::cover!(
        !head_words(size_of::<Config>() as u32, version),
        "another version is refused"
    );
}

#[kani::proof]
fn an_enumerator_word_numbers_one_member_or_nothing_and_zero_numbers_nothing() {
    let word: u32 = kani::any();
    if let Some(kind) = abi::pool_kind_of(word) {
        assert!(abi::pool_kind(kind) == word && word != 0);
    }
    if let Some(size) = abi::page_of(word) {
        assert!(abi::page(size) == word && word != 0);
    }
    if let Some(allowed) = abi::no_iommu_of(word) {
        assert!(abi::no_iommu(allowed) == word && word != 0);
    }
    for kind in PoolKind::ALL {
        assert!(abi::pool_kind_of(abi::pool_kind(kind)) == Some(kind));
    }
    for size in [HugepageSize::TwoMiB, HugepageSize::OneGiB] {
        assert!(abi::page_of(abi::page(size)) == Some(size));
    }
    let present: bool = kani::any();
    assert!(abi::no_iommu_of(abi::no_iommu(present)) == Some(present));
    assert!(abi::presence(present) != 0 && abi::presence(present) != abi::presence(!present));
    kani::cover!(abi::pool_kind_of(word).is_none(), "a word numbers no kind");
}

#[kani::proof]
fn a_list_is_read_from_a_placed_pointer_within_its_cap_and_an_empty_one_from_any() {
    let (address, count, cap): (usize, u32, u32) = kani::any();
    let pointer = address as *const Pool;
    let whole = address != 0 && address % align_of::<Pool>() == 0;
    assert!(placed(pointer) == whole);
    match counted(pointer, count, cap) {
        Some(read) => assert!(read == count as usize && (count == 0 || (count <= cap && whole))),
        None => assert!(count != 0 && (count > cap || !whole)),
    }
    kani::cover!(count > 0 && counted(pointer, count, cap).is_some());
    kani::cover!(count > cap && address == 0);
}

#[kani::proof]
#[kani::unwind(5)]
fn a_loan_s_token_names_its_loan_until_it_is_spent_and_nothing_after() {
    let mut loans = Loans::<u8>::new(PLACES as u32);
    // Each place with the generation its loan carries, or its next loan will.
    let mut shadow = [(Place::Free, 1u64); PLACES];
    let (mut again, mut stale) = (false, false);
    for _ in 0..STEPS {
        let (slot, generation, value): (u32, u64, u8) = kani::any();
        kani::assume(slot <= PLACES as u32 && generation <= 3);
        let named = shadow.get(slot as usize).copied();
        let named = named.filter(|(_, carried)| *carried == generation);
        let held = named.and_then(|(place, _)| match place {
            Place::Held(loan) => Some(loan),
            Place::Free | Place::Out => None,
        });
        let out = named.is_some_and(|(place, _)| place == Place::Out);
        stale |= shadow.get(slot as usize).is_some_and(|(place, carried)| {
            matches!(place, Place::Held(_)) && *carried > generation
        });
        match kani::any::<u8>() {
            0 => match loans.hold(value) {
                Ok((slot, generation)) => {
                    let place = &mut shadow[slot as usize];
                    assert!(
                        place.0 == Place::Free,
                        "a loan held in a place that is not free"
                    );
                    assert!(place.1 == generation && generation != 0);
                    again |= generation > 1;
                    place.0 = Place::Held(value);
                }
                Err(back) => {
                    assert!(back == value);
                    assert!(shadow.iter().all(|(place, _)| *place != Place::Free));
                }
            },
            1 => {
                assert!(loans.out(slot, generation) == held);
                if held.is_some() {
                    shadow[slot as usize].0 = Place::Out;
                }
            }
            2 => match loans.back(slot, generation, value) {
                Ok(()) => {
                    assert!(out, "a loan put back into a place whose loan is not out");
                    shadow[slot as usize].0 = Place::Held(value);
                }
                Err(back) => assert!(back == value && !out),
            },
            _ => {
                assert!(loans.spend(slot, generation) == held);
                if held.is_some() {
                    shadow[slot as usize] = (Place::Free, generation + 1);
                }
            }
        }
    }
    kani::cover!(
        again,
        "a place holds a second loan under a later generation"
    );
    kani::cover!(
        stale && again,
        "a spent token is tried on its place's later loan"
    );
}

#[kani::proof]
#[kani::unwind(5)]
fn a_kept_value_is_released_once_by_its_own_ticket_and_by_no_other() {
    let mut kept = Kept::<u8>::new(PLACES as u32);
    let mut shadow: [Option<(u64, u8)>; PLACES] = [None; PLACES];
    let (mut other, mut twice) = (false, false);
    for _ in 0..STEPS {
        let (entry, generation, value): (u32, u64, u8) = kani::any();
        kani::assume(entry <= PLACES as u32);
        let place = shadow.get(entry as usize).copied();
        if kani::any() {
            match kept.keep(entry, generation, value) {
                Ok(stands) => {
                    assert!(*stands == value && place == Some(None));
                    shadow[entry as usize] = Some((generation, value));
                }
                Err(back) => {
                    assert!(back == value && !matches!(place, Some(None)));
                    twice |= place.is_some();
                }
            }
        } else {
            let own = place.flatten().filter(|(under, _)| *under == generation);
            assert!(kept.release(entry, generation) == own.map(|(_, value)| value));
            other |= own.is_none() && place.flatten().is_some();
            if own.is_some() {
                shadow[entry as usize] = None;
            }
        }
    }
    kani::cover!(
        other,
        "a ticket of another generation releases nothing kept"
    );
    kani::cover!(
        twice,
        "a second value is handed back for a place that holds one"
    );
}
