//! The detector's count follows the shard records. A lost host that a record still names counts beside the hosts of
//! a later loss, so the two together can reach the threshold at which every survivor suspects itself and no standby
//! nominates. A record that stops naming the host takes it out of the count.
//!
//! The cases read the fleet's history and its agents' [`DetectorLog`]. A case that loses hosts in another number or
//! order than its scenario does not reach that scenario's required outcome, and reads no credit.

use std::collections::BTreeSet;
use std::ops::RangeBounds;

use super::faults::{Action, Episode, Trigger};
use super::host_tests::{played_over, taken};
use super::hosts::{self, Up};
use super::lost_owner_tests::{DUE_ROUNDS, SILENT_ROUNDS};
use super::reconcile::Repair;
use super::topology::{DetectorLog, DetectorRow, Knobs, KnobsSet, Placing, TickLog};
use super::*;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::status::Blocker;

pub(super) const H0: u64 = 1001;
pub(super) const H1: u64 = 1002;
pub(super) const H2: u64 = 1003;
pub(super) const H3: u64 = 1004;
pub(super) const H4: u64 = 1005;
pub(super) const H5: u64 = 1006;
pub(super) const H6: u64 = 1007;
pub(super) const H7: u64 = 1008;

/// The run of a case. The knobs it was placed under stay set for the life of the value, so a judgment of the report
/// that reads the layout again reads the run's own.
pub(super) struct Played {
    pub(super) report: Report,
    log: DetectorLog,
    pub(super) ticks: TickLog,
    lost: BTreeSet<u64>,
    _knobs: KnobsSet,
}

