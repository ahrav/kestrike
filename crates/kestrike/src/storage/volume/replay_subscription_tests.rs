//! The volume recovers no feed position, so `Volume::begin_replay` under a subscription of
//! another feed contract, or under one resuming past zero, withholds the attempt. A matching subscription
//! from zero over zero admitted bindings reaches `Live`.
//!
//! Each test brings a RESET attach over the simulated device to `Loaded` on a fresh storage, calls
//! `begin_replay` once with the subscription under test, reserves one fill, and calls `begin_replay` again
//! with the storage's own feed from zero. The withheld cases are another feed contract from zero, the
//! storage's own feed from a position above zero, and another feed contract from a position above zero.
//! The sibling subscribes to the storage's own feed from zero.
//!
//! A test copies what it reads out of the volume and asserts once the volume, the arena and the storage are
//! gone, so a failed assertion unwinds with no fixture alive.

use super::super::device::BufferArena;
use super::super::device::sim::SimControl;
use super::super::ledger::EngineBudget;
use super::super::owner::Storage;
use super::super::publication_tests::reserved;
use super::super::publish_tests::key;
use super::super::readiness::{ReadinessError, State};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, DEPTH, TICK, TestVolume, arena_with, device_with, fixture_format,
};
use super::super::writable::FillReserveError;
use super::super::{FeedContract, MetadataOutcome};
use super::Volume;
use super::journal_tests::storage_with;
use super::report::RecoveryPhase;

/// A feed contract no fixture storage subscribes to.
const OTHER_FEED: FeedContract = FeedContract {
    authority: [1; 16],
    contract: 9,
};

#[unit_fixture]
/// A volume attached to fresh media, not yet polled.
fn attach_fresh<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    let volume = Volume::attach(
        storage,
        buffers,
        disk,
        super::super::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("premise: the attach over fresh media is accepted");
    (volume, control)
}

/// Formats the fresh media and polls until both RESET roots persisted, with no subscription.
fn load(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        if volume.metadata_outcome() == MetadataOutcome::Unformatted {
            let _ = volume.format_from(fixture_format);
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
    }
}

/// What one RESET attach showed around its first `begin_replay`.
#[derive(Debug)]
struct Seen {
    /// The storage's own feed contract.
    own: FeedContract,
    /// The metadata outcome and the readiness after the load, before any subscription.
    loaded: (MetadataOutcome, State),
    /// The refusal of a fill reserved before any subscription, if it was refused.
    fill_before: Option<FillReserveError>,
    /// What the `begin_replay` under test returned.
    began: Result<State, ReadinessError>,
    /// The readiness the volume reports after that call.
    readiness: State,
    /// Whether the recovery report counts a replay phase as started.
    replay_started: bool,
    /// The last readiness transition the recovery report records.
    last_transition: Option<State>,
    /// The refusal of a fill reserved after that call, or `None` when the reservation was granted.
    fill_after: Option<FillReserveError>,
    /// What a later `begin_replay` with the storage's own feed from zero returned.
    again: Result<State, ReadinessError>,
}

#[unit_fixture]
/// Runs one RESET attach to `Loaded`, begins replay under `subscription`, given the storage's own feed, and
/// returns what the volume showed. The volume, the arena and the storage are gone when it returns.
fn subscribe(subscription: impl FnOnce(FeedContract) -> (FeedContract, u64)) -> Seen {
    let storage = storage_with(|_| {});
    let buffers = arena_with(4, 5);
    let (mut volume, control) = attach_fresh(&storage, &buffers);
    load(&mut volume, &control);
    let own = storage.feed_contract();
    let loaded = (volume.metadata_outcome(), volume.readiness());
    let fill_before = reserved(&storage, &key(1), &[1; 8]).err();
    let (feed, from) = subscription(own);
    let began = volume.begin_replay(feed, from);
    let readiness = volume.readiness();
    let report = volume.recovery_report();
    let replay_started = report.phase(RecoveryPhase::Replay).start.is_some();
    let last_transition =
        (report.transitions.iter().flatten().last()).map(|transition| transition.to);
    let fill_after = reserved(&storage, &key(2), &[1; 8]).err();
    let again = volume.begin_replay(own, 0);
    Seen {
        own,
        loaded,
        fill_before,
        began,
        readiness,
        replay_started,
        last_transition,
        fill_after,
        again,
    }
}

#[unit_fixture]
/// The premises every case shares: the load ended `Open` and `Loaded`, fills refused `Bootstrapping` before
/// any subscription, and the storage's own feed is not `OTHER_FEED`.
fn assert_loaded(seen: &Seen) {
    assert_eq!(
        seen.loaded,
        (MetadataOutcome::Open, State::Loaded),
        "premise: the RESET attach loaded: {seen:?}"
    );
    assert_eq!(
        seen.fill_before,
        Some(FillReserveError::Bootstrapping),
        "premise: no fill opens before a subscription: {seen:?}"
    );
    assert_ne!(
        seen.own, OTHER_FEED,
        "premise: the storage's feed is another"
    );
}

#[unit_fixture]
/// For one mismatched subscription: the call withholds the attempt, no replay phase starts, a fill
/// then refuses `Closed`, and a later matching subscription is refused `Ended(Withheld)`.
fn assert_withheld(seen: &Seen) {
    assert_loaded(seen);
    assert_eq!(
        seen.began,
        Ok(State::Withheld),
        "a subscription of another feed contract, or one resuming past zero, withholds the attempt: {seen:?}"
    );
    assert_eq!(seen.readiness, State::Withheld, "{seen:?}");
    assert!(
        !seen.replay_started,
        "a withheld attempt starts no replay: {seen:?}"
    );
    assert_eq!(seen.last_transition, Some(State::Withheld), "{seen:?}");
    assert_eq!(
        seen.fill_after,
        Some(FillReserveError::Closed),
        "a withheld attempt admits no fill: {seen:?}"
    );
    assert_eq!(
        seen.again,
        Err(ReadinessError::Ended(State::Withheld)),
        "no later subscription reopens a withheld attempt: {seen:?}"
    );
}

/// A subscription of another feed contract from position zero withholds the attempt.
#[test]
fn another_feed_contract_from_zero_withholds_the_attempt() {
    let seen = subscribe(|_| (OTHER_FEED, 0));
    assert_withheld(&seen);
}

/// A subscription to the storage's own feed that resumes past zero withholds the attempt.
#[test]
fn the_own_feed_resuming_past_zero_withholds_the_attempt() {
    let seen = subscribe(|own| (own, 5));
    assert_withheld(&seen);
}

/// A subscription that is wrong in both the feed contract and the position withholds the attempt.
#[test]
fn another_feed_contract_resuming_past_zero_withholds_the_attempt() {
    let seen = subscribe(|_| (OTHER_FEED, 5));
    assert_withheld(&seen);
}

/// The sibling: the storage's own feed from zero over zero admitted bindings reaches `Live`, opens fills,
/// and a second begin is refused `AlreadyLive`.
#[test]
fn the_own_feed_from_zero_reaches_live_and_opens_fills() {
    let seen = subscribe(|own| (own, 0));
    assert_loaded(&seen);
    assert_eq!(seen.began, Ok(State::Live), "{seen:?}");
    assert_eq!(seen.readiness, State::Live, "{seen:?}");
    assert!(seen.replay_started, "{seen:?}");
    assert_eq!(
        seen.fill_after, None,
        "a live volume admits a fill: {seen:?}"
    );
    assert_eq!(seen.again, Err(ReadinessError::AlreadyLive), "{seen:?}");
}
