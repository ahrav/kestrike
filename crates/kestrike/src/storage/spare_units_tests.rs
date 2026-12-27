//! The spare clause of the eviction watermark: "evict one victim in the domain when the domain has a member and
//! ... `free_units.saturating_sub(escrow_units) + in_flight_units < low_units + c + T` where `c` is above one
//! unit", and "an allowance `T` so large that `low_units + c + T` passes `u64` bounds no units in flight; no
//! spare covers them, the second clause never holds".
//!
//! The volume holds 64 units and 80 slots, and its largest object's extent takes four units, so the charge `c`
//! is 4. The low mark is 8 units, two charges. The test publishes sixty objects of one unit, one at a time, and
//! runs maintenance after each until a call leaves no work. With a retired allowance of 4 units the spare mark
//! is `8 + 4 + 4 = 16` free units, so 48 objects rest. Once they rest, the test takes a lease on every resident
//! but each fifth and drops it, so the residents SIEVE names first lie four units apart, and no two of their
//! returns join.
//!
//! Each publication behind the resting count must evict exactly one victim, and the placeable units must stand
//! at the low mark or above after every publication. A watermark with no spare evicts nothing for the next
//! eight publications, which take the free tail down to 8 units, two whole charges; the ninth leaves 7, the
//! volume reads short of placeable units, and eviction takes the residents four units apart, none of whose
//! returns completes a charge.
//!
//! With an allowance of `u64::MAX` the volume keeps no spare: 56 objects rest beside a free tail of 8 units
//! with no victim, as the first clause alone decides.
//!
//! On a volume of 16 units the spare mark of 16 is above the 12 units that stay free beside one object of the
//! largest size, so the volume keeps no spare, and eight one-unit objects rest.

use super::budget::WorkBudget;
use super::lookup_tests::{key, lookup, publish};
use super::maintain::DomainReport;
use super::maintain_tests::storage_arena;
use super::publish_tests::RETRIES;
use super::volume::VolumeWatermarks;
use super::{MaintainTotals, Maintained};

/// Units of the volume's payload.
const UNITS: usize = 64;

/// Object slots: more than the units, so slots stay free while units run short.
const SLOTS: usize = 80;

/// The body cap: with the fixture's 16 bytes of metadata the largest record passes three units and fits four.
const BODY_CAP: usize = 13_288;

/// The charge `c` the body cap gives, in units.
const CHARGE: u64 = 4;

/// The unit watermark `low_units`: two charges.
const LOW: u64 = 8;

/// Objects the test publishes, each of one unit.
const PUBLISHED: u8 = 60;

/// What one run read.
struct Run {
    /// The charge the storage reports.
    charge: u64,
    /// Members at rest when the fill first evicted, and the evictions counted up to that publication.
    rest: (usize, u64),
    /// For each publication behind the resting count: the victims maintenance evicted for it, and the
    /// placeable units after maintenance left no work.
    behind: Vec<(u64, u64)>,
    /// The domain and the totals after the last publication.
    last: (DomainReport, MaintainTotals),
}

/// Runs maintenance until a call reports no more work.
fn settle(storage: &super::owner::Storage<super::test_platform::TestPlatform>) {
    for _ in 0..256 {
        match storage.maintain(&mut WorkBudget::new(1 << 16)) {
            Ok(Maintained::Open(report)) if report.more_work => {}
            Ok(Maintained::Open(_)) => return,
            other => panic!("maintenance refused: {other:?}"),
        }
    }
    panic!("maintenance left work after 256 calls");
}

