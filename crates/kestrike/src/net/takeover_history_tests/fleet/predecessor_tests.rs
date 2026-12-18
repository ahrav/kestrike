//! These cases compare each committed takeover of a fleet run with the zone loop's reading of the host it
//! deposes. Each run is read twice: with every takeover period run, and under [`predecessor::hold_for`], which
//! holds a takeover's period back until a loop has read that host `Lost` for two detach settle periods of the
//! fleet's zone configuration.
//!
//! A loop reads a host `Lost` on report silence past the silence window together with instance evidence that
//! shows the instance down or impaired (`zone_loop::evidence::host_evidence`). A standby takes a shard over on its
//! own detector's witness. The cases state where the two readings part: a crashed host's shards are taken over
//! before a loop reads the host `Lost`, and a host that still runs, or is paused, is taken over while its
//! instance runs and the loop reads the host `Live` or `Unknown`.

use super::hosts::{self, Up};
use super::oracles;
use super::predecessor::{self, Taken};
use super::reconcile::SETTLE_FLOOR_US;
use super::*;
use crate::failover::zone_loop::evidence::HostEvidence;

/// Two detach settle periods of the fleet's zone configuration (`reconcile::zone_config`), in rounds.
const SETTLES: u64 = 2 * (SETTLE_FLOOR_US + super::super::ROUND_US) / super::super::ROUND_US;

const H0: u64 = 1001;

/// `config`'s run with every takeover period run, or under a hold of `rounds`: its credit, its committed
/// takeovers and the count of takeovers the hold held back.
fn observed(config: &Config, rounds: Option<u64>) -> (Verdict, Vec<Taken>, usize) {
    predecessor::hold_for(rounds);
    let ran = run(config);
    predecessor::hold_for(None);
    let report = ran.expect("a run inside the limits");
    (
        report.credit(),
        predecessor::taken(),
        predecessor::held().len(),
    )
}

/// The takeovers of `taken` whose predecessor's host was in state `up`.
fn over(taken: &[Taken], up: Up) -> Vec<&Taken> {
    taken.iter().filter(|taken| taken.up == up).collect()
}

/// H0 crashes and its three shards are taken over five rounds behind the crash. The zone's loop reads H0
/// `Unknown` at those takeovers and reads it `Lost` first 26 rounds behind them.
#[test]
fn a_crashed_host_s_shards_are_taken_over_before_the_loop_reads_the_host_lost() {
    let (credit, taken, held) = observed(&Config::reenroll(1), None);
    assert_eq!((credit, held), (Verdict::Pass, 0));
    let met: Vec<_> = (taken.iter())
        .map(|taken| {
            (
                taken.pred,
                taken.up,
                taken.behind_stop,
                taken.read.clone(),
                taken.lost_behind,
            )
        })
        .collect();
    let unknown = vec![Some(HostEvidence::Unknown)];
    assert_eq!(met, vec![(H0, Up::Down, 5, unknown, Some(26)); 3]);
}

/// Under the hold the same three takeovers commit 74 rounds behind H0's crash, with the loop reading H0 `Lost`,
/// and the run keeps its passing credit.
#[test]
fn under_the_hold_a_crashed_host_s_shards_are_taken_over_74_rounds_behind_the_crash() {
    let (credit, taken, held) = observed(&Config::reenroll(1), Some(SETTLES));
    assert_eq!((credit, held), (Verdict::Pass, 3));
    let met: Vec<_> = (taken.iter())
        .map(|taken| (taken.pred, taken.behind_stop, taken.read.clone()))
        .collect();
    assert_eq!(met, vec![(H0, 74, vec![Some(HostEvidence::Lost)]); 3]);
}

/// A stalled volume's shard is taken over from a host that runs. No survey of the run reads that host `Lost`.
/// Under the hold the takeover is held back to the end of the run, whose credit then lacks the takeover's
/// witness.
#[test]
fn a_stalled_volume_s_shard_is_taken_over_from_a_running_host_no_loop_reads_lost() {
    let (credit, taken, held) = observed(&Config::stall(1), None);
    assert_eq!((credit, held), (Verdict::Pass, 0));
    let met: Vec<_> = (taken.iter())
        .map(|taken| (taken.up, taken.lost_behind))
        .collect();
    assert_eq!(met, [(Up::Running, None)]);

    let (credit, taken, held) = observed(&Config::stall(1), Some(SETTLES));
    assert_eq!(credit, Verdict::Unrun(hosts::STALLED_TAKEOVER));
    assert_eq!((taken.len(), held), (0, 1));
}

