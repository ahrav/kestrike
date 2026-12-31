//! The detector's count follows the shard records. A lost host that a record still names counts beside the hosts of
//! a later loss, so the two together can reach the threshold at which every survivor suspects itself and no standby
//! nominates. A record that stops naming the host takes it out of the count.
//!
//! The cases read the fleet's history and its agents' [`DetectorLog`]. A case that loses hosts in another number or
//! order than its scenario does not reach that scenario's required outcome, and reads no credit.

use std::collections::BTreeSet;

use super::faults::{Action, Episode, Trigger};
use super::host_tests::{played_over, taken};
use super::hosts::{self, Up};
use super::topology::{DetectorLog, DetectorRow, Knobs, KnobsSet, Placing};
use super::*;
use crate::failover::zone_loop::status::Blocker;

pub(super) const H0: u64 = 1001;
pub(super) const H1: u64 = 1002;
pub(super) const H2: u64 = 1003;
pub(super) const H3: u64 = 1004;
pub(super) const H4: u64 = 1005;
pub(super) const H5: u64 = 1006;
const H6: u64 = 1007;
const H7: u64 = 1008;

/// The run of a case. The knobs it was placed under stay set for the life of the value, so a judgment of the report
/// that reads the layout again reads the run's own.
pub(super) struct Played {
    pub(super) report: Report,
    log: DetectorLog,
    lost: BTreeSet<u64>,
    _knobs: KnobsSet,
}

fn runs(fleet: &Fleet<'_>, host: Host) -> bool {
    let member = fleet.member_of(host);
    member.is_some_and(|member| fleet.hosts[member].up == Up::Running)
}

/// A host is down, and every open loss has sent its drawn GETs.
fn after_a_loss(fleet: &Fleet<'_>) -> bool {
    let sent = |loss: &hosts::Loss| loss.episode.due.is_empty();
    fleet.hosts.iter().any(|host| host.up == Up::Down) && fleet.losses.iter().all(sent)
}

fn placed(fleet: &Fleet<'_>) -> bool {
    let mut cells = 0..fleet.cells.len();
    hosts::booted(fleet) && cells.all(|at| fleet.record_now(at).standby.is_some())
}

/// The zone loop's repair of the first loss is over: every record names a running standby, and a running owner or one
/// whose shard the loop reports blocked, and no lost host's attach waits for its end or its release. An owner drops
/// the pair of an ended attach before its release, so a loss of the owner ahead of that leaves the reclaim due and the
/// fleet unsettled.
fn repaired(fleet: &Fleet<'_>) -> bool {
    let mut cells = 0..fleet.cells.len();
    let over = cells.all(|at| {
        let record = fleet.record_now(at);
        let owned = runs(fleet, record.owner) || fleet.cells[at].blocker.is_some();
        owned && record.standby.is_some_and(|host| runs(fleet, host))
    });
    after_a_loss(fleet) && over && !fleet.unwinding() && !fleet.end_due()
}

fn acknowledged(fleet: &Fleet<'_>) -> bool {
    fleet.cells.iter().all(|cell| cell.acknowledged)
}

/// With no zone loop, each takeover the first loss leaves open is over: no record names a lost owner beside a
/// running standby, and no taker's bring-up is in progress.
fn taken_over(fleet: &Fleet<'_>) -> bool {
    let mut cells = 0..fleet.cells.len();
    let over = cells.all(|at| {
        let record = fleet.record_now(at);
        let standby = record.standby.is_some_and(|host| runs(fleet, host));
        runs(fleet, record.owner) || !standby
    });
    after_a_loss(fleet) && over && fleet.rises.is_empty()
}

