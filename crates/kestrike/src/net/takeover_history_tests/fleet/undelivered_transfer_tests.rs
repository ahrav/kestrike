use super::handoff_faults::{HandoffFault, LOST_AT_ADMISSION};
use super::*;
use crate::failover::rollout::{Action, ActionKind, State};
use crate::failover::standbys::Need;

const HANDED_SHARD: u32 = 3;
const TARGET: u64 = 1006;

#[test]
fn a_target_lost_behind_its_transfer_s_admission_and_ahead_of_the_first_copy_leaves_the_shard_another_standby()
 {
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
        let failed: Vec<&Verdict> = report.failures().collect();
        assert!(failed.is_empty(), "root {root}: {failed:?}");
        assert_eq!(waves::checked(&report), None, "root {root}");
        let released = report.waves.released.len();
        assert_eq!(released, 0, "root {root}: the action stays unreleased");
        let [admitted] = report.waves.admissions[..] else {
            panic!("root {root}: {:?}", report.waves.admissions);
        };
        let target = crate::failover::sim::host(TARGET);
        assert_eq!(
            (admitted.shard.0.get(), admitted.kind),
            (HANDED_SHARD, ActionKind::Transfer { target }),
            "root {root}"
        );
        let listed: Vec<Action> = (report.waves.unreleased.iter())
            .map(|(_, action)| *action)
            .collect();
        assert_eq!(
            listed,
            [admitted],
            "root {root}: the gate lists the admitted action alone, by its id, tenure and target"
        );
        assert_eq!(
            report.verdicts.settles,
            Verdict::Pass,
            "root {root}: {}",
            report.summary()
        );
        let handed = |shard: &crate::net::ownership::Shard| shard.get() == HANDED_SHARD;
        let mut histories = report.evidence.histories.iter();
        let (_, history) = (histories.find(|(shard, _)| handed(shard))).expect("the handed shard");
        let last = history.last().expect("a committed record");
        assert!(
            last.standby.is_some_and(|standby| standby != target),
            "root {root}: the last committed record names another standby than the target: {last:?}"
        );
        let mut settled = report.evidence.settled.iter();
        let settled = settled.find(|settled| handed(&settled.shard));
        let settled = settled.expect("the handed shard's settle state");
        assert_eq!(
            (settled.served, settled.blocker),
            (true, None),
            "root {root}: the handed shard serves with its standby and names no blocker"
        );
    }
}
