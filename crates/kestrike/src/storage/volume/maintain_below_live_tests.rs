//! Reclaim, Expiry and Headroom visit no slot below Live or while an attached volume waits
//! at its gate and leave a maintenance call free to report no more work, and the owner's maintenance rest
//! ends when replay reaches Live.
//!
//! Each case builds a storage with watermarks, attaches its volume on fresh simulated media and stops the attach
//! at one readiness state. It then calls `maintain` with a large budget until a call reports no more work (the
//! second call on a fresh storage, whose first call certifies the first era), and records for every call which
//! stages ran, whether the Headroom stage read the domain, and the evicted and expired counts, together with the
//! readiness word and the storage's maintenance totals. The storage, the volume and the arena are gone before a
//! test compares the record with the values it states.
//!
//! - At the gate: the driver withholds the gate's Report, so the word reads `Detached`. Then the Report
//!   passes and the word reads `Loading`.
//! - RESET attach: both roots persist and the word reads `Loaded`; no replay has begun. After `begin_replay`
//!   reaches `Live` the same call runs Reclaim, Expiry and Headroom, and Headroom reads the domain.
//! - Sibling: the same RESET attach, first maintained at `Live`. Every call runs all five stages.

use super::super::budget::WorkBudget;
use super::super::ledger::EngineBudget;
use super::super::maintain::{MaintainTotals, Maintained};
use super::super::owner::Storage;
use super::super::readiness::{ReadinessError, State};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{BUFFER, DEPTH, TICK, arena_with, device_with, fixture_format};
use super::super::{MetadataOutcome, VolumeWatermarks};
use super::Volume;
use super::gate_fixture::{arena as reserving_arena, attach_reserving};
use super::journal_tests::storage_with;

/// The CPU allowance of one maintenance call: far above every stage's minimum.
const FUNDED: usize = 1 << 20;
/// Calls a phase makes at most while a report says more work remains.
const CALLS: usize = 8;

/// What one maintenance call's open report says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    fills: bool,
    certify: bool,
    reclaim: bool,
    expiry: bool,
    headroom: bool,
    /// The Headroom stage read the volume's domain under its selection hold.
    domain_read: bool,
    evicted: usize,
    expired: usize,
    more_work: bool,
}

/// A call in which Fills and Certify ran, the three guarded stages did not, and no work remains.
const RESTING: Seen = Seen {
    fills: true,
    certify: true,
    reclaim: false,
    expiry: false,
    headroom: false,
    domain_read: false,
    evicted: 0,
    expired: 0,
    more_work: false,
};

/// A fresh storage's first call: as [`RESTING`], but the Certify stage advances the certificate over the
/// storage's first era, which leaves more work for the next call. The guarded stages have no part in it.
const CERTIFYING: Seen = Seen {
    more_work: true,
    ..RESTING
};

/// A call in which all five stages ran on a storage with no resident and no work remains.
const ALL_STAGES: Seen = Seen {
    reclaim: true,
    expiry: true,
    headroom: true,
    domain_read: true,
    ..RESTING
};

const NO_TOTALS: MaintainTotals = MaintainTotals {
    evicted: 0,
    expired: 0,
    short_stages: 0,
    evicted_units: 0,
    placed: 0,
    refused: 0,
    hand_backs: 0,
};

/// The readiness word and the calls made in one state: `None` stands for a call that returned no open report.
type Phase = (State, Vec<Option<Seen>>);

/// The tree's eight-slot storage with watermarks, so `maintain` is configured.
fn storage() -> Storage<TestPlatform> {
    storage_with(|volume| {
        volume.maintenance = Some(VolumeWatermarks {
            low_units: 2,
            min_free_slots: 1,
            retired_units: 2,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        });
    })
}

