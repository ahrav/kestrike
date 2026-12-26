//! A restart that holds on a bump whose reply is unknown publishes its hold, and its host reads unhealthy to its
//! standbys, which take its shards over. The cases read two parts of the harness that release such a hold: the
//! zone's hosts read the record a committed bump moved, so the standby's nomination names the record's current
//! tenure, and the draw's slot ledger charges a tenure slot to each standby that takes a held host's shards.

use super::cycles::{Kind, Kinds};
use super::*;

/// The `large` drawn cycles of `root` over the kinds of [`Kinds::ELEVEN`] and restarts with an unknown bump reply.
fn unknown_restarts(root: u64) -> Config {
    Config {
        drawn: Kinds::ELEVEN.with(Kind::RestartUnknown),
        ..Config::large(root)
    }
}

fn shard(report: &Report, shard: u32) -> &ShardReport {
    let mut shards = report.shards.iter();
    shards
        .find(|of| of.placement.shard.get() == shard)
        .expect("a shard of the layout")
}

/// Each tenure of `shard` that activated, in activation order: twice the attempt its record held, and its host.
fn tenures(report: &Report, shard: u32) -> Vec<(u64, u64)> {
    let activated = report.activated(self::shard(report, shard).placement.shard);
    activated
        .iter()
        .map(|(tenure, host)| (tenure.a, host.get()))
        .collect()
}

fn mark_then_takeover(report: &Report, shard: u32) -> Option<(u64, u64)> {
    use crate::failover::zone_loop::actuate::Verdict as Acted;
    use crate::failover::zone_loop::plan::Step;
    let mut marks = (report.recon.outcomes.iter()).filter_map(|row| match row.step {
        Step::ReleaseAttach { shard: of, .. }
            if of.get() == shard && row.verdict == Acted::Advance =>
        {
            Some(row.round)
        }
        _ => None,
    });
    let marked = marks.next()?;
    let acquired = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == shard && attempt.refused.is_none())
        .map(|attempt| attempt.round)
        .find(|&round| round >= marked)?;
    Some((marked, acquired))
}

fn last_host(report: &Report, shard: u32) -> u64 {
    let activated = report.activated(self::shard(report, shard).placement.shard);
    activated.last().expect("an activated tenure").1.get()
}

