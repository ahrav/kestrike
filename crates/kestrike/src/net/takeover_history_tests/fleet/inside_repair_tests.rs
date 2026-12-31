//! A fault inside a running repair: while the zone loop replaces a lost standby, a partition is lost.
//!
//! The loop reads a host lost some thirty rounds behind its stop. In that round it reserves a host in each lost
//! standby's place, eight rounds ahead of the host's designation. A takeover from the lost host waits longer: the loop
//! ends and detaches the lost owner's attach first. So a fault behind the reservation meets records that still name the
//! first lost host.
//!
//! The cases read the fleet's history and its agents' `DetectorLog`. A case that loses hosts in another number or order
//! than its scenario does not reach that scenario's required outcome, and reads no credit.

use std::collections::BTreeSet;

use super::degraded::Kind;
use super::detector_count_tests::{
    End, H0, H1, H2, H3, H4, H5, H6, H7, LOGGED, Played, SERVED, lose, losses, play, runs,
    short_of_a_pair,
};
use super::faults::Trigger;
use super::host_tests::taken;
use super::reconcile::{Designation, RETIRE_TICKS, Repair};
use super::*;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::status::Blocker;

/// A start of cell `at` is in flight: the zone's census gives the shard's slot to a running host that the shard's
/// record does not name standby.
fn in_flight(fleet: &Fleet<'_>, at: usize) -> bool {
    let placement = &fleet.cells[at].placement;
    let census = fleet.census_now(placement.zone);
    let slot = census.and_then(|census| census.slot(placement.shard));
    let named = fleet.record_now(at).standby;
    slot.is_some_and(|slot| named != Some(slot.host) && runs(fleet, slot.host))
}

/// The loss of the members `first`, and of `then` in the first round at whose start the loop has reserved a host in a
/// lost standby's place. The reservation is what tells the repair under way: a takeover commits only once the loop
/// fenced the lost owner, and every lost standby is replaced by then. The operator retires `retired` once the zone's
/// host hold stood [`RETIRE_TICKS`] ticks.
fn lose_inside(config: Config, first: &[usize], then: &[usize], retired: Option<u64>) -> Played {
    let mut script = losses(&config, first, then);
    let replacing = |fleet: &Fleet<'_>| (0..fleet.cells.len()).any(|at| in_flight(fleet, at));
    script[1].trigger = Trigger::When(replacing);
    play(&config, LOGGED, script, |fleet| {
        fleet.retires_down = retired;
    })
}

/// The loop's steps of `kind` that advanced, each as its round, its shard and its host.
fn steps(played: &Played, kind: Kind) -> Vec<(u64, u32, u64)> {
    let steps = played.report.recon.outcomes.iter();
    let steps = steps.filter(|row| row.advanced() && row.planned().0 == kind);
    let host = |step: &Step| match *step {
        Step::Reserve { host, .. }
        | Step::RecordAttach { host, .. }
        | Step::Attach { host, .. }
        | Step::Designate { host, .. }
        | Step::Release { host, .. }
        | Step::End { host, .. }
        | Step::Detach { host, .. }
        | Step::ReleaseAttach { host, .. } => host.get(),
        Step::Replace { .. } => panic!("no case replaces a volume"),
    };
    steps
        .map(|row| (row.round, row.planned().1, host(&row.step)))
        .collect()
}

/// The round in which `host` took `shard` over.
fn took(played: &Played, shard: u32, host: u64) -> u64 {
    let mut won = played.report.hosts.takeovers.iter();
    let won = won.find(|row| (row.shard, row.host, &row.refused) == (shard, host, &None));
    won.expect("the takeover").round
}

/// The first host the loop named for `shard`.
fn first_named(played: &Played, shard: u32) -> Designation {
    let mut named = played.report.recon.designations.iter();
    let first = named.find(|named| named.shard == shard);
    *first.expect("a designation")
}

/// The rounds from the last loss to each nomination behind it.
fn nominated_behind(played: &Played) -> Vec<u64> {
    let fired = &played.report.hosts.fired;
    let last = fired.last().copied().flatten().expect("the last loss");
    let published = played.report.hosts.published.iter();
    let behind = published.filter(|row| row.1 == fired.len());
    behind.map(|row| row.0 - last).collect()
}

