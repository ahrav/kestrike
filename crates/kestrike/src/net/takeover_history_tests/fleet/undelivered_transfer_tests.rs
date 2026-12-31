use super::handoff_faults::{HandoffFault, LOST_AT_ADMISSION, STORELESS};
use super::*;
use crate::failover::report::Ended;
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
/// rounds or for good, from the transfer's admission (`admission`) or from the record write that names the target
/// owner. The loss reaches the host, whose client the target's wait reads the record through and which holds the
/// client of each start as well, or the clients of the starts alone (`owner`): the wait's role read is then
/// answered, and the start behind it is not.
fn storeless(root: u64, (owner, admission): (bool, bool), heal: Option<u64>) -> Report {
    LOST_AT_ADMISSION.set(admission);
    STORELESS.set(Some((owner, heal)));
    let report = run(&Config::handoff_fault(root, HandoffFault::TargetDies));
    LOST_AT_ADMISSION.set(false);
    STORELESS.set(None);
    report.expect("a run that ends")
}

/// The four losses of [`storeless`]: each reach, from the admission and from the record write.
const LOSSES: [(bool, bool); 4] = [(false, true), (true, true), (false, false), (true, false)];

/// What a [`storeless`] run shows of the handed shard.
struct Handed {
    /// The round at which the loss of the store began.
    began: u64,
    /// The round of the loop's first read of a record that names the target owner, and of each later one that shows
    /// another attempt count.
    named: u64,
    raised: Vec<u64>,
    /// The tenures that starts of the target's owner process committed, by the record's history: each raises the
    /// attempt count once behind the transfer's own.
    starts: u32,
    /// How the newest report of the target's host says that the waiting process ended.
    ended: Option<Ended>,
    /// The rounds at which the target's wait read that the record names its host owner.
    roles: Vec<u64>,
    settled: oracles::Settled,
    gate: (State, Option<String>, usize),
}

/// The handed shard of `report`, behind what every loss leaves: one owner a tenure, no takeover, and a record that
/// names the target owner to the end of the run.
fn handed(report: &Report, what: &str) -> Handed {
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{what}");
    assert!(report.hosts.takeovers.is_empty(), "{what}");
    let [Some(began)] = report.hosts.fired[..] else {
        panic!("{what}: {:?}", report.hosts.fired);
    };
    let reads = (report.waves.owners.iter())
        .filter(|&&(_, shard, owner, _)| (shard, owner) == (HANDED_SHARD, TARGET));
    let mut rounds = reads.map(|&(at, ..)| at);
    let named = rounds.next().expect("the loop reads the transfer's write");
    let roles = report.hosts.role_changes.iter().map(|&(at, shard, host)| {
        assert_eq!((shard, host), (HANDED_SHARD, TARGET), "{what}");
        at
    });
    let of = |shard: &crate::net::ownership::Shard| shard.get() == HANDED_SHARD;
    let mut histories = report.evidence.histories.iter();
    let (_, history) = (histories.find(|(shard, _)| of(shard))).expect("the handed shard");
    let target = crate::failover::sim::host(TARGET);
    let last = history.last().expect("a committed record");
    assert_eq!(last.owner, target, "{what}");
    let mut owned = history.iter().filter(|record| record.owner == target);
    let transfer = owned.next().expect("the transfer's write");
    let starts = last.attempts - transfer.attempts;
    let mut settled = report.evidence.settled.iter();
    let settled = *(settled.find(|settled| of(&settled.shard))).expect("the settle state");
    let (_, _, state, reason) = (report.waves.states.last())
        .expect("the gate's states")
        .clone();
    let mut reader = crate::failover::report::Reader::default();
    let key = |host| {
        let key = super::hosts::host_key(host);
        Some(crate::failover::report::ReportKey::derive(&key))
    };
    let sealed = (report.alarm_log.sealed.iter())
        .filter(|sealed| matches!(sealed.source, super::alarms::Source::Report));
    let mut ended = None;
    for sealed in sealed {
        let Ok(read) = reader.accept(&sealed.bytes, key) else {
            continue;
        };
        if read.writer.host == target {
            let entry = read.entries.iter().find(|entry| of(&entry.shard));
            ended = entry.map_or(ended, |entry| entry.ended);
        }
    }
    Handed {
        began,
        named,
        raised: rounds.collect(),
        starts,
        ended,
        roles: roles.collect(),
        settled,
        gate: (state, reason, report.waves.unreleased.len()),
    }
}

