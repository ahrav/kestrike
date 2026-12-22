//! `SlotDecode::landed` adopts a finished job: a window stitches once every earlier unit has, so damage is
//! taken in unit order, and queues its facts and entries for their destinations; a repeated window is dropped.
//!
//! Every test decodes one encoded checkpoint slot of unit 0 and six data units through `SlotDecode::window` and
//! `SlotDecode::landed`, one unit per window, as `checkpoint_tests::Fed::land` lands them. Unit `REPEATED` lands
//! twice. Its torn copy has the last sector overwritten, as a write torn before its last sector leaves it. The
//! first test runs three arrival orders: the intact copy then the torn repeat while the unit still waits for unit 0,
//! the same two copies once the unit stitched, and the torn copy then the intact repeat while the unit waits. The
//! controls run the same orders with no torn copy, and the torn copy alone.

use crate::storage::record::Crc32c;

use super::GuardedLoad;
use super::capture::CaptureEntry;
use super::checkpoint::{UNIT_LEN, encode};
use super::checkpoint_tests::{Fed, checkpoint, entries, outside};

/// The capture `Fed` decodes.
const CAPTURE: u32 = 5;
/// Entries of the slot, which fill unit 0 and six data units.
const ENTRIES: usize = 120;
/// Units of the slot: unit 0 and six data units.
const UNITS: usize = 7;
/// The unit that lands twice. Units 0, 1 and 2 come before it, so it waits while unit 0 has not landed.
const REPEATED: usize = 3;

/// Which copy of a unit one landing carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landing {
    Intact,
    Torn,
}

/// What one decode shows: whether the slot is damaged, the units that failed their check, the units whose read
/// failed, and the load.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    damaged: bool,
    failed: Vec<u32>,
    unread: Vec<u32>,
    load: GuardedLoad,
}

#[unit_fixture]
/// The encoded slot of `entries`.
fn slot(entries: &[CaptureEntry]) -> Vec<Box<[u8; UNIT_LEN]>> {
    let units = encode(Crc32c::detect(), checkpoint(CAPTURE), entries, u32::MAX).unwrap();
    assert_eq!(
        units.len(),
        UNITS,
        "premise: the slot is unit 0 and six data units"
    );
    units
}

#[unit_fixture]
/// Unit `REPEATED` with its last sector overwritten.
fn torn(units: &[Box<[u8; UNIT_LEN]>]) -> Box<[u8; UNIT_LEN]> {
    let mut torn = units[REPEATED].clone();
    torn[UNIT_LEN - 512..].fill(0xA5);
    assert_ne!(
        torn, units[REPEATED],
        "premise: the torn copy differs from the intact copy"
    );
    torn
}

#[unit_fixture]
/// The arrivals in which unit `REPEATED` lands as `first` and then as `second` before any other unit, so both
/// copies land while the unit waits for unit 0; every other unit then lands intact in unit order.
fn waiting(first: Landing, second: Landing) -> Vec<(usize, Landing)> {
    let rest = (0..UNITS)
        .filter(|&unit| unit != REPEATED)
        .map(|unit| (unit, Landing::Intact));
    [(REPEATED, first), (REPEATED, second)]
        .into_iter()
        .chain(rest)
        .collect()
}

#[unit_fixture]
/// The arrivals in which every unit lands in unit order, unit `REPEATED` as `first`, and unit `REPEATED` lands
/// again as `second` after the last unit, so the repeat lands once the unit stitched.
fn stitched(first: Landing, second: Landing) -> Vec<(usize, Landing)> {
    let all = (0..UNITS).map(|unit| {
        (
            unit,
            if unit == REPEATED {
                first
            } else {
                Landing::Intact
            },
        )
    });
    all.chain([(REPEATED, second)]).collect()
}

