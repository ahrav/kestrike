//! The slot count of a configuration at the table index limit.
//!
//! A volume whose slot table reaches `2^31 - 1` entries cannot be addressed by policy links:
//! validation refuses it, so no initialization maps anything for it.
//!
//! One configuration validates with `slot_count = 2^31 - 2`. Its search bound is the largest validation
//! accepts and its volume holds 18 units, so every check before the slot-count check passes at each
//! count used here. Copies that differ from it in the slot count alone are refused with exactly
//! `ConfigError::TableIndexLimit { slot_count }` at `2^31 - 1`, at `2^31` and at `2^32`, which stays
//! within the era reserve. A refusal is the `Err` of `StorageConfig::validate`, so the refused
//! configuration yields no `ValidatedConfig`, the only configuration `Storage::initialize` takes.
//! Validation is a pure function and allocates nothing, so the tests hold no fixture.

use super::config::{ALLOC_SEARCH_WORDS_LIMIT, ConfigError, StorageConfig};
use super::{IO_UNIT, test_volume};

/// The exclusive bound on the slot count, `2^31 - 1`.
const LIMIT: usize = (1 << 31) - 1;

#[unit_fixture]
/// A configuration that differs between calls in its slot count alone.
fn config(slot_count: usize) -> StorageConfig {
    let mut volume = test_volume(IO_UNIT, slot_count);
    volume.raw_bytes = 18 * IO_UNIT;
    volume.alloc_search_words = ALLOC_SEARCH_WORDS_LIMIT;
    StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 24,
        body_cap: 200,
        metadata_cap: Some(16),
        lease_limit: 64,
        object_rights: 8,
        reader_limit: 4,
        volume,
    }
}

#[test]
fn the_configurations_differ_in_the_slot_count_alone() {
    let (accepted, mut refused) = (config(LIMIT - 1), config(LIMIT));
    assert_ne!(accepted, refused);
    refused.volume.slot_count = LIMIT - 1;
    assert_eq!(accepted, refused, "premise: only the slot count differs");
}

#[test]
fn a_slot_count_one_below_the_index_limit_validates() {
    let accepted = config(LIMIT - 1).validate();
    assert!(
        accepted.is_ok(),
        "premise: the configuration validates with 2^31 - 2 slots: {accepted:?}"
    );
}

#[test]
fn a_slot_count_at_the_index_limit_is_refused_with_table_index_limit() {
    assert_eq!(
        config(LIMIT).validate(),
        Err(ConfigError::TableIndexLimit { slot_count: LIMIT }),
        "validation refuses a slot table of 2^31 - 1 entries"
    );
}

#[test]
fn a_slot_count_above_the_index_limit_within_the_era_reserve_is_refused_with_table_index_limit() {
    for slot_count in [LIMIT + 1, 1 << 32] {
        assert_eq!(
            config(slot_count).validate(),
            Err(ConfigError::TableIndexLimit { slot_count }),
            "validation refuses a slot table past 2^31 - 1 entries"
        );
    }
}
