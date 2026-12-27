//! The zone loop designates H0 for s5 after s5 loses its standby H5.

use super::faults::{Action, Episode, Trigger};
use super::host_tests::{played_rerunning, taken};
use super::*;

const H0: u64 = 1001;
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