/// The loss of the members `first`, and of `then` once the fleet is through with the first loss.
fn losses(config: &Config, first: &[usize], then: &[usize]) -> Vec<Episode> {
    type Holds = fn(&Fleet<'_>) -> bool;
    let triggers: [Holds; 2] = match config.scenario.repairs() {
        true => [placed, repaired],
        false => [acknowledged, taken_over],
    };
    let losses = [first, then].into_iter().zip(triggers);
    let losses = losses.filter(|(scope, _)| !scope.is_empty());
    let crash = |(scope, holds): (&[usize], Holds)| Episode {
        trigger: Trigger::When(holds),
        scope: scope.to_vec(),
        action: Action::Crash,
        heal: None,
    };
    losses.map(crash).collect()
}

/// Plays `script` over a fleet of its own that is placed under `knobs`. The run ends behind the last episode, and an
/// episode that never fires stalls it.
fn play(config: &Config, knobs: Knobs, script: Vec<Episode>) -> Played {
    let crashes = (script.iter()).filter(|episode| episode.action == Action::Crash);
    let lost = crashes.flat_map(|episode| &episode.scope);
    let lost: BTreeSet<u64> = lost.map(|&member| H0 + member as u64).collect();
    let knobs = knobs.set();
    let report = played_over(config, script, |_| {}).expect("a run inside the limits");
    Played {
        report,
        log: knobs.take_log(),
        lost,
        _knobs: knobs,
    }
}

/// The run of `config` that loses the members `first` and then the members `then` ([`losses`]).
pub(super) fn lose(config: Config, knobs: Knobs, first: &[usize], then: &[usize]) -> Played {
    play(&config, knobs, losses(&config, first, then))
}

impl Played {
    fn partition(&self, host: u64) -> u32 {
        let partitions: &[u32] = match self.report.config.shape.placing {
            Placing::Trio => &Placing::TRIO_PARTITIONS,
            _ => &Placing::SMALL_PARTITIONS,
        };
        partitions[(host - H0) as usize]
    }

    fn survivors(&self) -> impl Iterator<Item = u64> {
        let hosts = H0..H0 + u64::from(self.report.config.shape.hosts);
        hosts.filter(|host| !self.lost.contains(host))
    }

    /// The owner and the standby each shard's last record names, in shard order.
    pub(super) fn pairs(&self) -> Vec<(u64, Option<u64>)> {
        let histories = self.report.evidence.histories.iter();
        let last = histories.map(|(_, versions)| versions.last().expect("a seeded record"));
        let names = |record: &ShardRecord| (record.owner.get(), record.standby.map(Host::get));
        last.map(names).collect()
    }

    /// The count of partitions `standby` can take a prober's vote about `owner` from at the run's end: those of the
    /// running hosts besides the two, less the owner's own.
    pub(super) fn quorum(&self, standby: u64, owner: u64) -> usize {
        let probers = (self.survivors()).filter(|host| ![standby, owner].contains(host));
        let partitions: BTreeSet<u32> = probers.map(|host| self.partition(host)).collect();
        let apart = |of: &&u32| **of != self.partition(owner);
        partitions.iter().filter(apart).count()
    }

    /// The shards that end otherwise than served with no blocker, and the blocker of each. A shard is served by a
    /// serving owner beside an enrolled standby.
    pub(super) fn unserved(&self) -> Vec<(u32, Option<Blocker>)> {
        let settled = self.report.evidence.settled.iter();
        let unserved = settled.filter(|settled| !settled.served || settled.blocker.is_some());
        let blocked = |settled: &oracles::Settled| (settled.shard.get(), settled.blocker);
        unserved.map(blocked).collect()
    }

    /// The loop's ticks under the zone's host hold, less those ahead of the hosts' first reports.
    pub(super) fn held_ticks(&self) -> usize {
        let held = self.report.recon.zone_held_rounds.iter();
        held.filter(|&&round| round >= hosts::REPORT_ROUNDS).count()
    }

    fn rows(&self, host: u64) -> impl Iterator<Item = &DetectorRow> {
        self.log.iter().filter(move |row| row.host == host)
    }

    fn last(&self, host: u64) -> &DetectorRow {
        self.rows(host).last().expect("a turn of the host")
    }

    /// No turn of the run counted three suspects or returned a repair demand, and each survivor counted two and ends
    /// at `end`.
    fn counts_two_at_most(&self, end: (usize, usize, bool)) {
        assert_eq!(self.report.hosts.repair_demands, 0);
        for host in self.survivors() {
            let most = self.rows(host).map(|row| row.census.suspected).max();
            assert_eq!((most, count(self.last(host))), (Some(2), end), "{host}");
        }
    }

    /// Each survivor ends at `end` with the lost host `named` among the hosts it tracks, and every nomination of the
    /// run was published ahead of the second loss.
    fn ends_in_self_suspicion(&self, end: (usize, usize, bool), named: u64) {
        for host in self.survivors() {
            let last = self.last(host);
            assert_eq!(count(last), end, "{host}");
            assert!(last.tracks.contains(&named), "{host}: {last:?}");
        }
        let published = &self.report.hosts.published;
        assert!(published.iter().all(|&(_, losses, _)| losses == 1));
    }
}

fn count(row: &DetectorRow) -> (usize, usize, bool) {
    (row.census.tracked, row.census.suspected, row.demand)
}

const LOGGED: Knobs = Knobs {
    detector_log: true,
    ..Knobs::OFF
};

fn placed_on(pairs: [(usize, usize); 6]) -> Knobs {
    Knobs {
        pairs: Some(pairs),
        ..LOGGED
    }
}

/// H2 stands by for s2 alone, so the designation that replaces it takes it out of every record. From the turn behind
/// that designation each survivor counts the two lost owners the records still name, and the dwell of its last turn
/// at three runs out.
#[test]
fn the_loss_at_the_threshold_recovers_once_a_designation_drops_a_lost_standby() {
    let played = lose(
        Config::partition_repair_at(1),
        LOGGED,
        &Placing::TRIO_LOST,
        &[],
    );
    let report = &played.report;
    let mut designations = report.recon.designations.iter();
    let dropped = designations.find(|named| named.shard == 3);
    let dropped = dropped.expect("a standby for s2 in H2's place").round;
    for host in played.survivors() {
        let suspected = played.rows(host).map(|row| row.census.suspected);
        let mut suspected: Vec<usize> = suspected.collect();
        suspected.dedup();
        assert_eq!(suspected, [0, 3, 2, 0], "{host}");
        let ahead = played.rows(host).filter(|row| row.round <= dropped).last();
        let behind = played.rows(host).find(|row| row.round > dropped);
        let counts = [ahead, behind].map(|row| row.map(count));
        assert_eq!(counts, [Some((7, 3, true)), Some((6, 2, true))], "{host}");
        assert_eq!(count(played.last(host)), (4, 0, false), "{host}");
    }
    let nominated = report.recon.first_nomination;
    assert!(nominated.is_some_and(|round| round > dropped));
    assert_eq!(taken(report), [(1, H3), (2, H5)]);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// A round past the one at which the zone loop names another standby for a lost owner whose standby states no
/// nomination.
const HELD_OPEN: u64 = 160;

/// The partition (H0, H1, H2) is lost where each of the three owns one shard and stands by for none. The run is held
/// open to [`HELD_OPEN`].
fn three_lost_owners(config: &Config) -> Played {
    let mut script = losses(config, &Placing::TRIO_LOST, &[]);
    script.push(Episode {
        trigger: Trigger::AtTime(HELD_OPEN),
        scope: Vec::new(),
        // The episode cuts no link: the run goes on until its round.
        action: Action::Drop(Vec::new()),
        heal: None,
    });
    play(config, placed_on(Placing::TRIO_OWNERS), script)
}

/// No record drops a lost owner without a takeover, so every survivor counts the three to the end and nominates none
/// of them. The zone loop names no other standby either: a host that suspects itself is no possible prober, so no
/// standby it could name would gather a quorum.
#[test]
fn three_lost_owners_at_the_threshold_keep_every_survivor_in_self_suspicion() {
    let played = three_lost_owners(&Config::partition_repair_at(1));
    let report = &played.report;
    assert!(report.degraded.end > HELD_OPEN);
    assert_eq!(
        played.pairs()[..3],
        [(H0, Some(H3)), (H1, Some(H5)), (H2, Some(H4))]
    );
    assert_eq!(report.recon.outcomes, [], "no step of the zone loop");
    assert_eq!(report.hosts.nominations, 0);
    assert!(report.hosts.takeovers.is_empty());
    let suspect = Some(Blocker::SelfSuspect);
    assert_eq!(played.unserved(), [1, 2, 3].map(|shard| (shard, suspect)));
    let runs = report.recon.runs.iter();
    let runs: Vec<_> = runs
        .map(|&(shard, blocker, _, to)| (shard, blocker, to))
        .collect();
    assert_eq!(
        runs,
        [1, 2, 3].map(|shard| (shard, Blocker::SelfSuspect, None))
    );
    assert_eq!(played.held_ticks(), 0);
    for host in played.survivors() {
        assert_eq!(count(played.last(host)), (7, 3, true), "{host}");
    }
    for (standby, owner) in [(H3, H0), (H5, H1), (H4, H2)] {
        assert_eq!(played.quorum(standby, owner), 3, "{standby}");
    }
}

/// Where the loop counts hosts that suspect themselves as probers it names a new standby for each of the three
/// shards ahead of [`HELD_OPEN`]. The new standbys suspect themselves as well, so the shards stay unserved.
#[test]
fn control_with_suspecting_hosts_counted_as_probers_the_loop_names_new_standbys_to_no_avail() {
    let config = Config::partition_repair_at(1).hostile(Plant::LostProbersCounted, 0);
    let played = three_lost_owners(&config);
    let named = played.report.recon.designations.iter();
    let named: BTreeSet<_> = named.map(|d| (d.shard, d.round < HELD_OPEN)).collect();
    assert_eq!(named, BTreeSet::from([1, 2, 3].map(|shard| (shard, true))));
    assert_eq!(played.report.hosts.nominations, 0);
    for host in played.survivors() {
        assert_eq!(count(played.last(host)), (7, 3, true), "{host}");
    }
}

/// The partition (H2, H3), which holds every standby of H0, is lost and repaired: H4 and H5 stand by in its place,
/// and no record names H2 or H3, so each running host counts none of its three peers. The loss of H0 behind that is
/// each survivor's one suspect, and still no host takes its shards over, since neither standby has two partitions of
/// probers left. The repair names H0 for s4: H0 and H1 both keep two there, and H1 stands by for s5 already.
#[test]
fn an_owner_lost_behind_its_standbys_repaired_partition_counts_alone_and_is_not_taken_over() {
    let knobs = placed_on(Placing::SMALL_ONE_PARTITION);
    let played = lose(Config::partition_repair(1), knobs, &[2, 3], &[0]);
    assert_eq!(taken(&played.report), [(4, H0), (5, H5)]);
    for host in [H0, H1, H4, H5] {
        let mut counts = played.rows(host).map(count);
        assert!(counts.any(|row| row == (3, 0, false)), "{host}");
    }
    played.counts_two_at_most((3, 1, false));
    let unreachable = Some(Blocker::QuorumUnreachable);
    let of_h0 = [1, 2, 3, 4].map(|shard| (shard, unreachable));
    let unserved = played.unserved();
    assert!(unserved.starts_with(&of_h0), "{unserved:?}");
    assert_eq!(played.pairs()[4], (H5, Some(H0)));
    let quorums = [H4, H5, H1].map(|standby| played.quorum(standby, H0));
    assert_eq!(quorums, [1, 1, 2]);
    assert!(played.held_ticks() > 0, "three hosts are lost");
    assert_eq!(played.report.verdicts.settles, Verdict::Pass);
}

/// H0 and H5 are lost, and s2's standby H4 has one partition of probers left. So s2's record goes on naming H0, and
/// the loss of the partition (H2, H3) behind the repair of the other shards makes three suspects of H1 and of H4.
#[test]
fn a_stuck_shards_lost_owner_counts_in_the_next_loss() {
    let knobs = placed_on(Placing::SMALL_LOOP);
    let played = lose(Config::double_loss(1), knobs, &[0, 5], &[2, 3]);
    assert_eq!(taken(&played.report), [(1, H2), (2, H3)]);
    assert_eq!(played.pairs()[2], (H0, Some(H4)));
    played.ends_in_self_suspicion((4, 3, true), H0);
    let suspect = Some(Blocker::SelfSuspect);
    let of_the_lost = [1, 2, 3, 4, 5].map(|shard| (shard, suspect));
    let unserved = played.unserved();
    assert!(unserved.starts_with(&of_the_lost), "{unserved:?}");
    let runs = played.report.recon.runs.iter().filter(|run| run.0 == 3);
    let blockers: Vec<_> = runs.map(|&(_, blocker, ..)| blocker).collect();
    let moved = [Blocker::QuorumUnreachable, Blocker::SelfSuspect];
    assert_eq!(blockers, moved);
}

/// With no zone loop H7 is lost and H3 takes s5 over, and s3's record goes on naming H7 standby. The loss of the
/// partition (H5, H6) then makes three suspects of every survivor, so H4 nominates nobody for s4, though the hosts
/// beside it stand in two partitions other than H6's.
#[test]
fn a_lost_standby_that_a_record_still_names_costs_the_next_partitions_takeover() {
    let played = lose(Config::partition_loss_at(1), LOGGED, &[7], &[5, 6]);
    assert_eq!(taken(&played.report), [(6, H3)]);
    assert_eq!(
        played.pairs()[3..],
        [(H5, Some(H7)), (H6, Some(H4)), (H3, None)]
    );
    played.ends_in_self_suspicion((7, 3, true), H7);
    assert_eq!(played.quorum(H4, H6), 2);
}

#[test]
fn control_the_partition_alone_counts_two_and_is_taken_over() {
    let played = lose(Config::partition_loss_at(1), LOGGED, &[5, 6], &[]);
    assert_eq!(taken(&played.report), [(4, H7), (5, H4)]);
    played.counts_two_at_most((6, 1, false));
}

/// With H2 in H7's place as s3's standby, no record names H7 once H3 took s5 over.
#[test]
fn control_the_same_two_losses_with_the_lost_host_out_of_the_records_are_taken_over() {
    let knobs = placed_on(Placing::TRIO_H7_OWNER);
    let played = lose(Config::partition_loss_at(1), knobs, &[7], &[5, 6]);
    assert_eq!(taken(&played.report), [(4, H2), (5, H4), (6, H3)]);
    let names = |(owner, standby): &(u64, Option<u64>)| *owner == H7 || *standby == Some(H7);
    assert!(!played.pairs().iter().any(names));
    played.counts_two_at_most((5, 1, false));
}

/// H0's three shards are taken over, and s3's record goes on naming H0 standby. H5 then nominates nobody for s4
/// behind the loss of the partition (H2, H3).
#[test]
fn on_small_a_lost_standby_that_a_record_still_names_costs_the_next_partitions_takeover() {
    let played = lose(Config::partition_loss(1), LOGGED, &[0], &[2, 3]);
    assert_eq!(taken(&played.report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(played.pairs()[3..5], [(H3, Some(H0)), (H2, Some(H5))]);
    played.ends_in_self_suspicion((5, 3, true), H0);
    assert_eq!(played.quorum(H5, H2), 2);
}

#[test]
fn control_on_small_the_partition_alone_counts_two_and_is_taken_over() {
    let played = lose(Config::partition_loss(1), LOGGED, &[2, 3], &[]);
    assert_eq!(taken(&played.report), [(4, H0), (5, H5)]);
    played.counts_two_at_most((4, 1, false));
}
