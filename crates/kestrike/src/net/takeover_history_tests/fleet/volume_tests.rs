use std::collections::BTreeSet;

use super::hosts::{self, BESIDE, FAULTED, Scenario};
use super::oracles;
use super::reconcile::Refused;
use super::volumes::{Boundary, CrashPoint, ReplaceCell};
use super::*;
use crate::failover::loss::{Phase, Receipt};
use crate::failover::records::VolumeId;
use crate::failover::report::Gauge;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::status::Blocker;

const H0: u64 = 1001;
const H1: u64 = 1002;
const H3: u64 = 1004;
const H5: u64 = 1006;
/// The shard numbers of the faulted cell and of the cell impaired beside it.
const S3: u32 = FAULTED as u32 + 1;
const S4: u32 = BESIDE as u32 + 1;

pub(super) fn passing(config: &Config) -> Report {
    let report = run_shared(config).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    report
}

/// `config`'s run with a passing credit, whose tape replays to an equal report.
pub(super) fn passing_and_replayed(config: &Config) -> Report {
    let report = passing(config);
    assert_eq!(replay(config, &report.recording()), Ok(report.clone()));
    report
}

/// The blockers the log entered for `shard`, in order.
pub(super) fn entered(report: &Report, shard: u32) -> Vec<Blocker> {
    let blockers = report.recon.blockers.iter();
    blockers
        .filter(|(_, of, ..)| *of == shard)
        .map(|(_, _, blocker, _)| *blocker)
        .collect()
}

fn carried(report: &Report, shard: u32) -> Option<Blocker> {
    let mut settled = report.evidence.settled.iter();
    settled
        .find(|settled| settled.shard.get() == shard)
        .and_then(|settled| settled.blocker)
}

fn history(report: &Report, shard: u32) -> &[ShardRecord] {
    &report.evidence.histories[shard as usize - 1].1
}

/// The owner changes of `shard`'s record inside one generation.
fn moves(report: &Report, shard: u32) -> usize {
    let changed = history(report, shard)
        .windows(2)
        .filter(|pair| pair[0].generation == pair[1].generation && pair[0].owner != pair[1].owner);
    changed.count()
}

/// The run's store history, provider log and hosts' effects hold no receipt, create, flip, flip request,
/// generation change or active-volume change.
pub(super) fn provisions_nothing(report: &Report) {
    assert_eq!(report.evidence.volumes, Volumes::default());
    let volumes = &report.volumes;
    assert_eq!((volumes.calls, volumes.made, volumes.flipped), (0, 0, 0));
    assert!(volumes.created.is_empty() && volumes.cold.is_empty());
    assert!(report.evidence.receipts.iter().all(Option::is_none));
    for (shard, versions) in &report.evidence.histories {
        let generations: BTreeSet<u64> = versions.iter().map(|r| r.generation.get()).collect();
        let actives: BTreeSet<_> = versions.iter().map(|r| r.active).collect();
        let at = shard.get();
        assert_eq!((generations.len(), actives.len()), (1, 1), "shard {at}");
    }
}

/// Every shard other than `faulted` keeps its boot tenure and its owner.
fn others_keep_serving(report: &Report, faulted: &[u32]) {
    for shard in &report.shards {
        let at = shard.placement.shard.get();
        if faulted.contains(&at) {
            continue;
        }
        assert_eq!(shard.recoveries.len(), 1, "shard {at} keeps its tenure");
        assert_eq!(shard.blockers, Vec::<String>::new(), "shard {at}");
        assert_eq!(moves(report, at), 0, "shard {at}");
    }
}

