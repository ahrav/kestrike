//! The refault marks against fingerprints chosen by hand: a table of two marks, where a fingerprint's highest bit
//! chooses the mark and its low 32 bits are the tag, and the count of asks as [`Refaults::asked_for`] shows it.

use super::place::REFUSED;
use super::refault::Refaults;

/// Eight slots give a table of two marks.
const SLOTS: usize = 8;
/// A fingerprint of the first mark with the tag 7.
const FIRST: u64 = 0x0000_0001_0000_0007;
/// A fingerprint of the first mark with the tag 9.
const FIRST_OTHER: u64 = 0x0000_0002_0000_0009;
/// A fingerprint of the second mark with the tag 7.
const SECOND: u64 = 0x8000_0000_0000_0007;

/// Whether the asks since the last return are `asks`: they answer 24 victims each and not one more.
fn counted(refaults: &Refaults, asks: u64) -> bool {
    refaults.asked_for(24 * asks) && !refaults.asked_for(24 * asks + 1)
}

#[test]
fn each_request_for_an_evicted_key_is_an_ask_while_its_mark_stands() {
    let refaults = Refaults::none();
    refaults.evicted(SLOTS, FIRST);
    assert!(counted(&refaults, 0), "an eviction alone is no ask");
    refaults.asked(FIRST);
    assert!(counted(&refaults, 1));
    refaults.asked(FIRST);
    assert!(
        counted(&refaults, 2),
        "the mark stays where an ask finds it, so the key's second request counts too"
    );
}

#[test]
fn a_request_for_a_key_that_no_standing_mark_names_is_no_ask() {
    let refaults = Refaults::none();
    refaults.asked(FIRST);
    assert!(
        counted(&refaults, 0),
        "no table stands ahead of an eviction"
    );
    refaults.evicted(SLOTS, FIRST);
    refaults.asked(SECOND);
    assert!(
        counted(&refaults, 0),
        "the second mark is empty, and the first mark's tag is not read for it"
    );
    refaults.asked(FIRST_OTHER);
    assert!(counted(&refaults, 0), "the first mark holds another tag");
}

#[test]
fn a_later_eviction_takes_the_mark_it_chooses_and_leaves_the_other() {
    let refaults = Refaults::none();
    refaults.evicted(SLOTS, FIRST);
    refaults.evicted(SLOTS, SECOND);
    refaults.evicted(SLOTS, FIRST_OTHER);
    refaults.asked(FIRST);
    assert!(counted(&refaults, 0), "the later eviction replaced the tag");
    refaults.asked(FIRST_OTHER);
    refaults.asked(SECOND);
    assert!(counted(&refaults, 2));
}

#[test]
fn a_fingerprint_whose_low_half_is_zero_is_marked_and_matches_no_empty_mark() {
    const ZERO_TAG: u64 = 0x0000_0003_0000_0000;
    let refaults = Refaults::none();
    refaults.evicted(SLOTS, SECOND);
    refaults.asked(ZERO_TAG);
    assert!(counted(&refaults, 0), "the first mark is empty");
    refaults.evicted(SLOTS, ZERO_TAG);
    refaults.asked(ZERO_TAG);
    assert!(counted(&refaults, 1));
}

#[test]
fn a_return_to_the_tail_leaves_its_sweep_s_asks_behind() {
    let refaults = Refaults::none();
    refaults.evicted(SLOTS, FIRST);
    refaults.asked(FIRST);
    assert!(refaults.asked_for(24) && !refaults.asked_for(25));
    refaults.returned();
    assert!(
        !refaults.asked_for(1),
        "the ask ahead of the return answers no victim behind it"
    );
    refaults.asked(FIRST);
    assert!(counted(&refaults, 1));
}

#[test]
fn a_table_of_no_marks_and_a_refused_allocation_count_no_ask() {
    let small = Refaults::none();
    small.evicted(3, FIRST);
    small.asked(FIRST);
    assert!(counted(&small, 0), "three slots give no mark");

    let refused = Refaults::none();
    REFUSED.with(|refused| refused.set(true));
    let allocated = refused.allocate(SLOTS);
    refused.evicted(SLOTS, FIRST);
    REFUSED.with(|refused| refused.set(false));
    refused.asked(FIRST);
    assert!(!allocated && counted(&refused, 0));
    refused.evicted(SLOTS, FIRST);
    refused.asked(FIRST);
    assert!(
        counted(&refused, 1),
        "the eviction behind the refusal allocates the table"
    );
}
