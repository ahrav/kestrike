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