/// The no-fault siblings: `small` and `tiny` under their reconciler settle with no receipt, create or flip.
#[test]
fn with_no_fault_the_reconciler_writes_no_receipt_and_calls_no_provider() {
    with_no_fault_the_reconciler_writes_no_receipt_and_calls_no_provider_on(1);
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn with_no_fault_the_reconciler_writes_no_receipt_and_calls_no_provider_on(root: u64) {
    for config in [Config::settle(root), Config::tiny_settle(root)] {
        let report = passing(&config);
        provisions_nothing(&report);
        assert_eq!(report.volumes, volumes::VolumeLog::default());
        assert_eq!(report.recon.blockers, []);
    }
}

/// s3's volume stalls and the control plane reports it impaired. The loop retains the volume and its status names
/// `VolumeImpaired` for the shard on every row from the impairment on, and no other blocker. H3's restart holds at its
/// device step, its host reports itself unhealthy, and H0, the named standby, takes the shard over by its own write and
/// holds at its device step too; each of the two hosts reports s3's entry in phase `Held` while it holds. The loop's
/// planner passes over the standby need of the shard while its volume reads impaired (ONE-STATE of
/// `failover::zone_loop::status`), so the shard moves once. After the stall clears, H0's restart finds H3's recorded
/// registration still holding and recovers the shard through its lineage arm: it serves warm with no standby
/// and carries `VolumeImpaired` while served, and the volume is retained once. Nothing is provisioned, and no other
/// shard moves. The test reads no device-hold guard count, because under `VolumeImpaired` the planner never reaches
/// the device-hold guard.
#[test]
fn an_impaired_volume_is_retained_through_one_takeover_that_holds_and_the_successor_s_restart() {
    an_impaired_volume_is_retained_through_one_takeover_that_holds_and_the_successor_s_restart_on(
        1,
    );
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn an_impaired_volume_is_retained_through_one_takeover_that_holds_and_the_successor_s_restart_on(
    root: u64,
) {
    let report = passing(&Config::impaired(root));
    provisions_nothing(&report);
    assert_eq!(report.volumes.stalled, [S3]);
    assert_eq!(report.volumes.retained, 1);
    assert_eq!(report.recon.designations, []);
    assert_eq!(carried(&report, S3), Some(Blocker::VolumeImpaired));
    let (_, held) = held_by_both(&report);
    // The scenario's second episode is the impairment.
    let impaired = report.hosts.fired[1].expect("the impairment fired");
    let runs = runs(&report, S3);
    assert!(
        matches!(runs[..], [(Blocker::VolumeImpaired, from, None)] if (impaired..=first_row_by(impaired)).contains(&from)),
        "{runs:?} after {impaired}"
    );
    assert_eq!(entered(&report, S3), [Blocker::VolumeImpaired]);
    assert_eq!(moves(&report, S3), 1);
    let last = history(&report, S3).last().unwrap();
    assert_eq!((last.owner.get(), last.standby), (H0, None));
    let attempts: Vec<_> = (report.hosts.takeovers.iter())
        .map(|attempt| (attempt.shard, attempt.host, attempt.refused.as_deref()))
        .collect();
    // The stalled volume delivers no completion, so the takeover's first Report after its compare-and-swap times out.
    let (taken, waited) = attempts.split_last().expect("H0's takeover");
    assert_eq!(*taken, (S3, H0, Some("FirstReport")));
    let marked = (report.recon.outcomes.iter())
        .find(|row| {
            let fenced = matches!(row.step, Step::ReleaseAttach { shard, host } if (shard.get(), host.get()) == (S3, H3));
            fenced && row.advanced()
        })
        .map(|row| row.round)
        .expect("the fence's mark of H3's entry");
    let rounds: Vec<u64> = (report.hosts.takeovers.iter())
        .map(|attempt| attempt.round)
        .collect();
    let (taken_at, waited_at) = rounds.split_last().expect("H0's takeover");
    assert!(
        !waited.is_empty()
            && waited
                .iter()
                .all(|attempt| *attempt == (S3, H0, Some("Stopped")))
            && waited_at.iter().all(|round| *round <= marked)
            && *taken_at > marked,
        "H0's periods end Stopped while its takeover's step 1 refuses Unfenced, until the fence's mark of H3's \
         entry at round {marked}: {attempts:?} at {rounds:?}"
    );
    let recovered = recovered_by_the_arm(&report);
    assert!(held < recovered && runs[0].1 < recovered, "{runs:?}");
    no_standby_while_held(&report, recovered);
    others_keep_serving(&report, &[S3]);
    assert_eq!(report.hosts.exempt, BTreeSet::from([S3]));
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
}

#[test]
fn an_impaired_volume_whose_stall_clears_early_restarts_warm_with_each_nomination_refused_stale() {
    an_impaired_volume_whose_stall_clears_early_restarts_warm_with_each_nomination_refused_stale_on(
        1,
    );
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn an_impaired_volume_whose_stall_clears_early_restarts_warm_with_each_nomination_refused_stale_on(
    root: u64,
) {
    let report = passing(&Config::impaired_brief(root));
    provisions_nothing(&report);
    assert_eq!(report.volumes.retained, 1);
    let periods = &report.hosts.takeovers;
    assert!(!periods.is_empty(), "H0 is nominated behind the hold");
    for period in periods {
        let refused = (period.shard, period.host, period.refused.as_deref());
        assert_eq!(refused, (S3, H0, Some("Stopped")));
        assert_eq!(period.commands, [""; 0]);
    }
    let rounds: Vec<u64> = periods.iter().map(|period| period.round).collect();
    let stale: Vec<u64> = (report.hosts.stale_refusals.iter())
        .map(|&(round, host, shard)| {
            assert_eq!((host, shard), (H0, S3));
            round
        })
        .collect();
    assert_eq!(stale, rounds, "each period is a `Stale` refusal");
    let versions = history(&report, S3);
    let last = versions.last().unwrap();
    let named = report.hosts.addressed_witnesses.iter();
    for &(_, host, _, target) in named.filter(|(.., shard, _)| *shard == S3) {
        assert_eq!((host, target.owner.get()), (H0, H3));
        assert_eq!(target.attempts + 1, last.attempts);
    }
    assert_eq!((report.takeovers, moves(&report, S3)), (0, 0));
    assert_eq!(
        (last.owner.get(), last.standby.map(Host::get)),
        (H3, Some(H0))
    );
    assert!(entered(&report, S3).contains(&Blocker::VolumeImpaired));
    assert_eq!(carried(&report, S3), None);
    let recoveries = &report.shards[FAULTED].recoveries;
    let last = recoveries.last().unwrap();
    assert_eq!(recoveries.len(), 2);
    assert_eq!((last.host.get(), last.sweep), (H3, Some((7, 7))));
    assert!(report.evidence.settled.iter().all(|settled| settled.served));
    others_keep_serving(&report, &[S3]);
}

#[test]
fn each_witness_of_the_two_branches_behind_a_hold_reads_missing_without_its_event() {
    let missing = |witness: &'static str| Verdict::Unrun(witness);
    let served = passing(&Config::impaired_brief(1));
    let unrefused = altered(&served, |r| r.hosts.stale_refusals.clear());
    assert_eq!(unrefused, missing(hosts::STALE_NOMINATIONS));
    let one_short = altered(&served, |r| {
        r.hosts.stale_refusals.pop();
    });
    assert_eq!(one_short, missing(hosts::STALE_NOMINATIONS));
    // Each refusal is credited from the period's own row. A row at the refused period's round that contradicts the
    // stale row, on another host or with a reservation command issued, reads the witness missing.
    let elsewhere = altered(&served, |r| r.hosts.takeovers[0].host = H5);
    assert_eq!(elsewhere, missing(hosts::STALE_NOMINATIONS));
    let commanded = altered(&served, |r| r.hosts.takeovers[0].commands.push("report"));
    assert_eq!(commanded, missing(hosts::STALE_NOMINATIONS));
    // The row names the nomination its period consumed, and the refusal stands on that nomination's target, the
    // record ahead of the restart's bump. A consumed nomination of another generation, which the list of
    // addresses holds as well, and a row that names no consumed nomination each read the witness missing.
    let regenerated = altered(&served, |r| {
        let consumed = r.hosts.takeovers[0].consumed.as_mut().unwrap();
        assert_eq!(r.hosts.addressed_witnesses[0], consumed.nomination);
        let generation = consumed.nomination.3.generation.get() + 1;
        let generation = crate::net::ownership::ShardGeneration::new(generation);
        consumed.nomination.3.generation = generation.unwrap();
        r.hosts.addressed_witnesses[0] = consumed.nomination;
    });
    assert_eq!(regenerated, missing(hosts::STALE_NOMINATIONS));
    let unconsumed = altered(&served, |r| r.hosts.takeovers[0].consumed = None);
    assert_eq!(unconsumed, missing(hosts::STALE_NOMINATIONS));
    let taken = passing(&Config::impaired_reread(1));
    let retry = taken.hosts.takeovers.len() - 1;
    let unnamed = altered(&taken, |r| r.hosts.addressed_witnesses.clear());
    assert_eq!(unnamed, missing(hosts::CURRENT_TAKEOVER));
    let refused = altered(&taken, |r| {
        r.hosts.takeovers[retry].refused = Some("Stopped".to_owned());
    });
    assert_eq!(refused, missing(hosts::CURRENT_TAKEOVER));
    // The witness adds one to no attempt count itself: it takes the bump's and the takeover's records from
    // `flip::bumped` and `flip::taken_over`, which refuse at `ATTEMPTS_MAX`. A report whose bump version carries
    // `u32::MAX` therefore reads the witness missing where a plain addition overflows. Three clauses miss on it:
    // the bump's edge, the takeover's version and the taking period's row, whose nomination names another target
    // and whose read is another record. So it isolates none. `kept_standby` and `recut` below alter the takeover's
    // version and miss by two clauses, that version and the row's write, which stands as the run wrote it.
    let exhausted = altered(&taken, |r| {
        let mut histories = r.evidence.histories.iter_mut();
        let (_, versions) = histories.find(|(of, _)| of.get() == S3).unwrap();
        let changed = (versions.windows(2)).position(|pair| pair[0].owner != pair[1].owner);
        versions[changed.unwrap()].attempts = u32::MAX;
    });
    assert_eq!(exhausted, missing(hosts::CURRENT_TAKEOVER));
    // The takeover's write clears the standby and keeps every member but the owner and the attempt count: a
    // takeover version that still names a standby, or that names another checkpoint cut, is not that write.
    let takeover_of = |versions: &[ShardRecord]| {
        let changed = (versions.windows(2)).position(|pair| pair[0].owner != pair[1].owner);
        changed.unwrap() + 1
    };
    let kept_standby = altered(&taken, |r| {
        let mut histories = r.evidence.histories.iter_mut();
        let (_, versions) = histories.find(|(of, _)| of.get() == S3).unwrap();
        let at = takeover_of(versions);
        versions[at].standby = Some(versions[at - 1].owner);
    });
    assert_eq!(kept_standby, missing(hosts::CURRENT_TAKEOVER));
    let recut = altered(&taken, |r| {
        let mut histories = r.evidence.histories.iter_mut();
        let (_, versions) = histories.find(|(of, _)| of.get() == S3).unwrap();
        let at = takeover_of(versions);
        versions[at].cut += 1;
    });
    assert_eq!(recut, missing(hosts::CURRENT_TAKEOVER));
    // The bump's write is `flip::bumped` of the version it read and nothing beside it: a bump version that
    // introduces a binding, which every later version carries, is not that write.
    let bound = altered(&taken, |r| {
        use crate::failover::records::{EXECUTION, Execution, TenureBinding};
        let instance = crate::failover::attachments::InstanceId::new("i-0123456789abcdef0");
        let binding = TenureBinding {
            instance: instance.expect("an instance ID"),
            execution: Execution::new([7; EXECUTION]),
        };
        let mut histories = r.evidence.histories.iter_mut();
        let (_, versions) = histories.find(|(of, _)| of.get() == S3).unwrap();
        let at = takeover_of(versions);
        let raised = (1..at)
            .rev()
            .find(|&v| versions[v - 1].attempts != versions[v].attempts);
        let bump = raised.expect("the bump's version");
        assert_eq!(versions[bump - 1].attempts + 1, versions[bump].attempts);
        for version in &mut versions[bump..] {
            version.binding = Some(binding);
        }
    });
    assert_eq!(bound, missing(hosts::CURRENT_TAKEOVER));
    // The held restart's bump and the takeover both stand inside the stall's window. A window that opens at the
    // takeover's version leaves the bump ahead of the stall, and one that opens behind the owner change leaves
    // the takeover ahead of it as well.
    for behind in [0, 1] {
        let outside = altered(&taken, |r| {
            let at = takeover_of(history(r, S3));
            r.volumes.stall_versions[0].1 = at + behind;
        });
        assert_eq!(
            outside,
            missing(hosts::CURRENT_TAKEOVER),
            "a window that opens {behind} behind the takeover's version"
        );
    }
    // The `hosts::SUPERSEDED_UNSERVED` witness requires a fenced rise for the successor.
    let unfenced = altered(&taken, |r| r.shards[FAULTED].fenced_rising.clear());
    assert_eq!(unfenced, missing(hosts::SUPERSEDED_UNSERVED));
    // `unswept` drops the taker's recovery, and `short` leaves the taker's sweep one object short of the retained
    // set. Each trips the clause that the taker's tenure swept the bumped record's volume whole, and the
    // superseded successor's witness reads missing.
    let unswept = altered(&taken, |r| r.shards[FAULTED].recoveries.truncate(1));
    assert_eq!(unswept, missing(hosts::SUPERSEDED_UNSERVED));
    let short = altered(&taken, |r| {
        let last = r.shards[FAULTED].recoveries.last_mut().unwrap();
        last.sweep = last.sweep.map(|(of, received)| (of, received - 1));
    });
    assert_eq!(short, missing(hosts::SUPERSEDED_UNSERVED));
    // A takeover version that names another volume is not the takeover's write, and the taker's sweep behind it is
    // not of the bumped record's volume: the takeover's witness reads missing, and the superseded successor's too.
    let mut moved = taken.clone();
    let other = moved.shards[FAULTED + 1].placement.volume;
    let mut histories = moved.evidence.histories.iter_mut();
    let (_, versions) = histories.find(|(of, _)| of.get() == S3).unwrap();
    let at = takeover_of(versions);
    versions[at].active = other;
    assert_eq!(hosts::expected(&moved), missing(hosts::CURRENT_TAKEOVER));
    let reached = hosts::situations(&moved);
    assert!(
        reached.contains(&(false, hosts::SUPERSEDED_UNSERVED)),
        "{reached:?}"
    );
    // Each wait must list its nomination in `addressed_witnesses`, sent no later than the round the wait ended in,
    // and a reservation command during a wait invalidates `CURRENT_TAKEOVER`. The fence must record an advanced
    // `ReleaseAttach` of H3, and the retry must send its nomination from the mark's round through the retry's
    // round, inclusive; the retry must read a record, and the store must acknowledge the retry's write.
    let late = altered(&taken, |r| {
        let behind = r.hosts.takeovers[retry].round + 1;
        for address in &mut r.hosts.addressed_witnesses {
            address.0 = behind;
        }
    });
    assert_eq!(late, missing(hosts::CURRENT_TAKEOVER));
    let late_wait = altered(&taken, |r| {
        let behind = r.hosts.takeovers[0].round + 1;
        let consumed = r.hosts.takeovers[0].consumed.as_mut().unwrap();
        let listed = (r.hosts.addressed_witnesses.iter_mut()).find(|a| **a == consumed.nomination);
        listed.expect("the wait's address").0 = behind;
        consumed.nomination.0 = behind;
    });
    assert_eq!(late_wait, missing(hosts::CURRENT_TAKEOVER));
    let late_row = altered(&taken, |r| {
        let behind = r.hosts.takeovers[retry].round + 1;
        r.hosts.takeovers[retry]
            .consumed
            .as_mut()
            .unwrap()
            .nomination
            .0 = behind;
    });
    assert_eq!(late_row, missing(hosts::CURRENT_TAKEOVER));
    let is_mark = |row: &super::reconcile::Stepped| {
        let released = matches!(row.step, Step::ReleaseAttach { shard, host } if (shard.get(), host.get()) == (S3, H3));
        row.advanced() && released
    };
    let mark = (taken.recon.outcomes.iter()).find(|row| is_mark(row));
    let mark = mark.expect("the fence's mark of H3's entry").round;
    let early = altered(&taken, |r| {
        r.hosts.takeovers[retry]
            .consumed
            .as_mut()
            .unwrap()
            .nomination
            .0 = mark - 1;
    });
    assert_eq!(early, missing(hosts::CURRENT_TAKEOVER));
    let unmarked = altered(&taken, |r| r.recon.outcomes.retain(|row| !is_mark(row)));
    assert_eq!(unmarked, missing(hosts::CURRENT_TAKEOVER));
    let commanded = altered(&taken, |r| r.hosts.takeovers[0].commands.push("report"));
    assert_eq!(commanded, missing(hosts::CURRENT_TAKEOVER));
    let unread = altered(&taken, |r| {
        r.hosts.takeovers[retry].consumed.as_mut().unwrap().read = None;
    });
    assert_eq!(unread, missing(hosts::CURRENT_TAKEOVER));
    let unacknowledged = altered(&taken, |r| {
        let consumed = r.hosts.takeovers[retry].consumed.as_mut().unwrap();
        consumed.wrote = consumed.wrote.map(|(record, _)| (record, false));
    });
    assert_eq!(unacknowledged, missing(hosts::CURRENT_TAKEOVER));
    // The shard names one active volume from the record the bump wrote through the version the takeover read: a
    // version at the bumped count between the two that names another volume, which the takeover's write then
    // keeps, misses both witnesses.
    let mut switched = taken.clone();
    let other = switched.shards[FAULTED + 1].placement.volume;
    let mut histories = switched.evidence.histories.iter_mut();
    let (_, versions) = histories.find(|(of, _)| of.get() == S3).unwrap();
    let at = takeover_of(versions);
    let between = ShardRecord {
        active: other,
        ..versions[at - 1]
    };
    versions.insert(at, between);
    for version in &mut versions[at + 1..] {
        version.active = other;
    }
    let reached = hosts::situations(&switched);
    for witness in [hosts::CURRENT_TAKEOVER, hosts::SUPERSEDED_UNSERVED] {
        assert!(
            reached.contains(&(false, witness)),
            "{witness}: {reached:?}"
        );
    }
    // The taker's whole sweep read as a first recovery, not one behind a crash, keeps the takeover's witnesses and
    // misses the warm restart's.
    let cold = altered(&taken, |r| {
        r.shards[FAULTED].recoveries.last_mut().unwrap().after_crash = false;
    });
    assert_eq!(cold, missing(hosts::WARM_AFTER_STALL));
    // The three facts of the warm restart are the taker's own recovery's: the boot recovery, read as one behind a
    // crash with the taker's whole sweep, does not stand in for a taker's recovery that is no restart.
    let borrowed = altered(&taken, |r| {
        let recoveries = &mut r.shards[FAULTED].recoveries;
        let whole = recoveries.last().unwrap().sweep;
        (recoveries[0].after_crash, recoveries[0].sweep) = (true, whole);
        recoveries.last_mut().unwrap().after_crash = false;
    });
    assert_eq!(borrowed, missing(hosts::WARM_AFTER_STALL));
    // The warm restart is the recovery of the taker's tenure on the taker's host: with that recovery read as no
    // restart, a later whole recovery of another tenure behind a crash does not stand in for it.
    let later = altered(&taken, |r| {
        let boot = r.shards[FAULTED].activated[0].0;
        let recoveries = &mut r.shards[FAULTED].recoveries;
        let taker = recoveries.last_mut().unwrap();
        taker.after_crash = false;
        let mut other = *taker;
        (other.tenure, other.after_crash) = (boot, true);
        recoveries.push(other);
    });
    assert_eq!(later, missing(hosts::WARM_AFTER_STALL));
    // The impairment's blocker is the stalled shard's own: with each `VolumeImpaired` blocker attributed to a
    // healthy neighbour, the impaired run and its two branches read the blocker's witness missing.
    let configs = [
        Config::impaired(1),
        Config::impaired_brief(1),
        Config::impaired_reread(1),
    ];
    for config in configs {
        let neighbour = altered(&passing(&config), |r| {
            for blocker in &mut r.recon.blockers {
                assert_eq!(blocker.1, S3);
                blocker.1 = S3 + 1;
            }
        });
        assert_eq!(neighbour, missing(hosts::IMPAIRED), "{:?}", config.scenario);
    }
    // With no stalled shard the situations that the guards hold to a stalled shard read missing:
    // `WARM_AFTER_STALL` and `STALE_NOMINATIONS` of the brief branch, `CURRENT_TAKEOVER`, `SUPERSEDED_UNSERVED` and
    // `WARM_AFTER_STALL` of the reread branch, and `RESTART_AFTER_STALL` of the impaired and the shared stall.
    let unstalled = |report: &Report| {
        let mut copy = report.clone();
        copy.volumes.stalled.clear();
        copy.volumes.stall_versions.clear();
        hosts::situations(&copy)
    };
    let brief = unstalled(&served);
    for witness in [hosts::WARM_AFTER_STALL, hosts::STALE_NOMINATIONS] {
        assert!(brief.contains(&(false, witness)), "{witness}: {brief:?}");
    }
    for config in [Config::impaired(1), Config::shared_stall(1)] {
        let restarted = unstalled(&passing(&config));
        assert!(
            restarted.contains(&(false, hosts::RESTART_AFTER_STALL)),
            "{restarted:?}"
        );
    }
    let reread = unstalled(&taken);
    for witness in [
        hosts::CURRENT_TAKEOVER,
        hosts::SUPERSEDED_UNSERVED,
        hosts::WARM_AFTER_STALL,
    ] {
        assert!(reread.contains(&(false, witness)), "{witness}: {reread:?}");
    }
}

#[test]
fn a_reread_behind_a_held_restart_s_bump_lets_the_standby_take_the_shard_over_once() {
    a_reread_behind_a_held_restart_s_bump_lets_the_standby_take_the_shard_over_once_on(1);
}

fn a_reread_behind_a_held_restart_s_bump_lets_the_standby_take_the_shard_over_once_on(root: u64) {
    use crate::failover::retire::Target;
    let report = passing(&Config::impaired_reread(root));
    provisions_nothing(&report);
    assert_eq!(report.volumes.retained, 1);
    assert_eq!(report.volumes.cold, [0u32; 0]);
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    assert_eq!(report.verdicts.retained, Verdict::Pass);
    let versions = history(&report, S3);
    let changed = (versions.windows(2)).position(|pair| pair[0].owner != pair[1].owner);
    let (bump, taken) = changed
        .map(|at| (&versions[at], &versions[at + 1]))
        .unwrap();
    assert_eq!((report.takeovers, moves(&report, S3)), (1, 1));
    assert_eq!(
        (bump.owner.get(), bump.standby.map(Host::get)),
        (H3, Some(H0))
    );
    assert_eq!((taken.owner.get(), taken.attempts), (H0, bump.attempts + 1));
    assert_eq!(taken.active, bump.active, "the takeover keeps the volume");
    let periods: Vec<_> = (report.hosts.takeovers.iter())
        .map(|period| (period.shard, period.host, period.refused.as_deref()))
        .collect();
    // The fence ends H3's entry for S3 at or after H0's first nomination, then detaches the entry and writes the
    // release mark. Through the mark's round, each H0 takeover period ends `Stopped` with an empty command list, and
    // H0's retry after the mark commits the takeover.
    let fenced = |of: &dyn Fn(&Step) -> bool| {
        (report.recon.outcomes.iter())
            .filter(|row| row.advanced() && of(&row.step))
            .map(|row| row.round)
            .next()
    };
    let ended = fenced(
        &|step| matches!(step, Step::End { shard, host } if (shard.get(), host.get()) == (S3, H3)),
    );
    let detached = fenced(
        &|step| matches!(step, Step::Detach { shard, host } if (shard.get(), host.get()) == (S3, H3)),
    );
    let marked = fenced(
        &|step| matches!(step, Step::ReleaseAttach { shard, host } if (shard.get(), host.get()) == (S3, H3)),
    );
    let nominated = (report.hosts.addressed_witnesses.iter())
        .find(|(.., shard, _)| *shard == S3)
        .map(|nomination| nomination.0);
    let (Some(nominated), Some(ended), Some(detached), Some(marked)) =
        (nominated, ended, detached, marked)
    else {
        panic!(
            "the fence's end, detach and mark of H3's entry behind H0's nomination: {nominated:?} {ended:?} \
             {detached:?} {marked:?}"
        );
    };
    assert!(nominated <= ended && ended < detached && detached < marked);
    let (taking, waits) = report.hosts.takeovers.split_last().expect("H0's takeover");
    assert_eq!(
        (taking.shard, taking.host, taking.refused.as_deref()),
        (S3, H0, None)
    );
    let rounds: Vec<u64> = report
        .hosts
        .takeovers
        .iter()
        .map(|period| period.round)
        .collect();
    assert!(
        !waits.is_empty()
            && waits.iter().all(|period| {
                (period.shard, period.host, period.refused.as_deref()) == (S3, H0, Some("Stopped"))
                    && period.commands.is_empty()
                    && period.round <= marked
            })
            && taking.round > marked,
        "{periods:?} at {rounds:?} around the mark at {marked}"
    );
    assert_eq!(report.hosts.stale_refusals, []);
    let named: Vec<_> = (report.hosts.addressed_witnesses.iter())
        .filter(|(.., shard, _)| *shard == S3)
        .map(|&(_, host, _, target)| (host, target))
        .collect();
    assert!(
        !named.is_empty() && named.iter().all(|&named| named == (H0, Target::of(bump))),
        "{named:?}"
    );
    let successor = owners::tenure_at(Target::of(bump));
    let served = owners::tenure_at(Target::of(taken));
    let row = &report.shards[FAULTED];
    let activated: Vec<_> = (row.activated.iter())
        .map(|&(tenure, host)| (tenure, host.get()))
        .collect();
    assert_eq!(activated[1..], [(successor, H3), (served, H0)]);
    // H0 takes S3 over after the fence ends the successor's bring-up.
    assert_eq!(row.fenced_rising, [successor]);
    assert!(report.hosts.deposed_unopened.is_empty());
    let swept: Vec<_> = (row.recoveries.iter())
        .map(|recovery| (recovery.tenure, recovery.host.get(), recovery.sweep))
        .collect();
    assert_eq!(swept[1..], [(served, H0, Some((7, 7)))]);
    assert!(report.evidence.settled.iter().all(|settled| settled.served));
    others_keep_serving(&report, &[S3]);
}

/// The volume log's record of the faults behind the volume-side blockers. An impairment's span opens at the round
/// its episode fired and closes at the round of its heal: for the brief impairment a round at least
/// [`hosts::IMPAIRED_ROUNDS`] later, within one tick of which the loop's rows stop naming `VolumeImpaired`, and
/// never for the impairment with no heal, whose span is in force when the run ends. An operator's release names
/// the shard whose hold it cleared: the correlated loss ends with s3 lost and cleared, and with the span of s4, the
/// volume impaired beside it, still open. On a fleet driven directly, a second impairment of a shard whose span is
/// open joins that span, the first heal closes it, a heal with no open span records nothing, an impairment after
/// the heal opens a second span, and another shard's impairment and heal open and close that shard's span alone.
#[test]
fn the_volume_log_closes_an_impairment_s_span_at_its_heal_and_names_the_shard_a_release_cleared() {
    let brief = passing(&Config::impaired_brief(1));
    let fired = brief.hosts.fired[1].expect("the impairment fired");
    let [(shard, from, Some(healed))] = brief.volumes.impaired[..] else {
        panic!("one healed span: {:?}", brief.volumes.impaired);
    };
    assert_eq!((shard, from), (S3, fired));
    assert!(
        healed >= fired + hosts::IMPAIRED_ROUNDS,
        "{fired} to {healed}"
    );
    // The loop's first row after the heal names no blocker, which ends the shard's one run of `VolumeImpaired`.
    let rows = runs(&brief, S3);
    let tick = super::reconcile::TICK_ROUNDS;
    assert!(
        matches!(rows[..], [(Blocker::VolumeImpaired, _, Some(to))] if (healed..healed + tick).contains(&to)),
        "{rows:?} after {healed}"
    );

    let standing = passing(&Config::impaired(1));
    let fired = standing.hosts.fired[1].expect("the impairment fired");
    assert_eq!(standing.volumes.impaired, [(S3, fired, None)]);

    let correlated = passing(&Config::correlated(1));
    let fired = correlated.hosts.fired[0].expect("the impairment fired");
    let volumes = &correlated.volumes;
    assert_eq!(volumes.impaired, [(S4, fired, None)]);
    assert_eq!((&volumes.lost, &volumes.cleared), (&vec![S3], &vec![S3]));

    let config = Config::impaired(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.host_start = 10;
    for (round, on) in [
        (12, false),
        (13, true),
        (15, true),
        (20, false),
        (22, false),
    ] {
        fleet.round = round;
        fleet.impair(FAULTED, on);
    }
    assert_eq!(fleet.volumes.impaired, [(S3, 3, Some(10))]);
    for (round, at) in [(30, FAULTED), (31, BESIDE)] {
        fleet.round = round;
        fleet.impair(at, true);
    }
    let spans = [(S3, 3, Some(10)), (S3, 20, None), (S4, 21, None)];
    assert_eq!(fleet.volumes.impaired, spans);
    fleet.round = 32;
    fleet.impair(FAULTED, false);
    let spans = [(S3, 3, Some(10)), (S3, 20, Some(22)), (S4, 21, None)];
    assert_eq!(fleet.volumes.impaired, spans);
}

/// The faulted shard's recoveries after a stall that outlasted one takeover: its seeded owner's, then the successor
/// H0's restart once the stall cleared, which served warm through the restart's lineage arm at a later `E` and
/// received every object of its sweep. Returns the round of that restart, counted as a designation's round is.
fn recovered_by_the_arm(report: &Report) -> u64 {
    let recoveries = &report.shards[FAULTED].recoveries;
    assert_eq!(recoveries.len(), 2, "{recoveries:?}");
    let (first, last) = (&recoveries[0], &recoveries[1]);
    assert_eq!((first.host.get(), last.host.get()), (H3, H0));
    assert!(last.tenure.a > first.tenure.a, "{recoveries:?}");
    assert!(
        last.sweep
            .is_some_and(|(of, served)| of > 0 && of == served),
        "the successor's sweep: {:?}",
        last.sweep
    );
    let arm = &report.volumes.arm;
    assert_eq!(arm.len(), 1, "{arm:?}");
    let (shard, host, round) = arm[0];
    assert_eq!((shard, host), (S3, H0));
    round
}

/// No standby is designated for the faulted shard before the successor's restart recovered it at round `recovered`,
/// so the guard held for the whole hold.
fn no_standby_while_held(report: &Report, recovered: u64) {
    let early: Vec<_> = (report.recon.designations.iter())
        .filter(|designation| designation.shard == S3 && designation.round < recovered)
        .collect();
    assert!(early.is_empty(), "{early:?}");
}

/// The latest round at which the status rows first name a blocker whose cause the loop reads from round `cause` on:
/// one tick after the later of `cause` and the end of the loop's warm-up. The warm-up lasts two report periods from
/// the loop's first tick, at the hosts' start, and its rows enter no run.
fn first_row_by(cause: u64) -> u64 {
    cause.max(2 * hosts::REPORT_ROUNDS) + super::reconcile::TICK_ROUNDS
}

/// `shard`'s runs of one blocker in the loop's status rows: the blocker, the round of its first row and the round of
/// the first row that named another or none.
fn runs(report: &Report, shard: u32) -> Vec<(Blocker, u64, Option<u64>)> {
    (report.recon.runs.iter())
        .filter(|(of, ..)| *of == shard)
        .map(|(_, blocker, from, to)| (*blocker, *from, *to))
        .collect()
}

/// The round of the takeover fence's mark of `host` on `shard`: the first `ReleaseAttach` of that host that advanced.
fn marked(report: &Report, shard: u32, host: u64) -> Option<u64> {
    use crate::failover::zone_loop::actuate::Verdict as Stepped;
    (report.recon.outcomes.iter())
        .find(|outcome| {
            outcome.verdict == Stepped::Advance
                && matches!(outcome.step, Step::ReleaseAttach { shard: of, host: by }
                    if of.get() == shard && by.get() == host)
        })
        .map(|outcome| outcome.round)
}

/// The faulted shard's two holds as the hosts report them: each of H3, the first owner, and H0, its successor, begins
/// to carry s3's entry in phase `Held` (the harness's `volumes::Held`) once, H3 in a report sealed no later than H0's.
/// Returns the sealing rounds of H3's and H0's first `Held` reports.
fn held_by_both(report: &Report) -> (u64, u64) {
    let held: Vec<_> = (report.hosts.held.iter())
        .filter(|(.., shard)| *shard == S3)
        .collect();
    assert_eq!(held.len(), 2, "{held:?}");
    let began = |host: u64| {
        let at = held.iter().find(|(_, of, _)| *of == host);
        at.map(|(round, ..)| *round).expect("the host's held entry")
    };
    let (first, successor) = (began(H3), began(H0));
    assert!(first <= successor, "{held:?}");
    (first, successor)
}

/// After the stall clears, H0's restart finds H3's recorded registration still holding and recovers the shard through
/// its lineage arm: the shard ends served with a standby enrolled again and carries no blocker.
#[test]
fn a_stall_the_control_plane_reports_healthy_moves_the_shard_once_holds_and_recovers_by_the_successor_s_restart()
 {
    a_stall_the_control_plane_reports_healthy_moves_the_shard_once_holds_and_recovers_on(1);
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn a_stall_the_control_plane_reports_healthy_moves_the_shard_once_holds_and_recovers_on(root: u64) {
    let report = passing(&Config::stall(root));
    provisions_nothing(&report);
    // The declared hold: H3's Held status makes its agent declare itself unhealthy, so s3 alone is exempt.
    assert_eq!(report.hosts.exempt, BTreeSet::from([S3]));
    assert_eq!(report.volumes.retained, 0);
    assert_eq!(
        moves(&report, S3),
        1,
        "a stall the control plane reports healthy: H3 holds, H0 takes s3 over once behind the takeover fence's \
         mark of H3 and holds at its own device step, each host reports s3's entry Held while it holds, and no \
         standby is enrolled for H0 while it holds"
    );
    let (first, held) = held_by_both(&report);
    let hold = Blocker::DeviceFailureHold;
    assert_eq!(entered(&report, S3), [hold]);
    assert_eq!(carried(&report, S3), None);
    let recovered = recovered_by_the_arm(&report);
    assert!(held < recovered);
    assert!(report.volumes.guarded >= 1);
    no_standby_while_held(&report, recovered);
    // H0's recovery slot as its sealed reports read it, by sealing round.
    let slot: Vec<(u64, Gauge)> = (report.hosts.headrooms.iter())
        .filter(|(_, host, _)| *host == H0)
        .map(|(round, _, gauges)| (*round, gauges[2]))
        .collect();
    let (busy, free) = (Gauge::known(1, 1), Gauge::known(0, 1));
    let freed = slot
        .iter()
        .find(|(round, gauge)| *round >= recovered && *gauge == free);
    let (freed, _) = *freed.expect("a report of H0 sealed after its recovery");
    let runs = runs(&report, S3);
    assert!(
        matches!(runs[..], [(Blocker::DeviceFailureHold, from, Some(to))] if (held..=first_row_by(held)).contains(&from) && from < recovered && recovered < to + hosts::REPORT_ROUNDS && to <= freed),
        "the status names DeviceFailureHold in one run from the successor's hold into the report period in which it \
         recovers: the takeover fence ends H3's attach at H0's nomination, and H0's takeover commits and holds behind \
         the fence's mark: {runs:?} after H3's hold at {first} and H0's at {held}, recovered {recovered}, freed {freed}"
    );
    let mark = marked(&report, S3, H3).expect("the fence's mark of H3");
    assert!(
        first < mark && mark < held,
        "the fence's mark of H3 at {mark} stands between H3's hold at {first} and H0's at {held}"
    );
    let volume = report.shards[FAULTED].placement.volume;
    let versions = oracles::versions_of(&report.evidence.volume_histories, volume);
    let (_, last) = versions.last().expect("s3's volume record");
    let ended = (last.latest_entry(crate::failover::sim::host(H3)))
        .is_some_and(|(_, event)| event.kind == crate::failover::records::EventKind::Ended);
    let pinned = (last.ended_pairs()).any(|recorded| recorded.host.get() == H3);
    assert!(
        !ended && !pinned,
        "the run ends once the reclaim of H3's ended entry completed: H0 served after its restart, dropped H3's \
         pair, and the settle phase waited for that reclaim"
    );
    let settled = &report.evidence.settled[FAULTED];
    assert!(settled.served && settled.blocker.is_none(), "{settled:?}");
    let last = history(&report, S3).last().unwrap();
    assert_eq!(last.owner.get(), H0);
    assert!(
        last.standby.is_some(),
        "the recovered shard has a standby enrolled again"
    );
    others_keep_serving(&report, &[S3]);
    // s3's former owner H3 holds its recovery of s3 to the end, so its last sealed report reads the recovery slot
    // held. Its successor H0 reads it held in a report sealed while it holds and free in its last report, after it
    // recovered through the arm.
    let last = report.hosts.sealed(H3).last().map(|gauges| gauges[2]);
    assert_eq!(last, Some(busy), "host {H3}");
    let holding =
        (slot.iter()).any(|(round, gauge)| (held..recovered).contains(round) && *gauge == busy);
    assert!(holding, "host {H0}: {slot:?}");
    assert_eq!(
        slot.last().map(|(_, gauge)| *gauge),
        Some(free),
        "host {H0}"
    );
}

#[test]
fn control_a_reconciler_that_enrolls_a_standby_for_the_held_successor_moves_a_stalled_shard_twice()
{
    let rule = "a shard on a stalled volume changed hands more than once";
    control_a_reconciler_that_enrolls_a_standby_for_the_held_successor_moves_a_stalled_shard_twice_on(
        1, rule,
    );
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn control_a_reconciler_that_enrolls_a_standby_for_the_held_successor_moves_a_stalled_shard_twice_on(
    root: u64,
    rule: &'static str,
) {
    assert_eq!(moves(&passing(&Config::stall(root)), S3), 1);
    let config = Config::stall(root).hostile(Plant::EnrollBack, FAULTED as u32);
    let report = run(&config).expect("a run inside the limits");
    assert!(report.planted);
    let named: Vec<_> = (report.recon.designations.iter())
        .filter(|d| d.shard == S3)
        .map(|d| (d.host, d.round))
        .collect();
    assert!(
        named.iter().all(|&(host, _)| host != H3),
        "the takeover fence's designation hold keeps the deposed H3 out of designation while its entry stays \
         ended: {named:?}"
    );
    let held = (report.hosts.held.iter()).filter(|(.., shard)| *shard == S3);
    let successor = held
        .map(|&(round, host, _)| (round, host))
        .find(|&(_, host)| host == H0)
        .map(|(round, _)| round);
    let successor = successor.expect("H0's hold of s3");
    assert!(
        named.first().is_some_and(|&(_, round)| round > successor),
        "control: a reconciler that keeps the Standby need of the held successor enrolls a standby for H0 \
         while it holds, H0's host reads unhealthy on its hold, and the shard moves again: {named:?} after H0's \
         hold at {successor}"
    );
    assert!(moves(&report, S3) >= 2);
    assert_eq!(hosts::expected(&report).rule(), Some(rule));
    assert_eq!(report.evidence.volumes.flips, 0);
}

/// A stall on a host that owns other shards: s0's volume stalls while the control plane reports it healthy, and H0
/// also owns s1 and s2. H0's restart of s0 runs the production `host::recover` over a device that completes no
/// reservation command and holds when its first Report times out, so H0's agent reports its host unhealthy and the
/// host-wide health bit falls for every shard H0 serves: the untouched-shard rule exempts s0, s1 and s2, two shards
/// beside the faulted one, and the named standbys H3 and H5 take s1 and s2 over warm by their own writes, once each.
/// s0 moves once, to H3, whose takeover holds at its first Report too; H0 and then H3 report s0's entry `Held`, the
/// status names `DeviceFailureHold` in one run from the first hold to the successor's restart (ONE-STATE), no standby
/// is designated for s0 while it holds, and once the stall clears H3's restart recovers s0 through the lineage arm
/// and serves its retained set with a standby the loop enrolled. Nothing is provisioned, no GET is offered to s0
/// while it has no tenure, and the shards of H2, H3 and H4 keep their boot tenures.
#[test]
fn a_stall_on_a_host_that_owns_other_shards_exempts_them_and_moves_each_of_its_shards_once() {
    a_stall_on_a_host_that_owns_other_shards_exempts_them_and_moves_each_of_its_shards_once_on(1);
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn a_stall_on_a_host_that_owns_other_shards_exempts_them_and_moves_each_of_its_shards_once_on(
    root: u64,
) {
    const S0: u32 = hosts::SHARED as u32 + 1;
    let report = passing(&Config::shared_stall(root));
    provisions_nothing(&report);
    assert_eq!(report.volumes.stalled, [S0]);
    assert_eq!(report.volumes.retained, 0);
    assert_eq!(report.hosts.exempt, BTreeSet::from([S0, S0 + 1, S0 + 2]));
    let (waits, attempts): (Vec<_>, Vec<_>) = (report.hosts.takeovers.iter())
        .partition(|attempt| attempt.refused.as_deref() == Some("Stopped"));
    let tried: Vec<_> = (attempts.iter())
        .map(|attempt| (attempt.shard, attempt.host, attempt.refused.as_deref()))
        .collect();
    assert_eq!(
        tried,
        [
            (S0, H3, Some("FirstReport")),
            (S0 + 1, H3, None),
            (S0 + 2, H5, None)
        ]
    );
    for attempt in &attempts {
        let (shard, round) = (attempt.shard, attempt.round);
        let mark = marked(&report, shard, H0).expect("the fence's mark of H0");
        let stopped = waits.iter().filter(|wait| wait.shard == shard);
        assert!(
            mark < round
                && stopped
                    .clone()
                    .all(|wait| wait.host == attempt.host && wait.round < round),
            "shard {shard}: the standby's periods that end Stopped while the takeover fence waits for its mark of \
             H0, at {mark}, end ahead of the takeover at {round}"
        );
    }
    assert_eq!(
        waits.len(),
        (waits.iter()).filter(|wait| wait.shard <= S0 + 2).count(),
        "every Stopped period is a standby's of one of H0's three shards"
    );
    // The restart over the stalled device and the successor's takeover each refuse at their first Report.
    let faulted = &report.shards[hosts::SHARED];
    assert_eq!(faulted.blockers, ["FirstReport", "FirstReport"]);
    assert!(faulted.requested.is_empty(), "{:?}", faulted.requested);
    for (shard, successor) in [(S0, H3), (S0 + 1, H3), (S0 + 2, H5)] {
        assert_eq!(moves(&report, shard), 1, "shard {shard}");
        let last = history(&report, shard).last().unwrap();
        assert_eq!(last.owner.get(), successor, "shard {shard}");
        assert!(
            last.standby.is_some_and(|standby| standby != last.owner),
            "shard {shard}: {last:?}"
        );
        let recoveries = &report.shards[shard as usize - 1].recoveries;
        let (first, recovered) = (&recoveries[0], recoveries.last().unwrap());
        assert_eq!(recoveries.len(), 2, "shard {shard}: {recoveries:?}");
        assert_eq!((first.host.get(), recovered.host.get()), (H0, successor));
        assert!(recovered.tenure.a > first.tenure.a, "shard {shard}");
        assert!(
            recovered
                .sweep
                .is_some_and(|(of, served)| of > 0 && of == served),
            "shard {shard}: {:?}",
            recovered.sweep
        );
    }
    let held: Vec<(u64, u32)> = (report.hosts.held.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect();
    assert_eq!(held, [(H0, S0), (H3, S0)]);
    let runs: Vec<_> = (report.recon.runs.iter())
        .filter(|(of, ..)| *of == S0)
        .map(|(_, blocker, from, to)| (*blocker, *from, *to))
        .collect();
    let [(Blocker::DeviceFailureHold, from, Some(to))] = runs[..] else {
        panic!("{runs:?}");
    };
    let arm = &report.volumes.arm;
    assert!(
        matches!(arm[..], [(S0, H3, recovered)] if from < recovered && recovered < to + hosts::REPORT_ROUNDS),
        "{arm:?} {runs:?}"
    );
    let early = (report.recon.designations.iter())
        .any(|designation| designation.shard == S0 && designation.round < to);
    assert!(!early, "{:?}", report.recon.designations);
    others_keep_serving(&report, &[S0, S0 + 1, S0 + 2]);
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
}

/// Control: under the same stall, one more read of s4's shard record (on H2, a host whose health bit stays true)
/// through its duties' store while the stall is open fails the untouched-shard rule by its reads rule, so the
/// exemption of H0's three shards leaves the rule judging every other host's shards; the unplanted sibling passes.
#[test]
fn control_an_extra_read_beside_a_stall_on_a_host_that_owns_other_shards_fails_the_untouched_rule()
{
    let reads = "an untouched shard's reads were other than one volume-record and one shard-record read a view period";
    let config = Config::shared_stall(1).hostile(Plant::ExtraRead, BESIDE as u32);
    let report = run(&config).expect("a run inside the limits");
    assert!(report.planted);
    assert!(!report.hosts.exempt.contains(&(BESIDE as u32 + 1)));
    assert_eq!(
        report.verdicts.untouched.rule(),
        Some(reads),
        "{}",
        report.summary()
    );
}

fn receipt(report: &Report, shard: u32) -> Receipt {
    report.evidence.receipts[shard as usize - 1]
        .clone()
        .expect("the shard's receipt")
}

/// The lost shard's generation rose by one onto the one volume the provider made, its receipt records that volume,
/// its owner activated at `E = 1` by the fresh path, attached cold and counts no retained object, the flip's version
/// of the record names no checkpoint and the last names one that tenure's duties published, and no other shard
/// changed its generation or its volume or holds a receipt.
fn replaced_once(report: &Report, shard: u32, stranded: &[VolumeId]) {
    let volumes = &report.volumes;
    assert_eq!(volumes.stranded, stranded, "the stranded volumes");
    assert_eq!(volumes.lost, [shard]);
    assert!(volumes.made == 1 && volumes.flipped <= 1);
    assert_eq!(report.evidence.replaced, [(1, 1)]);
    assert_eq!(report.evidence.volumes, Volumes::default());
    let versions = history(report, shard);
    let (first, last) = (versions[0], *versions.last().unwrap());
    assert_eq!(last.generation.get(), first.generation.get() + 1);
    assert_ne!(last.active, first.active);
    let tenure = crate::oracle::Tenure {
        g: last.generation.get(),
        a: 2,
    };
    let flipped = versions.iter().find(|v| v.generation == last.generation);
    assert_eq!(flipped.map(|v| v.checkpoint), Some(None));
    let published = last.checkpoint.map(|named| tenure_of(named.session));
    assert_eq!((last.spare, published), (None, Some(tenure)));
    let receipt = receipt(report, shard);
    assert_eq!(receipt.phase, Phase::Created(last.active));
    assert_eq!((receipt.attempt, receipt.held), (1, false));
    assert_eq!(volumes.created, [(shard, last.active.as_str().to_owned())]);
    assert_eq!(volumes.provided, [(receipt.token(), last.active)]);
    assert_eq!(volumes.cold, [shard]);
    let cold = report.shards[shard as usize - 1].recoveries.last().unwrap();
    assert_eq!((cold.tenure, cold.sweep), (tenure, Some((0, 0))));
    assert_eq!(cold.host, last.owner);
    for (other, versions) in &report.evidence.histories {
        if other.get() != shard {
            let kept = versions.iter().all(|record| {
                (record.generation, record.active) == (versions[0].generation, versions[0].active)
            });
            assert!(kept, "shard {}", other.get());
            let receipt = &report.evidence.receipts[other.get() as usize - 1];
            assert_eq!(*receipt, None, "shard {}", other.get());
        }
    }
    let settled = &report.evidence.settled[shard as usize - 1];
    assert!(settled.served, "the replaced shard serves with a standby");
}

/// s3's volume is lost alone: the first listing in state `error` retains it, the second confirms the loss, and the
/// reconciler runs the receipt to one create, records the attach, names the spare and flips, the owner activates by
/// `Fresh::run` and serves cold, and the reconciler then enrolls a standby on the replacement.
#[test]
fn a_volume_lost_alone_is_replaced_once_at_the_next_generation_and_starts_cold() {
    a_volume_lost_alone_is_replaced_once_at_the_next_generation_and_starts_cold_on(1);
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn a_volume_lost_alone_is_replaced_once_at_the_next_generation_and_starts_cold_on(root: u64) {
    let report = passing(&Config::lost_alone(root));
    replaced_once(&report, S3, &[]);
    assert_eq!(report.volumes.calls, 1);
    assert_eq!((report.volumes.latched, report.volumes.released), (0, 0));
    // One listing in state `error` is short of the loss count: the first survey retains the volume as impaired,
    // and the receipt starts only once a second listing confirms the loss.
    assert_eq!(report.volumes.retained, 1);
    let entered = entered(&report, S3);
    assert!(entered.contains(&Blocker::VolumeImpaired), "{entered:?}");
    others_keep_serving(&report, &[S3]);
}

const UNWRITTEN: u64 = 0xF1EE_7B10_5EED_0004;

fn a_seeded_replacement_reports_as_a_zeroed_one() {
    let config = Config::lost_alone(1);
    let shared = passing(&config);
    replaced_once(&shared, S3, &[]);
    assert_eq!(shared.volumes.cold, [S3], "the replacement starts cold");
    let zeroed = run(&config);
    assert_eq!(
        zeroed.as_ref().ok(),
        Some(&shared),
        "a second run over a zeroed replacement"
    );
    let seeded = {
        let _seeded = super::volumes::Seeded::hold(UNWRITTEN);
        run(&config)
    };
    assert_eq!(
        seeded.as_ref().ok(),
        Some(&shared),
        "seed {UNWRITTEN:#x}: a replacement volume of seeded bytes attaches cold and formats as a zeroed one does (Plant::MagicAlone fails here)"
    );
}

#[test]
fn a_replacement_volume_of_seeded_bytes_attaches_cold_and_formats_as_a_zeroed_one_does() {
    let media = crate::storage::volume_fixture::seeded_media(UNWRITTEN);
    let prefix = crate::storage::warm_sim::PREFIX as usize * crate::storage::IO_UNIT;
    for block in media.borrow()[..prefix].chunks(crate::storage::IO_UNIT) {
        assert!(
            block.iter().any(|&byte| byte != 0),
            "seed {UNWRITTEN:#x}: each block of the metadata prefix holds nonzero bytes"
        );
    }
    a_seeded_replacement_reports_as_a_zeroed_one();
    let failed = crate::storage::unwritten_armed(a_seeded_replacement_reports_as_a_zeroed_one);
    assert!(
        failed.contains(
            "a replacement volume of seeded bytes attaches cold and formats as a zeroed one does (Plant::MagicAlone fails here)"
        ),
        "{failed}"
    );
}

/// s3's volume is lost while s4's is impaired: the receipt latches held, the loop's replacement step waits `Held` and
/// the shard carries `CorrelatedHold` with no provider call, until the operator's release; the replacement then runs
/// as for a lone loss. s4 keeps serving under `VolumeImpaired`.
#[test]
fn a_loss_beside_an_impaired_volume_holds_until_the_operator_release() {
    a_loss_beside_an_impaired_volume_holds_until_the_operator_release_on(1);
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn a_loss_beside_an_impaired_volume_holds_until_the_operator_release_on(root: u64) {
    let report = passing(&Config::correlated(root));
    assert_eq!(
        (report.volumes.latched, report.volumes.latched_at_create),
        (1, 0),
        "the decide call latched the hold"
    );
    held_until_the_release(&report);
}

/// The hold of s3's replacement refused its create step `Held` with no provider call until the operator's one
/// release, the replacement then ran as for a lone loss, and s4 kept serving under `VolumeImpaired`.
fn held_until_the_release(report: &Report) {
    let volumes = &report.volumes;
    assert_eq!(volumes.released, 1);
    assert_eq!(volumes.calls_at_release, Some(0));
    assert!(entered(report, S3).contains(&Blocker::CorrelatedHold));
    let refused = report.recon.refusals.iter();
    assert!(
        refused.into_iter().any(|(_, shard, of)| *shard == S3
            && matches!(of, Refused::Status(_, Blocker::CorrelatedHold)))
    );
    replaced_once(report, S3, &[]);
    assert_eq!(volumes.calls, 1);
    assert!(receipt(report, S3).released);
    assert_eq!(carried(report, S4), Some(Blocker::VolumeImpaired));
    assert_eq!(report.shards[BESIDE].recoveries.len(), 1);
    others_keep_serving(report, &[S3]);
}

/// s3's volume is lost with every other volume healthy, so `Reconciler::replacement` starts an unheld receipt. The
/// control plane then reports s4's volume impaired before the create step runs. The loop's replacement step latches
/// the receipt held before its create and then waits `Held`, with no provider call, and the shard carries
/// `CorrelatedHold` until the operator's release; the replacement then runs as for a lone loss. The run has its own identity and replays to an equal
/// report.
#[test]
fn a_volume_that_turns_impaired_after_the_receipt_holds_the_create_until_the_operator_release() {
    a_volume_that_turns_impaired_after_the_receipt_holds_the_create_until_the_operator_release_on(
        1,
    );
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn a_volume_that_turns_impaired_after_the_receipt_holds_the_create_until_the_operator_release_on(
    root: u64,
) {
    let config = Config::correlated_late(root);
    let report = passing(&config);
    assert_eq!(
        (report.volumes.latched, report.volumes.latched_at_create),
        (0, 1),
        "the create step latched the hold"
    );
    held_until_the_release(&report);
    assert_ne!(config.identity(), Config::correlated(root).identity());
    if root == 1 {
        assert_eq!(replay(&config, &report.recording()), Ok(report));
    }
}

/// What a cell's step leaves at its crash. The step commits the writes that precede the cell's write: the issue
/// write before the volume-record create, both before the created-volume write, and the spare record's rewrite before
/// the flip. It commits the cell's own write unless the cell names it lost, and the loop dies right after that write,
/// so a crash at the issue write precedes the provider's call. The receipt reads issued at every crash that follows
/// a provider call, and it records the volume once the created-volume write committed.
fn crash_point(cell: ReplaceCell, created: VolumeId) -> CrashPoint {
    use reconcile::Ending;
    let lost = cell.ending == Ending::Lost;
    let written = |after: Phase, before: Option<Phase>| if lost { before } else { Some(after) };
    let (before, calls, receipt) = match cell.boundary {
        Boundary::Replacement => (0, 0, written(Phase::Open, None)),
        Boundary::CreateOpen => (0, 0, written(Phase::Issued, Some(Phase::Open))),
        Boundary::CreateIssued => (1, 1, Some(Phase::Issued)),
        Boundary::CreateCreated => {
            let receipt = written(Phase::Created(created), Some(Phase::Issued));
            (2, 1, receipt)
        }
        Boundary::RecordAttach | Boundary::AddSpare => (0, 1, Some(Phase::Created(created))),
        Boundary::Flip => (1, 1, Some(Phase::Created(created))),
    };
    CrashPoint {
        commits: before + usize::from(!lost),
        calls,
        receipt,
    }
}

/// One cell of the replacement crash table on `tiny`: the reconciler crashed once in the cell's step, after the
/// commits and provider calls the cell names, and restarted once, the restarted reconciler converged on one volume
/// for the receipt and one flip, fleet oracles F1 and F4 pass, and the run replays to an equal report. A crash after
/// the flip's write landed, acknowledged or with its reply unknown, strands the displaced volume: its record reads
/// `Active` to the end of the run and no shard record names it. The operator clears that state with two acts,
/// `Reconciler::retire(shard, displaced)` for the stranded volume and then `Reconciler::release_hold` for the receipt
/// the next loss in the zone latches; the zone status counts such volumes (`ZoneStatus::unnamed`), which the alarm
/// catalog's `volume-unnamed` row reads, and this test reads the store's records instead. Every other cell strands no
/// volume.
fn replace_cell_converges(cell: ReplaceCell) -> String {
    let name = cell.name();
    let config = Config::replace(1, cell);
    let report = passing(&config);
    assert_eq!(report.volumes.crashed, std::slice::from_ref(&name));
    assert_eq!(report.recon.restarts, 1, "{name}");
    let displaced = history(&report, 1).first().unwrap().active;
    let stranded: &[_] = if cell.strands() { &[displaced] } else { &[] };
    replaced_once(&report, 1, stranded);
    let created = history(&report, 1).last().unwrap().active;
    let point = crash_point(cell, created);
    assert_eq!(report.volumes.crash_points, [point], "{name}");
    // A crash after the provider's call with no committed created-volume write repeats the create under the
    // receipt's token, which the provider answers with the volume it made.
    let recorded = matches!(point.receipt, Some(Phase::Created(_)));
    let calls = 1 + usize::from(point.calls == 1 && !recorded);
    assert_eq!(report.volumes.calls, calls, "{name}");
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{name}");
    assert_eq!(report.verdicts.census, Some(Verdict::Pass), "{name}");
    assert_eq!(replay(&config, &report.recording()), Ok(report), "{name}");
    name
}

/// Runs the crash cells of `boundaries`: every ending of each when `every` is set, and otherwise one ending of each,
/// the ending turning with the boundary's place in the table so the fast cells reach all three endings. Returns the
/// name of each cell it ran.
fn replace_cells_converge(boundaries: &[Boundary], every: bool) -> Vec<String> {
    let fast = |cell: &ReplaceCell| {
        let code = usize::from(cell.code());
        code % 3 == (code / 3) % 3
    };
    let cells: Vec<String> = (ReplaceCell::all().into_iter())
        .filter(|cell| boundaries.contains(&cell.boundary) && (every || fast(cell)))
        .map(replace_cell_converges)
        .collect();
    let distinct = cells.iter().collect::<BTreeSet<_>>().len();
    let endings = if every { 3 } else { 1 };
    assert_eq!(distinct, boundaries.len() * endings, "{cells:?}");
    cells
}

#[test]
fn one_crash_cell_of_each_boundary_at_the_receipt_and_its_issue_is_reached_and_converges() {
    replace_cells_converge(&[Boundary::Replacement, Boundary::CreateOpen], false);
}

#[test]
fn one_crash_cell_of_each_boundary_at_the_created_volume_is_reached_and_converges() {
    replace_cells_converge(&[Boundary::CreateIssued, Boundary::CreateCreated], false);
}

#[test]
fn one_crash_cell_of_each_boundary_at_the_attach_record_the_spare_and_the_flip_is_reached_and_converges()
 {
    replace_cells_converge(
        &[Boundary::RecordAttach, Boundary::AddSpare, Boundary::Flip],
        false,
    );
}

/// A crash after an unknown create write repeats the create under the receipt's one token, which the provider
/// answers with the volume it made. A receipt whose committed write records the volume calls no provider again.
#[test]
fn a_restarted_reconciler_repeats_the_receipts_token_and_gets_its_one_volume() {
    for boundary in [Boundary::CreateIssued, Boundary::CreateCreated] {
        for ending in [reconcile::Ending::Committed, reconcile::Ending::Lost] {
            let report = passing(&Config::replace(1, ReplaceCell { boundary, ending }));
            let volumes = &report.volumes;
            let recorded =
                (boundary, ending) == (Boundary::CreateCreated, reconcile::Ending::Committed);
            let calls = if recorded { 1 } else { 2 };
            assert_eq!(
                (volumes.calls, volumes.made),
                (calls, 1),
                "{boundary:?} {ending:?}"
            );
        }
    }
}

#[test]
fn the_replacement_crash_table_has_21_cells_with_distinct_codes_names_and_identities() {
    let cells = ReplaceCell::all();
    let codes: BTreeSet<u8> = cells.iter().map(|cell| cell.code()).collect();
    let names: BTreeSet<String> = cells.iter().map(|cell| cell.name()).collect();
    let identities: BTreeSet<String> = (cells.iter())
        .map(|cell| Config::replace(1, *cell).identity())
        .collect();
    assert_eq!(
        (cells.len(), codes.len(), names.len(), identities.len()),
        (21, 21, 21, 21)
    );
    assert_eq!(cells[4].name(), "replace-createopen-committed");
}

/// Control: in the host-loss case with the reconciler running, the plant makes the reconciler read s0's volume lost
/// once H0, its host, is lost, and leaves the shard's record alone otherwise. The production replacement acts on
/// that verdict: it writes s0's receipt, makes one volume with one provider create call and flips s0 to it at the
/// next generation, and fleet oracle F2 fails by its host-loss rule. The unplanted sibling passes F2 with host
/// losses counted.
#[test]
fn control_a_host_loss_reported_as_volume_loss_fails_host_loss_keeps_volume() {
    let rule = "a host loss changed a shard's generation or provisioned a volume";
    control_a_host_loss_reported_as_volume_loss_fails_host_loss_keeps_volume_on(1, rule);
}

/// The checks of the test above on one root; the scheduled case runs root 2.
fn control_a_host_loss_reported_as_volume_loss_fails_host_loss_keeps_volume_on(
    root: u64,
    rule: &'static str,
) {
    let sibling = passing(&Config::reenroll(root));
    assert_eq!(sibling.verdicts.keeps_volume, Verdict::Pass);
    assert!(sibling.hosts.host_losses >= 1);
    let report = run(&Config::reenroll(root).hostile(Plant::LossEvidence, 0))
        .expect("a run inside the limits");
    assert!(report.planted);
    assert!(report.hosts.host_losses >= 1);
    assert!(
        report.volumes.lost.is_empty(),
        "the injector lost no volume"
    );
    let volumes = &report.volumes;
    assert_eq!((volumes.calls, volumes.made, volumes.flipped), (1, 1, 1));
    let created: Vec<u32> = volumes.created.iter().map(|(shard, _)| *shard).collect();
    assert_eq!(created, [1]);
    let receipts = &report.evidence.receipts;
    let receipt = receipts[0]
        .as_ref()
        .expect("a replacement receipt for shard 1");
    assert_eq!(receipt.request.shard.get(), 1);
    assert!(matches!(receipt.phase, Phase::Created(_)), "{receipt:?}");
    assert!(receipts[1..].iter().all(Option::is_none), "{receipts:?}");
    let generations = history(&report, 1)
        .iter()
        .map(|record| record.generation.get());
    assert_eq!(
        generations.max(),
        Some(history(&report, 1)[0].generation.get() + 1)
    );
    let failed = Verdict::Fail(rule, "shard 1".to_owned());
    assert_eq!(report.verdicts.keeps_volume, failed);
    assert_eq!(report.credit(), failed);
    // LOSS-NEEDS-EVIDENCE on the provider double itself: the sibling's loop called no create, and the planted loop's
    // one call fails the host-loss provider rule.
    assert_eq!(sibling.volumes.calls, 0);
    let provisioned = Verdict::Fail(hosts::PROVISIONED, "1 create calls".to_owned());
    assert_eq!(hosts::expected(&report), provisioned);
    let exits = report.duties.exits.iter();
    let deposed = exits.filter(|(_, _, exit, _)| *exit == crate::host::Exit::Deposed);
    let deposed: Vec<_> = deposed
        .map(|&(shard, tenure, ..)| (shard, tenure, true))
        .collect();
    assert_eq!(deposed, [], "{:?}", report.duties.exits);
    assert_eq!(report.duties.torn, deposed);
}

/// F2 judges against what the injector lost: a generation change of a shard whose volume it marked lost passes, of
/// a shard whose host it lost fails by the host-loss rule, and of any other shard by the generation rule, another
/// shard's lost volume notwithstanding.
#[test]
fn the_volume_check_excuses_a_lost_volume_and_names_a_host_loss() {
    let evidence = passing(&Config::lost_alone(1)).evidence;
    let judge = |losses: &oracles::Losses| {
        oracles::keeps_volume(&evidence.histories, Volumes::default(), 1, losses)
    };
    assert_eq!(evidence.losses.volumes, [S3]);
    assert_eq!(judge(&evidence.losses), Verdict::Pass);
    let host = oracles::Losses {
        volumes: Vec::new(),
        hosts: vec![S3],
    };
    assert_eq!(judge(&host).rule(), Some(oracles::HOST_LOSS));
    let none = oracles::Losses::default();
    assert_eq!(judge(&none).rule(), Some(oracles::GENERATION));
    // A lost volume excuses its own shard alone.
    let beside = oracles::Losses {
        volumes: vec![S4],
        hosts: Vec::new(),
    };
    let failed = Verdict::Fail(oracles::GENERATION, format!("shard {S3}"));
    assert_eq!(judge(&beside), failed);
    let host_beside = oracles::Losses {
        volumes: vec![S4],
        hosts: vec![S3],
    };
    assert_eq!(judge(&host_beside).rule(), Some(oracles::HOST_LOSS));
}

/// `report` judged by its scenario's required outcomes and witnesses after `edit` altered a copy of it.
fn altered(report: &Report, edit: impl FnOnce(&mut Report)) -> Verdict {
    let mut report = report.clone();
    edit(&mut report);
    hosts::expected(&report)
}

#[test]
fn a_copied_restart_row_fails_the_zone_rule_where_it_stands_in_for_another_restart() {
    let zone = passing(&Config::zone_loss(1));
    let (shard, host, ..) = zone.zones.restarts[0];
    assert_ne!(zone.zones.restarts[0], zone.zones.restarts[1]);
    let rows = zone.zones.restarts.len();
    let copied = altered(&zone, |r| r.zones.restarts[1] = r.zones.restarts[0]);
    assert_eq!(rows, 6);
    let at = format!("shard {shard} host {host}");
    assert_eq!(copied, Verdict::Fail(hosts::RESTART_TWICE, at));
}

#[test]
fn a_restart_row_at_a_boot_tenure_fails_the_zone_rule_where_it_stands_in_for_another_restart() {
    let zone = passing(&Config::zone_loss(1));
    let (shard, host, returned, _) = zone.zones.restarts[0];
    let boot = zone.shards[shard as usize - 1].recoveries[0];
    assert_ne!(boot.tenure, returned);
    assert_eq!((boot.host.get(), boot.after_crash), (host, false));
    let (_, versions) = &zone.evidence.histories[shard as usize - 1];
    let bump = versions.iter().find(|version| {
        (version.generation.get(), u64::from(version.attempts) * 2)
            == (boot.tenure.g, boot.tenure.a)
    });
    assert_eq!(bump.map(|bump| bump.owner.get()), Some(host));
    assert_eq!(boot.sweep, Some((8, 8)));
    let booted = (shard, host, boot.tenure, (boot.tenure.a / 2 - 1) as u32);
    let stood_in = altered(&zone, |r| r.zones.restarts[1] = booted);
    let at = format!("shard {shard} host {host}");
    assert_eq!(stood_in, Verdict::Fail(hosts::NO_BUMP, at));
}

/// `zones.restarts`, `volumes.lost` and `volumes.stalled` use one-based shard IDs to reference `report.shards`.
#[test]
fn a_shard_id_that_names_no_row_fails_the_unrowed_rule_from_each_log_that_names_it() {
    let zone = passing(&Config::zone_loss(1));
    let host = zone.zones.restarts[0].1;
    let landed = ReplaceCell {
        boundary: Boundary::Flip,
        ending: reconcile::Ending::Acknowledged,
    };
    let flipped = passing(&Config::replace(1, landed));
    assert_eq!(flipped.volumes.lost.len(), 1);
    let brief = passing(&Config::impaired_brief(1));
    assert_eq!(brief.volumes.stalled.len(), 1);
    let (mut judged, mut unrowed) = (Vec::new(), Vec::new());
    for id in [0, zone.shards.len() as u32 + 1] {
        judged.push(altered(&zone, |r| r.zones.restarts[0].0 = id));
        unrowed.push(format!("a zone restart of shard {id} host {host}"));
    }
    for id in [0, flipped.shards.len() as u32 + 1] {
        judged.push(altered(&flipped, |r| r.volumes.lost[0] = id));
        unrowed.push(format!("a lost volume of shard {id}"));
    }
    for id in [0, brief.shards.len() as u32 + 1] {
        judged.push(altered(&brief, |r| r.volumes.stalled[0] = id));
        unrowed.push(format!("a stalled volume of shard {id}"));
    }
    let unrowed: Vec<Verdict> = (unrowed.into_iter())
        .map(|at| Verdict::Fail(hosts::UNROWED, at))
        .collect();
    assert_eq!(judged, unrowed);
    let handoff = passing(&Config::handoff(1));
    let served = [(true, hosts::HANDED_OFF), (true, hosts::TARGET_SERVED)];
    assert_eq!(hosts::handed_off(&handoff), served);
    for id in [0, handoff.shards.len() as u32 + 1] {
        let mut unplaced = handoff.clone();
        for handed in &mut unplaced.hosts.handoffs {
            handed.shard = id;
        }
        let unserved = [(true, hosts::HANDED_OFF), (false, hosts::TARGET_SERVED)];
        assert_eq!(hosts::handed_off(&unplaced), unserved, "shard {id}");
    }
    let ended = passing(&Config::handoff_ended(1));
    let recovered = [
        (true, hosts::HANDED_OFF),
        (true, hosts::TARGET_PARKED),
        (true, hosts::FRESH_DESIGNATED),
        (true, hosts::DESIGNATED_RECOVERED),
    ];
    assert_eq!(hosts::handed_off(&ended), recovered);
    for id in [0, ended.shards.len() as u32 + 1] {
        let mut unplaced = ended.clone();
        for handed in &mut unplaced.hosts.handoffs {
            handed.shard = id;
        }
        let unrecovered = [
            (true, hosts::HANDED_OFF),
            (false, hosts::TARGET_PARKED),
            (false, hosts::FRESH_DESIGNATED),
            (false, hosts::DESIGNATED_RECOVERED),
        ];
        assert_eq!(hosts::handed_off(&unplaced), unrecovered, "shard {id}");
    }
}

/// The volume counts that F2 judges excuse the lost shard alone. With s3's volume marked lost, a receipt and a
/// generation change of s3 leave the counts at zero, and a receipt and a generation change of s0 each count.
#[test]
fn the_volume_counts_excuse_the_receipt_and_the_flip_of_the_lost_shard_alone() {
    use crate::failover::loss::Health;
    use crate::failover::reconcile::StandbyGate;
    use crate::net::ownership::ShardGeneration;
    use crate::storage::store::{Key, Outcome, Store, Write};
    use crate::storage::warm_sim::layout;
    let config = Config::lost_alone(1);
    let mut draws = draws::Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.start_hosts();
    fleet.volumes.lost.push(S3);
    let gate = StandbyGate::qualified();
    let receipt = |fleet: &Fleet<'_>, at: usize| {
        let placement = fleet.cells[at].placement;
        let lost = (placement.volume, Health::Lost);
        let mut reconciler = fleet.recon_client(0);
        let written = reconciler.replacement(&gate, placement.shard, lost, 0, layout());
        assert!(matches!(written, Ok(Some(_))), "{written:?}");
    };
    let flip = |fleet: &Fleet<'_>, at: usize| {
        let key = Key::Shard(fleet.cells[at].placement.shard);
        let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
        let record = ShardRecord::decode(&item.value).expect("a shard record");
        let generation = ShardGeneration::new(record.generation.get() + 1);
        let next = ShardRecord {
            generation: generation.expect("a next generation"),
            ..record
        };
        let write = Write::Exact {
            expect: item.version,
            value: next.encode(),
        };
        let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
        assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
    };
    receipt(&fleet, FAULTED);
    flip(&fleet, FAULTED);
    assert_eq!(fleet.volumes(), Volumes::default());
    receipt(&fleet, 0);
    let one_receipt = Volumes {
        receipts: 1,
        ..Volumes::default()
    };
    assert_eq!(fleet.volumes(), one_receipt);
    flip(&fleet, 0);
    let and_one_flip = Volumes {
        flips: 1,
        ..one_receipt
    };
    assert_eq!(fleet.volumes(), and_one_flip);
}

/// Control: the lone-loss fleet as seeded, judged through `Fleet::report` with no run. The seeded store strands no
/// volume. s3's shard record is then rewritten through the store to name another active volume and no checkpoint
/// at the next generation, the flip's write, while the displaced volume's record still reads `Active`: the stored state a crash
/// after the flip leaves, in a scenario with no crash. The report lists the displaced volume, fails the stranded rule,
/// and its credit reads that failure.
#[test]
fn control_a_store_whose_flip_left_the_displaced_volume_active_fails_the_stranded_rule() {
    use crate::net::ownership::ShardGeneration;
    use crate::storage::store::{Key, Outcome, Store, Write};
    let rule = "a volume no shard record names stayed active with no crash after its flip";
    let config = Config::lost_alone(1);
    let mut draws = draws::Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.start_hosts();
    fleet.volumes.lost.push(S3);
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let seeded = fleet.report(&live, 0, Vec::new());
    assert!(seeded.volumes.stranded.is_empty(), "{seeded:?}");
    assert_eq!(hosts::expected(&seeded), Verdict::Unrun(hosts::FLIPS));

    let key = Key::Shard(fleet.cells[FAULTED].placement.shard);
    let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
    let record = ShardRecord::decode(&item.value).expect("a shard record");
    let displaced = record.active;
    let generation = ShardGeneration::new(record.generation.get() + 1);
    let flipped = ShardRecord {
        active: VolumeId::new("vol-0f000000000000ccc").expect("a volume ID"),
        generation: generation.expect("a next generation"),
        checkpoint: None,
        ..record
    };
    let write = Write::Exact {
        expect: item.version,
        value: flipped.encode(),
    };
    let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
    let report = fleet.report(&live, 0, Vec::new());
    assert_eq!(report.volumes.stranded, [displaced]);
    let failed = Verdict::Fail(rule, format!("volume {}", displaced.as_str()));
    assert_eq!(hosts::expected(&report), failed);
    assert_eq!(report.credit(), failed);
}

/// Scenario checks report named failures when one receipt has two volumes, a receipt names a volume missing from the
/// provider's log, a create precedes the release, a stalled shard moves twice, or the stranded list holds a volume
/// other than the one a landed flip's crash displaced. Each volume-scenario witness reads `Unrun` when the log lacks
/// that witness. A cell whose flip landed reads its stranded-volume witness `Unrun` when its list omits the displaced
/// volume.
#[test]
fn the_volume_scenarios_fail_their_rules_by_name_and_read_a_missing_witness_unrun() {
    let missing = Verdict::Unrun;
    let correlated = passing(&Config::correlated(1));
    let rule = "a replacement receipt's create made a second volume";
    let second = altered(&correlated, |r| r.volumes.made = 2);
    assert_eq!(second.rule(), Some(rule));
    let rule = "a create reached the provider before the operator released the correlated hold";
    let early = altered(&correlated, |r| r.volumes.calls_at_release = Some(1));
    assert_eq!(early.rule(), Some(rule));
    let rule = "a replacement receipt records a volume the provider did not make for its token";
    let unprovided = Verdict::Fail(rule, format!("shard {S3}"));
    let seeded = history(&correlated, S3)[0].active;
    let swapped = altered(&correlated, |r| r.volumes.provided[0].1 = seeded);
    assert_eq!(swapped, unprovided);
    let retokened = altered(&correlated, |r| r.volumes.provided[0].0.push('0'));
    assert_eq!(retokened, unprovided);
    for latched in [0, 2] {
        let unlatched = altered(&correlated, |r| r.volumes.latched = latched);
        assert_eq!(unlatched, missing(hosts::HOLD_LATCHED), "{latched}");
    }
    let unreleased = altered(&correlated, |r| r.volumes.released = 0);
    assert_eq!(unreleased, missing(hosts::HOLD_RELEASED));
    let unflipped = altered(&correlated, |r| r.evidence.replaced = vec![(0, 1)]);
    assert_eq!(unflipped, missing(hosts::FLIPS));
    let warm = altered(&correlated, |r| r.volumes.cold.clear());
    assert_eq!(warm, missing(hosts::COLD_START));
    let unlost = altered(&correlated, |r| {
        r.volumes.lost.clear();
        (r.volumes.made, r.volumes.calls) = (0, 0);
    });
    assert_eq!(unlost, missing(hosts::VOLUME_LOST));
    // Judged as the late impairment and as a crash-table cell, the correlated log lacks their witnesses.
    let late = altered(&correlated, |r| {
        r.config.scenario = Scenario::CorrelatedLate
    });
    assert_eq!(late, missing(hosts::LATCHED_AT_CREATE));
    let late_unreleased = altered(&correlated, |r| {
        r.config.scenario = Scenario::CorrelatedLate;
        (r.volumes.latched_at_create, r.volumes.released) = (1, 0);
    });
    assert_eq!(late_unreleased, missing(hosts::HOLD_RELEASED));
    let cell = Scenario::Replace(ReplaceCell::all()[0]);
    let uncrashed = altered(&correlated, |r| r.config.scenario = cell);
    assert_eq!(uncrashed, missing(hosts::CRASH_CELL));
    // A listed volume fails the stranded rule in a run no crash cut after its flip. A cell whose flip landed lists
    // the displaced volume alone: without it the cell's witness is missing, and a second volume fails the rule, as
    // the displaced volume does when the cell is judged as one whose flip write was lost.
    let rule = "a volume no shard record names stayed active with no crash after its flip";
    let stranded = |volume: VolumeId| Verdict::Fail(rule, format!("volume {}", volume.as_str()));
    let left = altered(&correlated, |r| r.volumes.stranded = vec![seeded]);
    assert_eq!(left, stranded(seeded));
    let landed = ReplaceCell {
        boundary: Boundary::Flip,
        ending: reconcile::Ending::Acknowledged,
    };
    let flipped = passing(&Config::replace(1, landed));
    let displaced = history(&flipped, 1)[0].active;
    assert_eq!(flipped.volumes.stranded, [displaced]);
    let retired = altered(&flipped, |r| r.volumes.stranded.clear());
    assert_eq!(retired, missing(hosts::DISPLACED_STRANDED));
    let created = history(&flipped, 1).last().unwrap().active;
    let second = altered(&flipped, |r| r.volumes.stranded.push(created));
    assert_eq!(second, stranded(created));
    let unlanded = Scenario::Replace(ReplaceCell {
        ending: reconcile::Ending::Lost,
        ..landed
    });
    let lost = altered(&flipped, |r| r.config.scenario = unlanded);
    assert_eq!(lost, stranded(displaced));

    let stalled = passing(&Config::stall(1));
    let unmove = |r: &mut Report| {
        let versions = &mut r.evidence.histories[FAULTED].1;
        let owner = versions[0].owner;
        versions.iter_mut().for_each(|record| record.owner = owner);
    };
    let unmoved = altered(&stalled, unmove);
    assert_eq!(unmoved, missing(hosts::STALLED_TAKEOVER));
    let unstalled = altered(&stalled, |r| r.volumes.stalled.clear());
    assert_eq!(unstalled, missing(hosts::VOLUME_STALLED));
    let without =
        |r: &mut Report, blocker: Blocker| r.recon.blockers.retain(|(_, _, b, _)| *b != blocker);
    let unheld = altered(&stalled, |r| without(r, Blocker::DeviceFailureHold));
    assert_eq!(unheld, missing(hosts::DEVICE_HOLD));
    // The stalled shard moved once, to its named standby. One more move, back to the host the record then names
    // standby, fails the at-most-once rule while the stall's window is open: on a log whose stall did not close.
    let back = altered(&stalled, |r| {
        for stall in r.volumes.stall_versions.iter_mut() {
            stall.2 = None;
        }
        let versions = &mut r.evidence.histories[FAULTED].1;
        let (first, last) = (versions[0], *versions.last().unwrap());
        versions.push(ShardRecord {
            standby: Some(first.owner),
            ..last
        });
        versions.push(ShardRecord {
            owner: first.owner,
            standby: None,
            ..last
        });
    });
    let rule = "a shard on a stalled volume changed hands more than once";
    let twice = format!("shard {S3} moved 2 times");
    assert_eq!(back, Verdict::Fail(rule, twice));
    // Two changes of hands before the stall, away from the owner and back, leave the stall's window with its one move:
    // the rule counts the moves from the first version committed once the stall began. The same two changes inside
    // the window, beside the stall's own move, count three.
    let stall = (stalled.volumes.stall_versions.iter())
        .find(|(shard, ..)| *shard == S3)
        .copied()
        .expect("the stall of s3");
    assert_eq!(hosts::moved_in_stall(&stalled, stall), Some(1));
    let (_, from, _) = stall;
    let at = from.max(1);
    let mut twice = stalled.clone();
    let versions = &mut twice.evidence.histories[FAULTED].1;
    let before = versions[at - 1];
    let away = ShardRecord {
        owner: before.standby.expect("a named standby"),
        ..before
    };
    versions.splice(at..at, [away, before]);
    assert_eq!(
        hosts::moved_in_stall(&twice, (S3, at + 2, None)),
        Some(1),
        "two moves before the stall"
    );
    assert_eq!(
        hosts::moved_in_stall(&twice, (S3, at, None)),
        Some(3),
        "two moves inside the window"
    );
    // The same two changes after the stall closed, at the end of the history, leave the window with its one move,
    // and the stall the fleet closed at the successor's restart counts its one move.
    let mut after = stalled.clone();
    let versions = &mut after.evidence.histories[FAULTED].1;
    let until = versions.len();
    let last = versions[until - 1];
    let away = ShardRecord {
        owner: last.standby.expect("a named standby"),
        ..last
    };
    versions.extend([away, last]);
    assert_eq!(hosts::moved_in_stall(&after, (S3, from, None)), Some(3));
    assert_eq!(
        hosts::moved_in_stall(&after, (S3, from, Some(until))),
        Some(1),
        "two moves after the stall closed"
    );
    assert!(
        stall.2.is_some(),
        "the stall of s3 closed at its successor's restart"
    );
    assert_eq!(hosts::moved_in_stall(&after, stall), Some(1));

    // Judged as the impaired cases, the stall log lacks the impaired blocker; with that blocker logged it lacks each
    // outcome the stall did not have.
    let impaired = |r: &mut Report, scenario: Scenario| {
        r.config.scenario = scenario;
        (r.recon).enter(
            S3,
            Refused::row(Blocker::VolumeImpaired),
            Blocker::VolumeImpaired,
        );
    };
    let unretained = altered(&stalled, |r| r.config.scenario = Scenario::Impaired);
    assert_eq!(unretained, missing(hosts::IMPAIRED));
    let retained = altered(&stalled, |r| impaired(r, Scenario::Impaired));
    assert_eq!(retained, Verdict::Pass);
    let unrecovered = altered(&stalled, |r| {
        impaired(r, Scenario::Impaired);
        r.shards[FAULTED].recoveries.truncate(1);
    });
    assert_eq!(unrecovered, missing(hosts::RESTART_AFTER_STALL));
    let taken = altered(&stalled, |r| impaired(r, Scenario::ImpairedBrief));
    assert_eq!(taken, missing(hosts::NO_TAKEOVER));
    let cold = altered(&stalled, |r| {
        impaired(r, Scenario::ImpairedBrief);
        unmove(r);
        r.shards[FAULTED].recoveries.truncate(1);
    });
    assert_eq!(cold, missing(hosts::WARM_AFTER_STALL));
    let brief = altered(&stalled, |r| {
        impaired(r, Scenario::ImpairedBrief);
        r.volumes.stalled.clear();
    });
    assert_eq!(brief, missing(hosts::VOLUME_STALLED));
}

/// A flip gives the next generation to the host of the spare the read record names. A history altered to another
/// owner at the generation rise fails the named-successor rule, also when the read record names that owner
/// standby, and a rise onto the host of the spare the read record names passes it.
#[test]
fn a_generation_rise_onto_a_host_other_than_the_spares_fails_the_named_successor_rule() {
    let lone = passing(&Config::lost_alone(1));
    let versions = history(&lone, S3);
    let rises = versions.windows(2);
    let rise = (rises.clone()).position(|pair| pair[0].generation != pair[1].generation);
    let rise = rise.expect("the lone loss flips once");
    let spare = versions[rise].spare.expect("a flip reads a spare").1;
    assert_eq!(versions[rise + 1].owner, spare);
    let other = [H3, H5].map(|n| Host::new(n).unwrap());
    let before = versions[rise].owner;
    let other = (other.into_iter()).find(|&host| host != spare && host != before);
    let other = other.unwrap();
    // Every version from the flip on names `other` owner, so the rise is the one owner change the edit makes.
    let elsewhere = |r: &mut Report| {
        let versions = &mut r.evidence.histories[FAULTED].1;
        (versions[rise + 1..].iter_mut()).for_each(|record| record.owner = other);
    };
    let unnamed = Verdict::Fail(
        hosts::UNNAMED_SUCCESSOR,
        format!("shard {S3} on host {}", other.get()),
    );
    assert_eq!(altered(&lone, elsewhere), unnamed);
    let onto_the_standby = altered(&lone, |r| {
        r.evidence.histories[FAULTED].1[rise].standby = Some(other);
        elsewhere(r);
    });
    assert_eq!(onto_the_standby, unnamed);
    let onto_the_spare = altered(&lone, |r| {
        let read = &mut r.evidence.histories[FAULTED].1[rise];
        read.spare = read.spare.map(|(volume, _)| (volume, other));
        elsewhere(r);
    });
    assert_ne!(onto_the_spare.rule(), Some(hosts::UNNAMED_SUCCESSOR));
}

/// A volume run's tape one byte short is refused, on root 1; the scheduled case replays the run to an equal report.
#[test]
fn a_volume_run_s_tape_one_byte_short_is_refused() {
    let config = Config::impaired(1);
    refuses_a_short_tape(&config, passing(&config).recording());
}

/// `short`, a recording of `config`'s run, is refused as `Short` once its tape lacks its last byte.
fn refuses_a_short_tape(config: &Config, mut short: Recording) {
    short.tape.truncate(short.tape.len() - 1);
    let refused = replay(config, &short);
    let short = crate::sim::choice::ChoiceError::Short;
    assert!(
        matches!(&refused, Err(Stopped::Choice(refusal)) if refusal.error == short),
        "{refused:?}"
    );
}

/// `config`'s run replays its tape to an equal report, and a tape one byte short is refused.
pub(super) fn replays_and_refuses_a_short_tape(config: &Config) {
    let report = passing(config);
    let recording = report.recording();
    assert_eq!(replay(config, &recording), Ok(report));
    refuses_a_short_tape(config, recording);
}

/// A lone loss latches no hold, so `CorrelatedHold` named for its shard excuses nothing. The lone loss's run on
/// root 1 ends with s3 lost in the volume log, no release, and a receipt no step latched held. On a copy where the
/// loop's log enters `CorrelatedHold` for s3 and s3 ends unserved under it, F5 fails by the rule's text at s3. With
/// s3's receipt of that copy held and unreleased, as a latched hold the operator has not released reads, F5 passes:
/// the one whole report that ends unserved under a standing `CorrelatedHold`.
///
/// The hold's half of the faults at a run's end (`Report::end_faults`) reads the receipt by both its flags and the
/// script by its releases. Of the lone loss's report, whose script releases nothing: the receipt as the run left
/// it, one that reads held beside its release, and one neither held nor released each state no hold, and one held
/// and unreleased states s3's, and none once it lies in another cell's slot, where the shard it names is not
/// the cell's. Of the correlated loss's report, whose script releases s3's hold, a receipt rewritten held and
/// unreleased states none.
#[test]
fn a_lone_loss_latches_no_hold_and_a_correlated_hold_named_for_its_shard_is_unexcused() {
    let lone = passing(&Config::lost_alone(1));
    let volumes = &lone.volumes;
    assert_eq!((&volumes.lost, &volumes.cleared), (&vec![S3], &vec![]));
    assert_eq!((volumes.latched, volumes.latched_at_create), (0, 0));
    let receipt = |report: &Report, latched: bool, released: bool| {
        let mut report = report.clone();
        let receipt = report.evidence.receipts[FAULTED].as_mut();
        let receipt = receipt.expect("the lost shard's receipt");
        assert_eq!(receipt.request.shard.get(), S3);
        (receipt.held, receipt.released) = (latched, released);
        report.end_faults().held
    };
    let none = BTreeSet::new();
    assert_eq!(lone.end_faults().held, none);
    assert_eq!(receipt(&lone, true, true), none);
    assert_eq!(receipt(&lone, false, false), none);
    assert_eq!(receipt(&lone, true, false), BTreeSet::from([S3]));
    // A cell's shard is the one the report's shard row of that cell places, whatever the place of the shard's
    // history row: the same hold stands in a copy with that row in another place.
    let mut moved = lone.clone();
    moved.evidence.histories.swap(0, FAULTED);
    assert_eq!(receipt(&moved, true, false), BTreeSet::from([S3]));
    let correlated = passing(&Config::correlated(1));
    assert_eq!(receipt(&correlated, true, false), none);
    // s3's receipt, held and unreleased, in the slot of another cell: a hold of neither shard.
    let mut misplaced = lone.clone();
    let mut held = misplaced.evidence.receipts[FAULTED].take();
    (held.as_mut().expect("the lost shard's receipt")).held = true;
    assert_eq!(misplaced.evidence.receipts[BESIDE], None);
    misplaced.evidence.receipts[BESIDE] = held;
    assert_eq!(misplaced.end_faults().held, none);

    let mut named = lone.clone();
    let hold = Blocker::CorrelatedHold;
    named.recon.enter(S3, Refused::row(hold), hold);
    let settled = &mut named.evidence.settled[FAULTED];
    assert_eq!(settled.shard.get(), S3);
    (settled.served, settled.blocker) = (false, Some(hold));
    let lapsed = Verdict::Fail(oracles::UNEXCUSED, format!("shard {S3} CorrelatedHold"));
    assert_eq!(named.judged().settles, lapsed);
    // The same report with s3's receipt held and unreleased: a hold that stands, in the log and at the end.
    let receipt = named.evidence.receipts[FAULTED].as_mut();
    receipt.expect("the lost shard's receipt").held = true;
    assert_eq!(named.end_faults().held, BTreeSet::from([S3]));
    assert_eq!(named.judged().settles, Verdict::Pass);
}

/// A run of a scenario other than the drawn cycles, with no store window and no control-plane window, leaves its
/// unserved shards to F5: the recovery judgment reads none of them there, under either of its two rules. A
/// drawn-cycles run with no window is read by both rules (`oracles::degraded`). The brief impairment's run on root 1
/// holds no window and ends with every shard served. On a copy with s3 ended unserved under `VolumeImpaired`, the
/// blocker its log entered last and whose impairment healed, the recovery judgment reads `None`, F5 fails by the
/// rule's text at s3, and so does the credit of the copy judged again.
#[test]
fn a_run_with_no_window_leaves_an_unserved_shard_under_a_healed_impairment_to_f5() {
    let brief = passing(&Config::impaired_brief(1));
    let log = &brief.degraded;
    assert!(log.planes.is_empty() && log.windows.is_empty());
    assert_eq!(oracles::degraded(&brief), None);
    assert!(matches!(brief.volumes.impaired[..], [(S3, _, Some(_))]));
    let mut ended = brief.clone();
    let settled = &mut ended.evidence.settled[FAULTED];
    assert_eq!(settled.shard.get(), S3);
    (settled.served, settled.blocker) = (false, Some(Blocker::VolumeImpaired));
    ended.verdicts = ended.judged();
    let lapsed = Verdict::Fail(oracles::UNEXCUSED, format!("shard {S3} VolumeImpaired"));
    assert_eq!(oracles::degraded(&ended), None);
    assert_eq!(ended.verdicts.settles, lapsed);
    assert_eq!(ended.credit(), lapsed);
}

/// The cells a script's impairments leave impaired when a run ends, as F5 and the recovery judgment read them
/// beside the volume log ([`oracles::impaired_at`]). An impairment with no heal stands from its firing. One with a
/// heal does not stand, at whatever round its heal falls: every heal of a fired impairment counts. Each cell reads
/// its own impairments. On one cell the last change decides, as the zone double's one listing of the volume reads:
/// a later impairment's heal ends a standing one as well, an impairment after a heal stands again whichever of the
/// two the script lists first, and in one round the script's order decides between one impairment's heal and
/// another's firing. An impairment whose firing is bound to no round leaves its cell not impaired: alone, beside
/// a standing impairment of the cell, and whether or not it holds a heal, while another cell's stands.
#[test]
fn a_scripts_impairment_stands_at_the_end_only_with_no_heal_and_no_later_heal_of_its_cell() {
    type Impairment = (usize, Option<u64>, Option<u64>);
    let cases: [(&[Impairment], &[usize]); 15] = [
        (&[], &[]),
        (&[(3, Some(10), None)], &[3]),
        (&[(3, Some(10), Some(5))], &[]),
        (&[(3, Some(10), Some(0))], &[]),
        (&[(3, Some(10), Some(u64::MAX))], &[]),
        (&[(3, Some(10), Some(5)), (4, Some(12), None)], &[4]),
        (&[(3, Some(10), None), (3, Some(20), Some(5))], &[]),
        (&[(3, Some(10), Some(5)), (3, Some(30), None)], &[3]),
        (&[(3, Some(30), None), (3, Some(10), Some(5))], &[3]),
        (&[(3, Some(10), Some(5)), (3, Some(15), None)], &[3]),
        (&[(3, Some(15), None), (3, Some(10), Some(5))], &[]),
        (&[(3, None, None)], &[]),
        (&[(3, Some(10), None), (3, None, Some(5))], &[]),
        (&[(3, Some(10), None), (3, None, None)], &[]),
        (&[(3, None, Some(5)), (4, Some(12), None)], &[4]),
    ];
    for (impairments, impaired) in cases {
        let expected: BTreeSet<usize> = impaired.iter().copied().collect();
        let at = format!("{impairments:?}");
        assert_eq!(oracles::impaired_at(impairments), expected, "{at}");
    }
}

/// F5 lets a served shard carry `VolumeImpaired`, the reconciler's retention of an impaired volume its tenure serves
/// on, and no other blocker; an unserved shard's `VolumeImpaired` or `CorrelatedHold` stays its final blocker past a
/// later restart's or takeover's hold, and only while no later volume-side blocker was entered. Either of the two
/// excuses its unserved shard only while two records hold its fault in force, the volume log and the faults the
/// script and the receipts give ([`oracles::EndFaults`]). In the volume log, under `VolumeImpaired` an open span of
/// the shard's own volume, so a healed span, another shard's open span and no span each fail by the rule's text;
/// under `CorrelatedHold` one loss of the shard's volume more than the releases that cleared its receipt, so no
/// loss, a loss the release cleared and another shard's loss each fail, while a second loss after one cleared hold
/// and a release that cleared another shard's receipt leave the hold standing. In the faults at the run's end, the
/// shard's own impairment and its own held receipt: a log that holds the fault in force fails beside an end with no
/// such fault, and beside one that holds the fault of another shard or of the other kind. A served shard's
/// `VolumeImpaired` and an unserved shard's blocker outside the two read no fault, and a superseded volume-side
/// blocker fails as unbacked before its fault is read.
#[test]
fn a_served_shard_carries_only_volume_impaired_and_a_later_hold_leaves_a_volume_blocker_carried() {
    use super::reconcile::{ReconLog, SettlePhase};
    use super::volumes::VolumeLog;
    let unexcused = "a shard ended unserved under a volume blocker whose fault was not in force at the run's end";
    assert_eq!(unexcused, oracles::UNEXCUSED);
    let shard = crate::net::ownership::Shard::new(1).unwrap();
    let state = |served, blocker| {
        [oracles::Settled {
            shard,
            served,
            blocker: Some(blocker),
        }]
    };
    let mut log = ReconLog::default();
    log.settle = Some(SettlePhase {
        started: 0,
        turns: Some(3),
    });
    log.enter(
        1,
        Refused::row(Blocker::VolumeImpaired),
        Blocker::VolumeImpaired,
    );
    let hold = Refused::row(Blocker::RecordedHolderHold);
    log.enter(1, hold, Blocker::RecordedHolderHold);
    let unfaulted = (&VolumeLog::default(), &oracles::EndFaults::default());
    // The faults at the run's end hold shard 1's impairment and its held receipt, so each log below decides.
    let ended = |impaired: &[u32], held: &[u32]| oracles::EndFaults {
        impaired: impaired.iter().copied().collect(),
        held: held.iter().copied().collect(),
        plane_down: BTreeSet::new(),
    };
    let standing = ended(&[1], &[1]);
    type Span = (u32, u64, Option<u64>);
    let impaired = |spans: &[Span]| VolumeLog {
        impaired: spans.to_vec(),
        ..VolumeLog::default()
    };
    let lost = |lost: &[u32], cleared: &[u32]| VolumeLog {
        lost: lost.to_vec(),
        cleared: cleared.to_vec(),
        ..VolumeLog::default()
    };

    let serving = state(true, Blocker::VolumeImpaired);
    assert!(serving[0].settled());
    assert_eq!(oracles::settled(&serving, &log, unfaulted), Verdict::Pass);
    let stale = state(true, Blocker::RecordedHolderHold);
    assert!(!stale[0].settled());
    let at = "shard 1 Some(RecordedHolderHold)".to_owned();
    assert_eq!(
        oracles::settled(&stale, &log, unfaulted),
        Verdict::Fail(oracles::STALE_BLOCKER, at)
    );

    let held = state(false, Blocker::RecordedHolderHold);
    assert!(held[0].settled());
    assert_eq!(oracles::settled(&held, &log, unfaulted), Verdict::Pass);
    let held = state(false, Blocker::VolumeImpaired);
    assert!(held[0].settled());
    let lapsed = Verdict::Fail(unexcused, "shard 1 VolumeImpaired".to_owned());
    let spans: [(&[Span], bool); 5] = [
        (&[(1, 4, None)], true),
        (&[(1, 4, Some(9)), (1, 12, None)], true),
        (&[(1, 4, Some(9))], false),
        (&[(2, 4, None)], false),
        (&[], false),
    ];
    for (spans, excused) in spans {
        let judged = oracles::settled(&held, &log, (&impaired(spans), &standing));
        let expected = if excused {
            Verdict::Pass
        } else {
            lapsed.clone()
        };
        assert_eq!(judged, expected, "{spans:?}");
    }
    // An open span in the log beside an end that holds no impairment of the shard: none, another shard's, and
    // the shard's held receipt alone.
    let open = impaired(&[(1, 4, None)]);
    for (impairments, receipts) in [(&[][..], &[][..]), (&[2], &[]), (&[], &[1])] {
        let faults = (&open, &ended(impairments, receipts));
        let judged = oracles::settled(&held, &log, faults);
        assert_eq!(judged, lapsed, "impaired {impairments:?} held {receipts:?}");
    }

    let mut later = log.clone();
    later.enter(
        1,
        Refused::row(Blocker::CorrelatedHold),
        Blocker::CorrelatedHold,
    );
    let superseded = state(false, Blocker::VolumeImpaired);
    let at = "shard 1 Some(VolumeImpaired)".to_owned();
    assert_eq!(
        oracles::settled(&superseded, &later, unfaulted),
        Verdict::Fail(oracles::UNBACKED, at)
    );
    let correlated = state(false, Blocker::CorrelatedHold);
    let released = Verdict::Fail(unexcused, "shard 1 CorrelatedHold".to_owned());
    let holds: [(&[u32], &[u32], bool); 6] = [
        (&[1], &[], true),
        (&[1, 1], &[1], true),
        (&[1], &[2], true),
        (&[1], &[1], false),
        (&[2], &[], false),
        (&[], &[], false),
    ];
    for (volumes, cleared, excused) in holds {
        let faults = (&lost(volumes, cleared), &standing);
        let judged = oracles::settled(&correlated, &later, faults);
        let expected = if excused {
            Verdict::Pass
        } else {
            released.clone()
        };
        assert_eq!(judged, expected, "lost {volumes:?} cleared {cleared:?}");
    }
    // A loss with no release in the log beside an end whose receipts hold no hold of the shard: a lone loss that
    // latched none, another shard's held receipt, and the shard's impairment alone.
    let unreleased = lost(&[1], &[]);
    for (impairments, receipts) in [(&[][..], &[][..]), (&[], &[2]), (&[1], &[])] {
        let faults = (&unreleased, &ended(impairments, receipts));
        let judged = oracles::settled(&correlated, &later, faults);
        assert_eq!(
            judged, released,
            "impaired {impairments:?} held {receipts:?}"
        );
    }
}

/// The scheduled roots of the volume scenarios: every check above that runs one root on the fast tier, on root 2,
/// the correlated run's replay on root 1, the rerun-first order of the held owner's rerun against its standby's
/// takeover on root 1, and all 21 replacement crash cells with their three endings each. Each check and each cell
/// that passes prints one line, and the last line counts them.
#[test]
#[ignore = "volume scenarios on their second root and the full replacement crash table; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn the_volume_scenarios_pass_on_their_scheduled_roots_and_every_crash_cell() {
    let moved = "a shard on a stalled volume changed hands more than once";
    let provisioned = "a host loss changed a shard's generation or provisioned a volume";
    let checks: [(&str, &dyn Fn()); 13] = [
        ("no-fault root 2", &|| {
            with_no_fault_the_reconciler_writes_no_receipt_and_calls_no_provider_on(2)
        }),
        ("impaired root 2", &|| {
            an_impaired_volume_is_retained_through_one_takeover_that_holds_and_the_successor_s_restart_on(2)
        }),
        ("impaired-brief root 2", &|| {
            an_impaired_volume_whose_stall_clears_early_restarts_warm_with_each_nomination_refused_stale_on(2)
        }),
        ("impaired-reread root 2", &|| {
            a_reread_behind_a_held_restart_s_bump_lets_the_standby_take_the_shard_over_once_on(2)
        }),
        ("stall root 2", &|| {
            a_stall_the_control_plane_reports_healthy_moves_the_shard_once_holds_and_recovers_on(2)
        }),
        ("shared-stall root 2", &|| {
            a_stall_on_a_host_that_owns_other_shards_exempts_them_and_moves_each_of_its_shards_once_on(2)
        }),
        ("control enroll-back root 2", &|| {
            control_a_reconciler_that_enrolls_a_standby_for_the_held_successor_moves_a_stalled_shard_twice_on(
                2, moved,
            )
        }),
        ("lost-alone root 2", &|| {
            a_volume_lost_alone_is_replaced_once_at_the_next_generation_and_starts_cold_on(2)
        }),
        ("correlated root 2", &|| {
            a_loss_beside_an_impaired_volume_holds_until_the_operator_release_on(2)
        }),
        ("correlated-late root 2", &|| {
            a_volume_that_turns_impaired_after_the_receipt_holds_the_create_until_the_operator_release_on(2)
        }),
        ("control loss-evidence root 2", &|| {
            control_a_host_loss_reported_as_volume_loss_fails_host_loss_keeps_volume_on(
                2,
                provisioned,
            )
        }),
        ("correlated-replay root 1", &|| {
            replays_and_refuses_a_short_tape(&Config::correlated(1))
        }),
        ("held-race-rerun-first root 1", &|| {
            a_held_owner_s_rerun_and_its_standby_s_takeover_race_on(true)
        }),
    ];
    for (name, check) in checks {
        check();
        println!("fleet: scheduled volume {name}: pass");
    }
    let cells = replace_cells_converge(&Boundary::ALL, true);
    for cell in &cells {
        println!("fleet: scheduled volume {cell} root 1: pass");
    }
    println!(
        "fleet: scheduled volume: {} checks and {} crash cells passed",
        checks.len(),
        cells.len()
    );
}

/// The control of the declared hold with the production statuses: on the stall scenario H3's restart ends `Exit::Held`,
/// and H3 publishes the `Held` status built from that incarnation's `host::recover::Ended::refusal`, so its host agent
/// declares itself unhealthy. H0, s3's named standby, publishes `Standby` from its own wait, with the target that
/// wait's role read returned, and its agent addresses the witness to that status; the stall test checks that H0's
/// takeover then moves s3 once and serves it warm after the stall. Under plant `WaitUnpublished` (code 55) H0's wait
/// publishes no `Standby` status for s3, so no witness reaches H0, the shard never moves, and the credit reads its
/// stalled-takeover witness missing.
#[test]
fn a_standby_whose_wait_publishes_no_status_takes_no_held_shard_over() {
    let unpublished = run(&Config::stall(1).hostile(Plant::WaitUnpublished, FAULTED as u32));
    let unpublished = unpublished.expect("a run inside the limits");
    assert!(unpublished.planted);
    let log = &unpublished.hosts;
    assert!(log.nominations > 0, "{}", unpublished.summary());
    assert_eq!((log.addressed, log.lapsed), (0, 0));
    assert_eq!(moves(&unpublished, S3), 0);
    assert!(unpublished.hosts.takeovers.is_empty());
    assert_eq!(unpublished.hosts.exempt, BTreeSet::from([S3]));
    let missing = "witness takeovers-of-stalled-shard missing";
    assert_eq!(missing, hosts::STALLED_TAKEOVER);
    assert_eq!(
        unpublished.credit(),
        Verdict::Unrun(missing),
        "{}",
        unpublished.summary()
    );
}

/// Whether a witness for s3 waits in the fleet's queue for its standby process.
fn s3_nominated(fleet: &Fleet<'_>) -> bool {
    let shard = fleet.cells[FAULTED].placement.shard;
    (fleet.nominated.iter()).any(|(_, _, witness, _)| witness.shard == shard)
}

#[test]
fn a_held_owner_s_rerun_wins_the_race_against_its_standby_s_takeover_in_either_order_while_no_fence_marks_the_owner()
 {
    let two = "two hosts own one attempt of a shard";
    assert_eq!(two, oracles::TWO_OWNERS);
    a_held_owner_s_rerun_and_its_standby_s_takeover_race_on(false);
}

/// The one-owner verdict over `report`'s histories with s3's last version repeated under `loser` as owner.
fn loser_beside_winner(report: &Report, loser: u64) -> Verdict {
    let mut histories = report.evidence.histories.clone();
    let (_, versions) = (histories.iter_mut())
        .find(|(shard, _)| shard.get() == S3)
        .expect("s3's history");
    let won = *versions.last().unwrap();
    let loser = crate::failover::records::Host::new(loser).unwrap();
    versions.push(ShardRecord {
        owner: loser,
        ..won
    });
    oracles::one_owner(&histories, &report.evidence.activations)
}

/// The checks of the test above with the held process's rerun ordered first (`rerun_first`) or second, and the
/// order's control.
pub(super) fn a_held_owner_s_rerun_and_its_standby_s_takeover_race_on(rerun_first: bool) {
    let race = "H0's takeover acquires a tenure only once the fence's mark of H3's entry stands; no committed version \
                of s3's volume record holds that mark, so each period of H0 ends Stopped with no device command and \
                H3's rerun bumps E over the version the witness names and serves s3, in either order";
    let mut script = Scenario::Stall.episodes(false);
    script.push(super::faults::Episode {
        trigger: super::faults::Trigger::When(s3_nominated),
        scope: Vec::new(),
        action: super::faults::Action::Rerun(FAULTED),
        heal: None,
    });
    {
        let report = super::host_tests::scripted_with(&Config::stall(1), script, rerun_first);
        let versions = history(&report, S3);
        let last = versions.last().unwrap();
        assert_eq!(last.owner.get(), H3, "{race}: rerun first {rerun_first}");
        assert!(
            versions.iter().all(|version| version.owner.get() == H3),
            "{race}: rerun first {rerun_first}: {versions:?}"
        );
        let recoveries = &report.shards[FAULTED].recoveries;
        let served = recoveries.last().unwrap();
        assert_eq!(served.host.get(), H3, "{race}: rerun first {rerun_first}");
        assert!(
            served
                .sweep
                .is_some_and(|(of, swept)| of > 0 && of == swept),
            "rerun first {rerun_first}: {:?}",
            served.sweep
        );
        let after_hold = recoveries.iter().skip(1);
        assert!(
            after_hold
                .into_iter()
                .all(|recovery| recovery.host.get() != H0),
            "rerun first {rerun_first}: {recoveries:?}"
        );
        assert_eq!(moves(&report, S3), 0, "{race}: rerun first {rerun_first}");
        let fence: Vec<_> = (report.recon.outcomes.iter())
            .filter(|row| row.step.shard().get() == S3)
            .filter(|row| {
                matches!(
                    row.step,
                    Step::End { .. } | Step::Detach { .. } | Step::ReleaseAttach { .. }
                )
            })
            .collect();
        assert!(
            fence.is_empty(),
            "{race}: rerun first {rerun_first}: the loop's fence rows of s3 {fence:?}"
        );
        let volume = report.shards[FAULTED].placement.volume;
        let (_, kept) = (report.evidence.volume_histories.iter())
            .find(|(of, _)| *of == volume)
            .expect("s3's volume record");
        let h3 = crate::failover::records::Host::new(H3).unwrap();
        assert!(
            (kept.iter())
                .all(|(_, record)| record.live(h3).is_some() && record.deposed(h3).is_none()),
            "{race}: rerun first {rerun_first}: s3's volume record keeps H3's attach live and unmarked: {kept:?}"
        );
        let attempts: Vec<_> = (report.hosts.takeovers.iter())
            .map(|attempt| (attempt.shard, attempt.host, attempt.refused.as_deref()))
            .collect();
        let log = &report.hosts;
        // Every incarnation of the race runs: H3's rerun reads its own role and `host::recover` either way.
        assert_eq!(
            (log.refused_reruns, log.rerun_dropped),
            (1, 0),
            "rerun first {rerun_first}"
        );
        assert!(
            !attempts.is_empty() && attempts.iter().all(|a| *a == (S3, H0, Some("Stopped"))),
            "{race}: rerun first {rerun_first}: {attempts:?}"
        );
        for attempt in &report.hosts.takeovers {
            let commands = &attempt.commands;
            assert!(
                commands.is_empty(),
                "{race}: rerun first {rerun_first}: H0's reservation commands: {commands:?}"
            );
        }
        // One write commits over the version both read, and none after it: the winner's swap or bump, and no second
        // restart over the winner's serving tenure once the stall's own heal falls due.
        let first = versions.first().expect("s3's seeded record");
        let changes: Vec<(u64, u32)> = (versions.windows(2))
            .filter(|pair| (pair[0].owner, pair[0].attempts) != (pair[1].owner, pair[1].attempts))
            .map(|pair| (pair[1].owner.get(), pair[1].attempts))
            .collect();
        let booted = first.attempts + 1;
        let named: Vec<(u64, u32)> = (report.hosts.addressed_witnesses.iter())
            .filter(|(_, _, shard, _)| *shard == S3)
            .map(|(_, _, _, target)| (target.owner.get(), target.attempts))
            .collect();
        assert!(
            !named.is_empty() && named.iter().all(|target| *target == (H3, booted)),
            "{race}: rerun first {rerun_first}: every witness names the version H3's rerun bumps: {named:?}"
        );
        assert_eq!(
            changes,
            [(H3, booted), (H3, booted + 1)],
            "{race}: rerun first {rerun_first}: H3's boot bump, then its rerun's bump"
        );
        assert_eq!(
            recoveries.len(),
            2,
            "rerun first {rerun_first}: {recoveries:?}"
        );
        let windows = &report.volumes.stall_versions;
        assert!(
            matches!(windows[..], [(S3, _, Some(_))]),
            "rerun first {rerun_first}: {windows:?}"
        );
        // Both rerun orders leave H3's recovery slot free.
        let slot = report.hosts.sealed(H3).last().map(|gauges| gauges[2]);
        assert_eq!(
            slot,
            Some(Gauge::known(0, 1)),
            "rerun first {rerun_first}: host {H3}"
        );
        assert_eq!(
            hosts::unscripted_exit(&report),
            None,
            "rerun first {rerun_first}"
        );
        // The stall scenario's credit judges every verdict but the census cap, which reads pass or unrun here.
        for (name, verdict) in report.verdicts.named() {
            match report.config.scenario.judges(name) {
                true => assert_eq!(verdict, &Verdict::Pass, "rerun first {rerun_first}: {name}"),
                false => assert_eq!(verdict.rule(), None, "rerun first {rerun_first}: {name}"),
            }
        }
        assert_eq!(
            report.credit(),
            Verdict::Unrun(hosts::STALLED_TAKEOVER),
            "rerun first {rerun_first}: {}",
            report.summary()
        );
        assert_eq!(
            loser_beside_winner(&report, H0).rule(),
            Some(oracles::TWO_OWNERS),
            "rerun first {rerun_first}"
        );
    }
}

/// STORED-FORMAT-RETIRES over the fleet, on `small` with one reconciler: s3's volume holds an earlier build's format,
/// and its record names the boot checkpoint (`warm`) or none. s3's boot restart refuses `ForeignFormat` at its root
/// probes and parks as `Retire` with no write; the operator's exit B names a spare on s3's named standby's host, flips
/// the shard to it and retires the refused volume; and the standby's fresh activation formats the spare and serves s3
/// cold. The scenario's outcome and both witnesses hold, every verdict the scenario judges passes, the run earns
/// credit and replays to an equal report, and the one flip moves s3 alone.
#[test]
fn a_volume_of_an_earlier_format_ends_in_a_retirement_request_and_a_fresh_start_on_the_spare() {
    for warm in [true, false] {
        let config = Config::earlier_format(1, warm);
        let report = run_shared(&config).expect("a run that ends");
        let summary = report.summary();
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "warm {warm}: {summary}"
        );
        assert_eq!(report.credit(), Verdict::Pass, "warm {warm}: {summary}");
        // The script crashes no host and the refused tenure serves nothing, so three verdicts read unrun and the
        // credit leaves them out; it leaves out the census cap as every scenario without a reservation does.
        let unjudged: Vec<(&str, Verdict)> = (report.verdicts.named().into_iter())
            .filter(|(name, _)| !config.scenario.judges(name))
            .map(|(name, verdict)| (name, verdict.clone()))
            .collect();
        let unreached = [
            ("volume kept", Verdict::Unrun(oracles::NO_CRASH)),
            ("retained set", Verdict::Unrun(oracles::UNSWEPT)),
            ("untouched shards", Verdict::Unrun(oracles::NO_NEIGHBOUR)),
            ("census cap", Verdict::Pass),
        ];
        assert_eq!(unjudged, unreached, "warm {warm}: {summary}");
        assert_eq!(
            replay(&config, &report.recording()).as_ref(),
            Ok(&report),
            "warm {warm}"
        );
        let shard = FAULTED as u32 + 1;
        let refused = &report.shards[FAULTED].blockers;
        assert_eq!(
            refused,
            &["ForeignFormat { slot: A, version: 32771 }"],
            "warm {warm}"
        );
        // The seeded capture landed at zero, below the record's first store version, whether that version names
        // the boot checkpoint or none.
        let seeded = report.evidence.captures[FAULTED].first();
        let first = report.evidence.shard_versions[FAULTED].1[0];
        assert!(first > 0, "warm {warm}");
        assert_eq!(
            seeded.map(|&(.., landed)| landed),
            Some(Some(0)),
            "warm {warm}"
        );
        assert_eq!(
            report.volumes.served_retirements,
            [(shard, 1, true)],
            "warm {warm}"
        );
        // The reconcilers' log holds no blocker for s3: no survey of the zone loop out of its warm-up named one for
        // the shard. The operator's trigger, `retirement_requested`, reads the host's count of flip requests
        // (`flip_requests` of s3's cell), which `Fleet::serve_retirement` reads too, and not the loop's status, as
        // `Scenario::EarlierFormat` states.
        let named = (report.recon.blockers.iter()).filter(|entry| entry.1 == shard);
        assert_eq!(named.count(), 0, "warm {warm}");
        // The log of created volumes names the spare by its volume ID, the one the flipped record names active.
        let spare = history(&report, shard).last().expect("s3's record").active;
        assert_eq!(
            report.volumes.created,
            [(shard, spare.as_str().to_owned())],
            "warm {warm}"
        );
        for other in (1..=report.shards.len() as u32).filter(|&other| other != shard) {
            assert_eq!(flips(&report, other), 0, "warm {warm}: shard {other}");
        }
        assert_eq!(flips(&report, shard), 1, "warm {warm}");
    }
}

/// The spare's fresh start is witnessed by the served request, the spare's cold start and the shard's first recovery,
/// on the named standby's host under a tenure the activation log names on that host. The activation log alone does
/// not witness it: a bring-up logs its activation as it starts, before its load, so a fresh attach that refused its
/// load leaves an activation with no cold start and no recovery. The three readings are of one tenure: the earlier
/// volume serves no tenure, so the shard's first recovery is the recovery of the first tenure that served the spare,
/// the tenure the cold start counts. The passing report of the warm arm, altered to lack the cold start, the
/// recovery, or both with the activation kept, to name another host in the recovery, to name in it a tenure no
/// activation names, to move that tenure's activation to another host, or to hold a recovery on another host ahead
/// of the standby's, reads the witness missing; altered to lack the served request, it reads both witnesses missing.
#[test]
fn the_spare_s_fresh_start_is_witnessed_by_its_cold_start_and_the_standby_s_recovery() {
    let report = passing(&Config::earlier_format(1, true));
    let (retired, served) = (hosts::RETIREMENT, hosts::SPARE_SERVED);
    assert_eq!(
        hosts::situations(&report),
        [(true, retired), (true, served)]
    );
    let standby = report.shards[FAULTED].standby;
    let activated = &report.shards[FAULTED].activated;
    assert!(activated.iter().any(|&(_, host)| host == standby));
    let uncold = |r: &mut Report| r.volumes.cold.clear();
    let unrecovered = |r: &mut Report| r.shards[FAULTED].recoveries.clear();
    let seeded = history(&report, S3)[0].owner;
    assert_ne!(seeded, standby);
    let elsewhere = |r: &mut Report| r.shards[FAULTED].recoveries[0].host = seeded;
    let refused = |r: &mut Report| {
        uncold(r);
        unrecovered(r);
    };
    // The legal run's one recovery of the shard is the spare's: on the standby's host, under the tenure the
    // activation log names there.
    let first = report.shards[FAULTED].recoveries[0];
    assert_eq!(report.shards[FAULTED].recoveries.len(), 1);
    assert!(activated.contains(&(first.tenure, standby)));
    // A recovery whose tenure no activation names: the cold start and the recovery are of two tenures.
    let unnamed = |r: &mut Report| r.shards[FAULTED].recoveries[0].tenure.a += 2;
    let named = |a: u64| activated.iter().any(|&(tenure, _)| tenure.a == a);
    assert!(named(first.tenure.a) && !named(first.tenure.a + 2));
    // The standby's recovery behind one on the seeded owner's host: another tenure served the spare first.
    let behind = |r: &mut Report| {
        let mut other = r.shards[FAULTED].recoveries[0];
        other.host = seeded;
        r.shards[FAULTED].recoveries.insert(0, other);
    };
    type Edit<'a> = (&'a str, &'a dyn Fn(&mut Report));
    let edits: [Edit<'_>; 6] = [
        ("no cold start", &uncold),
        ("no recovery", &unrecovered),
        ("a recovery on another host", &elsewhere),
        ("an activation whose load refused", &refused),
        ("a recovery of a tenure no activation names", &unnamed),
        ("a recovery on another host ahead of the standby's", &behind),
    ];
    for (name, edit) in edits {
        let mut altered = report.clone();
        edit(&mut altered);
        assert_eq!(altered.shards[FAULTED].activated, *activated, "{name}");
        let situations = hosts::situations(&altered);
        assert_eq!(situations, [(true, retired), (false, served)], "{name}");
        assert_eq!(hosts::expected(&altered), Verdict::Unrun(served), "{name}");
    }
    // The recovering tenure's activation logged on another host: the recovery on the standby's host is of a tenure
    // that activated elsewhere.
    let mut moved = report.clone();
    let entries = moved.shards[FAULTED].activated.iter_mut();
    (entries.filter(|(tenure, _)| *tenure == first.tenure)).for_each(|entry| entry.1 = seeded);
    assert_ne!(moved.shards[FAULTED].activated, *activated);
    let situations = hosts::situations(&moved);
    assert_eq!(situations, [(true, retired), (false, served)]);
    assert_eq!(hosts::expected(&moved), Verdict::Unrun(served));
    let mut unserved = report.clone();
    unserved.volumes.served_retirements.clear();
    let situations = hosts::situations(&unserved);
    assert_eq!(situations, [(false, retired), (false, served)]);
}

/// The generation changes of `shard`'s record history.
fn flips(report: &Report, shard: u32) -> usize {
    let windows = history(report, shard).windows(2);
    windows
        .filter(|pair| pair[0].generation != pair[1].generation)
        .count()
}

/// The control of the earlier-format scenario: under `DamagedRoot` (code 89) s3's volume keeps this build's format
/// with both roots' version fields damaged, so its root pair shows no other format. The warm boot restart goes on to its
/// load and serves s3, and the cold one refuses `Unsupported` and holds; neither raises a retirement request, the
/// operator retires no volume and s3's record never flips, so each run misses the scenario's retirement witness.
/// The warm run earns no credit for want of that witness. The cold run fails two verdicts. Its held bring-up hands
/// its host a final status whose entry names no tenure and no hold (phase `recovering`, label `held`, metadata
/// `unsupported`), which the loop reads as no device hold whether or not a report seals it, so the loop names no
/// blocker for s3 and the settle verdict fails unsettled. Its record names
/// no checkpoint over a volume whose capture the plant leaves in place, so the history oracle fails the held
/// tenure's activation as a cold start over a retained cut, which the credit reads first. Each run's report reads
/// planted.
#[test]
fn a_damaged_root_raises_no_retirement_request_and_misses_the_earlier_format_witness() {
    assert_eq!(hosts::RETIREMENT, "witness retirement-requested missing");
    let cold_start = "host loss replaced a retained cut with a cold start";
    for warm in [true, false] {
        let config = Config::earlier_format(1, warm).hostile(Plant::DamagedRoot, FAULTED as u32);
        let report = run_shared(&config).expect("a run that ends");
        let summary = report.summary();
        assert!(report.planted, "warm {warm}: {summary}");
        // The count of flip requests leaves out a shard whose volume the operator retired, and none was.
        assert!(report.volumes.lost.is_empty(), "warm {warm}: {summary}");
        assert_eq!(
            report.evidence.volumes.flip_requests, 0,
            "warm {warm}: {summary}"
        );
        assert!(report.volumes.served_retirements.is_empty(), "warm {warm}");
        assert_eq!(flips(&report, FAULTED as u32 + 1), 0, "warm {warm}");
        assert_eq!(
            hosts::expected(&report),
            Verdict::Unrun(hosts::RETIREMENT),
            "warm {warm}: {summary}"
        );
        let blockers = &report.shards[FAULTED].blockers;
        let at = format!("shard {}", FAULTED + 1);
        match warm {
            true => {
                assert!(blockers.is_empty(), "{blockers:?}");
                assert_eq!(
                    report.credit(),
                    Verdict::Unrun(hosts::RETIREMENT),
                    "{summary}"
                );
            }
            false => {
                assert!(
                    !blockers.is_empty()
                        && (blockers.iter())
                            .all(|b| b == "Unsupported { slot: A, version: 32771 }"),
                    "{blockers:?}"
                );
                let unsettled = Verdict::Fail(oracles::UNSETTLED, at.clone());
                assert_eq!(report.verdicts.settles, unsettled, "{summary}");
                assert_eq!(report.credit(), Verdict::Fail(cold_start, at), "{summary}");
            }
        }
    }
}

/// `DamagedRoot` at a cell whose seed holds no earlier format rewrites no seed: the run is the legal run of the
/// earlier-format scenario, which meets its outcome and both witnesses, and its report reads unplanted.
#[test]
fn a_damaged_root_plant_at_a_cell_that_holds_no_earlier_format_plants_nothing() {
    let config = Config::earlier_format(1, true).hostile(Plant::DamagedRoot, BESIDE as u32);
    let report = run_shared(&config).expect("a run that ends");
    assert!(!report.planted, "{}", report.summary());
    assert_eq!(hosts::expected(&report), Verdict::Pass);
}

/// A replacement volume starts its cell's attempt counts again. In the lone-loss run, H0's held takeover of s3
/// counts as one attempt on the lost volume. The reconciler assigns the replacement to H1, which activates it by the
/// fresh path and serves. A hold of H1's next incarnation then reads two attempts, the fresh activation and the
/// hold.
#[test]
fn a_hold_on_a_replacement_volume_counts_from_its_fresh_activation() {
    use crate::failover::report::RecoveryRefusal;
    use crate::failover::restart::Check;
    use crate::storage::store::StoreError;
    let config = Config::lost_alone(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _agent = super::AgentPlant::set(&config);
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        let member = fleet.cells[FAULTED].holder;
        assert_eq!(
            fleet.topology.members[member].host.get(),
            H1,
            "the loop's Replace names H1 while H0's takeover waits for the fence's mark of H3's entry"
        );
        let held_on_the_lost_volume = (fleet.log.takeovers.iter())
            .any(|attempt| (attempt.shard, attempt.host) == (S3, H0) && attempt.refused.is_some());
        assert!(held_on_the_lost_volume, "{:?}", fleet.log.takeovers);
        assert!(fleet.cells[FAULTED].cold, "s3 serves from its replacement");
        let target = crate::failover::retire::Target::of(&fleet.record_now(FAULTED));
        let refusal = RecoveryRefusal::from(&crate::failover::restart::Refused {
            check: Check::Bump(StoreError::Unknown),
            flip: None,
            recovery: Some(target),
        });
        fleet.held(FAULTED, member, volumes::Held::of_restart(Some(refusal)));
        let idle: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let mut holds = fleet.holds(&idle, member);
        let (_, held, _) = holds.find(|(at, ..)| *at == FAULTED).expect("the hold");
        assert_eq!(
            held.status().recovery(0).attempts,
            Some(2),
            "the fresh activation and the hold, and none of the lost volume's attempts"
        );
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// The agreed property `admitted-set-enrollment-is-not-ownership` over the fleet, on `small` with one reconciler:
/// after its volume write commits, a standby's attach record reads the shard record again and returns no witness
/// unless that record still names the volume active. s3's volume holds an earlier build's format and s3 names no
/// standby, so s3's boot restart parks with its retirement request while the zone loop, which reads no request for
/// the shard, reserves a standby and plans its attach record. At that step the operator's exit B flips s3 to a
/// spare, and the flip's shard write, parked in the store, applies behind the step's reads and ahead of its volume
/// write. The step's write commits the standby's attach entry on the displaced volume, its row waits
/// `OwnerNotReady` and no attach request follows for that volume; the operator retires the displaced volume, the
/// spare's host serves s3 cold and the loop names a standby on the spare. The run earns credit, meets its catalog
/// entry and replays to an equal report.
#[test]
fn a_flip_across_a_standby_s_attach_record_leaves_its_entry_and_returns_no_witness() {
    use crate::failover::records::VolumeState;
    use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
    use crate::failover::zone_loop::plan::Step;
    let config = Config::standby_across_flip(1);
    let report = run_shared(&config).expect("a run that ends");
    let summary = report.summary();
    assert_eq!(hosts::expected(&report), Verdict::Pass, "{summary}");
    assert_eq!(report.credit(), Verdict::Pass, "{summary}");
    let entry = catalog::Entry::new("standby-across-flip", config);
    let replayed = replay(&config, &report.recording());
    assert_eq!(entry.credited(&report, &replayed), Ok(()), "{summary}");
    let reached = [
        (true, hosts::RETIREMENT),
        (true, hosts::SPARE_SERVED),
        (true, hosts::FLIP_ACROSS),
        (true, hosts::RECORD_REFUSED),
    ];
    assert_eq!(hosts::situations(&report), reached);
    let across = report.recon.across.expect("the operator's flip");
    assert_eq!((across.shard, across.host.get()), (S3, H0));
    assert!(across.crossed, "{across:?}");
    let refused = StepVerdict::Wait(Reason::OwnerNotReady);
    assert_eq!(across.verdict, Some(refused));
    assert_eq!(
        across.requests, 0,
        "no attach request names the displaced volume"
    );
    // The step's row is the one attach record the loop planned on the displaced volume, and it did not advance.
    let records: Vec<_> = (report.recon.outcomes.iter())
        .filter(|row| {
            matches!(row.step, Step::RecordAttach { shard, host, .. }
                if shard.get() == S3 && host == across.host)
        })
        .map(|row| (row.round, row.verdict))
        .collect();
    assert_eq!(records, [(across.round, refused)]);
    // One flip moved s3, to the spare on the host the step recorded, and the displaced volume's stored record reads
    // retired with that host's attach entry, which the step's write left there.
    assert_eq!(flips(&report, S3), 1);
    let versions = history(&report, S3);
    let (first, last) = (versions[0], versions[versions.len() - 1]);
    assert_eq!(across.volume, first.active);
    assert_ne!(last.active, across.volume);
    assert_eq!(last.owner, across.host);
    assert_eq!(report.volumes.served_retirements, [(S3, 1, true)]);
    let volumes = report.evidence.volume_histories.iter();
    let displaced = volumes
        .filter(|(volume, _)| *volume == across.volume)
        .filter_map(|(_, versions)| versions.last())
        .map(|(_, held)| (held.state, held.live(across.host).is_some()))
        .collect::<Vec<_>>();
    assert_eq!(displaced, [(VolumeState::Retired, true)]);
}

/// Controls of the standby-across-flip outcome, each over the passing report of root 1 with one field altered: a
/// step's row that advanced fails the run by the witness rule's text, a flip that did not land inside the step
/// leaves the crossing unreached, and a step's row that waits on another reason, or that the tick did not log,
/// leaves the refusal unreached.
#[test]
fn a_witness_on_the_displaced_volume_fails_the_standby_across_flip_by_its_rule() {
    use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
    let report = passing(&Config::standby_across_flip(1));
    let across = report.recon.across.expect("the operator's flip");
    let altered = |edit: &dyn Fn(&mut reconcile::Across)| {
        let mut report = report.clone();
        let mut across = across;
        edit(&mut across);
        report.recon.across = Some(across);
        hosts::expected(&report)
    };
    let advanced = altered(&|across| across.verdict = Some(StepVerdict::Advance));
    let rule = "a standby's attach record returned its witness on a volume a flip displaced";
    assert_eq!(hosts::DISPLACED_WITNESS, rule);
    let at = format!("shard {S3} host {H0} round {}", across.round);
    assert_eq!(advanced, Verdict::Fail(rule, at));
    let uncrossed = altered(&|across| across.crossed = false);
    assert_eq!(uncrossed, Verdict::Unrun(hosts::FLIP_ACROSS));
    let moved = altered(&|across| across.verdict = Some(StepVerdict::Wait(Reason::Moved)));
    assert_eq!(moved, Verdict::Unrun(hosts::RECORD_REFUSED));
    let unlogged = altered(&|across| across.verdict = None);
    assert_eq!(unlogged, Verdict::Unrun(hosts::RECORD_REFUSED));
    // A report with no crossing reads the spare's service unreached ahead of it: the witness names the host the
    // step recorded.
    let mut none = report.clone();
    none.recon.across = None;
    assert_eq!(hosts::expected(&none), Verdict::Unrun(hosts::SPARE_SERVED));
}

/// The standing stall history leaves the fleet's rerun arm off: the report of its script played with the switch
/// set off by hand equals the standing history's, but for the mark a played script leaves on its alarm log
/// (`AlarmLog::scripted`). A seeded fleet whose switch stood on would read another report on the standing side
/// of the comparison, and a played script that differed from the scenario's on the other.
#[test]
fn the_standing_stall_history_reads_the_report_of_its_script_with_the_rerun_arm_off() {
    let config = Config::stall(1);
    let standing = passing(&config);
    let script = Scenario::Stall.episodes(false);
    let off = super::host_tests::played_rerunning(&config, script, None);
    let mut off = off.expect("a run inside the limits");
    assert!(off.alarm_log.scripted && !standing.alarm_log.scripted);
    off.alarm_log.scripted = false;
    assert_eq!(off, standing);
    assert_eq!(off.digest(), standing.digest());
}

/// The stall of cell `at`'s volume at `trigger` with no heal: the volume completes no command to the end of the
/// run.
fn stalled_for_good(at: usize, trigger: super::faults::Trigger) -> super::faults::Episode {
    super::faults::Episode {
        trigger,
        scope: Vec::new(),
        action: super::faults::Action::Stall(at),
        heal: None,
    }
}

/// The rows of the shipped alarm catalog that fired over `report`'s sealed reports and statuses, each with the
/// count of its firings, by the fleet's alarm evaluation ([`super::alarms::fired`]). A played script's alarm set
/// is not judged ([`super::alarms::verdict`]). The count rests on one premise, which the helper asserts: the
/// readers accept every sealed record of the log.
fn fired_rows(report: &Report) -> std::collections::BTreeMap<String, usize> {
    let (inputs, refused) = super::alarms::inputs(&report.alarm_log);
    assert_eq!(
        refused, 0,
        "premise: the alarm readers accept every sealed record of the log"
    );
    let catalog = crate::failover::report::alarm_tests::catalog();
    let mut rows = std::collections::BTreeMap::new();
    for fired in super::alarms::fired(&catalog, &inputs) {
        *rows.entry(fired.row).or_insert(0) += 1;
    }
    rows
}

/// The attempts a shard record consumed along `versions`, each given as its generation and its attempts, oldest
/// first: the sum of the rises of the count from each version to the next, a version of a new generation counting
/// from zero as a replacement's record does. It reads `None` where the count falls inside one generation, and
/// where the sum of the rises passes the count's range. A list of no version or of one version holds no rise and
/// reads zero.
fn attempts_consumed<G: PartialEq>(versions: &[(G, u32)]) -> Option<u32> {
    versions.windows(2).try_fold(0u32, |sum, pair| {
        let base = match pair[0].0 == pair[1].0 {
            true => pair[0].1,
            false => 0,
        };
        sum.checked_add(pair[1].1.checked_sub(base)?)
    })
}

/// The attempts a shard record consumed from a stall on: [`attempts_consumed`] over `versions` from the one at
/// the stall, where `from` is the count of versions the record held when the stall began, as the volume log
/// keeps it (`VolumeLog::stall_versions`), so the version at the stall is the `from`-th, the last one committed
/// ahead of the stall, and each rise behind it counts. A start count that passes the history's length names no
/// version, and no figure is read.
fn consumed_from<G: PartialEq>(versions: &[(G, u32)], from: usize) -> Option<u32> {
    let at_stall = from.saturating_sub(1);
    if at_stall >= versions.len() {
        return None;
    }
    attempts_consumed(&versions[at_stall..])
}

/// The attempts a record consumed are the rises of its count along its versions, a new generation counting from
/// zero ([`attempts_consumed`]), and the sum from a stall on starts at the version that stood when the stall
/// began ([`consumed_from`]). Each row is worked by hand from that rule: a list that gains inside one
/// generation, changes generation and gains again, once with the new generation's count above the last one and
/// once below it; a list whose count falls inside one generation, which reads `None`; a list whose rises sum
/// past the count's range, which reads `None`; and the list of no version and of one version, which hold no
/// rise. Three wrong forms fail the rows. The last count less the first reads 4 where the first row consumed 8,
/// underflows on the second and reads 1 where the count fell. A checked difference of the last count and the
/// first, which reads no generation, reads `Some(4)`, `None` and `Some(1)` on those three rows, and `None` for
/// the list of no version. An unchecked sum of the rises overflows on the row past the range, and reads
/// `Some(0)` there where it wraps. The rows of the sum from a stall give the count of versions that stood when
/// the stall began: a sum that started one version late would read 3 where two versions stood, and 5 where one
/// did.
#[test]
fn the_attempts_a_record_consumed_sum_its_rises_and_count_a_new_generation_from_zero() {
    // Each version as its generation and its attempts, oldest first.
    let consumed = |versions: &[(u8, u32)]| attempts_consumed(versions);
    // 3 to 4 is one, the new generation's 5 counts from zero as five, and 5 to 7 is two.
    let above = [(1, 3), (1, 4), (2, 5), (2, 7)];
    assert_eq!(
        consumed(&above),
        Some(8),
        "gains, a new generation above the last count, gains"
    );
    // 3 to 6 is three, the new generation's 1 counts from zero as one, and 1 to 2 is one.
    let below = [(1, 3), (1, 6), (2, 1), (2, 2)];
    assert_eq!(
        consumed(&below),
        Some(5),
        "gains, a new generation below the last count, gains"
    );
    let falls = [(1, 3), (1, 5), (1, 4)];
    assert_eq!(
        consumed(&falls),
        None,
        "a count that falls inside one generation"
    );
    // Zero to the largest count is the largest count, and the new generation's 1 counts from zero as one: the
    // sum is one past the count's range.
    let past = [(1, 0), (1, u32::MAX), (2, 1)];
    assert_eq!(
        consumed(&past),
        None,
        "rises that sum past the count's range"
    );
    assert_eq!(consumed(&[]), Some(0), "no version");
    assert_eq!(consumed(&[(1, 7)]), Some(0), "one version");
    // Two versions stood when the stall began, so the second is the version at the stall: 4 to 6 is two and 6 to
    // 9 is three. With one version standing, the first is at the stall, and 3 to 4 is one more.
    let stalled = [(1, 3), (1, 4), (1, 6), (1, 9)];
    assert_eq!(
        consumed_from(&stalled, 2),
        Some(5),
        "from the second version"
    );
    assert_eq!(
        consumed_from(&stalled, 1),
        Some(6),
        "from the first version"
    );
}

/// The figure lines read the attempts consumed as the sum of the rises from the version at the stall
/// ([`consumed_from`]), over a record that changes generation behind its stall and ends below its count at the
/// stall. A copy of the standing stall history's report is edited as the case of the outcome read past a rule
/// edits one: s3's record takes one more version, of the next generation with one attempt, and the shard reports
/// that count. The record's versions then read, as generation and attempts, (3, 4), (3, 5), (3, 5), (3, 5),
/// (3, 6), (3, 7), (3, 7), (3, 7), (3, 7) and (4, 1), and four versions stood when the stall began, so the
/// version at the stall counts 5. The third line of [`rerun_figures`] reads 3 attempts consumed. A line that read
/// the shard's reported count less the count at the stall would take 5 from 1, which underflows.
#[test]
fn the_figure_lines_read_the_attempts_consumed_as_the_sum_of_the_rises_across_a_new_generation() {
    use crate::net::ownership::ShardGeneration;
    let mut report = passing(&Config::stall(1));
    let versions = &mut report.evidence.histories[FAULTED].1;
    let last = *versions.last().expect("a version of s3's record");
    let generation = ShardGeneration::new(last.generation.get() + 1);
    versions.push(ShardRecord {
        generation: generation.expect("a next generation"),
        attempts: 1,
        ..last
    });
    report.shards[FAULTED].attempts = 1;
    let counts: Vec<(u64, u32)> = (history(&report, S3).iter())
        .map(|version| (version.generation.get(), version.attempts))
        .collect();
    let standing = [4, 5, 5, 5, 6, 7, 7, 7, 7].map(|attempts| (3, attempts));
    let edited: Vec<(u64, u32)> = standing.into_iter().chain([(4, 1)]).collect();
    let stalls = report.volumes.stall_versions.iter();
    let began: Vec<(u32, usize)> = stalls.map(|&(of, from, _)| (of, from)).collect();
    assert_eq!(
        (counts, began),
        (edited, vec![(S3, 4)]),
        "premise: the edited record's versions, and the four that stood when its stall began"
    );
    // By hand: behind the stall's start the count rises by 1 and by 1 in generation 3, and the next counts 1 from zero.
    let lines = rerun_figures("an edited report", &report, FAULTED);
    let consumed = ", consumed Some(3) attempts from its stall ";
    assert!(lines[2].contains(consumed), "{}", lines[2]);
}

/// The outcome read with rules passed over ([`hosts::expected_past`]) names the first rule that fails and is not
/// passed over, and with no rule named it is the outcome every credit reads ([`hosts::expected`]). The standing
/// stall history's report passes. Two edits of a copy fail one rule each, as the standing cases of those rules
/// edit a report: a stall window that closes outside the shard's history fails the stall rule
/// ([`hosts::MOVED_TWICE`]), and one rerun counted with no free tenure slot fails the rule of the slots
/// ([`hosts::UNSLOTTED`]), which the outcome judges behind the stall rule. With no rule passed over, and with
/// the rule of the slots alone passed over, the outcome names the stall rule; with the stall rule passed over it
/// names the rule of the slots; with both passed over it names neither. A reading that passed over no rule, or
/// every rule behind the stall rule, fails the case.
#[test]
fn the_outcome_read_past_a_rule_names_the_first_failing_rule_that_is_not_passed_over() {
    let standing = passing(&Config::stall(1));
    assert_eq!(hosts::expected(&standing), Verdict::Pass);
    let mut failing = standing.clone();
    let stalled = failing.volumes.stall_versions[0].0;
    let recorded = history(&failing, stalled).len();
    failing.volumes.stall_versions[0].2 = Some(recorded + 1);
    failing.hosts.unslotted = 1;
    let outside = format!("shard {stalled} holds a stall window outside its history");
    let moved = Verdict::Fail(hosts::MOVED_TWICE, outside);
    let unslotted = Verdict::Fail(hosts::UNSLOTTED, "1 reruns".to_owned());
    assert_eq!(hosts::expected(&failing), moved);
    assert_eq!(hosts::expected_past(&failing, &[]), moved);
    assert_eq!(hosts::expected_past(&failing, &[hosts::UNSLOTTED]), moved);
    assert_eq!(
        hosts::expected_past(&failing, &[hosts::MOVED_TWICE]),
        unslotted
    );
    let behind = hosts::expected_past(&failing, &[hosts::MOVED_TWICE, hosts::UNSLOTTED]);
    assert!(behind != moved && behind != unslotted, "{behind:?}");
}

/// The figure lines of a stall history, under the rerun arm or with it off, over `report`, for the shard of cell
/// `at`: how the run ended, the report's own summary line with each verdict and the credit, the shard's owner
/// changes, the attempts its record consumed from its first stall on and the attempts the shard reports, the
/// host log's count of reruns, the starts behind a `Held` end with those that stand more than the arm's rounds
/// behind the start ahead of them, the verdict on the retained set with the shard's activations, the fired
/// alarm rows, and the rules the scenario's outcome judges behind its stall rule. The attempts consumed are the
/// rises of the count along the record's versions from the one at the stall ([`consumed_from`]), and read
/// `None` where no stall is logged for the shard, where the stall's start count passes the history's length, so
/// that no version stands at the stall, where the count falls inside one generation, and where the sum passes
/// the count's range.
///
/// Where nothing that the report's credit reads ahead of the scenario's outcome fails, the credit names
/// the first rule of the outcome that fails and no rule behind it. The last line therefore lists each rule
/// the outcome judges behind the stall rule, to the host health rule, with the figure the rule read and
/// its verdict ([`hosts::behind_stall`]), and then what the outcome reads with the stall rule and each
/// listed rule that fails passed over ([`hosts::expected_past`]): the first rule behind them that fails,
/// the first witness the scenario misses, or a pass. The line asserts nothing on a rule.
fn rerun_figures(name: &str, report: &Report, at: usize) -> Vec<String> {
    let shard = &report.shards[at];
    let number = shard.placement.shard.get();
    let versions = history(report, number);
    let stalls = report.volumes.stall_versions.iter();
    let stalled = stalls
        .filter(|(of, ..)| *of == number)
        .map(|(_, from, _)| *from);
    let counts: Vec<_> = (versions.iter())
        .map(|version| (version.generation, version.attempts))
        .collect();
    let consumed = (stalled.min()).and_then(|from| consumed_from(&counts, from));
    let behind = super::host_tests::starts_behind_a_hold(shard);
    let due = super::host_tests::HELD_RERUN_ROUNDS;
    let late = behind.iter().filter(|(_, held, next)| *next > held + due);
    let judged = hosts::behind_stall(report);
    let failing = judged.iter().filter(|(.., failed)| failed.is_some());
    let past: Vec<&'static str> = std::iter::once(hosts::MOVED_TWICE)
        .chain(failing.map(|(rule, ..)| *rule))
        .collect();
    let rules: Vec<String> = (judged.iter())
        .map(|(rule, read, failed)| {
            let verdict = match failed {
                Some(Verdict::Fail(_, place)) => format!("FAIL at {place}"),
                Some(other) => other.word(),
                None => "pass".to_owned(),
            };
            format!("[{rule}] read {read}: {verdict}")
        })
        .collect();
    vec![
        format!(
            "fleet: {name}: ended by the fleet's own end after {} rounds: credit {}; outcome {:?}",
            report.rounds,
            report.credit().word(),
            hosts::expected(report)
        ),
        format!("fleet: {name}: summary: {}", report.summary()),
        format!(
            "fleet: {name}: shard {number} changed hands {} times, consumed {consumed:?} attempts from its stall \
             and reports attempts {}; the host log counts {} reruns",
            moves(report, number),
            shard.attempts,
            report.hosts.refused_reruns
        ),
        format!(
            "fleet: {name}: shard {number} holds {} starts behind a held end, {} of them more than {due} rounds \
             behind the start ahead of them",
            behind.len(),
            late.count()
        ),
        format!(
            "fleet: {name}: retained set {}; shard {number} activated {} tenures and served {} recoveries",
            report.verdicts.retained.word(),
            shard.activated.len(),
            shard.recoveries.len()
        ),
        format!("fleet: {name}: fired alarm rows {:?}", fired_rows(report)),
        format!(
            "fleet: {name}: behind the stall rule the outcome judges, in order: {}; with the stall rule and each of \
             these that fails passed over, the outcome reads {}",
            rules.join("; "),
            hosts::expected_past(report, &past).word()
        ),
    ]
}

/// The script of the first history of a hold under reruns: the stall scenario's stall of s3's volume with no
/// heal.
fn stall_with_no_heal() -> Vec<super::faults::Episode> {
    let booted = super::faults::Trigger::When(hosts::booted);
    vec![stalled_for_good(FAULTED, booted)]
}

/// The history of a hold under reruns beside a reconciler: on `small` with one reconciler and the rerun arm on,
/// s3's volume stalls and no heal clears it. H3's restart holds and reruns, H0 takes the shard over and its next
/// incarnation holds and reruns, and each next incarnation ends the hold of the one before it as it starts, so a
/// former owner's report stops carrying its held entry once its rerun reads another owner. That entry is the
/// fleet driver's own: as the obligation record
/// `fleet-volume-faults-retain-an-impaired-volume-and-replace-a-lone-loss-once` states, "production can publish
/// a final Held status only for a restart held on an unknown or unsent bump or for a bring-up held on a refused
/// warm load, not for a restart or takeover held at a device step", and each hold of this history stands at a
/// device step. The agreed property the run is judged against is DEVICE-FAILURE-HOLD's rule of one takeover on
/// a stalled volume, which that record holds through the fleet's standing rule [`hosts::MOVED_TWICE`]: the
/// rule judges this run, since the stall's window stays open. The case prints how the run ended with each
/// verdict and the credit, the shard's owner changes, the attempts consumed, the reruns and the fired alarm
/// rows, and asserts nothing on the rule, the credit, a verdict, a count or the end. Its premises are that the
/// run returned a report, from which the figures are read, and that the alarm readers accept every sealed
/// record of its log ([`fired_rows`]). Two more limits bound what the figures say: the
/// arm states rounds and no seconds, and a bring-up whose warm load is refused records no hold in the fleet.
#[test]
fn a_hold_on_a_stalled_volume_under_reruns_beside_a_reconciler_reports_its_figures() {
    use super::host_tests::{HELD_RERUN_ROUNDS, played_rerunning};
    let rounds = Some(HELD_RERUN_ROUNDS);
    let ran = played_rerunning(&Config::stall(1), stall_with_no_heal(), rounds);
    let report = ran.expect("premise: the run returned a report, from which the figures are read");
    for line in rerun_figures("hold under reruns", &report, FAULTED) {
        println!("{line}");
    }
}

/// The first history's script, the stall of s3's volume with no heal, played with the rerun arm off: the case
/// prints the figures the first history prints, beside which that history's figures are read, and asserts
/// nothing on them. Its premises are the first history's: the run returned a report, and the alarm readers
/// accept every sealed record of its log.
#[test]
fn a_stall_with_no_heal_and_the_rerun_arm_off_reports_its_figures() {
    let ran = super::host_tests::played_rerunning(&Config::stall(1), stall_with_no_heal(), None);
    let report = ran.expect("premise: the run returned a report, from which the figures are read");
    for line in rerun_figures("hold with the rerun arm off", &report, FAULTED) {
        println!("{line}");
    }
}

/// What the reads of a fleet at the stops of its host loop keep of a cascade of holds. A case that runs the loop
/// a round at a time reads at the stop behind each round; a recovery sweep and a takeover's drain run several
/// rounds inside one pass of the loop, so the round kept for a state is the round of the first stop that read
/// it.
#[derive(Default)]
struct Cascade {
    /// Each host whose agent read its own host unhealthy, its health bit, with the round of the first stop that
    /// read it so.
    declared: std::collections::BTreeMap<u64, u64>,
    /// The most hosts whose agents read their own host unhealthy at one stop, and the round of the first such
    /// stop.
    together: (usize, u64),
    /// Each process's first hold a stop read: the round, the host, the shard, and the shards whose serving
    /// tenure the host held at that stop.
    holds: Vec<(u64, u64, u32, Vec<u32>)>,
    /// The shards that held a serving tenure at the last read.
    served: BTreeSet<u32>,
}

/// Whether `member`'s agent reads its own host unhealthy now, its health bit, which each of its reports seals.
fn declares(fleet: &Fleet<'_>, member: usize) -> bool {
    let now = fleet.detector_now() + fleet.agent_phase(member);
    let agent = fleet.hosts[member].agent.as_ref();
    agent.is_some_and(|agent| !agent.healthy(now))
}

impl Cascade {
    /// Reads `fleet` and its live tenures at one stop of the host loop. Rounds count from the hosts' start.
    fn read(&mut self, fleet: &Fleet<'_>, live: &Live<'_>) {
        let round = fleet.round - fleet.host_start;
        let shard = |at: usize| fleet.cells[at].placement.shard.get();
        let cells = 0..fleet.cells.len();
        let members = 0..fleet.hosts.len();
        let unhealthy = members.filter(|&member| declares(fleet, member));
        let unhealthy: Vec<u64> = unhealthy
            .map(|member| fleet.hosts[member].host.get())
            .collect();
        for &host in &unhealthy {
            self.declared.entry(host).or_insert(round);
        }
        if unhealthy.len() > self.together.0 {
            self.together = (unhealthy.len(), round);
        }
        for at in cells.clone() {
            for &(member, _) in &fleet.cells[at].held {
                let host = fleet.topology.members[member].host.get();
                let listed =
                    |&(_, of, on, _): &(u64, u64, u32, Vec<u32>)| (of, on) == (host, shard(at));
                if self.holds.iter().any(listed) {
                    continue;
                }
                let serves =
                    |&other: &usize| live[other].is_some() && fleet.cells[other].holder == member;
                let served = cells.clone().filter(serves).map(shard).collect();
                self.holds.push((round, host, shard(at), served));
            }
        }
        self.served = cells.filter(|&at| live[at].is_some()).map(shard).collect();
    }
}

/// Plays `script` on `config`'s seeded fleet under the rerun arm with the host loop run a round at a time, at a
/// horizon of the round it stands in, and hands `read` the fleet and its live tenures at each stop of the loop
/// and where it ended. The run ends as the whole loop ends it: by the fleet's own end condition, or as stalled
/// at the fleet's horizon. A wait that spends its turns inside the loop stops it as stalled too and reads as one
/// more stop; the run then differs from the script played whole, which a case that steps a run compares it with.
fn played_round_by_round(
    config: &Config,
    script: Vec<super::faults::Episode>,
    mut read: impl FnMut(&Fleet<'_>, &Live<'_>),
) -> Result<Report, Stopped> {
    let rounds = Some(super::host_tests::HELD_RERUN_ROUNDS);
    let arm = |fleet: &mut Fleet<'_>| fleet.held_rerun_rounds = rounds;
    super::host_tests::played_with(config, script, arm, |fleet, live, slots| {
        let horizon = fleet.horizon;
        loop {
            let since = fleet.round - fleet.host_start;
            fleet.horizon = since.min(horizon);
            let ran = fleet.run_hosts(live, slots);
            read(fleet, live);
            if !matches!(ran, Err(Stopped::Stalled(_))) || since >= horizon {
                fleet.horizon = horizon;
                return ran;
            }
        }
    })
}

/// The waves of takeovers of `report`, a wave being the takeover periods the fleet logged in one round, as figure
/// lines: for each of the first `shown` waves behind the first, its round, its periods as shard, host and the
/// refusal its row reads at the run's end, none once the process's next incarnation acquired a tenure, and
/// the latest designation of each period's shard to its host at or ahead of that round, with the
/// verdict the reconciler log holds for that step. The designation is the write that names the taker standby,
/// ahead of which its takeover has no nomination to act on.
fn wave_lines(name: &str, report: &Report, shown: usize) -> Vec<String> {
    use crate::failover::zone_loop::plan::Step;
    let mut waves: Vec<(u64, Vec<&hosts::Attempt>)> = Vec::new();
    for attempt in &report.hosts.takeovers {
        match waves.last_mut() {
            Some((round, periods)) if *round == attempt.round => periods.push(attempt),
            _ => waves.push((attempt.round, vec![attempt])),
        }
    }
    let designated = |attempt: &hosts::Attempt, by: u64| {
        let named = |d: &&reconcile::Designation| {
            (d.shard, d.host) == (attempt.shard, attempt.host) && d.round <= by
        };
        let write = report.recon.designations.iter().rfind(named)?;
        let stepped = report.recon.outcomes.iter().rfind(|row| {
            row.round == write.round
                && matches!(row.step, Step::Designate { shard, host, .. }
                    if (shard.get(), host.get()) == (write.shard, write.host))
        });
        Some((write.round, write.repair, stepped.map(|row| row.verdict)))
    };
    let mut lines = vec![format!(
        "fleet: {name}: {} takeover periods in {} waves",
        report.hosts.takeovers.len(),
        waves.len()
    )];
    for (round, periods) in waves.iter().skip(1).take(shown) {
        let periods: Vec<_> = (periods.iter())
            .map(|of| {
                (
                    of.shard,
                    of.host,
                    of.refused.as_deref(),
                    designated(of, *round),
                )
            })
            .collect();
        lines.push(format!("fleet: {name}: wave at round {round}: {periods:?}"));
    }
    lines
}

/// The second history of a hold under reruns: on `small` with one reconciler and the rerun arm on, s0's volume
/// stalls with no heal, so the held process sits on H0, which serves s1 and s2 with standbys on other hosts, and
/// the volumes of s1 and s2 stall with no heal once H0's agent reads its host unhealthy, so the successors hold
/// at the same device step. It runs against the same agreed property as the first, DEVICE-FAILURE-HOLD's
/// rule of one takeover on a stalled volume ([`hosts::MOVED_TWICE`]), beside the planner's DEVICE-HOLD-GUARD,
/// under the same limits: the held entries its reports carry are the fleet driver's own, each hold standing at a
/// device step. The case prints the first history's figures and four more: each shard's owner changes and
/// attempts, for each process's first hold the shards its host served then and those of them with no serving
/// tenure at the end, the designation, if any, behind each period of the first six later waves of takeovers,
/// and the hosts whose agents read their own host unhealthy over the run with the most that stood so at one
/// stop. The holds and the health bits are read at the stops of the host loop, which the case runs a round at a time.
/// It asserts nothing on the rule, the credit, a verdict, a count or the end. Its premises are that the stepped
/// run returns the report of the script played whole, so the stepping and the reads changed no outcome, that
/// the run returned a report, from which the figures are read, and that the alarm readers accept every sealed
/// record of its log.
#[test]
fn a_hold_on_a_host_that_serves_other_shards_under_reruns_reports_its_cascade() {
    use super::faults::Trigger;
    let h0_declared = |fleet: &Fleet<'_>| declares(fleet, 0);
    let script = vec![
        stalled_for_good(hosts::SHARED, Trigger::When(hosts::booted)),
        stalled_for_good(hosts::SHARED + 1, Trigger::When(h0_declared)),
        stalled_for_good(hosts::SHARED + 2, Trigger::When(h0_declared)),
    ];
    let config = Config::shared_stall(1);
    let mut cascade = Cascade::default();
    let played = played_round_by_round(&config, script.clone(), |fleet, live| {
        cascade.read(fleet, live)
    });
    let rounds = Some(super::host_tests::HELD_RERUN_ROUNDS);
    let whole = super::host_tests::played_rerunning(&config, script, rounds);
    assert_eq!(
        played, whole,
        "premise: the run stepped a round at a time returns the report of the script played whole"
    );
    let report =
        played.expect("premise: the run returned a report, from which the figures are read");
    let name = "cascade under reruns";
    for line in rerun_figures(name, &report, hosts::SHARED) {
        println!("{line}");
    }
    let moved: Vec<(u32, usize, u32)> = (report.shards.iter())
        .map(|shard| (shard.placement.shard.get(), shard.attempts))
        .map(|(shard, attempts)| (shard, moves(&report, shard), attempts))
        .collect();
    println!("fleet: {name}: each shard's owner changes and attempts {moved:?}");
    for line in wave_lines(name, &report, 6) {
        println!("{line}");
    }
    for (round, host, shard, served) in &cascade.holds {
        let unserved: Vec<u32> = (served.iter().copied())
            .filter(|shard| !cascade.served.contains(shard))
            .collect();
        println!(
            "fleet: {name}: host {host} first held shard {shard} at the stop of round {round}: it served \
             {served:?} then, and {unserved:?} of them hold no serving tenure at the end"
        );
    }
    println!(
        "fleet: {name}: hosts whose agents read their host unhealthy, each with the round of the first stop \
         that read it so: {:?}; the most at one stop: {} (first at the stop of round {})",
        cascade.declared, cascade.together.0, cascade.together.1
    );
}