/// On root 9, H1001 restarts s1 to s4 and holds on s2 after its bump commits with an unknown reply, which leaves the
/// record one attempt above the attempt the restart read. The draw names that restart of H1001, and H1001's report
/// starts a held entry of s2. The zone's hosts read the moved record, so H1006's nomination of s2 names the record's
/// current tenure and its takeover's compare-and-swap commits one attempt above it; every oracle passes. The held
/// restart reads its host unhealthy, so the standbys of every shard the host holds take those shards over, the
/// shards it restarted with tenures included: H1004 and H1006 take s1 to s4 over. Under [`Plant::UnreadBump`] the
/// hosts keep the record they read before the bump: H1006's nomination names the earlier attempt, and every takeover
/// period of s2 is H1006's and ends `Stopped` with no device command, the ending of a period that started no
/// takeover or whose takeover's compare-and-swap did not commit. s2 keeps its boot tenure alone on a record that
/// stays at the bumped attempt, and the hold's `Bump` is the one blocker its report lists. The settle check reads s2
/// unserved with no named blocker, which fleet oracle F5 alone fails. The fleet counts no rerun of the held restart.
#[test]
fn a_restart_held_on_a_committed_unknown_bump_is_taken_over_once_the_hosts_read_the_moved_record() {
    let report = run(&unknown_restarts(9)).expect("a run inside the limits");
    // H1001 is member 0 of the layout.
    let drawn = &report.cycles.kinds;
    assert!(drawn.contains(&(Kind::RestartUnknown, 0)), "{drawn:?}");
    let held = &report.hosts.held;
    assert!(
        (held.iter()).any(|&(_, host, shard)| (host, shard) == (1001, 2)),
        "{held:?}"
    );
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let s2 = shard(&report, 2);
    assert!(
        s2.blockers.iter().any(|blocker| blocker == "Bump"),
        "{:?}",
        s2.blockers
    );
    // The boot tenure at attempt 5, then H1006's takeover from the bumped attempt 6 to attempt 7.
    assert_eq!(tenures(&report, 2), [(10, 1001), (14, 1006)]);
    let taken: Vec<(u32, u64)> = (1..=4).map(|of| (of, last_host(&report, of))).collect();
    assert_eq!(taken, [(1, 1004), (2, 1006), (3, 1004), (4, 1006)]);
    for of in 1..=4 {
        let (marked, taken) = mark_then_takeover(&report, of).expect("a fenced takeover");
        assert!(
            taken - marked <= super::reconcile::REPAIR_SETTLE_ROUNDS,
            "s{of}: the mark at round {marked}, the takeover at {taken}"
        );
    }

    let planted =
        run(&unknown_restarts(9).hostile(Plant::UnreadBump, 0)).expect("a run inside the limits");
    assert!(planted.planted);
    assert_eq!(
        oracles::UNSETTLED,
        "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound"
    );
    assert_eq!(
        planted.verdicts.settles,
        Verdict::Fail(oracles::UNSETTLED, "shard 2".to_owned()),
        "{}",
        planted.summary()
    );
    // The plant breaks the settle rule alone: every other verdict the scenario judges passes, and none fails.
    for (name, verdict) in planted.verdicts.named() {
        match (name, planted.config.scenario.judges(name)) {
            ("settle or blocker", _) => {}
            (_, true) => assert_eq!(*verdict, Verdict::Pass, "{name}"),
            (_, false) => assert_eq!(verdict.rule(), None, "{name}"),
        }
    }
    assert_eq!(
        planted.hosts.rerun_shards,
        [1, 3, 4, 6, 13],
        "the fence's End of H1001's attaches of s1, s3 and s4 withdraws those tenures, whose processes rerun once \
         the takeovers behind the mark commit; so do H1003's attach of s6 and H2003's of s13, which H1006 and \
         H2002 take over behind their marks after the stalls of s5 in round 9 and of s14 in round 14 on those \
         hosts; the held restart of s2 reruns none"
    );
    for of in [6, 13] {
        let (marked, taken) = mark_then_takeover(&planted, of).expect("a fenced takeover");
        assert!(
            taken - marked <= super::reconcile::REPAIR_SETTLE_ROUNDS,
            "s{of}: the mark at round {marked}, the takeover at {taken}"
        );
    }
    // The boot tenure alone, on a record that stays at the bumped attempt 6.
    assert_eq!(tenures(&planted, 2), [(10, 1001)]);
    let s2 = shard(&planted, 2);
    assert_eq!(s2.attempts, 6);
    assert_eq!(s2.blockers, ["Bump"]);
    let periods: BTreeSet<(u64, Option<&str>, &[&str])> = (planted.hosts.takeovers.iter())
        .filter(|of| of.shard == 2)
        .map(|of| (of.host, of.refused.as_deref(), &of.commands[..]))
        .collect();
    assert_eq!(periods, BTreeSet::from([(1006, Some("Stopped"), &[][..])]));
}