/// Funded maintenance calls until one reports no more work, at most [`CALLS`].
fn settle(storage: &Storage<TestPlatform>) -> Vec<Option<Seen>> {
    let mut calls = Vec::new();
    for _ in 0..CALLS {
        let seen = match storage.maintain(&mut WorkBudget::new(FUNDED)) {
            Ok(Maintained::Open(report)) => Some(Seen {
                fills: report.fills.ran,
                certify: report.certify.ran,
                reclaim: report.reclaim.ran,
                expiry: report.expiry.ran,
                headroom: report.headroom.ran,
                domain_read: report.domain.is_some(),
                evicted: report.evicted,
                expired: report.expired,
                more_work: report.more_work,
            }),
            _ => None,
        };
        calls.push(seen);
        if !seen.is_some_and(|seen| seen.more_work) {
            break;
        }
    }
    calls
}

/// An attach whose driver withholds the gate's Report, maintained at `Detached`; then the Report passes
/// and the volume is maintained at `Loading`.
fn at_the_gate() -> (Phase, Phase, MaintainTotals) {
    let storage = storage();
    let buffers = reserving_arena();
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &buffers,
        crate::storage::ServingAuthority::fixture(),
    );
    registry.borrow_mut().budget = Some(2);
    let mut out = Vec::with_capacity(16);
    for _ in 0..32 {
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
    }
    let waiting = (volume.readiness(), settle(&storage));
    registry.borrow_mut().budget = None;
    control.tick(64);
    let _ = volume.poll_storage(0, &mut out);
    let loading = (volume.readiness(), settle(&storage));
    (waiting, loading, storage.maintain_totals())
}

/// A RESET attach polled until both roots persist, which leaves the word at `Loaded`. With `below_live` the
/// volume is maintained there. The storage's own feed is then subscribed from position zero and the volume
/// is maintained at the state that leaves.
fn reset_attach(
    below_live: bool,
) -> (
    MetadataOutcome,
    Option<Phase>,
    Result<State, ReadinessError>,
    Phase,
    MaintainTotals,
) {
    let storage = storage();
    let buffers = arena_with(4, 5);
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = Volume::attach(
        &storage,
        &buffers,
        disk,
        super::super::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("the attach is admitted");
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        if volume.metadata_outcome() == MetadataOutcome::Unformatted {
            let _ = volume.format_from(fixture_format);
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
    }
    let metadata = volume.metadata_outcome();
    let loaded = below_live.then(|| (volume.readiness(), settle(&storage)));
    let begun = volume.begin_replay(storage.feed_contract(), 0);
    let live = (volume.readiness(), settle(&storage));
    (metadata, loaded, begun, live, storage.maintain_totals())
}

#[test]
fn maintenance_at_the_attach_gate_and_while_loading_runs_no_reclaim_expiry_or_headroom() {
    let observed = at_the_gate();
    assert_eq!(
        observed,
        (
            (State::Detached, vec![Some(CERTIFYING), Some(RESTING)]),
            (State::Loading, vec![Some(RESTING)]),
            NO_TOTALS,
        ),
        "Reclaim, Expiry and Headroom run in no call while an attached volume waits at its gate \
         or loads, and the call reports no more work"
    );
}

#[test]
fn maintenance_on_a_loaded_reset_attach_runs_no_reclaim_expiry_or_headroom_until_replay_is_live() {
    let observed = reset_attach(true);
    assert_eq!(
        observed,
        (
            MetadataOutcome::Open,
            Some((State::Loaded, vec![Some(CERTIFYING), Some(RESTING)])),
            Ok(State::Live),
            (State::Live, vec![Some(ALL_STAGES)]),
            NO_TOTALS,
        ),
        "Reclaim, Expiry and Headroom run in no call below Live, the call reports no more work, \
         and the rest ends when replay reaches Live"
    );
}

/// The sibling without the fault: the same attach, never maintained below `Live`.
#[test]
fn maintenance_first_called_at_live_runs_all_three_stages() {
    let observed = reset_attach(false);
    assert_eq!(
        observed,
        (
            MetadataOutcome::Open,
            None,
            Ok(State::Live),
            (
                State::Live,
                vec![
                    Some(Seen {
                        more_work: true,
                        ..ALL_STAGES
                    }),
                    Some(ALL_STAGES),
                ],
            ),
            NO_TOTALS,
        ),
        "at Live a funded call runs Reclaim, Expiry and Headroom"
    );
}
