//! The zone loop designates H0 for s5 after s5 loses its standby H5.

use super::faults::{Action, Episode, Trigger};
use super::host_tests::{played_rerunning, taken};
use super::*;

const H0: u64 = 1001;
const H4: u64 = 1005;
const S3: u32 = 3;
const S5: u32 = 5;
const ROOTS: [u64; 3] = [1, 2, 3];

fn at(member: usize, round: u64, action: Action) -> Episode {
    Episode {
        trigger: Trigger::AtTime(round),
        scope: vec![member],
        action,
        heal: None,
    }
}

fn served_by_h0(name: &str, root: u64, script: Vec<Episode>) {
    let played = played_rerunning(&Config::impaired_reread(root), script, None);
    let report = played.expect("a run inside the limits");
    let case = format!("{name}, root {root}: {}", report.summary());
    let designated = report.recon.designations.iter().find(|d| d.shard == S5);
    assert_eq!(designated.map(|d| d.host), Some(H0), "{case}");
    assert_eq!(taken(&report), [(S5, H0)], "{case}");
    assert_eq!(report.failures().next(), None, "{case}");
    let unserved: Vec<_> = (report.evidence.settled.iter())
        .filter(|settled| !settled.served)
        .collect();
    assert!(unserved.is_empty(), "{case}: {unserved:?}");
}

#[test]
fn a_shard_whose_standby_s_host_is_lost_is_served_again_once_its_owner_s_host_goes_silent() {
    for root in ROOTS {
        let script = vec![at(5, 31, Action::Crash), at(2, 61, Action::Pause)];
        served_by_h0("H5 lost, then H2 silent", root, script);
    }
}

#[test]
fn a_shard_that_loses_its_standby_s_host_and_its_owner_s_host_is_served_again() {
    for root in ROOTS {
        let script = vec![at(5, 31, Action::Crash), at(2, 111, Action::Crash)];
        served_by_h0("H5 lost, then H2", root, script);
        let script = vec![at(2, 31, Action::Crash), at(5, 35, Action::Crash)];
        served_by_h0("H2 lost, then H5 ahead of the fence", root, script);
    }
}

fn unreachable_behind(name: &str, root: u64, fault: Action) -> Report {
    let script = vec![at(4, 31, fault), at(0, 131, Action::Crash)];
    let played = played_rerunning(&Config::impaired_reread(root), script, None);
    let report = played.expect("a run inside the limits");
    let case = format!("{name}, root {root}: {}", report.summary());
    assert_eq!(report.failures().next(), None, "{case}");
    let row = (report.evidence.settled.iter()).find(|settled| settled.shard.get() == S3);
    let row = row.map(|settled| (settled.served, settled.blocker));
    let unreachable = crate::failover::zone_loop::status::Blocker::QuorumUnreachable;
    assert_eq!(row, Some((false, Some(unreachable))), "{case}");
    report
}

#[test]
fn a_lost_owner_whose_standby_needs_a_cut_off_host_s_partition_reads_quorum_unreachable() {
    for root in ROOTS {
        let report = unreachable_behind("H4 cut off, then H0 lost", root, Action::Partition);
        let late = (report.recon.designations.iter()).filter(|named| named.round > 31);
        let cut_off = late.filter(|named| named.host == H4).count();
        assert_eq!(cut_off, 0, "root {root}: {}", report.summary());
    }
}

#[test]
fn a_lost_owner_whose_standby_needs_a_silent_host_s_partition_reads_quorum_unreachable() {
    for root in ROOTS {
        unreachable_behind("H4 silent, then H0 lost", root, Action::Pause);
    }
}

const SILENT_ROOT: u64 = 1;
const PAUSED: u64 = 31;
const SILENCE_US: u64 = 1_000_000;
const SILENCE: u64 = SILENCE_US / super::super::ROUND_US;
const CONTROL_LOSS: u64 = PAUSED + SILENCE + 200;

fn silent_then_lost(owner_lost: Trigger) -> Report {
    let lost = Episode {
        trigger: owner_lost,
        scope: vec![2],
        action: Action::Crash,
        heal: None,
    };
    let script = vec![at(5, PAUSED, Action::Pause), lost];
    let horizon = SILENCE + 10_000;
    let config = Config::impaired_reread(SILENT_ROOT);
    crate::failover::zone_loop::WAITS_US.set(Some(SILENCE_US));
    let played = super::host_tests::played_over(&config, script, |fleet| fleet.horizon = horizon);
    crate::failover::zone_loop::WAITS_US.set(None);
    played.expect("a run inside the limits")
}

fn unserved(report: &Report) -> Vec<u32> {
    let rows = report.evidence.settled.iter();
    let unserved = rows.filter(|settled| !settled.served);
    unserved.map(|settled| settled.shard.get()).collect()
}

#[test]
fn a_shard_whose_standby_s_host_is_silent_beside_a_healthy_instance_is_served_by_its_successor() {
    let designated: fn(&Fleet<'_>) -> bool = |fleet| {
        let mut named = fleet.recon.designations.iter();
        named.any(|named| named.shard == S5)
    };
    let report = silent_then_lost(Trigger::When(designated));
    let case = report.summary();
    let named = report.recon.designations.iter().find(|d| d.shard == S5);
    let named = named.map(|named| (named.host, named.round));
    let (host, round) = named.expect("a designation of s5");
    assert_eq!(host, H0, "{case}");
    assert!(
        PAUSED + SILENCE < round && round < CONTROL_LOSS,
        "{case}: s5's successor is named in round {round}, behind the bound of the silence and ahead of \
         the round at which the control loses the owner"
    );
    let fired = [Some(PAUSED), Some(round + 1)];
    assert_eq!(report.hosts.fired, fired, "{case}: the owner's loss");
    assert_eq!(taken(&report), [(S5, H0)], "{case}");
    assert_eq!(report.failures().next(), None, "{case}");
    assert!(unserved(&report).is_empty(), "{case}");
    let mut settled = report.evidence.settled.iter();
    let s5 = settled.find(|settled| settled.shard.get() == S5);
    assert!(s5.is_some_and(|settled| settled.served), "{case}: s5's row");
}

#[test]
fn control_with_the_silent_host_s_rule_taken_out_the_lost_owner_s_shard_is_taken_over_by_no_host() {
    crate::failover::zone_loop::UNQUIET.set(true);
    let report = silent_then_lost(Trigger::AtTime(CONTROL_LOSS));
    crate::failover::zone_loop::UNQUIET.set(false);
    let case = report.summary();
    let fired = [Some(PAUSED), Some(CONTROL_LOSS)];
    assert_eq!(report.hosts.fired, fired, "{case}: the owner's loss");
    assert!(report.recon.designations.is_empty(), "{case}");
    assert!(taken(&report).is_empty(), "{case}");
    assert_eq!(
        unserved(&report),
        [S3, S5],
        "{case}: s3 keeps its owner beside the paused standby, and s5 has neither"
    );
}
