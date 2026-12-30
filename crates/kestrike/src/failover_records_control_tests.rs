//! Boundary witnesses for the checkpoint prefix-floor proof's wrong forms.

use crate::failover::records::{prefix_floor, slot_units};

/// One unit holds 41 entries. A rounded-down slot loses entry 42; one slot too few changes a fitting floor and
/// can make an overflowing floor fit.
#[test]
fn each_planted_prefix_floor_differs_from_the_formula() {
    assert_eq!(slot_units(42), 3);
    assert_eq!(
        slot_units(41),
        2,
        "sizing for 41 leaves no room for entry 42"
    );
    assert_eq!(prefix_floor(3, 42), Some(18), "9 + 3 times 3");
    assert_eq!(
        prefix_floor(2, 42),
        Some(15),
        "the two-slot answer is three units short"
    );
    // 41 times the ceil of MAX / 41 is already at least MAX, before the header units.
    assert_eq!(prefix_floor(41, u64::MAX), None);
    assert!(
        prefix_floor(40, u64::MAX).is_some(),
        "one slot too few fits"
    );
}
