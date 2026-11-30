use super::hosts::{self, HANDOFF_CELL};
use super::*;
use crate::failover::restart::{Check, Local};
use crate::host::{Exit, Refusal, Rerun};

const H1: u64 = 1002;
const H4: u64 = 1005;
const S6: u32 = HANDOFF_CELL as u32 + 1;

fn handed(report: &Report) -> &handoff::Handed {
    let handoffs = &report.hosts.handoffs;
    assert_eq!(handoffs.len(), 1, "{handoffs:?}");
    let handed = &handoffs[0];
    assert_eq!(
        (handed.shard, handed.from, handed.to, handed.committed),
        (S6, H4, H1, true),
        "{handed:?}"
    );
    assert_eq!(handed.exit, Some(Exit::Stopped));
    handed
}

fn from_transfer(report: &Report) -> Vec<ShardRecord> {
    let (_, versions) = &report.evidence.histories[HANDOFF_CELL];
    let at = (versions.iter())
        .position(|record| record.owner.get() == H1)
        .expect("a version naming the target owner");
    versions[at - 1..].to_vec()
}

/// The host and the shard of each held entry's start the host log lists ([`hosts::HostLog::held`]).
fn held(report: &Report) -> Vec<(u64, u32)> {
    let starts = report.hosts.held.iter();
    starts.map(|&(_, host, shard)| (host, shard)).collect()
}

#[test]
fn an_admitted_transfer_s_target_reads_its_role_and_serves_through_its_lineage_arm() {
    let report =
        an_admitted_transfer_s_target_reads_its_role_and_serves_through_its_lineage_arm_on(1);
    // H1's recovery counts its rounds from the round its wait read the role change, with no crash before it.
    let last = report.shards[HANDOFF_CELL].recoveries.last();
    let last = last.expect("H1's load");
    assert_eq!((last.after_crash, last.rounds), (false, 20));
}

pub(super) fn an_admitted_transfer_s_target_reads_its_role_and_serves_through_its_lineage_arm_on(
    root: u64,
) -> Report {
    let config = Config::handoff(root);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(replay(&config, &report.recording()).as_ref(), Ok(&report));
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    handed(&report);
    let versions = from_transfer(&report);
    let (outgoing, transferred) = (versions[0], versions[1]);
    assert_eq!(outgoing.owner.get(), H4);
    assert_eq!(
        (
            transferred.owner.get(),
            transferred.standby,
            transferred.attempts
        ),
        (H1, None, outgoing.attempts + 1)
    );
    assert_eq!(
        (transferred.generation, transferred.active),
        (outgoing.generation, outgoing.active)
    );
    let restarted = versions[2];
    assert_eq!(
        (restarted.owner.get(), restarted.attempts),
        (H1, transferred.attempts + 1),
        "H1's own bump opens its tenure"
    );
    let shard = &report.shards[HANDOFF_CELL];
    // H1's wait ends once, at its role read after the handoff, and the host log lists that period's role change.
    let [wait] = &shard.wait_exits[..] else {
        panic!("one ended period of H1's wait: {:?}", shard.wait_exits);
    };
    assert_eq!(
        (wait.host, &wait.exit),
        (H1, &Exit::Rerun(Rerun::RoleChanged))
    );
    assert!(handed(&report).round <= wait.round, "{wait:?}");
    assert_eq!(report.hosts.role_changes, [(wait.round, S6, H1)]);
    assert!(
        (report.volumes.arm.iter()).any(|&(of, host, _)| of == S6 && host == H1),
        "{:?}",
        report.volumes.arm
    );
    let last = shard.recoveries.last().expect("H1's load");
    assert_eq!(last.host.get(), H1);
    let (requested, served) = last.sweep.expect("H1's sweep");
    assert!(requested > 0 && requested == served, "{:?}", last.sweep);
    let hosts: Vec<u64> = shard.activated.iter().map(|(_, host)| host.get()).collect();
    assert_eq!(hosts, [H4, H1]);
    assert_eq!(handed(&report).attempts, Some(transferred.attempts));
    let (h1, _) = shard.activated[1];
    assert_eq!(
        h1,
        crate::oracle::Tenure {
            g: restarted.generation.get(),
            a: u64::from(restarted.attempts) * 2
        },
        "H1 activates at its own bump, not at the attempt the transfer wrote"
    );
    assert!(report.hosts.takeovers.is_empty());
    assert!(report.hosts.parks.is_empty(), "{:?}", report.hosts.parks);
    // The host loop ran one next incarnation for a rerun exit, the target's, on a free slot of a running host.
    let log = &report.hosts;
    assert_eq!(
        (log.refused_reruns, log.rerun_dropped, log.unslotted),
        (1, 0, 0)
    );
    report
}

