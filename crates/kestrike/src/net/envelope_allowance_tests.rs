//! `Envelope::check` adds the twelve categories in `Category::ALL` order and refuses `Short` at the first
//! whose running sum passes the allowance. The scenario plants one envelope with `Envelope::of_bytes`: five
//! nonzero categories with zero ones before, between and after them, so the last nonzero category
//! (`OwnerServe`) is not the last category (`OwnerPut`), and a zero category shares its running sum with
//! the nonzero one before it.
//!
//! Premises, checked before any judgment: the envelope returns each planted byte count for its category,
//! every category outside the table of nonzero ones holds zero, and the table's running sums are the sums
//! of its own bytes and end at `TOTAL`. The expected values are written out as constants and are not
//! computed by the loop under test.
//!
//! Judgments, each through `Envelope::check`:
//! - an allowance equal to the total returns `Ok(TOTAL)`, and an empty envelope fits an allowance of zero;
//! - an allowance equal to a nonzero category's running sum is not refused at that category or at the zero
//!   ones after it: the refusal names the next nonzero category, and after the last one there is none. An
//!   allowance of zero, the running sum through the leading zero category `StorageRoot`, is refused the
//!   same way, at `StorageControl`;
//! - for each nonzero category an allowance one below its running sum refuses `Short` with that category,
//!   its running sum and the allowance. The last row is one byte less than the total: it names `OwnerServe`
//!   with `needed` equal to the total.
//!
//! `Envelope::check` is a pure function and the tests hold no fixture, so each assertion ends in the test's
//! own result line.

use super::activation::{Category, Envelope, EnvelopeError};

/// The nonzero categories of the planted envelope in check order: the category, its bytes and the running
/// sum through it.
const NONZERO: [(Category, usize, usize); 5] = [
    (Category::StorageControl, 5, 5),
    (Category::Arena, 7, 12),
    (Category::Volume, 11, 23),
    (Category::OwnerRequestTable, 13, 36),
    (Category::OwnerServe, 17, 53),
];

/// The sum of every category of the planted envelope.
const TOTAL: usize = 53;

/// The planted envelope, after its premises hold.
fn planted() -> Envelope {
    let mut bytes = [0usize; Category::ALL.len()];
    for (category, count, _) in NONZERO {
        bytes[category as usize] = count;
    }
    let envelope = Envelope::of_bytes(bytes);

    let mut running = 0usize;
    for (category, count, sum) in NONZERO {
        assert_eq!(
            envelope.bytes(category),
            count,
            "premise: {category:?} holds its planted bytes"
        );
        running += count;
        assert_eq!(
            running, sum,
            "premise: the table's running sum through {category:?}"
        );
    }
    assert_eq!(running, TOTAL, "premise: the table ends at the total");
    for category in Category::ALL {
        let listed = NONZERO.iter().any(|(nonzero, _, _)| *nonzero == category);
        assert!(
            listed || envelope.bytes(category) == 0,
            "premise: {category:?} is outside the table and holds zero"
        );
    }
    assert_eq!(
        NONZERO.last().map(|(category, _, _)| *category),
        Some(Category::OwnerServe),
        "premise: the last nonzero category is OwnerServe"
    );
    assert_ne!(
        Category::ALL.last(),
        Some(&Category::OwnerServe),
        "premise: a zero category follows the last nonzero one"
    );
    assert_eq!(
        (Category::ALL.first(), envelope.bytes(Category::StorageRoot)),
        (Some(&Category::StorageRoot), 0),
        "premise: the first category is StorageRoot and holds zero"
    );
    envelope
}

/// An allowance equal to the total admits the envelope and returns the total.
#[test]
fn an_allowance_equal_to_the_total_admits_it() {
    let envelope = planted();
    assert_eq!(envelope.check(TOTAL), Ok(TOTAL));
}

/// An envelope of twelve zero categories fits an allowance of zero.
#[test]
fn an_empty_envelope_fits_an_allowance_of_zero() {
    let envelope = Envelope::of_bytes([0; Category::ALL.len()]);
    assert_eq!(envelope.check(0), Ok(0));
}

/// An allowance equal to a category's running sum does not refuse at that category, nor at a zero category
/// that shares the sum: the refusal names the next nonzero category with its own running sum. The first sum
/// is zero, through the leading zero category `StorageRoot`.
#[test]
fn an_allowance_equal_to_a_running_sum_refuses_at_the_next_nonzero_category() {
    let envelope = planted();
    assert_eq!(
        envelope.check(0),
        Err(EnvelopeError::Short {
            category: Category::StorageControl,
            needed: 5,
            allowance: 0,
        }),
        "allowance 0 is the running sum through the leading zero category StorageRoot"
    );
    for pair in NONZERO.windows(2) {
        let (_, _, allowance) = pair[0];
        let (next, _, needed) = pair[1];
        assert_eq!(
            envelope.check(allowance),
            Err(EnvelopeError::Short {
                category: next,
                needed,
                allowance,
            }),
            "allowance {allowance} is the running sum through {:?}",
            pair[0].0
        );
    }
}

/// For each nonzero category, an allowance one below its running sum refuses `Short` with that category,
/// its running sum and the allowance. The last row is one byte less than the total and names `OwnerServe`
/// with `needed` equal to the total.
#[test]
fn one_below_a_running_sum_refuses_at_that_category() {
    let envelope = planted();
    for (category, _, needed) in NONZERO {
        let allowance = needed - 1;
        assert_eq!(
            envelope.check(allowance),
            Err(EnvelopeError::Short {
                category,
                needed,
                allowance,
            }),
            "allowance {allowance} is one below the running sum through {category:?}"
        );
    }
}
