//! The 37-bit start field of a packed locator and the volume size it addresses.
//!
//! From the documentation of crates/kestrike/src/storage/extent/locator.rs, the module's and that of
//! `LOCATOR_START_LIMIT`: "Construction refuses a start at or above `2^37`
//! or a length at or above `2^24`, so every locator decodes to the values it was built from. [...] Units
//! a locator start can name: `2^37`, so a volume of at most this many units, 512 TiB, is fully
//! addressable."
//!
//! The scenario is arithmetic on the packed locator and on configuration validation. It maps nothing and
//! holds no fixture.
//!
//! - `a_start_at_the_limit_is_refused_for_every_length_inside_the_length_limit`: `LOCATOR_START_LIMIT` is
//!   `1 << 37`, and `ExtentLocator::new` refuses a start of exactly that many units, of one more and of
//!   `u64::MAX` with `LocatorError::Start` naming the start, for each length of `LENGTHS`. No start at or
//!   above the limit yields a locator, so none decodes to another start than it was built from.
//! - `a_start_one_below_the_limit_decodes_as_built`: the counterpart. The same construction one unit below
//!   the limit, and at zero, yields a locator that decodes to the start and the length it was built
//!   from, with a zero tail.
//! - `a_volume_of_the_limit_validates_and_one_unit_more_is_too_large`: a `StorageConfig` whose volume
//!   holds exactly 2^37 units validates, and one unit more refuses `ConfigError::VolumeTooLarge` naming
//!   its units.
//!
//! Premise, which fails a test under the word "premise": every length of `LENGTHS` lies inside the
//! length limit, so a refusal at the limit is the start's.

use super::extent::work_bound;
use super::{
    ConfigError, ExtentLocator, IO_UNIT, LOCATOR_LEN_LIMIT, LOCATOR_START_LIMIT, LocatorError,
    PREFIX_UNIT_MAX, StorageConfig, test_volume,
};

/// Lengths inside the length limit, its ends included.
const LENGTHS: [u32; 4] = [0, 1, 77, LOCATOR_LEN_LIMIT - 1];

/// The slots of the validated configuration.
const SLOTS: usize = 7;

#[unit_fixture]
/// A configuration whose volume holds `units` units, with the engine budget open so that validation
/// refuses for no other cause than the volume's size.
fn config(units: u64) -> StorageConfig {
    let mut volume = test_volume(16 * IO_UNIT, SLOTS);
    volume.raw_bytes = units as usize * IO_UNIT;
    volume.alloc_search_words = work_bound(units, SLOTS, 1);
    StorageConfig {
        page_size: 4096,
        engine_budget: usize::MAX,
        body_cap: 4000,
        metadata_cap: Some(64),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume,
    }
}

/// The start, the length and the 3-bit tail field a locator decodes to, or the refusal of its
/// construction.
type Decoded = Result<(u64, u32, u64), LocatorError>;

#[unit_fixture]
/// What `ExtentLocator::new(start, len)` gave for each length of `LENGTHS`.
fn built(start: u64) -> Vec<(u32, Decoded)> {
    LENGTHS
        .iter()
        .map(|&len| {
            let decoded = ExtentLocator::new(start, len).map(|locator| {
                let tail = (locator.bits() >> 37) & 0b111;
                (locator.start_unit(), locator.len_units(), tail)
            });
            (len, decoded)
        })
        .collect()
}

#[unit_fixture]
fn assert_lengths_inside_the_limit() {
    assert!(
        LENGTHS.iter().all(|&len| len < LOCATOR_LEN_LIMIT),
        "premise: every length of {LENGTHS:?} lies inside the length limit {LOCATOR_LEN_LIMIT}"
    );
}

/// A locator start is 37 bits, and construction refuses a start at or above `2^37`.
#[test]
fn a_start_at_the_limit_is_refused_for_every_length_inside_the_length_limit() {
    assert_lengths_inside_the_limit();
    let limit = LOCATOR_START_LIMIT;
    let at_and_above: Vec<_> = [limit, limit + 1, u64::MAX]
        .into_iter()
        .map(|start| (start, built(start)))
        .collect();

    assert_eq!(
        limit,
        1 << 37,
        "limit: a locator start names other than 2^37 units"
    );
    for (start, results) in &at_and_above {
        for (len, result) in results {
            assert_eq!(
                *result,
                Err(LocatorError::Start { start_unit: *start }),
                "refusal: a locator of start {start} (limit {limit}) and length {len} was not \
                 refused for its start; an accepted one decodes to (start, length, tail)"
            );
        }
    }
}

/// The counterpart: the same construction below the limit yields a locator that decodes to the values it
/// was built from.
#[test]
fn a_start_one_below_the_limit_decodes_as_built() {
    assert_lengths_inside_the_limit();
    let below: Vec<_> = [0, 1, LOCATOR_START_LIMIT - 1]
        .into_iter()
        .map(|start| (start, built(start)))
        .collect();

    for (start, results) in &below {
        for (len, result) in results {
            assert_eq!(
                *result,
                Ok((*start, *len, 0)),
                "decode: a locator of start {start} and length {len} does not decode to the \
                 values it was built from with a zero tail"
            );
        }
    }
}

/// A volume of at most `2^37` units is addressable, so it validates, and one unit more does not.
#[test]
fn a_volume_of_the_limit_validates_and_one_unit_more_is_too_large() {
    let limit = LOCATOR_START_LIMIT;
    let at = config(limit).validate().err();
    let past = config(limit + 1).validate().err();

    assert_eq!(
        at, None,
        "volume: a volume of exactly 2^37 units did not validate"
    );
    assert_eq!(
        past,
        Some(ConfigError::VolumeTooLarge { units: limit + 1 }),
        "volume: a volume of 2^37 + 1 units was not refused as too large"
    );
}

#[test]
fn a_prefix_that_leaves_two_payload_units_validates_and_one_that_leaves_one_is_refused() {
    let prefixed = |metadata_units: u64| {
        let mut config = config(LOCATOR_START_LIMIT);
        config.body_cap = 1;
        config.metadata_cap = Some(0);
        config.volume.metadata_units = metadata_units;
        config.volume.reserve_units = 1;
        config.validate().map(|valid| {
            (
                valid.geometry().payload_units(),
                valid.largest_geometry().total_units(),
            )
        })
    };
    assert_eq!(
        prefixed(PREFIX_UNIT_MAX),
        Ok((2, 1)),
        "prefix: a volume of 2^37 units with the smallest reserve and a one-unit record did not validate \
         with two payload units"
    );
    assert_eq!(
        prefixed(PREFIX_UNIT_MAX + 1),
        Err(ConfigError::ReserveExceedsPayload {
            reserve_units: 1,
            record_units: 1,
            payload_units: 1
        }),
        "prefix: one payload unit was not refused for the reserve beside the record"
    );
}