/// A target that loses the store behind its transfer, before the record names it owner or once it does, serves the
/// shard once the store answers it again, and nobody takes the shard over. A target whose host lost the store reads
/// no role until then. One whose starts alone lost it reads its role at once, and they take no tenure until the store
/// answers. Where the outage outlives the reconciler's wait for a standby, the standby that
/// the record then names waits beside the target, whose own period behind the outage's end still reads the role.
///
/// The gate releases the handoff where the target's report says that its wait ended by the role change. A start that
/// got no answer ends for a rerun, and the report shows that end in the place of the role change, so the gate reads
/// no label of the transfer and halts at the progress bound, although the shard is served.
#[test]
fn a_target_that_loses_the_store_behind_its_transfer_serves_the_shard_once_the_store_answers() {
    for heal in [5, 40, 300] {
        for lost in LOSSES {
            let what = format!("heal {heal}, (owner, admission) {lost:?}");
            let report = storeless(1, lost, Some(heal));
            let shard = handed(&report, &what);
            let answers = shard.began + heal;
            let [read] = shard.roles[..] else {
                panic!("{what}: {:?}", shard.roles);
            };
            if lost.0 && answers > shard.named {
                assert!(read < answers, "{what}: read at {read}, not {answers}");
            } else {
                assert!(read >= answers, "{what}: read at {read}, not {answers}");
            }
            let relabelled = match shard.ended {
                Some(Ended::Rerun) => true,
                Some(Ended::RoleChanged) => false,
                other => panic!("{what}: {other:?}"),
            };
            assert_eq!(relabelled, read < answers, "{what}: a start got no answer");
            assert_eq!(shard.starts, 1, "{what}: one start took the shard");
            let [raised] = shard.raised[..] else {
                panic!("{what}: {:?}", shard.raised);
            };
            assert!(raised >= answers, "{what}: a start at {raised}");
            let settled = (shard.settled.served, shard.settled.blocker);
            assert_eq!(settled, (true, None), "{what}");
            let failed: Vec<&Verdict> = report.failures().collect();
            assert!(failed.is_empty(), "{what}: {failed:?}");
            let gate = if relabelled {
                (State::Halted, Some("ProgressUnverified".to_owned()), 1)
            } else {
                (State::Idle, Some("NoWave".to_owned()), 0)
            };
            assert_eq!(shard.gate, gate, "{what}: {:?}", report.waves.states);
        }
    }
}

/// A target whose store never answers again leaves the handed shard unserved, since the record names it owner and no
/// standby was enrolled behind its transfer. No start of the target takes the shard and no second owner starts. The
/// wave halts, and the alarms name a silent shard and the halted wave.
#[test]
fn a_target_whose_store_never_answers_again_leaves_the_shard_to_the_alarms_and_the_halted_wave() {
    for lost in LOSSES {
        let what = format!("(owner, admission) {lost:?}");
        let report = storeless(1, lost, None);
        let shard = handed(&report, &what);
        assert_eq!(shard.roles.len(), usize::from(lost.0), "{what}: the role");
        assert_eq!(shard.raised, [] as [u64; 0], "{what}: no start");
        assert_eq!(shard.starts, 0, "{what}: no start took a tenure");
        let settled = (shard.settled.served, shard.settled.blocker);
        assert_eq!(settled, (false, None), "{what}");
        let started = report.activated(shard.settled.shard);
        let of_target = started.iter().any(|(_, host)| host.get() == TARGET);
        assert!(!of_target, "{what}: {started:?}");
        let halted = (State::Halted, Some("ProgressUnverified".to_owned()), 1);
        assert_eq!(shard.gate, halted, "{what}");
        let (inputs, _) = super::alarms::inputs(&report.alarm_log);
        let catalog = crate::failover::report::alarm_tests::catalog();
        let fired = super::alarms::rows(&super::alarms::fired(&catalog, &inputs));
        for row in ["shard-silent", "wave-halted"] {
            assert!(fired.contains(row), "{what}: {row} of {fired:?}");
        }
    }
}