fn names(played: &Played, host: u64) -> bool {
    let mut pairs = played.pairs().into_iter();
    pairs.any(|(owner, standby)| owner == host || standby == Some(host))
}

/// H0 is lost. In round 32 the loop reserves H4 in its place as s3's standby, and the partition (H2, H3) is lost ahead
/// of that designation. Three lost hosts of six raise the zone's host hold, which bars every start that would take
/// H0's name out of s3's record. So each survivor counts H0, H2 and H3 to the end, and H5 does not take s4 over,
/// though it has two partitions of probers about H2. H5 takes s2 alone, on the nomination it made ahead of the second
/// loss. s0, s1 and s3 lost both their hosts. A fresh need that the zone's hold stops names no blocker. The fleet's
/// settle rule asks for a served pair or a blocker, so it reads a failure at those three.
#[test]
fn a_partition_lost_inside_a_host_s_repair_is_held_by_the_zone_host_hold_in_self_suspicion() {
    let played = lose_inside(Config::partition_repair(1), &[0], &[2, 3], None);
    let report = &played.report;
    let second = played.second_loss();
    assert_eq!(steps(&played, Kind::Reserve), [(second - 1, 4, H4)]);
    assert_eq!(report.recon.designations, []);
    assert_eq!(taken(report), [(3, H5)]);
    let kept = [(H3, Some(H0)), (H2, Some(H5)), (H4, Some(H1))];
    let lost = (H0, Some(H3));
    let ahead = [lost, lost, (H5, None)];
    assert_eq!(played.pairs(), [ahead, kept].concat());
    played.ends_in_self_suspicion(5, H0, [H2, H3], 3);
    let barred: End = (false, None);
    let s2 = short_of_a_pair(Blocker::NoEligibleHost);
    let s4 = short_of_a_pair(Blocker::SelfSuspect);
    assert_eq!(played.ends(), [barred, barred, s2, barred, s4, SERVED]);
    let settles = report.verdicts.settles.rule();
    assert_eq!(settles, Some(oracles::UNSETTLED));
    assert_eq!(played.quorum(H5, H2), 2);
    assert!(played.held_ticks() > 0, "three hosts are lost");
    assert!(report.recon.retired.is_empty());
}

/// The same two losses with the first repair over ahead of the second loss: no record names H0 then, so each survivor
/// counts H2 and H3 alone. The hold stands here too and bars no takeover, and H4 and H5 take s3 and s4 over.
#[test]
fn the_same_two_losses_with_the_repair_between_them_count_two_and_are_taken_over() {
    let played = lose(Config::partition_repair(1), LOGGED, &[0], &[2, 3]);
    let of_h0 = [(1, H3), (2, H3), (3, H5)];
    let of_the_partition = [(1, H1), (2, H4), (4, H4), (5, H5)];
    let mut both = [&of_h0[..], &of_the_partition].concat();
    both.sort_unstable();
    assert_eq!(taken(&played.report), both);
    assert!(!names(&played, H0), "{:?}", played.pairs());
    played.counts_two_at_most((3, 1, false));
    assert!(played.held_ticks() > 0, "three hosts are lost");
}

