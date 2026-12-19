//! LOSS-NEEDS-EVIDENCE beside the tick period: an error run continues only across listings at most
//! `LISTING_GAP_TICKS` tick periods apart, so a zone whose every tick takes longer than that confirms no loss.

use crate::failover::reconcile::Reconciler;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::evidence::LISTING_GAP_TICKS;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::failover::zone_loop::tests::world::Recording;
use crate::storage::store::Client;
use crate::storage::store::sim::{AsReconciler, MemLog};

use super::config::config_of;
use super::observe::{Fixture, S, START, error, volume};
use super::survey::{roomy_fixture, state_of, surveyed};

/// A zone of six hosts and two shards whose loop runs under `tick_us`, with shard 2's active volume in state
/// `error`.
fn lossy(tick_us: u64) -> Fixture {
    let mut fixture = roomy_fixture(6, 2);
    let mut config = config_of(8);
    config.tick_us = tick_us;
    let bounds = config
        .validate()
        .expect("the tick period passes validation");
    let recording = Recording {
        inner: AsReconciler(fixture.store.clone()),
        log: fixture.world.log.clone(),
    };
    let client = Client::open(recording, MemLog::default()).unwrap();
    fixture.zone = ZoneLoop::new(Reconciler::new(client), bounds);
    fixture.world.volume(volume(2), error());
    fixture
}

/// Surveys `count` times, one survey every `spacing_us` of loop time, and returns the first survey at which shard 2
/// reads `Replacing` with the state of shard 2 at the last survey.
fn run(
    fixture: &mut Fixture,
    count: u64,
    spacing_us: u64,
) -> (Option<u64>, (ShardState, Option<Blocker>)) {
    let mut first = None;
    let mut last = None;
    for step in 0..count {
        let survey = surveyed(fixture, START + step * spacing_us);
        let state = state_of(survey.plan(), 2);
        if first.is_none() && matches!(state.0, ShardState::Replacing { .. }) {
            first = Some(step);
        }
        if step + 1 == count {
            assert!(!survey.plan().holds.warm_up);
        }
        last = Some(state);
    }
    (first, last.unwrap())
}

/// Each tick of the service takes its listings and store reads in series and the next tick starts at once behind
/// a tick longer than `tick_us`. Under a tick of three seconds, a tick period of ten seconds confirms the loss of
/// shard 2's volume, and a tick period of one second, which validation admits, reads the volume impaired through an
/// hour of ticks.
#[test]
fn a_tick_period_below_half_a_tick_s_duration_confirms_no_loss() {
    let spacing_us = 3 * S;
    let (confirmed, _) = run(&mut lossy(10 * S), 400, spacing_us);
    assert_eq!(confirmed, Some(2), "the third survey, six seconds in");

    let tick_us = S;
    assert!(spacing_us > tick_us * LISTING_GAP_TICKS);
    let (confirmed, last) = run(&mut lossy(tick_us), 1200, spacing_us);
    assert_eq!(confirmed, None);
    assert_eq!(
        last,
        (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired))
    );
}