pub(super) fn runs(fleet: &Fleet<'_>, host: Host) -> bool {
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
pub(super) fn losses(config: &Config, first: &[usize], then: &[usize]) -> Vec<Episode> {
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
pub(super) fn play(
    config: &Config,
    knobs: Knobs,
    script: Vec<Episode>,
    arm: impl FnOnce(&mut Fleet<'_>),
) -> Played {
    let crashes = (script.iter()).filter(|episode| episode.action == Action::Crash);
    let lost = crashes.flat_map(|episode| &episode.scope);
    let lost: BTreeSet<u64> = lost.map(|&member| H0 + member as u64).collect();
    let knobs = knobs.set();
    let report = played_over(config, script, arm).expect("a run inside the limits");
    Played {
        report,
        log: knobs.take_log(),
        ticks: knobs.take_ticks(),
        lost,
        _knobs: knobs,
    }
}

/// The run of `config` that loses the members `first` and then the members `then` ([`losses`]).
pub(super) fn lose(config: Config, knobs: Knobs, first: &[usize], then: &[usize]) -> Played {
    play(&config, knobs, losses(&config, first, then), |_| {})
}

impl Played {
    fn partition(&self, host: u64) -> u32 {
        let partitions: &[u32] = match self.report.config.shape.placing {
            Placing::Trio => &Placing::TRIO_PARTITIONS,
            _ => &Placing::SMALL_PARTITIONS,
        };
        partitions[(host - H0) as usize]
    }

    pub(super) fn survivors(&self) -> impl Iterator<Item = u64> {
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

    /// The pair each shard's record named ahead of the loss: the first with a standby.
    pub(super) fn placed(&self) -> Vec<(u64, u64)> {
        let histories = self.report.evidence.histories.iter();
        let pair = |record: &ShardRecord| Some((record.owner.get(), record.standby?.get()));
        let first = histories.map(|(_, versions)| versions.iter().find_map(pair));
        first.map(|pair| pair.expect("a named standby")).collect()
    }

    pub(super) fn owners(&self) -> Vec<u64> {
        self.pairs().into_iter().map(|(owner, _)| owner).collect()
    }

    /// The count of partitions `standby` can take a prober's vote about `owner` from at the run's end: those of the
    /// running hosts besides the two, less the owner's own.
    pub(super) fn quorum(&self, standby: u64, owner: u64) -> usize {
        let probers = (self.survivors()).filter(|host| ![standby, owner].contains(host));
        let partitions: BTreeSet<u32> = probers.map(|host| self.partition(host)).collect();
        let apart = |of: &&u32| **of != self.partition(owner);
        partitions.iter().filter(apart).count()
    }

    /// Whether each shard ends with a serving owner beside an enrolled standby, and its blocker, in shard order.
    pub(super) fn ends(&self) -> Vec<End> {
        let settled = self.report.evidence.settled.iter();
        settled.map(|end| (end.served, end.blocker)).collect()
    }

    /// The rounds of the loop's ticks under the zone's host hold, less those ahead of the hosts' first reports.
    pub(super) fn held(&self) -> impl Iterator<Item = u64> {
        let held = self.report.recon.zone_held_rounds.iter().copied();
        held.filter(|&round| round >= hosts::REPORT_ROUNDS)
    }

    /// The shards the loop designated a fresh host for, each with the host, in shard order. A shard stands once for
    /// each such designation, so a second one of a shard shows.
    pub(super) fn fresh(&self) -> Vec<(u32, u64)> {
        let named = self.report.recon.designations.iter();
        let named = named.filter(|d| d.repair == Repair::Need(Need::Fresh));
        let mut named: Vec<(u32, u64)> = named.map(|d| (d.shard, d.host)).collect();
        named.sort_unstable();
        named
    }

    /// The loop's ticks under the zone's host hold, less those ahead of the hosts' first reports.
    pub(super) fn held_ticks(&self) -> usize {
        self.held().count()
    }

    fn rows(&self, host: u64) -> impl Iterator<Item = &DetectorRow> {
        self.log.iter().filter(move |row| row.host == host)
    }

    pub(super) fn last(&self, host: u64) -> &DetectorRow {
        self.rows(host).last().expect("a turn of the host")
    }

    /// The host's reading as round `round` began.
    pub(super) fn ahead(&self, host: u64, round: u64) -> &DetectorRow {
        let ahead = self.rows(host).filter(|row| row.round < round);
        ahead.last().expect("a turn of the host")
    }

    /// The hosts that a turn of `host` in the rounds `span` read dead. While a probe cycle asks about a suspect anew it
    /// reads dead in some turns and not in others, and the census counts it in each.
    pub(super) fn suspected(&self, host: u64, span: impl RangeBounds<u64>) -> BTreeSet<u64> {
        let turns = self.rows(host).filter(|row| span.contains(&row.round));
        turns.flat_map(suspects).collect()
    }

    /// The host's counts from its first turn that counted three to its last, each repeat left out.
    pub(super) fn since_three(&self, host: u64) -> Vec<(usize, usize, bool)> {
        let mut counts: Vec<_> = self.rows(host).map(count).collect();
        counts.dedup();
        let three = counts.iter().position(|count| count.1 >= 3);
        counts.split_off(three.unwrap_or(counts.len()))
    }

    /// Each turn of the host in `rounds` names dead none but hosts of `lost`. The window close behind a spent probe
    /// cycle reads its suspect UNKNOWN until the next close, and the suspect stays counted. So a turn can name fewer
    /// hosts than it counts, and its names are held to `lost` and not to the count.
    fn names_none_but(&self, lost: &BTreeSet<u64>, host: u64, rounds: impl RangeBounds<u64>) {
        for row in self.rows(host).filter(|row| rounds.contains(&row.round)) {
            let (named, round) = (suspects(row), row.round);
            assert!(
                named.is_subset(lost),
                "{host} names {named:?} dead at round {round}, where {lost:?} are lost"
            );
        }
    }

    /// The host names all of `three` dead at its first turn that counts three and at its last turn.
    fn names_three(&self, three: &BTreeSet<u64>, host: u64) {
        let first = self.rows(host).find(|row| row.census.suspected >= 3);
        let first = first.expect("a turn that counts three");
        for row in [first, self.last(host)] {
            let round = row.round;
            assert_eq!(suspects(row), *three, "{host} at round {round}");
        }
    }

    pub(super) fn first_loss(&self) -> u64 {
        self.report.hosts.fired[0].expect("the first loss")
    }

    pub(super) fn second_loss(&self) -> u64 {
        self.report.hosts.fired[1].expect("the second loss")
    }

    /// No turn of the run counted three suspects or returned a repair demand, and each survivor counted two and ends
    /// at `end`.
    pub(super) fn counts_two_at_most(&self, end: (usize, usize, bool)) {
        assert_eq!(self.report.hosts.repair_demands, 0);
        for host in self.survivors() {
            let most = self.rows(host).map(|row| row.census.suspected).max();
            assert_eq!((most, count(self.last(host))), (Some(2), end), "{host}");
        }
    }

    /// Behind the first loss each survivor tracks `tracked` hosts and suspects one, the lost host `named` that a
    /// record still names. The loss of the two hosts of `partition` makes it three and a demand, to the end. No turn
    /// of a survivor names a host dead that is not lost by then, and behind the second loss none but those three. The
    /// run's nominations are those of the first loss's takeovers.
    fn ends_in_self_suspicion(&self, tracked: usize, named: u64, partition: [u64; 2]) {
        let first = &self.lost - &BTreeSet::from(partition);
        let three = BTreeSet::from([named, partition[0], partition[1]]);
        let (loss, second) = (self.first_loss(), self.second_loss());
        for host in self.survivors() {
            let one = self.ahead(host, second);
            assert_eq!(count(one), (tracked, 1, false), "{host}");
            assert_eq!(suspects(one), BTreeSet::from([named]), "{host}");
            assert_eq!(self.since_three(host), [(tracked, 3, true)], "{host}");
            self.names_none_but(&BTreeSet::new(), host, ..loss);
            self.names_none_but(&first, host, loss..second);
            self.names_none_but(&three, host, second..);
            self.names_three(&three, host);
        }
        let published = |loss: usize| -> u32 {
            let rows = self.report.hosts.published.iter();
            rows.filter(|row| row.1 == loss).map(|row| row.2).sum()
        };
        let takeovers = taken(&self.report).len() as u32;
        assert_eq!([published(1), published(2)], [takeovers, 0]);
        assert!(takeovers > 0 && self.report.hosts.nominations == takeovers);
    }

    /// The nominations published behind the first loss alone, and those behind the second.
    pub(super) fn nominated(&self) -> [u32; 2] {
        [1, 2].map(|loss| {
            let rows = self.report.hosts.published.iter();
            rows.filter(|row| row.1 == loss).map(|row| row.2).sum()
        })
    }
}

pub(super) type End = (bool, Option<Blocker>);

pub(super) const SERVED: End = (true, None);

/// A shard that ends short of the pair and under `blocker`. Its owner may still serve it: a case in which nobody does
/// asserts the owners or the takeovers beside this.
pub(super) const fn short_of_a_pair(blocker: Blocker) -> End {
    (false, Some(blocker))
}

/// The hosts the detector's own liveness readings name dead.
fn suspects(row: &DetectorRow) -> BTreeSet<u64> {
    let dead = row.tracks.iter().filter(|(_, dead)| *dead);
    dead.map(|(host, _)| *host).collect()
}

pub(super) fn count(row: &DetectorRow) -> (usize, usize, bool) {
    (row.census.tracked, row.census.suspected, row.demand)
}

pub(super) const LOGGED: Knobs = Knobs {
    logs: true,
    ..Knobs::OFF
};

pub(super) fn placed_on(pairs: [(usize, usize); 6]) -> Knobs {
    Knobs {
        pairs: Some(pairs),
        ..LOGGED
    }
}

#[test]
#[should_panic(expected = "the topology's knobs are set")]
fn a_shared_run_refuses_set_knobs() {
    let config = Config::reenroll(1);
    let warmed = run_shared(&config).map(|_| ());
    assert_eq!(warmed, Ok(()), "the run with no knob");
    let _knobs = LOGGED.set();
    let _ = run_shared(&config);
}

#[test]
#[should_panic(expected = "the topology's knobs are set, and a replay")]
fn a_replay_refuses_set_knobs() {
    let config = Config::reenroll(1);
    let recording = Recording {
        identity: config.identity(),
        tape: Vec::new(),
    };
    let _knobs = LOGGED.set();
    let _ = replay(&config, &recording);
}

/// H2 stands by for s2 alone, so the designation that replaces it takes it out of every record. From the turn behind
/// that designation each survivor counts the two lost owners the records still name, and the dwell of its last turn
/// at three runs out. The takeovers behind that and the run's credit stand in
/// `a_lost_partition_takes_five_designations_above_the_threshold_and_names_self_suspicion_at_it`.
#[test]
fn the_loss_at_the_threshold_recovers_once_a_designation_drops_a_lost_standby() {
    let played = lose(
        Config::partition_repair_at(1),
        LOGGED,
        &Placing::TRIO_LOST,
        &[],
    );
    let mut designations = played.report.recon.designations.iter();
    let dropped = designations.find(|named| named.shard == 3);
    let dropped = dropped.expect("a standby for s2 in H2's place").round;
    let recovers = [(7, 3, true), (6, 2, true), (6, 2, false), (4, 0, false)];
    for host in played.survivors() {
        assert_eq!(played.since_three(host), recovers, "{host}");
        let ahead = suspects(played.ahead(host, dropped + 1));
        assert_eq!(ahead, BTreeSet::from([H0, H1, H2]), "{host}");
        let behind = played.ahead(host, dropped + 2);
        assert_eq!(count(behind), recovers[1], "{host}");
        assert_eq!(suspects(behind), BTreeSet::from([H0, H1]), "{host}");
    }
}

/// A round past the one at which the zone loop names another standby for a lost owner whose standby states no
/// nomination.
const HELD_OPEN: u64 = 160;

/// The partition (H0, H1, H2) is lost where each of the three owns one shard and stands by for none. The run is held
/// open to [`HELD_OPEN`]. Every survivor ends with the three counted, and no turn of it names a host dead that is not
/// lost by then. The shards s0, s1 and s2 end under their lost owners.
fn three_lost_owners(config: &Config) -> Played {
    let mut script = losses(config, &Placing::TRIO_LOST, &[]);
    script.push(Episode {
        trigger: Trigger::AtTime(HELD_OPEN),
        scope: Vec::new(),
        // The episode cuts no link: the run goes on until its round.
        action: Action::Drop(Vec::new()),
        heal: None,
    });
    let played = play(config, placed_on(Placing::TRIO_OWNERS), script, |_| {});
    assert!(played.report.degraded.end > HELD_OPEN);
    let three = BTreeSet::from([H0, H1, H2]);
    let loss = played.first_loss();
    for host in played.survivors() {
        assert_eq!(count(played.last(host)), (7, 3, true), "{host}");
        played.names_none_but(&BTreeSet::new(), host, ..loss);
        played.names_none_but(&three, host, loss..);
        played.names_three(&three, host);
    }
    let lost = short_of_a_pair(Blocker::SelfSuspect);
    assert_eq!(played.ends(), [lost, lost, lost, SERVED, SERVED, SERVED]);
    assert_eq!(played.owners()[..3], [H0, H1, H2]);
    assert_eq!(played.report.hosts.nominations, 0);
    played
}

/// No record drops a lost owner without a takeover, so from the first turn that counts three every survivor counts
/// them to the end, and it nominates none of them. The zone loop names no other standby either: a host that suspects
/// itself is no possible prober, so no standby it could name would gather a quorum.
#[test]
fn three_lost_owners_at_the_threshold_keep_every_survivor_in_self_suspicion() {
    let played = three_lost_owners(&Config::partition_repair_at(1));
    let report = &played.report;
    for host in played.survivors() {
        assert_eq!(played.since_three(host), [(7, 3, true)], "{host}");
    }
    assert_eq!(
        played.pairs()[..3],
        [(H0, Some(H3)), (H1, Some(H5)), (H2, Some(H4))]
    );
    assert_eq!(report.recon.outcomes, [], "no step of the zone loop");
    assert!(report.hosts.takeovers.is_empty());
    let runs = report.recon.runs.iter();
    let runs: Vec<_> = runs
        .map(|&(shard, blocker, _, to)| (shard, blocker, to))
        .collect();
    assert_eq!(
        runs,
        [1, 2, 3].map(|shard| (shard, Blocker::SelfSuspect, None))
    );
    assert_eq!(played.held_ticks(), 0);
    for (standby, owner) in [(H3, H0), (H5, H1), (H4, H2)] {
        assert_eq!(played.quorum(standby, owner), 3, "{standby}");
    }
}

/// Where the loop counts hosts that suspect themselves as probers it names another standby once for each of the three
/// shards, when the wait for a nomination is over and ahead of [`HELD_OPEN`]. A new standby's detector opens its
/// observation of the lost owner anew, so behind the designations H5 counts one fewer for s2 and H6 two fewer for s0
/// and s1, and at the end both suspect themselves as before.
#[test]
fn control_with_suspecting_hosts_counted_as_probers_the_loop_names_new_standbys_to_no_avail() {
    let config = Config::partition_repair_at(1).hostile(Plant::LostProbersCounted, 0);
    let played = three_lost_owners(&config);
    let wait = played.first_loss() + SILENT_ROUNDS + DUE_ROUNDS;
    let fresh = played.fresh();
    let shards: Vec<u32> = fresh.iter().map(|named| named.0).collect();
    assert_eq!(shards, [1, 2, 3], "one new standby a shard: {fresh:?}");
    for ((shard, host), placed) in fresh.into_iter().zip([H3, H5, H4]) {
        assert_ne!(host, placed, "shard {shard}");
    }
    let named = &played.report.recon.designations;
    assert_eq!(named.len(), 3, "no designation beside the three: {named:?}");
    let counted = |host| count(played.ahead(host, named[2].round + 2)).1;
    assert_eq!([H5, H6].map(counted), [2, 1]);
    for named in named {
        assert!((wait..HELD_OPEN).contains(&named.round), "{named:?}");
    }
}

/// The partition (H2, H3), which holds every standby of H0, is lost and repaired: H4 and H5 stand by in its place,
/// and no record names H2 or H3, so each running host suspects none of its three peers. The loss of H0 behind that is
/// each survivor's one suspect, and still no host takes its shards over, since neither standby has two partitions of
/// probers left. The repair names H0 for s4: H0 and H1 both keep two there, and H1 stands by for s5 already. So s4
/// ends served by H5 and short of a standby.
#[test]
fn an_owner_lost_behind_its_standbys_repaired_partition_counts_alone_and_is_not_taken_over() {
    let knobs = placed_on(Placing::SMALL_ONE_PARTITION);
    let played = lose(Config::partition_repair(1), knobs, &[2, 3], &[0]);
    assert_eq!(taken(&played.report), [(4, H0), (5, H5)]);
    for host in [H0, H1, H4, H5] {
        let repaired = played.ahead(host, played.second_loss());
        assert_eq!(count(repaired), (3, 0, false), "{host}");
        assert_eq!(suspects(repaired), BTreeSet::new(), "{host}");
    }
    played.counts_two_at_most((3, 1, false));
    for host in played.survivors() {
        assert_eq!(suspects(played.last(host)), BTreeSet::from([H0]), "{host}");
    }
    let of_h0 = short_of_a_pair(Blocker::QuorumUnreachable);
    let s4 = short_of_a_pair(Blocker::NoEligibleHost);
    assert_eq!(played.ends(), [of_h0, of_h0, of_h0, of_h0, s4, SERVED]);
    assert_eq!(played.pairs()[4], (H5, Some(H0)));
    let quorums = [H4, H5, H1].map(|standby| played.quorum(standby, H0));
    assert_eq!(quorums, [1, 1, 2]);
    assert!(played.held_ticks() > 0, "three hosts are lost");
    assert_eq!(played.report.verdicts.settles, Verdict::Pass);
}

/// H0 and H5 are lost, and s2's standby H4 has one partition of probers left. So s2's record goes on naming H0, and
/// the loss of the partition (H2, H3) behind the repair of the other shards makes three suspects of H1 and of H4. H4
/// serves s5 on and is short of a standby.
#[test]
fn a_stuck_shards_lost_owner_counts_in_the_next_loss() {
    let knobs = placed_on(Placing::SMALL_LOOP);
    let played = lose(Config::double_loss(1), knobs, &[0, 5], &[2, 3]);
    assert_eq!(taken(&played.report), [(1, H2), (2, H3)]);
    assert_eq!(played.pairs()[2], (H0, Some(H4)));
    played.ends_in_self_suspicion(4, H0, [H2, H3]);
    let lost = short_of_a_pair(Blocker::SelfSuspect);
    let s5 = short_of_a_pair(Blocker::NoEligibleHost);
    assert_eq!(played.ends(), [lost, lost, lost, lost, lost, s5]);
    assert_eq!(played.owners(), [H2, H3, H0, H3, H2, H4]);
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
    played.ends_in_self_suspicion(7, H7, [H5, H6]);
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
    played.ends_in_self_suspicion(5, H0, [H2, H3]);
    assert_eq!(played.quorum(H5, H2), 2);
}

#[test]
fn control_on_small_the_partition_alone_counts_two_and_is_taken_over() {
    let played = lose(Config::partition_loss(1), LOGGED, &[2, 3], &[]);
    assert_eq!(taken(&played.report), [(4, H0), (5, H5)]);
    played.counts_two_at_most((4, 1, false));
}
