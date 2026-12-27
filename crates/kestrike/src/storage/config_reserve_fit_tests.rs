//! The reserve and watermark refusals of `StorageConfig::validate`, in their order.
//!
//! `StorageConfig::validate` refuses `ZeroReserve` for a zero `reserve_units`, then `ReserveExceedsPayload`
//! when `reserve_units` plus the largest object's charged units exceeds the payload units or overflows, then,
//! when `maintenance` is present, `LowUnitsOutOfRange` for a `low_units` below that sum or above the
//! placeable ceiling, then `MinFreeSlotsOutOfRange`, then `RetiredUnitsBelowLargest`.
//!
//! One volume geometry, fixed by the scenario and not read back from the code it judges: `PAYLOAD_UNITS` = 7
//! payload units behind the test metadata prefix, and caps whose largest object charges `RECORD_UNITS` = 2
//! units in one extent. The empty volume's placeable units are therefore `CEILING` = 7 - 7 mod 2 = 6, one
//! below the payload units, so the scenario tells the ceiling from the payload. The premises check that a
//! valid configuration of this geometry reports these three numbers.
//!
//! Every configuration is `base()` with only `reserve_units` and the maintenance watermarks changed. Each
//! test states the outcome it expects from the property's sentence and compares it with what `validate`
//! returned. The tests that end in a refusal each have a counterpart that takes the same steps with the nearest
//! value the property admits and validates.

use super::publish_tests::storage_config;
use super::{ConfigError, IO_UNIT, StorageConfig, VolumeWatermarks, work_bound};

/// The object slots of the volume. `storage_config` gives a volume of `SLOTS + 1` payload units.
const SLOTS: usize = 6;
/// The payload units `P` of the volume.
const PAYLOAD_UNITS: u64 = SLOTS as u64 + 1;
/// The charged units `Cmax` of the largest object: a body of one unit and one byte spans two units.
const RECORD_UNITS: u64 = 2;
/// The empty volume's placeable units: whole charges of the largest object's first extent, 2 units each.
const CEILING: u64 = PAYLOAD_UNITS - PAYLOAD_UNITS % RECORD_UNITS;
/// The largest reserve the property admits: its sum with `RECORD_UNITS` equals the payload units.
const LARGEST_RESERVE: u64 = PAYLOAD_UNITS - RECORD_UNITS;
/// The geometry separates the three bounds: a reserve one above the largest still fits the payload alone
/// while its sum is one above the payload units, and the ceiling lies below the payload units.
const _: () = assert!(
    LARGEST_RESERVE >= 1
        && LARGEST_RESERVE < PAYLOAD_UNITS
        && LARGEST_RESERVE + 1 + RECORD_UNITS == PAYLOAD_UNITS + 1
        && CEILING < PAYLOAD_UNITS
        && CEILING > RECORD_UNITS
);

/// What `validate` reported of a configuration it accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Accepted {
    reserve_units: u64,
    maintenance: Option<VolumeWatermarks>,
    payload_units: u64,
    record_units: u64,
    first_extent_units: u64,
    placeable_ceiling: u64,
}

/// A valid configuration of the scenario's geometry: one unit of clean reserve and no watermarks.
fn base() -> StorageConfig {
    let mut config = storage_config(SLOTS);
    config.metadata_cap = Some(0);
    config.body_cap = IO_UNIT + 1;
    config.volume.alloc_search_words = work_bound(PAYLOAD_UNITS, SLOTS, RECORD_UNITS);
    config.volume.reserve_units = 1;
    config.volume.maintenance = None;
    config
}

/// `base()` with `reserve_units` and no watermarks.
fn reserve(reserve_units: u64) -> StorageConfig {
    let mut config = base();
    config.volume.reserve_units = reserve_units;
    config
}

/// `base()` with `reserve_units` and the three watermarks.
fn marked(
    reserve_units: u64,
    low_units: u64,
    min_free_slots: usize,
    retired_units: u64,
) -> StorageConfig {
    let mut config = reserve(reserve_units);
    config.volume.maintenance = Some(VolumeWatermarks {
        low_units,
        min_free_slots,
        retired_units,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    });
    config
}

/// `base()` with `reserve_units` and watermarks whose slot and retired terms are valid.
fn low(reserve_units: u64, low_units: u64) -> StorageConfig {
    marked(reserve_units, low_units, 1, RECORD_UNITS)
}

/// Validates `config` and reports what came back. The input is unchanged afterwards.
fn outcome(config: StorageConfig) -> Result<Accepted, ConfigError> {
    let before = config;
    let result = config.validate();
    assert_eq!(
        config, before,
        "premise: validate leaves its input as it was"
    );
    result.map(|valid| Accepted {
        reserve_units: valid.volume().reserve_units,
        maintenance: valid.volume().maintenance,
        payload_units: valid.geometry().payload_units(),
        record_units: valid.largest_geometry().total_units(),
        first_extent_units: valid.largest_geometry().units(0),
        placeable_ceiling: valid.placeable_ceiling(),
    })
}