/// The unwaited target's fast witness: the planned handoff's report altered so that the target reads no role change,
/// as a target whose wait stops at the transfer reads none, leaves the target-lineage witness `Unrun`. The scheduled
/// case runs the live control ([`target_unwaited_on`]) on root 1.
#[test]
fn a_handoff_report_with_no_role_change_of_its_target_reads_the_lineage_witness_unrun() {
    let report = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let mut unwaited = report.clone();
    (unwaited.hosts.role_changes).retain(|&(_, shard, _)| shard != S6);
    assert_eq!(
        hosts::TARGET_SERVED,
        "witness target-lineage-served missing"
    );
    assert_eq!(
        hosts::expected(&unwaited),
        Verdict::Unrun(hosts::TARGET_SERVED)
    );
}

/// The live control on `root`: a target whose wait stops at the transfer never serves through its lineage arm. The
/// host rules read the lineage witness missing, and the credit reads the failed settle verdict ahead of them, since
/// no owner serves s6 when the run ends.
pub(super) fn target_unwaited_on(root: u64) {
    let config = Config::handoff(root).hostile(Plant::TargetUnwaited, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted);
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun(hosts::TARGET_SERVED),
        "{}",
        report.lines().join("\n")
    );
    assert_eq!(
        report.credit(),
        Verdict::Fail(
            "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound",
            format!("shard {S6}")
        ),
        "{}",
        report.summary()
    );
    handed(&report);
    assert!(report.hosts.role_changes.is_empty());
    let hosts: Vec<u64> = (report.shards[HANDOFF_CELL].activated.iter())
        .map(|(_, host)| host.get())
        .collect();
    assert_eq!(hosts, [H4]);
}

#[test]
fn a_transfer_to_an_ended_target_parks_it_and_the_designated_host_takes_the_shard_over_warm() {
    a_transfer_to_an_ended_target_parks_it_and_the_designated_host_takes_the_shard_over_warm_on(1);
}

pub(super) fn a_transfer_to_an_ended_target_parks_it_and_the_designated_host_takes_the_shard_over_warm_on(
    root: u64,
) {
    let config = Config::handoff_ended(root);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(replay(&config, &report.recording()).as_ref(), Ok(&report));
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    assert!(handed(&report).ended);
    let versions = from_transfer(&report);
    assert_eq!(
        (versions[1].owner.get(), versions[1].standby),
        (H1, None),
        "the record names the ended target"
    );
    // The ended target writes nothing: no version names H1 at a later attempt than the transfer's.
    let bumped = (versions.iter())
        .any(|record| record.owner.get() == H1 && record.attempts != versions[1].attempts);
    assert!(!bumped, "{versions:?}");
    let parks = &report.hosts.parks;
    assert_eq!(parks.len(), 1, "{parks:?}");
    let park = &parks[0];
    assert_eq!((park.shard, park.host), (S6, H1));
    assert_eq!(
        park.exit,
        Exit::Refused(Refusal::Restart(Check::Local(Local::Ended)))
    );
    assert!(park.commands.is_empty(), "{:?}", park.commands);
    // Two next incarnations ran for a rerun exit: the target's restart that parks, and its rerun when the park ends.
    assert_eq!(report.hosts.refused_reruns, 2);
    let (left, exit) = park.left.clone().expect("the park ends at the takeover");
    assert_eq!(exit, Some(Exit::Rerun(Rerun::RoleChanged)));
    assert!(park.periods > 1 && left > park.round, "{park:?}");
    assert!(
        !(report.hosts.held.iter()).any(|&(_, host, shard)| host == H1 && shard == S6),
        "{:?}",
        report.hosts.held
    );
    assert!(report.hosts.parked_published.is_empty());
    assert_eq!(
        report.hosts.exempt,
        std::collections::BTreeSet::from([S6]),
        "H1's health bit drops once its silence passes the scaled grace"
    );
    let fresh = crate::failover::standbys::Need::Fresh;
    let designated = (report.recon.designations.iter())
        .find(|d| d.shard == S6 && d.repair == reconcile::Repair::Need(fresh))
        .expect("a fresh-host designation of s6");
    assert_eq!(
        designated.host, H4,
        "the fresh need prefers the host with a live attach, the outgoing owner"
    );
    assert!(report.hosts.nominations > 0);
    let taken: Vec<(u32, u64)> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    assert_eq!(taken, [(S6, H4)]);
    let last = report.shards[HANDOFF_CELL]
        .recoveries
        .last()
        .expect("H4's load");
    assert_eq!(last.host.get(), H4);
    let (requested, served) = last.sweep.expect("H4's sweep");
    assert!(requested > 0 && requested == served, "{:?}", last.sweep);
    assert_eq!(report.verdicts.settles, Verdict::Pass);
}