/// A paused host's three shards are taken over six rounds behind the pause while the loop reads the host
/// `Unknown`. The loop reads the host `Lost` first 458 rounds behind the takeovers, once its whole zone has
/// stopped. Under the hold no takeover commits, and the run's credit lacks the witness of the resumed host's
/// withdrawal.
#[test]
fn a_paused_host_s_shards_are_taken_over_while_the_loop_reads_the_host_unknown() {
    let (credit, taken, held) = observed(&Config::zone_paused(1), None);
    assert_eq!((credit, held), (Verdict::Pass, 0));
    let met: Vec<_> = (taken.iter())
        .map(|taken| {
            (
                taken.up,
                taken.behind_stop,
                taken.read.clone(),
                taken.lost_behind,
            )
        })
        .collect();
    let unknown = vec![Some(HostEvidence::Unknown)];
    assert_eq!(met, vec![(Up::Paused, 6, unknown, Some(458)); 3]);

    let (credit, taken, held) = observed(&Config::zone_paused(1), Some(SETTLES));
    assert_eq!(credit, Verdict::Unrun(hosts::WITHDRAWN));
    assert_eq!((taken.len(), held), (0, 3));
}

/// The drawn faults of the `large` layout at root 1 commit sixteen takeovers: ten over a crashed host, two over a
/// running host and four over a paused host. Each of the ten commits five or six rounds behind the crash while
/// the loop reads the host `Conflict`. Each of the six commits while the loop reads the host `Live`, and no
/// later survey reads it `Lost`. The loop names the paused host the standby of each of its four shards again
/// five rounds behind the takeover. Under the hold the ten commit 65 to 71 rounds behind the crash, the six are
/// held back, and the run fails its settle bound.
#[test]
fn the_drawn_faults_at_root_1_take_six_of_sixteen_shards_over_from_a_host_whose_instance_runs() {
    let (credit, taken, held) = observed(&Config::large(1), None);
    assert_eq!((credit, taken.len(), held), (Verdict::Pass, 16, 0));
    let (down, running, paused) = (
        over(&taken, Up::Down),
        over(&taken, Up::Running),
        over(&taken, Up::Paused),
    );
    assert_eq!((down.len(), running.len(), paused.len()), (10, 2, 4));
    for taken in &down {
        assert!((5..=6).contains(&taken.behind_stop), "{taken:?}");
        assert_eq!(taken.read, [Some(HostEvidence::Conflict)], "{taken:?}");
        let later = taken.lost_behind.expect("a later reading of lost");
        assert!((16..=23).contains(&later), "{taken:?}");
    }
    for taken in running.iter().chain(&paused) {
        assert_eq!(taken.read, [Some(HostEvidence::Live)], "{taken:?}");
        assert_eq!(taken.lost_behind, None, "{taken:?}");
    }
    for taken in &paused {
        assert_eq!(taken.standby_behind, Some((5, true)), "{taken:?}");
    }

    let (credit, taken, held) = observed(&Config::large(1), Some(SETTLES));
    let unsettled = Verdict::Fail(oracles::UNSETTLED, "shard 7".to_owned());
    assert_eq!((credit, taken.len(), held), (unsettled, 10, 16));
    for taken in &taken {
        assert_eq!(taken.up, Up::Down, "{taken:?}");
        assert!((65..=71).contains(&taken.behind_stop), "{taken:?}");
    }
}

/// The drawn faults at root 3 commit twelve takeovers, eight over a running host and four over a paused host,
/// and none over a crashed one. Under the hold no takeover commits and the run fails its settle bound.
#[test]
fn the_drawn_faults_at_root_3_take_every_shard_over_from_a_host_whose_instance_runs() {
    let (credit, taken, held) = observed(&Config::large(3), None);
    assert_eq!((credit, held), (Verdict::Pass, 0));
    let (down, running, paused) = (
        over(&taken, Up::Down),
        over(&taken, Up::Running),
        over(&taken, Up::Paused),
    );
    assert_eq!((down.len(), running.len(), paused.len()), (0, 8, 4));
    assert!(taken.iter().all(|taken| taken.lost_behind.is_none()));

    let (credit, taken, held) = observed(&Config::large(3), Some(SETTLES));
    let unsettled = Verdict::Fail(oracles::UNSETTLED, "shard 6".to_owned());
    assert_eq!((credit, taken.len(), held), (unsettled, 0, 13));
}
