//! Kani control of the prefix floor's proof in `failover::records`. The harness runs the production functions with
//! one input changed, and each cover is the negation of an assertion of the proof there, so a cover that is met shows
//! that the proof refuses the planted form.
//!
//! Bounds: the entry cap is any `u32`, the slot count is any `u8` above zero, and the entries that size a slot in the
//! floor's covers are any `u64`, so the sum exceeds `u64` for some of them, as the proof's symbolic slot length does.

#[cfg(kani)]
mod verification {
    use crate::failover::records::{FIRST_SLOT_UNIT, UNIT_ENTRIES, prefix_floor, slot_units};

    /// A slot length without the entries' remainder holds fewer entries than the cap. A floor over one slot too few
    /// differs from `9 + K·S`, and it stands where that sum exceeds `u64` and the proof expects a refusal.
    #[kani::proof]
    fn each_planted_prefix_floor_differs_from_the_formula() {
        let entries = u64::from(kani::any::<u32>());
        let ceiling = slot_units(entries - entries % UNIT_ENTRIES) - 1;
        kani::cover!(ceiling * UNIT_ENTRIES < entries);
        let (slots, entries) = (u64::from(kani::any::<u8>()), kani::any::<u64>());
        kani::assume(slots > 0);
        let units = u128::from(slot_units(entries));
        let exact = u128::from(FIRST_SLOT_UNIT) + u128::from(slots) * units;
        let one_short = prefix_floor(slots - 1, entries);
        kani::cover!(one_short.is_some_and(|floor| u128::from(floor) != exact));
        kani::cover!(one_short.is_some() && exact > u128::from(u64::MAX));
    }
}