/// Publishes the sixty objects under a retired allowance of `retired_units`, with maintenance after each, and
/// returns the readings after the storage is gone. Once `rest` objects are published, every resident but each
/// fifth is hit; `rest` is the count the caller expects to rest with no victim.
fn run(retired_units: u64, rest: usize) -> Run {
    let marks = VolumeWatermarks {
        low_units: LOW,
        min_free_slots: 1,
        retired_units,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = storage_arena(UNITS, Some(marks), BODY_CAP, 1, 0, SLOTS);
    let charge = storage.domain_report().unwrap().charge_units;
    let mut rested = None;
    let mut behind = Vec::new();
    for n in 1..=PUBLISHED {
        let before = storage.maintain_totals().evicted;
        publish(&storage, key(n), u64::MAX, &[n; 100]);
        settle(&storage);
        let domain = storage.domain_report().unwrap();
        let evicted = storage.maintain_totals().evicted - before;
        if usize::from(n) <= rest {
            if usize::from(n) == rest {
                rested = Some((domain.members, storage.maintain_totals().evicted));
                let mut reader = storage.register().unwrap();
                for hit in (1..=n).filter(|hit| hit % 5 != 1) {
                    drop(lookup(&mut reader, &key(hit), RETRIES).unwrap());
                }
            }
        } else {
            behind.push((evicted, domain.placeable_units));
        }
    }
    let last = (storage.domain_report().unwrap(), storage.maintain_totals());
    drop(storage);
    Run {
        charge,
        rest: rested.expect("the fill reached the resting count"),
        behind,
        last,
    }
}

/// The readings of a run whose spare mark leaves room for `rest` residents: the fill evicts nothing up to that
/// count, each publication behind it evicts exactly one victim and leaves the placeable units at the low mark
/// or above, and `rest` residents remain.
fn holds_its_charges(run: &Run, rest: usize) {
    let further = usize::from(PUBLISHED) - rest;
    assert_eq!(run.charge, CHARGE, "the fixture's charge");
    assert_eq!(run.rest, (rest, 0), "the fill up to the spare mark");
    assert_eq!(
        run.behind
            .iter()
            .map(|&(evicted, _)| evicted)
            .collect::<Vec<_>>(),
        vec![1; further],
        "victims for each publication behind the spare mark"
    );
    assert_eq!(
        run.behind
            .iter()
            .filter(|&&(_, placeable)| placeable < LOW)
            .count(),
        0,
        "publications that left the placeable units under the low mark: {:?}",
        run.behind
    );
    assert_eq!(
        (run.last.0.members, run.last.1.evicted),
        (rest, further as u64),
        "residents and victims after the last publication"
    );
}

/// Under a retired allowance of four units the spare mark is sixteen free units: 48 one-unit objects rest, and
/// each of the twelve publications behind them costs one victim.
#[test]
fn one_unit_claims_cost_one_victim_each_and_break_no_charge_under_the_low_mark() {
    holds_its_charges(&run(4, 48), 48);
}

/// An allowance of `u64::MAX` bounds no units in flight, so the volume keeps no spare: the fill reaches the 56
/// objects that leave two whole charges free, and no publication up to there evicts.
#[test]
fn an_unbounded_allowance_keeps_no_spare() {
    let run = run(u64::MAX, 56);
    assert_eq!((run.charge, run.rest), (CHARGE, (56, 0)));
}

/// A volume of 16 units holds 12 free units beside one object of four units, fewer than the spare mark of 16
/// that its low mark, its charge and its allowance of 4 units add up to. It keeps no spare: eight objects of
/// one unit rest beside a free tail of 8 units, two whole charges, with no victim. A mark of 16 would leave
/// no resident, and a mark cut to the 12 units would evict four of the eight.
#[test]
fn a_volume_too_small_for_the_spare_beside_the_largest_object_keeps_none() {
    let marks = VolumeWatermarks {
        low_units: LOW,
        min_free_slots: 1,
        retired_units: 4,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    let storage = storage_arena(16, Some(marks), BODY_CAP, 1, 0, SLOTS);
    for n in 1..=8 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
        settle(&storage);
    }
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.charge_units,
            domain.beside_units,
            domain.free_units,
            domain.members,
            storage.maintain_totals().evicted
        ),
        (CHARGE, 12, 8, 8, 0)
    );
}
