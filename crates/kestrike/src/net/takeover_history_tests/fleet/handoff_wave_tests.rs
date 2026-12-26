//! The release's wave behind a planned handoff, with the agents' freshness bound at three rounds.

use super::reconcile::TICK_ROUNDS;
use super::waves::{BEHIND_ROUNDS, COLORS};
use super::*;
use crate::failover::report::ExitStatus;
use crate::failover::rollout::State;

const H0: u64 = 1001;
const ROUNDS: std::ops::Range<u8> = 20..30;

fn whole_wave(report: &Report, name: &str) {
    let log = &report.waves;
    let transfer = log.transfers[0];
    assert_eq!((transfer.from, log.released.len()), (H0, 1), "{name}");
    let started: Vec<u16> = log.colors.iter().map(|&(.., color)| color).collect();
    assert_eq!(started, COLORS.map(|color| color.0), "{name}");
    let last = log.states.last().map(|&(_, _, state, _)| state);
    assert_eq!(last, Some(State::Done), "{name}");
    let due = log.released[0].round + BEHIND_ROUNDS;
    let first = log.colors[0].0;
    assert!((due..due + TICK_ROUNDS).contains(&first), "{name}: {first}");
    let restarts = (log.admitted.iter()).filter(|&&(at, ..)| at > transfer.round);
    let on_former = restarts.filter(|&&(.., host, _)| host == H0).count();
    assert_eq!(on_former, 2, "{name}: {:?}", log.admitted);
}

#[test]
fn a_wave_behind_a_released_handoff_reaches_its_last_done_where_a_status_goes_stale_in_three_rounds()
 {
    for root in 1..=3 {
        let mut released = 0;
        for round in ROUNDS {
            let name = format!("root {root}, round {round}");
            let config = Config::handoff_wave(root, round);
            let report = run_shared(&config).expect("a run inside the limits");
            let log = &report.waves;
            let (held, sent) = (u64::from(round), log.admitted[0].0);
            assert!((held..held + TICK_ROUNDS).contains(&sent), "{name}: {sent}");
            let read = |status| log.exits.iter().any(|&(.., of)| of == status);
            if log.released.is_empty() {
                assert!(!read(ExitStatus::Withdrawn), "{name}: {:?}", log.exits);
                let last =
                    (log.states.last()).map(|(_, _, state, reason)| (*state, reason.as_deref()));
                let halted = (State::Halted, Some("ProgressUnverified"));
                assert_eq!(last, Some(halted), "{name}");
                continue;
            }
            let first = &log.released[0];
            let withdrawn = (log.exits.iter())
                .find(|&&(_, shard, of)| shard == first.shard && of == ExitStatus::Withdrawn)
                .map(|&(round, ..)| round);
            assert!(
                withdrawn.is_some_and(|round| round <= first.round),
                "{name}: {:?}, released at round {}",
                log.exits,
                first.round
            );
            assert_eq!(report.credit(), Verdict::Pass, "{name}");
            whole_wave(&report, &name);
            released += 1;
        }
        assert!(released > 0, "{root}");
    }
}