/// The accepted outcome the property gives a configuration of this geometry.
fn accepted(
    reserve_units: u64,
    maintenance: Option<VolumeWatermarks>,
) -> Result<Accepted, ConfigError> {
    Ok(Accepted {
        reserve_units,
        maintenance,
        payload_units: PAYLOAD_UNITS,
        record_units: RECORD_UNITS,
        first_extent_units: RECORD_UNITS,
        placeable_ceiling: CEILING,
    })
}

/// The refusal the property gives a reserve whose sum with the largest object's charge does not fit.
fn exceeds(reserve_units: u64) -> Result<Accepted, ConfigError> {
    Err(ConfigError::ReserveExceedsPayload {
        reserve_units,
        record_units: RECORD_UNITS,
        payload_units: PAYLOAD_UNITS,
    })
}

/// The premises of every test: the base configuration validates, and the geometry it reports is the one
/// the scenario's constants state.
fn premises() {
    let seen = outcome(base());
    let Ok(valid) = seen else {
        panic!("premise: the base configuration validates, got {seen:?}");
    };
    assert_eq!(
        valid.payload_units, PAYLOAD_UNITS,
        "premise: the volume has {PAYLOAD_UNITS} payload units"
    );
    assert_eq!(
        valid.record_units, RECORD_UNITS,
        "premise: the largest object charges {RECORD_UNITS} units"
    );
    assert_eq!(
        valid.first_extent_units, RECORD_UNITS,
        "premise: the largest object's first extent holds its whole charge"
    );
    assert_eq!(
        valid.placeable_ceiling, CEILING,
        "premise: the empty volume places {CEILING} units"
    );
    assert_eq!(
        (valid.reserve_units, valid.maintenance),
        (1, None),
        "premise: the base configuration has one reserve unit and no watermarks"
    );
}

#[test]
fn a_zero_reserve_refuses_zero_reserve_with_and_without_watermarks() {
    premises();
    let bare = outcome(reserve(0));
    let marks = outcome(low(0, CEILING));
    // Watermarks that every later check would refuse do not change the refusal: the reserve is first.
    let bad_marks = outcome(marked(0, PAYLOAD_UNITS + 1, 0, 0));
    assert_eq!(bare, Err(ConfigError::ZeroReserve));
    assert_eq!(marks, Err(ConfigError::ZeroReserve));
    assert_eq!(bad_marks, Err(ConfigError::ZeroReserve));
}

#[test]
fn a_reserve_whose_sum_is_one_above_the_payload_refuses_reserve_exceeds_payload() {
    premises();
    // The reserve alone fits the payload; only its sum with the largest object's charge does not.
    let one_above = LARGEST_RESERVE + 1;
    let seen = outcome(reserve(one_above));
    assert_eq!(seen, exceeds(one_above));
}

#[test]
fn every_reserve_between_the_largest_and_the_payload_refuses_reserve_exceeds_payload() {
    premises();
    for reserve_units in LARGEST_RESERVE + 1..=PAYLOAD_UNITS {
        let seen = outcome(reserve(reserve_units));
        assert_eq!(
            seen,
            exceeds(reserve_units),
            "reserve {reserve_units} alone fits the payload"
        );
    }
    for reserve_units in [PAYLOAD_UNITS + 1, 2 * PAYLOAD_UNITS] {
        let seen = outcome(reserve(reserve_units));
        assert_eq!(
            seen,
            exceeds(reserve_units),
            "reserve {reserve_units} is above the payload"
        );
    }
}

#[test]
fn a_reserve_whose_sum_does_not_fit_refuses_before_any_watermark_is_judged() {
    premises();
    let one_above = LARGEST_RESERVE + 1;
    // The sum of this reserve is above the ceiling, so no low_units is in range. The property orders
    // ReserveExceedsPayload before LowUnitsOutOfRange, whatever the watermarks are.
    for low_units in [0, CEILING, PAYLOAD_UNITS, PAYLOAD_UNITS + 1, u64::MAX] {
        let seen = outcome(low(one_above, low_units));
        assert_eq!(seen, exceeds(one_above), "low_units {low_units}");
    }
    let bad_marks = outcome(marked(one_above, CEILING, 0, 0));
    assert_eq!(bad_marks, exceeds(one_above));
}

#[test]
fn a_reserve_whose_sum_overflows_or_passes_the_payload_far_refuses_reserve_exceeds_payload() {
    premises();
    // The two largest reserves overflow u64 once the charge is added; the third reaches u64::MAX exactly.
    for reserve_units in [u64::MAX, u64::MAX - 1, u64::MAX - RECORD_UNITS] {
        let seen = outcome(reserve(reserve_units));
        assert_eq!(seen, exceeds(reserve_units), "reserve {reserve_units}");
        let marks = outcome(low(reserve_units, CEILING));
        assert_eq!(
            marks,
            exceeds(reserve_units),
            "reserve {reserve_units} with watermarks"
        );
    }
}