#[test]
fn control_a_restart_that_reports_after_its_ended_refusal_fails_the_parked_device_rule() {
    let config = Config::handoff_ended(1).hostile(Plant::ParkedCommand, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    let parks = &report.hosts.parks;
    assert_eq!(parks.len(), 1, "{parks:?}");
    // One Report from the restart, before the park, and one from the park's first view period.
    assert_eq!(parks[0].commands, ["report", "report"]);
    match hosts::expected(&report) {
        Verdict::Fail(rule, at) => {
            assert_eq!(
                rule,
                "a restart that refused its ended attach issued a reservation command"
            );
            assert!(at.starts_with(&format!("shard {S6} host {H1}")), "{at}");
        }
        other => panic!("{other:?}\n{}", report.lines().join("\n")),
    }
}

/// The unscaled grace's fast witness: the ended-target handoff's report altered so that s6 ends unserved with no
/// blocker, as with every agent left at its unscaled restart grace, fails F5 by `UNSETTLED`. The scheduled case
/// runs the live control ([`unscaled_grace_on`]) on root 1.
#[test]
fn an_ended_handoff_report_whose_shard_ends_unserved_with_no_blocker_fails_f5_unsettled() {
    let report = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    let judged = |report: &Report| report.judged().settles;
    assert_eq!(judged(&report), Verdict::Pass);
    let mut stranded = report.clone();
    let settled = (stranded.evidence.settled.iter_mut()).find(|of| of.shard.get() == S6);
    let settled = settled.expect("s6's settle state");
    (settled.served, settled.blocker) = (false, None);
    assert_eq!(
        judged(&stranded),
        Verdict::Fail(
            "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound",
            format!("shard {S6}")
        )
    );
}

/// The live control on `root`: a parked target whose health bit never drops leaves its shard unsettled.
pub(super) fn unscaled_grace_on(root: u64) {
    let config = Config::handoff_ended(root).hostile(Plant::UnscaledGrace, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted);
    assert!(handed(&report).ended);
    let fresh = crate::failover::standbys::Need::Fresh;
    let designated = (report.recon.designations.iter())
        .find(|d| d.shard == S6 && d.repair == reconcile::Repair::Need(fresh))
        .expect("a fresh-host designation of s6");
    assert!(
        report.rounds > designated.round + hosts::HANDOFF_GRACE_ROUNDS,
        "the run outlasts the scaled grace after the designation"
    );
    assert_eq!(
        report.verdicts.settles,
        Verdict::Fail(
            "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound",
            format!("shard {S6}")
        ),
        "{}",
        report.lines().join("\n")
    );
    let park = &report.hosts.parks[0];
    assert_eq!(park.host, H1);
    assert_eq!(
        park.exit,
        Exit::Refused(Refusal::Restart(Check::Local(Local::Ended)))
    );
    assert!(park.left.is_none(), "{park:?}");
    assert!(!report.hosts.exempt.contains(&S6));
    assert_eq!(report.hosts.nominations, 0);
    assert!(report.hosts.takeovers.is_empty());
}

#[test]
fn control_a_parked_process_that_publishes_a_status_fails_the_parked_status_rule() {
    let config = Config::handoff_ended(1).hostile(Plant::ParkedPublishes, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    match hosts::expected(&report) {
        Verdict::Fail(rule, at) => {
            assert_eq!(rule, "a parked process published a status");
            assert!(at.starts_with(&format!("shard {S6} host {H1}")), "{at}");
        }
        other => panic!("{other:?}\n{}", report.lines().join("\n")),
    }
    // The planted status carries a volume entry in phase `Held`, and H1's agent seals it into an accepted report.
    assert!(held(&report).contains(&(H1, S6)), "{:?}", report.hosts.held);
}

/// The entryless withdrawn status's fast witness: the ended-target handoff's report altered so that the parked H1
/// published one status, as a parked process that publishes an entryless withdrawn status does, fails the
/// parked-status rule. The scheduled case runs the live control ([`parked_withdraws_on`]) on root 1.
#[test]
fn an_ended_handoff_report_listing_a_status_of_the_parked_host_fails_the_parked_status_rule() {
    let report = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let mut published = report.clone();
    (published.hosts.parked_published).push((report.rounds, H1, S6));
    match hosts::expected(&published) {
        Verdict::Fail(rule, at) => {
            assert_eq!(rule, "a parked process published a status");
            assert!(at.starts_with(&format!("shard {S6} host {H1}")), "{at}");
        }
        other => panic!("{other:?}"),
    }
}

/// The live control on `root`: a parked process that publishes an entryless withdrawn status fails the parked-status
/// rule.
pub(super) fn parked_withdraws_on(root: u64) {
    let config = Config::handoff_ended(root).hostile(Plant::ParkedWithdraws, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    match hosts::expected(&report) {
        Verdict::Fail(rule, at) => {
            assert_eq!(rule, "a parked process published a status");
            assert!(at.starts_with(&format!("shard {S6} host {H1}")), "{at}");
        }
        other => panic!("{other:?}\n{}", report.lines().join("\n")),
    }
    // The planted status carries no volume entry, so H1's reports seal no held entry of s6.
    assert!(
        !held(&report).contains(&(H1, S6)),
        "{:?}",
        report.hosts.held
    );
}

/// Each handoff witness reads `Unrun` under its own name when the evidence it reads is taken out of a passing
/// report: the committed handoff, the target's role change and its lineage arm, the park's end at a role change,
/// the fresh-need designation of another host, and the nomination and the designated host's takeover.
#[test]
fn each_handoff_witness_reads_unrun_by_its_name_when_its_evidence_is_missing() {
    let plain = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    let ended = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    for report in [&plain, &ended] {
        assert_eq!(hosts::expected(report), Verdict::Pass);
    }
    let without = |report: &Report, take: fn(&mut Report)| {
        let mut altered = report.clone();
        take(&mut altered);
        hosts::expected(&altered)
    };
    type Case<'r> = (&'r Report, fn(&mut Report), &'static str);
    let cases: [Case<'_>; 8] = [
        (
            &plain,
            |r| r.hosts.handoffs[0].committed = false,
            hosts::HANDED_OFF,
        ),
        (
            &ended,
            |r| r.hosts.handoffs[0].committed = false,
            hosts::HANDED_OFF,
        ),
        (
            &plain,
            |r| r.hosts.role_changes.clear(),
            hosts::TARGET_SERVED,
        ),
        (&plain, |r| r.volumes.arm.clear(), hosts::TARGET_SERVED),
        (
            &ended,
            |r| r.hosts.parks[0].left = None,
            hosts::TARGET_PARKED,
        ),
        (
            &ended,
            |r| r.recon.designations.retain(|d| d.shard != S6),
            hosts::FRESH_DESIGNATED,
        ),
        (
            &ended,
            |r| r.hosts.nominations = 0,
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| r.hosts.takeovers.clear(),
            hosts::DESIGNATED_RECOVERED,
        ),
    ];
    for (at, (report, take, witness)) in cases.into_iter().enumerate() {
        assert_eq!(without(report, take), Verdict::Unrun(witness), "case {at}");
    }
}

/// A handoff scripts its target's `Rerun(RoleChanged)` and no other: the scripted and the planned handoff pass with
/// the one ended period of the target's wait, and each report fails the wait-exit rule at that period once the
/// handoff's row is gone, names another shard or another target, or is later than the period, once the row's
/// outgoing host is a host the record's transfer did not move the shard from, a third host or the target itself, and
/// once the shard's history holds no version naming the target owner directly after one naming the outgoing host,
/// with a third host in the outgoing host's versions or the outgoing host in the target's. The planned handoff's row
/// is its transfer, which also scripts nothing while the sink handed it to no tenure. A period of another host fails
/// too: no handoff names that host its target, and no transfer moved the shard from the outgoing host to itself. A
/// history that keeps both owners' versions scripts nothing either once a third host's version lies between the
/// outgoing host's and the target's, or once the versions stand in the opposite order. And a handoff scripts no
/// `Rerun(Records)`: the scripted handoff's report fails at its target's entry once that entry reads that exit.
#[test]
fn a_handoff_scripts_its_target_s_role_change_only_through_its_own_row_and_the_record_s_transfer() {
    const H0: u64 = 1001;
    const H5: u64 = 1006;
    const HANDED: usize = hosts::HANDED;
    const S3: u32 = HANDED as u32 + 1;
    assert_eq!(
        hosts::WAIT_EXIT,
        "a standby's wait with no witness ended at a rerun exit its scenario does not script"
    );
    let scripted = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    let planned = run_shared(&Config::planned_handoff(1)).expect("a run inside the limits");
    let changed = Exit::Rerun(Rerun::RoleChanged);
    for (report, cell, target) in [(&scripted, HANDOFF_CELL, H1), (&planned, HANDED, H5)] {
        assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
        assert_eq!(hosts::unscripted_wait(report), None);
        let [wait] = &report.shards[cell].wait_exits[..] else {
            panic!("one ended period: {:?}", report.shards[cell].wait_exits);
        };
        assert_eq!((wait.host, &wait.exit), (target, &changed));
    }
    // The rule's failure at the ended period of `cell`'s wait in `report`.
    let failure = |report: &Report, cell: usize| {
        let wait = &report.shards[cell].wait_exits[0];
        let place = format!(
            "shard {} host {} round {} exit Rerun(RoleChanged)",
            cell + 1,
            wait.host,
            wait.round
        );
        Verdict::Fail(hosts::WAIT_EXIT, place)
    };
    handed(&scripted);
    let [transfer] = planned.waves.transfers[..] else {
        panic!("one transfer: {:?}", planned.waves.transfers);
    };
    assert_eq!((transfer.shard, transfer.from, transfer.to), (S3, H0, H5));
    type Case<'r> = (&'r Report, usize, fn(&mut Report));
    let cases: [Case<'_>; 18] = [
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs.clear()),
        (&scripted, HANDOFF_CELL, |r| {
            r.hosts.handoffs[0].shard = S6 - 1;
        }),
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs[0].to = H4),
        (&scripted, HANDOFF_CELL, |r| {
            r.hosts.handoffs[0].round = r.shards[HANDOFF_CELL].wait_exits[0].round + 1;
        }),
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs[0].from = H0),
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs[0].from = H1),
        (&scripted, HANDOFF_CELL, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDOFF_CELL];
            let outgoing = versions.iter_mut().filter(|v| v.owner.get() == H4);
            outgoing.for_each(|v| v.owner = crate::failover::sim::host(H0));
        }),
        (&scripted, HANDOFF_CELL, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDOFF_CELL];
            let target = versions.iter_mut().filter(|v| v.owner.get() == H1);
            target.for_each(|v| v.owner = crate::failover::sim::host(H4));
        }),
        (&scripted, HANDOFF_CELL, |r| {
            r.shards[HANDOFF_CELL].wait_exits[0].host = H4;
        }),
        (&planned, HANDED, |r| r.waves.transfers.clear()),
        (&planned, HANDED, |r| r.waves.transfers[0].shard = S3 - 1),
        (&planned, HANDED, |r| r.waves.transfers[0].to = H0),
        (&planned, HANDED, |r| {
            r.waves.transfers[0].handed = Some(r.shards[HANDED].wait_exits[0].round + 1);
        }),
        (&planned, HANDED, |r| r.waves.transfers[0].handed = None),
        (&planned, HANDED, |r| r.waves.transfers[0].from = H1),
        (&planned, HANDED, |r| r.waves.transfers[0].from = H5),
        (&planned, HANDED, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDED];
            let outgoing = versions.iter_mut().filter(|v| v.owner.get() == H0);
            outgoing.for_each(|v| v.owner = crate::failover::sim::host(H1));
        }),
        (&planned, HANDED, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDED];
            let target = versions.iter_mut().filter(|v| v.owner.get() == H5);
            target.for_each(|v| v.owner = crate::failover::sim::host(H0));
        }),
    ];
    for (at, (report, cell, alter)) in cases.into_iter().enumerate() {
        let mut altered = report.clone();
        alter(&mut altered);
        assert_eq!(
            hosts::expected(&altered),
            failure(&altered, cell),
            "case {at}"
        );
    }
    // The history's pair is the target's version directly after the outgoing host's. Each history below keeps the
    // versions of both owners: one with a third host's version between the two, one in the opposite order.
    let mut between = scripted.clone();
    let (_, versions) = &mut between.evidence.histories[HANDOFF_CELL];
    let at = (versions.iter()).position(|v| v.owner.get() == H1);
    let at = at.expect("the transfer's version");
    let mut third = versions[at - 1];
    third.owner = crate::failover::sim::host(H0);
    versions.insert(at, third);
    let mut reversed = planned.clone();
    reversed.evidence.histories[HANDED].1.reverse();
    for (altered, cell, from, to) in [
        (&between, HANDOFF_CELL, H4, H1),
        (&reversed, HANDED, H0, H5),
    ] {
        let (_, versions) = &altered.evidence.histories[cell];
        let owned = |host: u64| versions.iter().any(|v| v.owner.get() == host);
        assert!(owned(from) && owned(to), "{versions:?}");
        assert_eq!(
            hosts::unscripted_wait(altered),
            Some(failure(altered, cell)),
            "shard {}",
            cell + 1
        );
    }
    let mut records = scripted.clone();
    records.shards[HANDOFF_CELL].wait_exits[0].exit = Exit::Rerun(Rerun::Records);
    let round = records.shards[HANDOFF_CELL].wait_exits[0].round;
    let place = format!("shard {S6} host {H1} round {round} exit Rerun(Records)");
    assert_eq!(
        hosts::expected(&records),
        Verdict::Fail(hosts::WAIT_EXIT, place)
    );
}

