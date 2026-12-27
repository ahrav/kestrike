//! A host crashes in the last rounds of a planned exit in the wide wave on `az`.

use super::faults::{Action, Episode, Trigger};
use super::host_tests::{played_rerunning, taken};
use super::*;

/// Member `m` of zone 1 is host `H0 + m` on `az`.
const H0: u64 = 1001;
const H2: u64 = 1003;
const H3: u64 = 1004;
/// Zone 1 holds shards 1 to 6 on `az`.
const ZONE_SHARDS: u32 = 6;
/// Each pair identifies a zone 1 member and its crash round during a planned exit.
const LAST_ROUNDS: [(usize, u64); 13] = [
    (2, 24),
    (4, 24),
    (2, 25),
    (4, 25),
    (0, 45),
    (0, 46),
    (0, 47),
    (3, 323),
    (3, 324),
    (2, 325),
    (4, 325),
    (2, 326),
    (4, 326),
];

/// `member` stays down from round `at` through the end of the run.
fn lost_at(member: usize, at: u64) -> Report {
    let script = vec![Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![member],
        action: Action::Crash,
        heal: None,
    }];
    let played = played_rerunning(&Config::wave_wide(1), script, None);
    played.expect("a run inside the limits")
}

#[test]
fn a_host_lost_in_the_last_rounds_of_a_planned_exit_is_taken_over_and_each_shard_names_a_standby() {
    for (member, at) in LAST_ROUNDS {
        let report = lost_at(member, at);
        let lost = H0 + member as u64;
        let histories = report.evidence.histories.iter();
        let zone: Vec<_> = histories
            .filter(|(shard, _)| shard.get() <= ZONE_SHARDS)
            .collect();
        let mut owned: Vec<(u32, u64)> = (zone.iter())
            .filter_map(|(shard, versions)| {
                let boot = versions.first().expect("a boot version");
                let standby = boot.standby.expect("a boot standby").get();
                (boot.owner.get() == lost).then_some((shard.get(), standby))
            })
            .collect();
        owned.sort_unstable();
        assert!(!owned.is_empty(), "member {member} owns a shard");
        assert_eq!(taken(&report), owned, "member {member} at round {at}");
        for (shard, versions) in zone {
            let last = versions.last().expect("a boot version");
            let standby = last.standby.map(|host| host.get());
            assert!(
                standby.is_some_and(|host| host != lost),
                "member {member} at round {at}, s{}: {last:?}",
                shard.get()
            );
        }
    }
}

#[test]
fn each_restart_of_the_wave_ends_beside_a_host_lost_in_the_last_rounds_of_two_planned_exits() {
    let report = lost_at(4, 325);
    let mut restarted: Vec<(u64, u32)> = (report.waves.restarted.iter())
        .filter(|&&(zone, ..)| zone == 1)
        .map(|&(_, host, shard, _)| (host, shard))
        .collect();
    restarted.sort_unstable();
    assert_eq!(restarted, [(H0, 1), (H0, 2), (H0, 3), (H2, 5), (H3, 4)]);
}