/// The draw's slot ledger admits a restart with an unknown bump reply only while each standby of the host's shards
/// has a tenure slot for the shards it would take, and charges those takeovers: root 124 draws such a restart, and
/// its draw otherwise takes a takeover past H2001's tenure slots, so the run stays inside the hosts' slots and
/// passes every oracle. The restart is H1003's, the boot owner of s5 and s6: it holds on s6, the one `Bump` blocker
/// of the run, and the standbys end with both shards. H1006 takes s6 over one attempt above the boot tenure, since
/// the bump did not commit, and H1002 takes over s5, which H1003 had restarted with a tenure.
#[test]
fn a_restart_held_on_an_unknown_bump_charges_the_slots_of_the_standbys_that_take_its_host_s_shards()
{
    use crate::failover::report::{
        RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome, StoreClass,
    };
    let report = run(&unknown_restarts(124)).expect("a run inside the limits");
    let drawn = report.cycles.kinds.iter();
    let restarts = drawn.filter(|(kind, _)| *kind == Kind::RestartUnknown);
    assert!(restarts.count() > 0, "{:?}", report.cycles.kinds);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let held: Vec<u32> = (report.shards.iter())
        .filter(|of| of.blockers.iter().any(|blocker| blocker == "Bump"))
        .map(|of| of.placement.shard.get())
        .collect();
    assert_eq!(held, [6]);
    let blockers = &shard(&report, 6).blockers;
    assert_eq!(*blockers, ["Bump"], "the run records the hold once");
    // The script arms the bump of that restart, H1003's as member 2 of the layout, with an unknown reply to a write
    // that does not commit.
    let arms: Vec<_> = (report.cycles.script.iter())
        .filter_map(|(action, reach, _)| match action {
            super::faults::Action::RestartArm(arm) => Some((arm, reach)),
            _ => None,
        })
        .collect();
    let uncommitted = crate::storage::store::sim::Arm::Timeout { commit: false };
    let member = super::faults::Reach::Listed(vec![2]);
    assert_eq!(arms, [(&uncommitted, &member)]);
    // H1003's report starts the run's one held entry, of s6, with the recovery of a restart whose bump refused as a
    // hold under the store class of an unknown reply: the reply the restart met, where the script holds the one asked.
    let unknown = (
        Some(RecoveryKind::Restart),
        Some(RecoveryOutcome::Refused),
        Some(RecoveryCheck::Bump),
        Some(RecoveryNext::Hold),
        Some(StoreClass::Unknown),
    );
    let held: Vec<_> = (report.hosts.held.iter().zip(&report.hosts.held_recovery))
        .map(|(&(_, host, shard), recovery)| (host, shard, *recovery))
        .collect();
    assert_eq!(held, [(1003, 6, unknown)]);
    // H1006 takes s6 over on attempt 6, right after H1003's boot tenure on attempt 5, and serves it again on
    // attempt 7.
    assert_eq!(tenures(&report, 6), [(10, 1003), (12, 1006), (14, 1006)]);
    let owned = report.shards.iter().filter(|of| of.owner.get() == 1003);
    let taken: Vec<(u32, u64)> = owned
        .map(|of| of.placement.shard.get())
        .map(|of| (of, last_host(&report, of)))
        .collect();
    assert_eq!(taken, [(5, 1002), (6, 1006)]);
    // H1003 retains s5 for its restart tenure before H1002 takes over.
    assert_eq!(
        tenures(&report, 5),
        [(10, 1003), (12, 1003), (14, 1002), (16, 1002)]
    );
}

fn takes_over_behind_its_mark(config: &Config, shard: u32) {
    let report = run_shared(config).expect("a run inside the limits");
    let (marked, taken) = mark_then_takeover(&report, shard).unwrap_or_else(|| {
        panic!(
            "s{shard}: no takeover follows the fence's mark: {:?}",
            (report.hosts.takeovers.iter())
                .filter(|attempt| attempt.shard == shard)
                .map(|attempt| (attempt.round, attempt.host, attempt.refused.clone()))
                .collect::<Vec<_>>()
        )
    });
    assert!(
        taken - marked <= super::reconcile::REPAIR_SETTLE_ROUNDS,
        "s{shard}: the mark at round {marked}, the takeover at {taken}"
    );
}

#[test]
fn the_shared_stall_s_third_shard_is_taken_over_behind_its_fence_s_mark() {
    takes_over_behind_its_mark(&Config::shared_stall(1), 3);
}

#[test]
fn the_quorum_loss_s_sixth_shard_is_taken_over_behind_its_fence_s_mark() {
    takes_over_behind_its_mark(&Config::quorum_loss(1), 6);
}

#[test]
fn a_drawn_cycles_shard_on_root_2_is_taken_over_behind_its_fence_s_mark() {
    takes_over_behind_its_mark(&Config::large(2), 6);
}

#[test]
fn a_drawn_cycles_shard_under_dropped_heals_is_taken_over_behind_its_fence_s_mark() {
    takes_over_behind_its_mark(&Config::large(6).hostile(Plant::Unhealed, 0), 14);
}

/// One entry of a sealed host report: the host whose agent sealed the report, the entry's shard and tenure, the
/// phase its process published and the exit label it carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SealedEntry {
    host: u64,
    shard: u32,
    tenure: Option<Tenure>,
    phase: Option<crate::failover::report::Phase>,
    ended: Option<crate::failover::report::Ended>,
}

