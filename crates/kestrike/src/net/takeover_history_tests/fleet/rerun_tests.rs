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
    let activated = self::shard(report, shard).activated.iter();
    activated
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
    let activated = self::shard(report, shard).activated.last();
    activated.expect("an activated tenure").1.get()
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
        [1, 3, 4],
        "the fence's End of H1001's attaches of s1, s3 and s4 withdraws those tenures, whose processes rerun once \
         the takeovers behind the mark commit; the held restart of s2 reruns none"
    );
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
/// has a tenure slot for the shards it would take, and charges those takeovers: root 68 draws such a restart, and
/// its draw otherwise takes a takeover past H2001's tenure slots, so the run stays inside the hosts' slots and
/// passes every oracle. The restart is H1005's, the boot owner of s7 and s8: it holds on s7 after its bump commits,
/// the one `Bump` blocker of the run, and the standbys end with both shards. H1002 takes s7 over one attempt above
/// the bumped record and serves it again after its own drawn restart, and H1004 takes over s8, which H1005 had
/// restarted with a tenure.
#[test]
fn a_restart_held_on_an_unknown_bump_charges_the_slots_of_the_standbys_that_take_its_host_s_shards()
{
    let report = run(&unknown_restarts(68)).expect("a run inside the limits");
    let drawn = report.cycles.kinds.iter();
    let restarts = drawn.filter(|(kind, _)| *kind == Kind::RestartUnknown);
    assert!(restarts.count() > 0, "{:?}", report.cycles.kinds);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let held: Vec<u32> = (report.shards.iter())
        .filter(|of| of.blockers.iter().any(|blocker| blocker == "Bump"))
        .map(|of| of.placement.shard.get())
        .collect();
    assert_eq!(held, [7]);
    // The hold's `Bump` is the whole list of s7's report, so the run records it once.
    assert_eq!(shard(&report, 7).blockers, ["Bump"]);
    // The boot tenure at attempt 5, H1002's takeover from the bumped attempt 6 to attempt 7, and the tenure of
    // H1002's own drawn restart at attempt 8.
    assert_eq!(tenures(&report, 7), [(10, 1005), (14, 1002), (16, 1002)]);
    let owned = report.shards.iter().filter(|of| of.owner.get() == 1005);
    let taken: Vec<(u32, u64)> = owned
        .map(|of| of.placement.shard.get())
        .map(|of| (of, last_host(&report, of)))
        .collect();
    assert_eq!(taken, [(7, 1002), (8, 1004)]);
    // The boot tenure at attempt 5, the tenure of H1005's restart at attempt 6 and H1004's takeover at attempt 7.
    assert_eq!(tenures(&report, 8), [(10, 1005), (12, 1005), (14, 1004)]);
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
