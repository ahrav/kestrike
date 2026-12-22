//! `VolumeConfig::read_ahead` counts the commands a read may hold ahead, up to `MAX_READ_AHEAD`
//! (7), and attach refuses a larger value.
//!
//! Each run builds the default two-read test storage with one field changed,
//! `VolumeConfig::read_ahead`, and attaches a test volume over it with the inputs every other
//! attach test uses: the default arena, a simulated device the storage fits, table depth 8 and
//! the default tick. Storage validation admits every `read_ahead`, so the value reaches attach,
//! and `read_commands` stays 2, below the depth, so no earlier check of attach answers for it.
//! The run records what attach returned: the `read_ahead` the attached volume carries, or the
//! error, and the engine budget after the call.
//!
//! Every value from 0 through `MAX_READ_AHEAD` attaches and the volume carries the configured
//! value. `MAX_READ_AHEAD + 1` and `u8::MAX` are each refused
//! `AttachError::ReadAheadOutOfRange` naming the configured value, with the budget unchanged.
//! The last test pins the bound itself at 7.

use super::super::ledger::EngineBudget;
use super::volume_tests::{DEPTH, TICK, arena, device, storage_changed};
use super::{AttachError, MAX_READ_AHEAD, Volume};

/// Bytes of the engine budget every run starts with, as the module's attach fixture does.
const BUDGET: usize = 1 << 24;

/// What one attach over a storage configured with `read_ahead` returned.
#[derive(Debug, PartialEq)]
struct Outcome {
    /// The `read_ahead` the attached volume carries, or attach's error.
    attach: Result<u8, AttachError>,
    /// Whether the call left the engine budget as it found it.
    budget_unchanged: bool,
}

#[unit_fixture]
/// Attaches a test volume over the default storage whose `read_ahead` is `read_ahead`.
fn attach_with(read_ahead: u8) -> Outcome {
    let storage = storage_changed(2, |volume| volume.read_ahead = read_ahead)
        .expect("premise: storage validation admits every read_ahead");
    let arena = arena();
    let (disk, _control) = device(7);
    let mut budget = EngineBudget::new(BUDGET);
    let attach = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut budget,
    )
    .map(|volume| volume.read_ahead)
    .map_err(|(error, _disk)| error);
    Outcome {
        attach,
        budget_unchanged: budget == EngineBudget::new(BUDGET),
    }
}

#[test]
fn attach_admits_read_ahead_from_zero_through_the_maximum() {
    let outcomes: Vec<(u8, Result<u8, AttachError>)> = (0..=MAX_READ_AHEAD)
        .map(|read_ahead| (read_ahead, attach_with(read_ahead).attach))
        .collect();
    let expected: Vec<(u8, Result<u8, AttachError>)> = (0..=MAX_READ_AHEAD)
        .map(|read_ahead| (read_ahead, Ok(read_ahead)))
        .collect();
    assert_eq!(
        outcomes, expected,
        "attach admits read_ahead 0 through MAX_READ_AHEAD and the volume carries it"
    );
}

#[test]
fn attach_refuses_read_ahead_above_the_maximum_naming_the_value() {
    let outcomes = [MAX_READ_AHEAD + 1, u8::MAX].map(attach_with);
    let expected = [MAX_READ_AHEAD + 1, u8::MAX].map(|read_ahead| Outcome {
        attach: Err(AttachError::ReadAheadOutOfRange { read_ahead }),
        budget_unchanged: true,
    });
    assert_eq!(
        outcomes, expected,
        "attach refuses a read_ahead above MAX_READ_AHEAD with ReadAheadOutOfRange"
    );
}

#[test]
fn the_maximum_read_ahead_is_seven() {
    assert_eq!(MAX_READ_AHEAD, 7, "MAX_READ_AHEAD is 7");
}
