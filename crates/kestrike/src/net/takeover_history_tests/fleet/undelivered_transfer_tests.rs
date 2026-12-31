use super::handoff_faults::{HandoffFault, LOST_AT_ADMISSION, STORELESS};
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

/// The run of the target-dies cell on `root` whose target loses the store in the place of its crash, for `heal`
/// rounds or for good: its host alone or its owner process as well (`owner`), from the transfer's admission
/// (`admission`) or from the record write that names the target owner.
fn storeless(root: u64, (owner, admission): (bool, bool), heal: Option<u64>) -> Report {
    LOST_AT_ADMISSION.set(admission);
    STORELESS.set(Some((owner, heal)));
    let report = run(&Config::handoff_fault(root, HandoffFault::TargetDies));
    LOST_AT_ADMISSION.set(false);
    STORELESS.set(None);
    report.expect("a run that ends")
}

/// A target that loses the store behind its transfer, before the record names it owner or once it does, serves the
/// shard once the store answers it again. Until then it reads no role and starts no owner, the record keeps naming it,
/// and nobody takes the shard over. Where the outage outlives the reconciler's wait for a standby, the standby that
/// the record then names waits beside it, and the target's own period behind the outage's end still reads the role.
#[test]
fn a_target_that_loses_the_store_behind_its_transfer_serves_the_shard_once_the_store_answers() {
    for heal in [5, 40, 300] {
        for lost in [(false, true), (true, true), (false, false), (true, false)] {
            let what = format!("heal {heal}, (owner, admission) {lost:?}");
            let report = storeless(1, lost, Some(heal));
            let [Some(began)] = report.hosts.fired[..] else {
                panic!("{what}: {:?}", report.hosts.fired);
            };
            let [(read, shard, host)] = report.hosts.role_changes[..] else {
                panic!("{what}: {:?}", report.hosts.role_changes);
            };
            assert_eq!((shard, host), (HANDED_SHARD, TARGET), "{what}");
            assert!(
                read >= began + heal,
                "{what}: read at {read}, lost at {began}"
            );
            assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{what}");
            assert!(report.hosts.takeovers.is_empty(), "{what}");
            let handed = |shard: &crate::net::ownership::Shard| shard.get() == HANDED_SHARD;
            let mut histories = report.evidence.histories.iter();
            let (_, history) =
                (histories.find(|(shard, _)| handed(shard))).expect("the handed shard");
            let last = history.last().expect("a committed record");
            let target = crate::failover::sim::host(TARGET);
            assert_eq!(last.owner, target, "{what}");
            let mut settled = report.evidence.settled.iter();
            let settled = settled.find(|settled| handed(&settled.shard));
            let settled = settled.expect("the handed shard's settle state");
            assert_eq!((settled.served, settled.blocker), (true, None), "{what}");
            let failed: Vec<&Verdict> = report.failures().collect();
            assert!(failed.is_empty(), "{what}: {failed:?}");
            let (_, _, last, _) = report.waves.states.last().expect("the gate's states");
            assert_eq!(*last, State::Idle, "{what}: {:?}", report.waves.states);
        }
    }
}

/// A target whose store never answers again leaves the shard unserved, since the record names it owner and no
/// standby was enrolled behind its transfer. The wave halts, no second owner starts, and the alarms name the silent
/// shard and the halted wave.
#[test]
fn a_target_whose_store_never_answers_again_leaves_the_shard_to_the_alarms_and_the_halted_wave() {
    for lost in [(false, true), (true, true), (false, false), (true, false)] {
        let what = format!("(owner, admission) {lost:?}");
        let report = storeless(1, lost, None);
        assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{what}");
        assert!(report.hosts.takeovers.is_empty(), "{what}");
        assert!(report.hosts.role_changes.is_empty(), "{what}");
        let (_, _, state, reason) = (report.waves.states.last())
            .expect("the gate's states")
            .clone();
        let halted = (State::Halted, Some("ProgressUnverified"));
        assert_eq!((state, reason.as_deref()), halted, "{what}");
        let (inputs, _) = super::alarms::inputs(&report.alarm_log);
        let catalog = crate::failover::report::alarm_tests::catalog();
        let fired = super::alarms::rows(&super::alarms::fired(&catalog, &inputs));
        for row in ["shard-silent", "wave-halted"] {
            assert!(fired.contains(row), "{what}: {row} of {fired:?}");
        }
    }
}
