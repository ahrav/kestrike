//! Two hosts of the `small` layout are lost at once beside a running zone loop: the partition that holds every
//! standby of one owner, and pairs of hosts of two partitions. The cases state which shards the named standbys take
//! over and which standbys the repair can name.
//!
//! A standby's quorum about a lost owner takes probers in two partitions other than the owner's. A loss that empties
//! one of the four partitions leaves a standby that stands alone in its own one partition to probe from.

use std::collections::BTreeSet;

use super::detector_count_tests::{
    H0, H1, H2, H3, H4, H5, LOGGED, Played, SERVED, lose, placed_on,
};
use super::host_tests::taken;
use super::reconcile::Repair;
use super::topology::{Knobs, Placing};
use super::*;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::status::Blocker;

/// The shards the loop named a standby for behind the loss.
fn repaired(played: &Played) -> BTreeSet<u32> {
    let named = played.report.recon.designations.iter();
    named.filter(|d| d.after_loss).map(|d| d.shard).collect()
}

/// Each shard the loop named a standby for ahead of the loss, with the standby.
fn named_ahead(played: &Played) -> Vec<(u32, u64)> {
    let named = played.report.recon.designations.iter();
    let named = named.filter(|d| !d.after_loss).map(|d| (d.shard, d.host));
    let mut named: Vec<_> = named.collect();
    named.sort_unstable();
    named
}

fn hosts_of(pairs: [(usize, usize); 6]) -> Vec<(u64, u64)> {
    let host = |member: usize| H0 + member as u64;
    let pairs = pairs.into_iter();
    pairs
        .map(|(owner, standby)| (host(owner), host(standby)))
        .collect()
}