/// A handoff scripts its target's `Rerun(RoleChanged)` only on evidence that its transfer committed. On H0's loss H3
/// takes s0 over from H0: s0's history holds a version naming H3 owner directly after one naming H0, and the passing
/// report lists no handoff. With a period of H3's wait ended `Rerun(RoleChanged)`, that report fails the wait-exit
/// rule beside a host-log row of a handoff of s0 from H0 to H3 whose transfer committed nothing, and beside a wave-log
/// transfer the sink handed that stopped no tenure and whose write no fault cell's store took. The scripted
/// handoff's row scripts nothing once it names no committed attempt counter, or another counter than the history's
/// version naming its target. The planned handoff's transfer scripts nothing once it stopped no tenure; it then
/// scripts the exit again beside a fault cell's transfer write that reached the store, and not beside a transfer
/// write that did not or beside a write of another step that did.
#[test]
fn a_handoff_scripts_its_target_s_role_change_only_on_evidence_that_its_transfer_committed() {
    use super::handoff_faults::{Answered, Reply, Step};
    const H0: u64 = 1001;
    const H3: u64 = 1004;
    const HANDED: usize = hosts::HANDED;
    assert_eq!(
        hosts::WAIT_EXIT,
        "a standby's wait with no witness ended at a rerun exit its scenario does not script"
    );
    let changed = Exit::Rerun(Rerun::RoleChanged);
    // The rule's failure at the first ended period of `cell`'s wait in `report`.
    let failure = |report: &Report, cell: usize| {
        let wait = &report.shards[cell].wait_exits[0];
        let place = format!(
            "shard {} host {} round {} exit Rerun(RoleChanged)",
            cell + 1,
            wait.host,
            wait.round
        );
        Some(Verdict::Fail(hosts::WAIT_EXIT, place))
    };
    let lost = run_shared(&Config::host_loss(1)).expect("a run inside the limits");
    assert_eq!(lost.credit(), Verdict::Pass, "{}", lost.summary());
    assert!(lost.hosts.handoffs.is_empty() && lost.waves.transfers.is_empty());
    let (_, versions) = &lost.evidence.histories[0];
    let taken =
        (versions.windows(2)).any(|pair| pair[0].owner.get() == H0 && pair[1].owner.get() == H3);
    assert!(taken, "H3's takeover of s0 from H0: {versions:?}");
    let mut ended = lost.clone();
    ended.shards[0].wait_exits.push(owners::WaitExit {
        round: 0,
        host: H3,
        exit: changed,
    });
    let mut refused = ended.clone();
    refused.hosts.handoffs.push(handoff::Handed {
        round: 0,
        shard: 1,
        from: H0,
        to: H3,
        tenure: crate::oracle::Tenure { g: 0, a: 0 },
        attempts: None,
        ended: false,
        committed: false,
        exit: None,
        refused: Some("the target holds no enrolled pair".to_owned()),
    });
    let mut unwritten = ended.clone();
    unwritten.waves.transfers.push(waves::Transfer {
        round: 0,
        shard: 1,
        from: H0,
        to: H3,
        handed: Some(0),
        stopped: None,
    });
    for (at, altered) in [&ended, &refused, &unwritten].into_iter().enumerate() {
        assert_eq!(
            hosts::unscripted_wait(altered),
            failure(altered, 0),
            "case {at}"
        );
    }
    let scripted = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    let planned = run_shared(&Config::planned_handoff(1)).expect("a run inside the limits");
    for report in [&scripted, &planned] {
        assert_eq!(hosts::unscripted_wait(report), None);
    }
    let named = handed(&scripted).attempts.expect("a committed counter");
    let (_, versions) = &scripted.evidence.histories[HANDOFF_CELL];
    let target: Vec<u32> = (versions.windows(2))
        .filter(|pair| pair[0].owner.get() == H4 && pair[1].owner.get() == H1)
        .map(|pair| pair[1].attempts)
        .collect();
    assert_eq!(target, [named], "{versions:?}");
    for (at, attempts) in [None, Some(named + 1)].into_iter().enumerate() {
        let mut altered = scripted.clone();
        altered.hosts.handoffs[0].attempts = attempts;
        assert_eq!(
            hosts::unscripted_wait(&altered),
            failure(&altered, HANDOFF_CELL),
            "case {at}"
        );
    }
    assert!(planned.waves.transfers[0].stopped.is_some() && planned.waves.answered.is_empty());
    let mut unstopped = planned.clone();
    unstopped.waves.transfers[0].stopped = None;
    assert_eq!(
        hosts::unscripted_wait(&unstopped),
        failure(&unstopped, HANDED)
    );
    let answer = |step, wrote| {
        let mut altered = unstopped.clone();
        let reply = Reply::Unknown;
        altered.waves.answered = vec![Answered { step, reply, wrote }];
        altered
    };
    assert_eq!(hosts::unscripted_wait(&answer(Step::Transfer, true)), None);
    for (at, (step, wrote)) in [(Step::Transfer, false), (Step::Certify, true)]
        .into_iter()
        .enumerate()
    {
        let altered = answer(step, wrote);
        assert_eq!(
            hosts::unscripted_wait(&altered),
            failure(&altered, HANDED),
            "case {at}"
        );
    }
}