/// The entries of `report`'s sealed host reports, in receive order: what each host's agent sealed from the
/// statuses it took. The production reader reads every sealed report: one it refuses fails the case, so a label
/// that is absent is absent from an entry that was decoded and not from a report nobody read.
fn sealed_entries(report: &Report) -> Vec<SealedEntry> {
    use super::alarms::Source;
    use crate::failover::report::{Reader, ReportKey};
    let mut reader = Reader::default();
    let mut entries = Vec::new();
    for sealed in &report.alarm_log.sealed {
        if sealed.source != Source::Report {
            continue;
        }
        let key = |host| Some(ReportKey::derive(&hosts::host_key(host)));
        let accepted = reader.accept(&sealed.bytes, key);
        let accepted =
            accepted.unwrap_or_else(|refused| panic!("the reader refuses a report: {refused:?}"));
        let host = accepted.writer.host.get();
        let sealed = |entry: &crate::failover::report::VolumeEntry| SealedEntry {
            host,
            shard: entry.shard.get(),
            tenure: entry.tenure.map(|(generation, epoch)| Tenure {
                g: generation.get(),
                a: u64::from(epoch.get()),
            }),
            phase: entry.phase,
            ended: entry.ended,
        };
        entries.extend(accepted.entries.iter().map(sealed));
    }
    entries
}

/// The entries among `entries` that the process of `host` sealed for `shard` while it served `tenure`: the
/// reports of the incarnation that acquired that tenure, and no entry of an earlier tenure of the shard or of
/// another host's wait.
fn served_entries(
    entries: &[SealedEntry],
    shard: &ShardReport,
    tenure: Tenure,
) -> Vec<SealedEntry> {
    use crate::failover::report::Phase;
    let (host, shard) = (shard.owner.get(), shard.placement.shard.get());
    let own = |entry: &&SealedEntry| {
        (entry.host, entry.shard, entry.tenure) == (host, shard, Some(tenure))
            && entry.phase == Some(Phase::Serving)
    };
    entries.iter().filter(own).copied().collect()
}

/// The reruns of `report` that started behind an end under the label `Rerun`, and the hand-overs that published.
/// In each shard's log, host by host, a start behind an end carries a greater incarnation than the ended run and
/// the exit label that end carried, no start stands inside an open hand-over, a hand-over closes the end that
/// left its status, and the `Starting` status behind a start carries that start's label.
fn reruns(report: &Report) -> (u32, u32) {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    let (mut relabelled, mut handed) = (0, 0);
    for shard in &report.shards {
        let hosts: BTreeSet<u64> = (shard.supervised.iter())
            .filter_map(|entry| match entry {
                Supervised::Start { host, .. } => Some(host.get()),
                _ => None,
            })
            .collect();
        for host in hosts {
            // The end no start has followed yet, whether its hand-over is open, and the label of the last start.
            let (mut ended, mut open, mut started) = (None, false, None);
            for entry in &shard.supervised {
                match *entry {
                    Supervised::Starting {
                        host: of,
                        ended: carried,
                        ..
                    } if of.get() == host => {
                        assert_eq!(carried, started, "the status carries its start's label");
                    }
                    Supervised::End {
                        host: of,
                        incarnation,
                        label,
                        unpublished,
                    } if of.get() == host => {
                        (ended, open) = (Some((incarnation, label)), unpublished)
                    }
                    Supervised::HandedOver {
                        host: of,
                        incarnation,
                        published,
                    } if of.get() == host => {
                        assert!(open, "a hand-over with no status left: {entry:?}");
                        assert_eq!(ended.map(|(last, _)| last), Some(incarnation));
                        open = false;
                        handed += u32::from(published);
                    }
                    Supervised::Start {
                        host: of,
                        incarnation,
                        ended: behind,
                    } if of.get() == host => {
                        started = behind;
                        let Some((last, label)) = ended.take() else {
                            continue;
                        };
                        assert!(!open, "a start inside the hand-over of {last:?}");
                        assert!(incarnation > last, "{incarnation:?} follows {last:?}");
                        assert_eq!(behind, label, "the start carries its predecessor's label");
                        relabelled += u32::from(label == Some(Ended::Rerun));
                    }
                    _ => {}
                }
            }
        }
    }
    (relabelled, handed)
}

