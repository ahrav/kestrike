//! The wave reaches `Done` whether the handed shard names its former owner or another host as standby.

use super::hosts::HANDED;
use super::volume_tests::passing;
use super::waves::COLORS;
use super::*;
use crate::failover::report::ExitStatus;
use crate::failover::rollout::State;

const H0: u64 = 1001;
const ROUNDS: std::ops::Range<u8> = 20..30;

fn standby_behind(report: &Report) -> u64 {
    let (_, versions) = &report.evidence.histories[HANDED];
    let target = report.waves.transfers[0].to;
    let named = (versions.iter())
        .filter(|record| record.owner.get() == target)
        .find_map(|record| record.standby);
    named.expect("a standby of the handed shard").get()
}

#[test]
fn a_wave_behind_a_planned_handoff_reaches_its_last_done_at_each_round_of_a_report_period() {
    for root in 1..=3 {
        let (mut former, mut other) = (0, 0);
        for round in ROUNDS {
            let report = passing(&Config::handoff_wave(root, round));
            let log = &report.waves;
            let transfer = log.transfers[0];
            assert_eq!((transfer.from, log.released.len()), (H0, 1));
            let started: Vec<u16> = log.colors.iter().map(|&(.., color)| color).collect();
            assert_eq!(started, COLORS.map(|color| color.0), "{root} {round}");
            let last = log.states.last().map(|&(_, _, state, _)| state);
            assert_eq!(last, Some(State::Done), "{root} {round}");
            let restarts = (log.admitted.iter()).filter(|&&(at, ..)| at > transfer.round);
            let on_former = restarts.filter(|&&(.., host, _)| host == H0).count();
            assert_eq!(on_former, 2, "{root} {round}: {:?}", log.admitted);
            let withdrawn = log.exits.last().map(|&(.., status)| status);
            assert_eq!(withdrawn, Some(ExitStatus::Withdrawn), "{root} {round}");
            match standby_behind(&report) {
                H0 => former += 1,
                _ => other += 1,
            }
        }
        assert!(former > 0 && other > 0, "{root}: {former} {other}");
    }
}
