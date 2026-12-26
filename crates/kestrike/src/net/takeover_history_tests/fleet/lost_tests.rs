use super::lost::{Case, SINGLE};
use super::*;

const SHARD: &str = "shard 6";

fn unproved(case: Case) -> Report {
    let config = Config::single_loss(1, case).hostile(Plant::UnprovedMove, SINGLE as u32);
    let report = run(&config).expect("a run that ends");
    assert!(report.planted, "{case:?}");
    let (_, history) = &report.evidence.histories[SINGLE];
    let generations = history.iter().map(|record| record.generation.get());
    assert_eq!(generations.max(), Some(4), "{case:?}");
    report
}

#[test]
fn control_a_single_host_shard_that_moves_with_no_lost_disk_fails_by_its_generation_and_by_its_receipt()
 {
    let cases = [
        (Case::Kept, oracles::GENERATION),
        (Case::Stopped, oracles::HOST_LOSS),
        (Case::CutOff, oracles::HOST_LOSS),
    ];
    for (case, rule) in cases {
        let report = unproved(case);
        let moved = Verdict::Fail(rule, SHARD.to_owned());
        assert_eq!(report.verdicts.keeps_volume, moved, "{case:?}");
        let evidence = &report.evidence;
        let written = Volumes {
            flips: 0,
            ..evidence.volumes
        };
        let seeded: Vec<_> = (evidence.histories.iter())
            .map(|(shard, history)| (*shard, history[..1].to_vec()))
            .collect();
        let judged = oracles::keeps_volume(&seeded, written, 1, &evidence.losses);
        let provisioned = "1 volume writes, 1 receipts".to_owned();
        assert_eq!(
            judged,
            Verdict::Fail(oracles::PROVISIONED, provisioned),
            "{case:?}"
        );
    }
}

#[test]
fn a_single_host_shard_moves_behind_its_ended_instance_and_no_other_shard_s_count_is_excused() {
    for case in [Case::Ended, Case::StoppedThenEnded] {
        let report = unproved(case);
        assert_eq!(report.verdicts.keeps_volume, Verdict::Pass, "{case:?}");
        assert_eq!(report.evidence.volumes, Volumes::default(), "{case:?}");
        assert_eq!(report.volumes.lost, [6], "{case:?}");
        assert_eq!(report.evidence.replaced, [(1, 1)], "{case:?}");
        let served = report.shards[SINGLE].recoveries.last().expect("a recovery");
        assert_eq!(
            (served.tenure, served.host.get()),
            (Tenure { g: 4, a: 2 }, 1006),
            "{case:?}"
        );
    }
}
