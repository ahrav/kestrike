//! The release's wave behind a planned handoff, with the agents' freshness bound at three rounds.

use super::reconcile::TICK_ROUNDS;
use super::waves::{BEHIND_ROUNDS, COLORS};
use super::*;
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
        for round in ROUNDS {
            let name = format!("root {root}, round {round}");
            let config = Config::handoff_wave(root, round);
            let report = run_shared(&config).expect("a run inside the limits");
            let log = &report.waves;
            let (held, sent) = (u64::from(round), log.admitted[0].0);
            assert!((held..held + TICK_ROUNDS).contains(&sent), "{name}: {sent}");
            let due = match sent {
                ..=24 => 80,
                _ => 90,
            };
            let released: Vec<u64> = log.released.iter().map(|first| first.round).collect();
            assert_eq!(
                released,
                [due],
                "{name}: the handoff sent at round {sent} is released where the report of round {due} \
                 carries the former owner's exit, in its own entry or as the ended exit of the entry \
                 behind it. A gate that reads the present exit alone releases the handoffs sent at \
                 rounds 20 and 28 to 30 and halts the others at the progress bound: {:?}",
                log.exits
            );
            assert_eq!(report.credit(), Verdict::Pass, "{name}");
            whole_wave(&report, &name);
        }
    }
}
