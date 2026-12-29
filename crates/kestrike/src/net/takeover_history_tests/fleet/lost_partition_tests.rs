use super::faults::{Action, Episode, Trigger};
use super::host_tests::{played_rerunning, taken};
use super::topology::Placing;
use super::*;

const STRUCK: u64 = 131;

fn twelve_in_four(root: u64) -> Config {
    let mut config = Config::settle(root);
    config.shape = Shape {
        placing: Placing::Drawn,
        partitions: 4,
        hosts: 12,
        shards: 12,
        cap: 12,
        ..config.shape
    };
    assert_eq!(config.shape.check(), Ok(()));
    assert!(config.scenario.admits(&config.shape).is_ok());
    config
}

const FIRST_PARTITION: [usize; 3] = [0, 4, 8];

struct Struck {
    report: Report,
    owned: Vec<u32>,
    moved: Vec<u32>,
    acquired: Vec<u64>,
    first_gets: Vec<u64>,
}

fn struck(config: &Config, scope: &[usize], action: Action, heal: Option<u64>) -> Struck {
    let episode = Episode {
        trigger: Trigger::AtTime(STRUCK),
        scope: scope.to_vec(),
        action,
        heal,
    };
    let report = played_rerunning(config, vec![episode], None).expect("a run inside the limits");
    let inside = |record: &ShardRecord| {
        (scope.iter()).any(|&at| config.shape.host_of(at) == Some(record.owner))
    };
    let first = report.evidence.histories.iter();
    let owned = first.filter(|(_, history)| history.first().is_some_and(inside));
    let owned: Vec<u32> = owned.map(|(shard, _)| shard.get()).collect();
    let moved: Vec<u32> = taken(&report).iter().map(|(shard, _)| *shard).collect();
    let committed = report.hosts.takeovers.iter();
    let committed = committed.filter(|attempt| attempt.refused.is_none());
    let mut acquired: Vec<u64> = committed
        .map(|attempt| attempt.round.saturating_sub(STRUCK))
        .collect();
    acquired.sort_unstable();
    let mut first_gets = Vec::new();
    for shard in &moved {
        let sweeps = report.hosts.sweeps.iter();
        let later = sweeps.filter(|(of, from, _)| of == shard && *from > STRUCK);
        first_gets.extend(later.map(|(_, from, _)| from - STRUCK).min());
    }
    Struck {
        report,
        owned,
        moved,
        acquired,
        first_gets,
    }
}

fn row(name: &str, root: u64, run: &Struck) {
    let failures: Vec<String> = (run.report.failures())
        .map(|failed| format!("{failed:?}"))
        .collect();
    let mut blockers: Vec<String> = (run.report.recon.blockers.iter())
        .map(|(_, shard, blocker, _)| format!("{shard} {blocker:?}"))
        .collect();
    blockers.sort_unstable();
    blockers.dedup();
    eprintln!(
        "FLEET\t{name}\troot {root}\towned {:?}\tmoved {:?}\tfirst nomination in round {:?}\tacquired in rounds {:?}\tfirst GET in rounds {:?}\tof {} rounds\tnominations {}\trepair demands {}\tblockers {blockers:?}\tfailures {failures:?}",
        run.owned,
        run.moved,
        (run.report.recon.first_nomination).map(|round| round.saturating_sub(STRUCK)),
        run.acquired,
        run.first_gets,
        run.report.rounds,
        run.report.hosts.nominations,
        run.report.hosts.repair_demands,
    );
}

fn passed(run: &Struck) -> bool {
    run.report.failures().next().is_none()
}

#[test]
fn a_lost_partition_of_three_of_twelve_hosts_has_each_shard_served_again() {
    for root in 1..=3 {
        let config = twelve_in_four(root);
        let mut run = struck(&config, &FIRST_PARTITION, Action::Crash, None);
        row("a lost partition of three", root, &run);
        assert_eq!(run.owned.len(), 3, "each lost host owns a shard");
        assert_eq!(run.moved, run.owned);
        run.first_gets.sort_unstable();
        assert_eq!(
            run.first_gets,
            [81, 113, 145],
            "one recovery sweep at a time"
        );
        assert_eq!(run.acquired, [60; 3]);
        let hosts = &run.report.hosts;
        assert_eq!(hosts.nominations, 3);
        assert!(
            hosts.repair_demands > 0,
            "each standby names its owner while it suspects itself"
        );
        assert!(passed(&run), "{}", run.report.summary());
    }
}

#[test]
fn a_sound_partition_of_three_that_is_cut_off_loses_its_three_shards_and_no_other() {
    let rows = [
        (None, 3, 3),
        (Some(2), 0, 0),
        (Some(8), 3, 0),
        (Some(20), 3, 3),
    ];
    for root in 1..=3 {
        let config = twelve_in_four(root);
        for (heal, nominations, moved) in rows {
            let run = struck(&config, &FIRST_PARTITION, Action::Partition, heal);
            row(
                &format!("a sound partition of three cut off, heal {heal:?}"),
                root,
                &run,
            );
            assert!(
                run.moved.iter().all(|shard| run.owned.contains(shard)),
                "a shard outside the cut-off partition moved: {:?}",
                run.moved
            );
            assert_eq!(run.report.hosts.nominations, nominations, "heal {heal:?}");
            assert_eq!(run.moved.len(), moved, "heal {heal:?}");
            assert!(passed(&run), "{}", run.report.summary());
        }
    }
}

#[test]
fn the_trio_layout_s_first_partition_is_taken_over_when_it_is_lost_whole() {
    for root in 1..=2 {
        let mut config = Config::settle(root);
        config.shape = Shape {
            reconcilers: 1,
            ..Config::trio(root).shape
        };
        let admitted =
            config.shape.check().is_ok() && config.scenario.admits(&config.shape).is_ok();
        assert!(admitted, "the settle scenario admits the trio layout");
        let run = struck(&config, &Placing::TRIO_PARTITION, Action::Crash, None);
        row("the trio layout's first partition lost", root, &run);
        assert_eq!(run.owned, [1, 2]);
        assert_eq!(taken(&run.report), [(1, 1004), (2, 1006)], "by H3 and H5");
        assert!(
            run.report.hosts.repair_demands > 0,
            "H3 and H5 name their owners while they suspect themselves"
        );
        assert!(passed(&run), "{}", run.report.summary());
    }
}
