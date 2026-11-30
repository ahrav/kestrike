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
/// hosts keep the record they read before the bump: H1006's nomination names the earlier attempt, each takeover
/// period refuses it, and s2 ends with no serving tenure and no blocker, which fleet oracle F5 alone fails.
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
    let tenures: Vec<(u64, u64)> = (s2.activated.iter())
        .map(|(tenure, host)| (tenure.a, host.get()))
        .collect();
    // The boot tenure at attempt 5, then H1006's takeover from the bumped attempt 6 to attempt 7.
    assert_eq!(tenures, [(10, 1001), (14, 1006)]);
    let taken: Vec<(u32, u64)> = (1..=4).map(|of| (of, last_host(&report, of))).collect();
    assert_eq!(taken, [(1, 1004), (2, 1006), (3, 1004), (4, 1006)]);

    let planted =
        run(&unknown_restarts(9).hostile(Plant::UnreadBump, 0)).expect("a run inside the limits");
    assert!(planted.planted);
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
    assert_eq!(last_host(&planted, 2), 1001);
}

/// The draw's slot ledger admits a restart with an unknown bump reply only while each standby of the host's shards
/// has a tenure slot for the shards it would take, and charges those takeovers: root 68 draws such a restart, and
/// its draw otherwise takes a takeover past H2001's tenure slots, so the run stays inside the hosts' slots and
/// passes every oracle.
#[test]
fn a_restart_held_on_an_unknown_bump_charges_the_slots_of_the_standbys_that_take_its_host_s_shards()
{
    let report = run(&unknown_restarts(68)).expect("a run inside the limits");
    let drawn = report.cycles.kinds.iter();
    let restarts = drawn.filter(|(kind, _)| *kind == Kind::RestartUnknown);
    assert!(restarts.count() > 0, "{:?}", report.cycles.kinds);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}