/// Every rerun the fleet queues takes its start from its supervisor's core, behind its predecessor's end and the
/// close of that end's hand-over (P10, P11). Three runs of root 1 hold it ([`reruns`]): a restart cell whose
/// step-1 record read fails, so the fleet reruns the process; a restart cell whose store is out, so each
/// restart's role read fails and the process reruns until the heal; and the supervised kill, whose end leaves a
/// final status to hand over. Each of the first two runs reruns under the label `Rerun`, and the entries its
/// owner's agent sealed for the tenure the rerun acquired carry that label: the statuses of the rerun's
/// incarnation carried their predecessor's exit label to the agent. The kill's rerun follows a hand-over that
/// published, under no label: the entries the owner's agent sealed for the successor's tenure, of which the case
/// requires one at least, carry none, and no other sealed entry of the run does. The boot tenure's entries and
/// the standbys' are not the successor's: with the successor's entries taken out, what is left of the killed
/// shard's entries holds none of that tenure.
#[test]
fn each_rerun_takes_the_next_incarnation_behind_its_predecessor_s_hand_over() {
    use super::restarting::Cell;
    use super::supervised::starting_order;
    use crate::failover::report::Ended;
    // The last tenure the shard's owner activated, where the owner's host activated the shard's last tenure.
    let last_own = |report: &Report, shard: &ShardReport| {
        let &(tenure, host) = report.activated(shard.placement.shard).last()?;
        (host == shard.owner).then_some(tenure)
    };
    for cell in [Cell::RecordReadFails, Cell::Outage] {
        let report = run_shared(&Config::restart(1, cell)).expect("a run inside the limits");
        assert_eq!(starting_order(&report), None, "{}", report.summary());
        let (relabelled, handed) = reruns(&report);
        assert!(relabelled >= 1, "{cell:?}: no rerun behind a rerun exit");
        assert_eq!(handed, 0, "{cell:?}: a rerun leaves no final status");
        let entries = sealed_entries(&report);
        // The shards whose owner's entries for its last tenure all carry `Rerun`, with one entry at least.
        let labelled: Vec<u32> = (report.shards.iter())
            .filter(|shard| {
                let served =
                    last_own(&report, shard).map(|tenure| served_entries(&entries, shard, tenure));
                let rerun = |entry: &SealedEntry| entry.ended == Some(Ended::Rerun);
                served.is_some_and(|served| !served.is_empty() && served.iter().all(rerun))
            })
            .map(|shard| shard.placement.shard.get())
            .collect();
        assert!(
            !labelled.is_empty(),
            "{cell:?}: no restarted owner sealed its rerun's entries under `Rerun`"
        );
    }
    let report = run_shared(&Config::supervised_kill(1)).expect("a run inside the limits");
    assert_eq!(starting_order(&report), None, "{}", report.summary());
    assert_eq!(reruns(&report), (0, 1), "the kill's final status");
    let entries = sealed_entries(&report);
    let shard = &report.shards[super::supervised::KILLED];
    let killed = shard.placement.shard.get();
    let activated = report.activated(shard.placement.shard);
    assert_eq!(activated.len(), 2, "{activated:?}");
    let restart =
        last_own(&report, shard).expect("the successor's tenure on the killed owner's host");
    let successor = served_entries(&entries, shard, restart);
    assert!(
        !successor.is_empty(),
        "no sealed entry of the killed run's successor was read"
    );
    assert!(
        successor.iter().all(|entry| entry.ended.is_none()),
        "{successor:?}"
    );
    assert!(entries.iter().all(|entry| entry.ended.is_none()));
    // Control: the boot tenure's entries and the standbys' entries of the killed shard do not stand for the
    // successor's.
    let earlier: Vec<SealedEntry> = (entries.iter())
        .filter(|entry| !successor.contains(entry))
        .copied()
        .collect();
    assert!(earlier.iter().any(|entry| entry.shard == killed));
    assert_eq!(served_entries(&earlier, shard, restart), []);
}
