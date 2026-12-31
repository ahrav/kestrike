//! Two hosts of the `small` layout are lost at once beside a running zone loop: the partition that holds every
//! standby of one owner, and pairs of hosts of two partitions. The cases state which shards the named standbys take
//! over and which standbys the repair can name.
//!
//! A standby's quorum about a lost owner takes probers in two partitions other than the owner's. A loss that empties
//! one of the four partitions leaves a standby that stands alone in its own one partition to probe from.

use std::collections::BTreeSet;

use super::detector_count_tests::{H0, H1, H2, H3, H4, H5, Played, lose};
use super::host_tests::taken;
use super::reconcile::Repair;
use super::topology::{Knobs, Placing};
use super::*;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::status::Blocker;

const ONE_PARTITION: Knobs = Knobs {
    pairs: Some(Placing::SMALL_ONE_PARTITION),
    ..Knobs::OFF
};

const LOOP: Knobs = Knobs {
    pairs: Some(Placing::SMALL_LOOP),
    ..Knobs::OFF
};

/// The shards the loop named a standby for behind the loss.
fn repaired(played: &Played) -> BTreeSet<u32> {
    let named = played.report.recon.designations.iter();
    named.filter(|d| d.after_loss).map(|d| d.shard).collect()
}

/// The partition (H0, H1) is lost. H3 then owns three shards in the partition (H2, H3), and H4 and H5, the hosts the
/// loop may name for them, each leave the other's partition alone to probe from. So does H5 as the standby H2 kept.
/// The host with two partitions left stands in the owner's own.
#[test]
fn a_lost_partition_of_owners_leaves_the_standbys_of_four_shards_short_of_a_quorum() {
    let played = lose(Config::partition_repair(1), Knobs::OFF, &[0, 1], &[]);
    let report = &played.report;
    assert_eq!(taken(report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(played.unserved(), []);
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
    assert_eq!(played.unserved(), []);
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
    let played = h2_s_partition_lost(ONE_PARTITION);
    assert_eq!(repaired(&played), BTreeSet::from([1, 2, 3, 4, 5]));
}

#[test]
fn the_same_partition_lost_on_the_standing_pairs_leaves_the_standby_outside_it_in_place() {
    let played = h2_s_partition_lost(Knobs::OFF);
    assert_eq!(repaired(&played), BTreeSet::from([1, 2, 4, 5]));
    assert_eq!(played.pairs()[2], (H0, Some(H5)));
}

#[test]
fn the_loop_puts_every_standby_of_one_owner_into_the_partition_that_is_then_lost() {
    let played = h2_s_partition_lost(Knobs {
        bare: &[2],
        ..Knobs::OFF
    });
    let first = played.report.recon.designations[0];
    assert_eq!((first.shard, first.host, first.after_loss), (3, H2, false));
    assert_eq!(repaired(&played), BTreeSet::from([1, 2, 3, 4, 5]));
}

/// H0 and H3 are lost where the loop's own standbys leave two shards, s1 and s3, with neither host. s0 and s2 go to
/// their standbys, and each of the two others goes to the fresh host the loop names for it.
fn h0_and_h3_lost(knobs: Knobs) -> Played {
    let played = lose(Config::double_loss(1), knobs, &[0, 3], &[]);
    let report = &played.report;
    let fresh = report.recon.designations.iter();
    let fresh = fresh.filter(|d| d.repair == Repair::Need(Need::Fresh));
    let mut takers: Vec<(u32, u64)> = fresh.map(|d| (d.shard, d.host)).collect();
    let shards: Vec<u32> = takers.iter().map(|(shard, _)| *shard).collect();
    assert_eq!(shards, [2, 4]);
    takers.extend([(1, H2), (3, H4)]);
    takers.sort_unstable();
    assert_eq!(taken(report), takers);
    assert_eq!(played.unserved(), []);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    played
}

/// H0 and H5 are lost. H2 and H3 take s0 and s1 over. s2's standby H4 has H2 and H3 of one partition to probe with,
/// so s2 ends unserved under its lost owner's name, though each of the three other hosts would gather a quorum.
fn h0_and_h5_lost(knobs: Knobs) -> Played {
    let played = lose(Config::double_loss(1), knobs, &[0, 5], &[]);
    let report = &played.report;
    assert_eq!(taken(report), [(1, H2), (2, H3)]);
    assert_eq!(played.pairs()[2], (H0, Some(H4)));
    let unreachable = Blocker::QuorumUnreachable;
    assert_eq!(played.unserved(), [(3, Some(unreachable))]);
    let mut runs = report.recon.runs.iter();
    assert!(runs.any(|&(shard, blocker, _, to)| (shard, blocker, to) == (3, unreachable, None)));
    assert!(!repaired(&played).contains(&3));
    assert_eq!(report.verdicts.settles, Verdict::Pass);
    let quorums = [H4, H1, H2, H3].map(|standby| played.quorum(standby, H0));
    assert_eq!(quorums, [1, 2, 2, 2]);
    assert_eq!(played.held_ticks(), 0);
    played
}

#[test]
fn two_shards_that_lose_both_hosts_go_to_the_fresh_hosts_the_loop_names() {
    h0_and_h3_lost(LOOP);
}

#[test]
fn a_shard_whose_standby_has_one_partition_of_probers_left_is_not_taken_over() {
    h0_and_h5_lost(LOOP);
}

#[test]
fn the_loop_names_its_table_s_pairs_from_an_empty_census_and_both_losses_end_as_on_the_table() {
    let bare = Knobs {
        bare: &[0, 1, 2, 3, 4, 5],
        ..Knobs::OFF
    };
    let table: Vec<(u32, u64)> = (1..)
        .zip(Placing::SMALL_LOOP)
        .map(|(shard, (_, standby))| (shard, H0 + standby as u64))
        .collect();
    for lost in [h0_and_h3_lost as fn(Knobs) -> Played, h0_and_h5_lost] {
        let played = lost(bare);
        let named = played.report.recon.designations.iter();
        let first = named.filter(|d| !d.after_loss).map(|d| (d.shard, d.host));
        assert_eq!(first.collect::<Vec<_>>(), table);
    }
}
