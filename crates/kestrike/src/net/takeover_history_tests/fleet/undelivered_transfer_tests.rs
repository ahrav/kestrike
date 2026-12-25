use super::handoff_faults::{HandoffFault, LOST_AT_ADMISSION};
use super::*;
use crate::failover::rollout::State;
use crate::failover::standbys::Need;

const HANDED_SHARD: u32 = 3;
const TARGET: u64 = 1006;

#[test]
fn a_target_lost_in_the_round_of_its_transfer_s_admission_leaves_the_shard_another_standby() {
    for root in 1..=8 {
        LOST_AT_ADMISSION.set(true);
        let report = run(&Config::handoff_fault(root, HandoffFault::TargetDies));
        LOST_AT_ADMISSION.set(false);
        let report = report.expect("a run that ends");
        assert_eq!(report.crashes, 1, "root {root}");
        assert!(
            report.waves.handed.is_empty(),
            "root {root}: no copy leaves"
        );
        assert!(report.waves.bound.is_empty(), "root {root}");
        let standby = reconcile::Repair::Need(Need::Standby);
        let named = (report.recon.designations.iter())
            .filter(|named| named.shard == HANDED_SHARD && named.repair == standby);
        let hosts: Vec<u64> = named.map(|named| named.host).collect();
        assert!(
            !hosts.is_empty() && !hosts.contains(&TARGET),
            "root {root}: {hosts:?}"
        );
        let (_, _, state, reason) = (report.waves.states.last())
            .expect("the gate's states")
            .clone();
        let halted = (State::Halted, Some("ProgressUnverified"));
        assert_eq!((state, reason.as_deref()), halted, "root {root}");
        assert!(report.hosts.takeovers.is_empty(), "root {root}");
        assert_eq!(report.verdicts.one_owner, Verdict::Pass, "root {root}");
        assert_eq!(
            report.verdicts.settles,
            Verdict::Pass,
            "root {root}: {}",
            report.summary()
        );
    }
}