#[unit_fixture]
/// Decodes the slot of `entries` with its units landed as `arrivals` name them, one unit per window.
fn decode(entries: &[CaptureEntry], arrivals: &[(usize, Landing)]) -> Seen {
    let units = slot(entries);
    let torn = torn(&units);
    let mut fed = Fed::new(UNITS, 4);
    for &(unit, copy) in arrivals {
        assert!(
            copy == Landing::Intact || unit == REPEATED,
            "premise: only unit {REPEATED} has a torn copy"
        );
        let bytes = match copy {
            Landing::Intact => &units[unit][..],
            Landing::Torn => &torn[..],
        };
        fed.land(unit, bytes);
    }
    let slot = fed.finish();
    let load = slot.load();
    let (failed, unread) = match &slot.damage {
        Some(damage) => (damage.failed.clone(), damage.unread.clone()),
        None => (vec![], vec![]),
    };
    Seen {
        damaged: slot.damage.is_some(),
        failed,
        unread,
        load,
    }
}

#[unit_fixture]
/// The decode of a slot with no damage and every entry.
fn warm(entries: &[CaptureEntry]) -> Seen {
    Seen {
        damaged: false,
        failed: vec![],
        unread: vec![],
        load: GuardedLoad::Warm(entries.to_vec()),
    }
}

/// The decode of a slot whose unit `REPEATED` failed its check: the load is the entries with no row on that unit.
fn failed(entries: &[CaptureEntry]) -> Seen {
    let kept = outside(entries, REPEATED);
    assert!(
        !kept.is_empty() && kept.len() < entries.len(),
        "premise: unit {REPEATED} holds some entries, not all"
    );
    Seen {
        damaged: true,
        failed: vec![REPEATED as u32],
        unread: vec![],
        load: GuardedLoad::Warm(kept),
    }
}

/// The first landing of unit `REPEATED` decides it in each of the three arrival orders.
#[test]
fn the_first_landing_of_a_unit_decides_it_and_its_repeat_is_dropped() {
    let entries = entries(ENTRIES);
    let seen = [
        decode(&entries, &waiting(Landing::Intact, Landing::Torn)),
        decode(&entries, &stitched(Landing::Intact, Landing::Torn)),
        decode(&entries, &waiting(Landing::Torn, Landing::Intact)),
    ];
    assert_eq!(
        seen,
        [warm(&entries), warm(&entries), failed(&entries)],
        "a torn repeat of a waiting unit, a torn repeat of a stitched unit, an intact repeat of a torn waiting unit"
    );
}

/// The control: the same arrival orders with both copies intact load every entry with no damage.
#[test]
fn an_intact_repeat_of_an_intact_unit_loads_every_entry() {
    let entries = entries(ENTRIES);
    let seen = [
        decode(&entries, &waiting(Landing::Intact, Landing::Intact)),
        decode(&entries, &stitched(Landing::Intact, Landing::Intact)),
    ];
    assert_eq!(seen, [warm(&entries), warm(&entries)]);
}

/// The torn copy fails its check when it is the only copy to land and when both copies are torn, so a slot that
/// stays warm beside a torn repeat stays warm because the repeat was dropped, and an intact repeat that lands once
/// the torn unit stitched changes nothing either.
#[test]
fn a_torn_unit_fails_its_check_with_no_repeat_and_with_a_late_intact_repeat() {
    let entries = entries(ENTRIES);
    let alone: Vec<(usize, Landing)> = stitched(Landing::Torn, Landing::Intact)[..UNITS].to_vec();
    assert_eq!(
        alone.iter().filter(|(unit, _)| *unit == REPEATED).count(),
        1,
        "premise: unit {REPEATED} lands once"
    );
    let seen = [
        decode(&entries, &alone),
        decode(&entries, &waiting(Landing::Torn, Landing::Torn)),
        decode(&entries, &stitched(Landing::Torn, Landing::Intact)),
    ];
    assert_eq!(
        seen,
        [failed(&entries), failed(&entries), failed(&entries)],
        "the torn copy alone, two torn copies of a waiting unit, an intact repeat of a torn stitched unit"
    );
}