/// The partition (H0, H1) is lost. H3 then owns three shards in the partition (H2, H3), and H4 and H5, the hosts the
/// loop may name for them, each leave the other's partition alone to probe from. So does H5 as the standby H2 kept.
/// The host with two partitions left stands in the owner's own.
#[test]
fn a_lost_partition_of_owners_leaves_the_standbys_of_four_shards_short_of_a_quorum() {
    let played = lose(Config::partition_repair(1), Knobs::OFF, &[0, 1], &[]);
    let report = &played.report;
    assert_eq!(taken(report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(played.ends(), [SERVED; 6]);
    let quorums: Vec<_> = (played.pairs().into_iter())
        .map(|(owner, standby)| (owner, played.quorum(standby.expect("a standby"), owner)))
        .collect();
    assert_eq!(
        quorums,
        [(H3, 1), (H3, 1), (H5, 2), (H3, 1), (H2, 1), (H4, 2)]
    );
    assert_eq!(played.pairs()[4], (H2, Some(H5)));
    assert_eq!([played.quorum(H2, H3), played.quorum(H3, H2)], [2, 2]);
    assert_eq!(played.held_ticks(), 0);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// The partition (H2, H3) is lost. H0 takes s3 over and H5 takes s4 over. Each of H0's four shards ends under H4 or
/// H5, which leaves one partition to probe from; H1 would leave two and stands in H0's partition.
fn h2_s_partition_lost(knobs: Knobs) -> Played {
    let played = lose(Config::partition_repair(1), knobs, &[2, 3], &[]);
    let report = &played.report;
    assert_eq!(taken(report), [(4, H0), (5, H5)]);
    assert_eq!(played.ends(), [SERVED; 6]);
    for (owner, standby) in &played.pairs()[..4] {
        assert_eq!(*owner, H0);
        assert!([Some(H4), Some(H5)].contains(standby), "{standby:?}");
    }
    let quorums = [H4, H5, H1].map(|standby| played.quorum(standby, H0));
    assert_eq!(quorums, [1, 1, 2]);
    let mut designations = report.recon.designations.iter();
    assert!(designations.all(|d| d.repair == Repair::Need(Need::Standby)));
    assert_eq!(played.held_ticks(), 0);
    played
}

#[test]
fn the_lost_partition_of_every_standby_of_one_owner_is_repaired_outside_the_owner_s_partition() {
    let played = h2_s_partition_lost(placed_on(Placing::SMALL_ONE_PARTITION));
    assert_eq!(repaired(&played), BTreeSet::from([1, 2, 3, 4, 5]));
}

#[test]
fn the_same_partition_lost_on_the_standing_pairs_leaves_the_standby_outside_it_in_place() {
    let played = h2_s_partition_lost(Knobs::OFF);
    assert_eq!(repaired(&played), BTreeSet::from([1, 2, 4, 5]));
    assert_eq!(played.pairs()[2], (H0, Some(H5)));
}

/// s0 and s1 are placed under H3. The loop names the standby of H0's third shard, s2, and takes H2.
#[test]
fn the_loop_puts_the_last_standby_of_one_owner_into_the_partition_that_is_then_lost() {
    let played = h2_s_partition_lost(Knobs {
        bare: &[2],
        ..Knobs::OFF
    });
    assert_eq!(named_ahead(&played), [(3, H2)]);
    assert_eq!(played.placed(), hosts_of(Placing::SMALL_ONE_PARTITION));
    assert_eq!(repaired(&played), BTreeSet::from([1, 2, 3, 4, 5]));
}

/// H0 and the member `second` are lost, and each survivor counts the two at the most. A lost owner's shard goes to
/// its standby, or to its host in `fresh` where the loss took both, so the six shards end under `owners`. The loop
/// designates a fresh host once for each shard of `fresh`, ahead of any other designation of that shard behind the
/// loss.
fn all_taken_over(knobs: Knobs, second: usize, fresh: &[(u32, u64)], owners: [u64; 6]) -> Played {
    let played = lose(Config::double_loss(1), knobs, &[0, second], &[]);
    let report = &played.report;
    assert_eq!(played.fresh(), fresh, "one fresh host a shard");
    for &(shard, host) in fresh {
        let mut named = report.recon.designations.iter();
        let first = named.find(|d| d.shard == shard && d.after_loss);
        let first = first.map(|d| (d.host, d.repair));
        assert_eq!(
            first,
            Some((host, Repair::Need(Need::Fresh))),
            "shard {shard}"
        );
    }
    assert_eq!(played.owners(), owners);
    let lost = |(owner, _): (usize, usize)| [0, second].contains(&owner);
    let moved: Vec<(u32, u64)> = (1..)
        .zip(owners)
        .zip(Placing::SMALL)
        .filter_map(|(taken, placed)| lost(placed).then_some(taken))
        .collect();
    assert_eq!(taken(report), moved);
    assert_eq!(played.ends(), [SERVED; 6]);
    played.counts_two_at_most((3, 0, false));
    played
}

/// H0 and H3 are lost where the loop's own standbys leave s1 and s3 with neither host. Each survivor stands by for
/// one shard, so the loop gives s1 to the lowest of them, H1, and s3 to the next, H2, which then stands by for fewer
/// than H1.
fn h0_and_h3_lost(knobs: Knobs) -> Played {
    let played = all_taken_over(knobs, 3, &[(2, H1), (4, H2)], [H2, H1, H4, H2, H2, H4]);
    let report = &played.report;
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    played
}

/// H0 and H5 are lost. H2 and H3 take s0 and s1 over. s2's standby H4 has H2 and H3 of one partition to probe with,
/// so s2 ends unserved under its lost owner's name, though each of the three other hosts would gather a quorum.
fn h0_and_h5_lost(knobs: Knobs) -> Played {
    let played = lose(Config::double_loss(1), knobs, &[0, 5], &[]);
    let report = &played.report;
    assert_eq!(taken(report), [(1, H2), (2, H3)]);
    assert_eq!(played.owners(), [H2, H3, H0, H3, H2, H4]);
    assert_eq!(played.pairs()[2], (H0, Some(H4)));
    let unreachable = Blocker::QuorumUnreachable;
    let s2 = (false, Some(unreachable));
    assert_eq!(played.ends(), [SERVED, SERVED, s2, SERVED, SERVED, SERVED]);
    let mut runs = report.recon.runs.iter();
    assert!(runs.any(|&(shard, blocker, _, to)| (shard, blocker, to) == (3, unreachable, None)));
    assert!(!repaired(&played).contains(&3));
    assert_eq!(report.verdicts.settles, Verdict::Pass);
    let quorums = [H4, H1, H2, H3].map(|standby| played.quorum(standby, H0));
    assert_eq!(quorums, [1, 2, 2, 2]);
    assert_eq!(played.held_ticks(), 0);
    played.counts_two_at_most((4, 1, false));
    played
}

/// On the standing pairs H0 and H5 are both hosts of s2. H2 and H4 stand by for no shard, and H2 alone of the two
/// keeps two partitions of probers about H0.
#[test]
fn a_shard_that_loses_both_hosts_goes_to_the_fresh_host_the_loop_names() {
    drop(h0_and_h3_lost(placed_on(Placing::SMALL_LOOP)));
    all_taken_over(LOGGED, 5, &[(3, H2)], [H3, H3, H2, H3, H2, H4]);
}

#[test]
fn a_shard_whose_standby_has_one_partition_of_probers_left_is_not_taken_over() {
    h0_and_h5_lost(placed_on(Placing::SMALL_LOOP));
}

#[test]
fn the_loop_names_its_table_s_pairs_from_an_empty_census_and_both_losses_end_as_on_the_table() {
    let bare = Knobs {
        bare: &[0, 1, 2, 3, 4, 5],
        ..LOGGED
    };
    let standbys = hosts_of(Placing::SMALL_LOOP).into_iter().map(|pair| pair.1);
    let table: Vec<(u32, u64)> = (1..).zip(standbys).collect();
    for lost in [h0_and_h3_lost as fn(Knobs) -> Played, h0_and_h5_lost] {
        assert_eq!(named_ahead(&lost(bare)), table);
    }
}