/// The counterpart of the reserve refusals: the same steps with a sum that fits.
#[test]
fn a_reserve_whose_sum_equals_the_payload_validates_and_so_does_every_smaller_one() {
    premises();
    for reserve_units in 1..=LARGEST_RESERVE {
        let seen = outcome(reserve(reserve_units));
        assert_eq!(
            seen,
            accepted(reserve_units, None),
            "reserve {reserve_units}"
        );
    }
    let seen = outcome(reserve(LARGEST_RESERVE));
    assert_eq!(seen, accepted(LARGEST_RESERVE, None));
}

#[test]
fn low_units_one_below_the_sum_or_one_above_the_ceiling_refuses_low_units_out_of_range() {
    premises();
    for reserve_units in 1..=LARGEST_RESERVE {
        let floor = reserve_units + RECORD_UNITS;
        let below = outcome(low(reserve_units, floor - 1));
        let above = outcome(low(reserve_units, CEILING + 1));
        assert_eq!(
            below,
            Err(ConfigError::LowUnitsOutOfRange {
                low_units: floor - 1
            }),
            "reserve {reserve_units}: one below the sum"
        );
        assert_eq!(
            above,
            Err(ConfigError::LowUnitsOutOfRange {
                low_units: CEILING + 1
            }),
            "reserve {reserve_units}: one above the ceiling"
        );
    }
    // The ceiling of this geometry is one below the payload units: a low_units at the payload refuses.
    let at_payload = outcome(low(1, PAYLOAD_UNITS));
    assert_eq!(
        at_payload,
        Err(ConfigError::LowUnitsOutOfRange {
            low_units: PAYLOAD_UNITS
        })
    );
    for low_units in [0, u64::MAX] {
        let seen = outcome(low(1, low_units));
        assert_eq!(seen, Err(ConfigError::LowUnitsOutOfRange { low_units }));
    }
    // The largest reserve's sum is the payload units, above the ceiling: no low_units is in range.
    for low_units in [CEILING, PAYLOAD_UNITS] {
        let seen = outcome(low(LARGEST_RESERVE, low_units));
        assert_eq!(seen, Err(ConfigError::LowUnitsOutOfRange { low_units }));
    }
}

/// The counterpart of the low_units refusals: both ends of the range, and every value between them, validate.
#[test]
fn low_units_from_the_sum_to_the_ceiling_validates() {
    premises();
    for reserve_units in 1..=CEILING - RECORD_UNITS {
        let floor = reserve_units + RECORD_UNITS;
        for low_units in floor..=CEILING {
            let config = low(reserve_units, low_units);
            let seen = outcome(config);
            assert_eq!(
                seen,
                accepted(reserve_units, config.volume.maintenance),
                "reserve {reserve_units}, low_units {low_units}"
            );
        }
    }
}

#[test]
fn the_watermarks_refuse_in_the_property_s_order() {
    premises();
    let slots_out = [0, SLOTS, SLOTS + 1, usize::MAX];
    // low_units out of range at either end, one below the floor and one above the ceiling, comes before
    // the slot and retired terms.
    for low_units in [RECORD_UNITS, CEILING + 1] {
        for min_free_slots in slots_out {
            let seen = outcome(marked(1, low_units, min_free_slots, 0));
            assert_eq!(
                seen,
                Err(ConfigError::LowUnitsOutOfRange { low_units }),
                "low_units {low_units}, min_free_slots {min_free_slots}"
            );
        }
    }
    // With low_units in range, the slot term comes before the retired term.
    for min_free_slots in slots_out {
        let seen = outcome(marked(1, CEILING, min_free_slots, 0));
        assert_eq!(
            seen,
            Err(ConfigError::MinFreeSlotsOutOfRange { min_free_slots })
        );
    }
    // With both in range, a retired allowance below the largest object's charge refuses.
    for retired_units in 0..RECORD_UNITS {
        let seen = outcome(marked(1, CEILING, 1, retired_units));
        assert_eq!(
            seen,
            Err(ConfigError::RetiredUnitsBelowLargest {
                retired_units,
                record_units: RECORD_UNITS,
            })
        );
    }
    // The counterpart: the same watermarks at the nearest admitted values validate.
    for (min_free_slots, retired_units) in [(1, RECORD_UNITS), (SLOTS - 1, u64::MAX)] {
        let config = marked(1, CEILING, min_free_slots, retired_units);
        let seen = outcome(config);
        assert_eq!(seen, accepted(1, config.volume.maintenance));
    }
}