/// The operator retires H0 alone, and two lost hosts raise no hold. The loop names fresh hosts for the three shards
/// that lost both of theirs: H1 for s0 and H4 for s1 and s3. s0 and s1 still name H0 their owner, so each survivor
/// counts three until H1 and H4 took them over, which they do on the fence that H3's nominations of H0 brought about.
/// Then H4 takes s3, for which it was named, and H5 takes s4, whose standby it was placed: no successor stands in for
/// either. A fresh host's detector opens its observations anew, so H1 and H4 count fewer for the few turns behind
/// their designations.
#[test]
fn retiring_the_lost_host_alone_ends_the_hold_and_both_shards_are_taken_over() {
    let played = lose_inside(Config::partition_repair(1), &[0], &[2, 3], Some(H0));
    let report = &played.report;
    assert_eq!(report.recon.retired, [H0]);
    assert_eq!(played.held_ticks(), RETIRE_TICKS as usize);
    let released = played.held().last().expect("the hold");
    for (shard, host) in [(1, H1), (2, H4), (4, H4)] {
        let named = first_named(&played, shard);
        let fresh = (named.host, named.repair);
        assert_eq!(fresh, (host, Repair::Need(Need::Fresh)), "shard {shard}");
        assert!(named.round > released, "{named:?}");
    }
    assert_eq!(taken(report), [(1, H1), (2, H4), (3, H5), (4, H4), (5, H5)]);
    assert_eq!(played.ends(), [SERVED; 6]);
    assert!(!names(&played, H0), "{:?}", played.pairs());
    let freed = took(&played, 1, H1).max(took(&played, 2, H4));
    for (shard, host) in [(4, H4), (5, H5)] {
        assert!(took(&played, shard, host) > freed, "shard {shard}");
    }
    assert_eq!(played.nominated(), [3, 2]);
    let three = BTreeSet::from([H0, H2, H3]);
    for (host, anew) in [(H1, Some(2)), (H4, Some(1)), (H5, None)] {
        let anew = anew.map(|count| [(5, count, true), (5, count, false), (5, 3, true)]);
        let mut counts = vec![(5, 3, true)];
        counts.extend(anew.into_iter().flatten());
        counts.extend([(4, 2, true), (4, 2, false), (2, 0, false)]);
        assert_eq!(played.since_three(host), counts, "{host}");
        let read = played.suspected(host, played.second_loss()..freed);
        assert_eq!(read, three, "{host}");
    }
}

/// The rounds from the loss of the partition (H5, H6) of `trio` alone to the nominations of its two shards.
const NOMINATED_ALONE: [u64; 2] = [4, 5];

/// At the threshold no hold stands. H7 is lost, and the partition (H5, H6) behind the reservation of H0 in its place as
/// s3's standby. The designation of H0 takes H7's name out of s3's record, and H3's takeover of s5, on its nomination
/// ahead of the second loss, takes it out of the last. Until then each survivor counts three. H0 and H4 nominate
/// behind that takeover, within the dwell of a survivor's self-suspicion, `WatchBounds::arbiter`'s 2 rounds, and the
/// longer wait of [`NOMINATED_ALONE`]: by round 73 + 2 + 5.
#[test]
fn at_the_threshold_a_takeover_inside_the_repair_waits_until_no_record_names_the_lost_host() {
    let played = lose_inside(Config::partition_repair_at(1), &[7], &[5, 6], None);
    let second = played.second_loss();
    assert_eq!(steps(&played, Kind::Reserve)[0], (second - 1, 4, H0));
    assert_eq!(taken(&played.report), [(4, H0), (5, H4), (6, H3)]);
    assert_eq!(played.ends(), [SERVED; 6]);
    assert!(!names(&played, H7), "{:?}", played.pairs());
    assert_eq!(played.held_ticks(), 0);
    let fresh = first_named(&played, 4);
    let dropped = took(&played, 6, H3);
    assert_eq!((fresh.host, fresh.repair), (H0, Repair::Need(Need::Fresh)));
    assert!((second..dropped).contains(&fresh.round), "{fresh:?}");
    for host in played.survivors() {
        let read = played.suspected(host, second..dropped);
        assert_eq!(read, BTreeSet::from([H5, H6, H7]), "{host}");
        let counts = played.since_three(host);
        let end = [(6, 2, true), (6, 2, false), (5, 1, false), (4, 0, false)];
        assert!(counts.ends_with(&end), "{host}: {counts:?}");
    }
    let dwell = hosts::watch_bounds().arbiter.dwell / super::super::ROUND_US;
    let waits = dropped + 1..=dropped + dwell + NOMINATED_ALONE[1];
    let nominated = nominated_behind(&played);
    let rounds: Vec<u64> = nominated.iter().map(|behind| second + behind).collect();
    assert_eq!(rounds.len(), 2);
    assert!(
        rounds.iter().all(|round| waits.contains(round)),
        "{rounds:?}"
    );
    for (shard, host) in [(4, H0), (5, H4)] {
        assert!(took(&played, shard, host) > dropped, "shard {shard}");
    }
}

#[test]
fn control_the_partition_alone_is_taken_over_with_no_wait() {
    let played = lose(Config::partition_repair_at(1), LOGGED, &[5, 6], &[]);
    assert_eq!(taken(&played.report), [(4, H7), (5, H4)]);
    assert_eq!(nominated_behind(&played), NOMINATED_ALONE);
    played.counts_two_at_most((5, 0, false));
    assert_eq!(played.held_ticks(), 0);
}
