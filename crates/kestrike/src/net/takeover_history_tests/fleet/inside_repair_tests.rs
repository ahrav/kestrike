//! A fault inside a running repair: while the zone loop replaces a lost standby, a partition is lost or the owner that
//! waits for the standby falls silent.
//!
//! The loop reads a host lost some thirty rounds behind its stop. In that round it reserves a host in each lost
//! standby's place, eight rounds ahead of the host's designation. A takeover from the lost host waits longer: the loop
//! ends and detaches the lost owner's attach first. So a fault behind the reservation meets records that still name the
//! first lost host.
//!
//! The cases read the fleet's history, its agents' `DetectorLog` and its loop's `TickLog`. A case that loses hosts in
//! another number or order than its scenario does not reach that scenario's required outcome, and reads no credit.

use std::collections::BTreeSet;
use std::ops::Range;

use super::degraded::Kind;
use super::detector_count_tests::{
    End, H0, H1, H2, H3, H4, H5, H6, H7, LOGGED, Played, SERVED, count, lose, losses, play, runs,
    short_of_a_pair,
};
use super::faults::{Action, Episode, Trigger};
use super::host_tests::taken;
use super::hosts::Up;
use super::reconcile::{Designation, RETIRE_TICKS, Repair, TICK_ROUNDS};
use super::topology::{Knobs, TickRow};
use super::*;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, ShardState};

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
    let first = played.first_loss();
    let one = BTreeSet::from([H0]);
    let three = BTreeSet::from([H0, H2, H3]);
    for host in played.survivors() {
        assert_eq!(count(played.ahead(host, second)), (5, 1, false), "{host}");
        assert_eq!(played.since_three(host), [(5, 3, true)], "{host}");
        assert_eq!(played.suspected(host, ..first), BTreeSet::new(), "{host}");
        assert_eq!(played.suspected(host, first..second), one, "{host}");
        assert_eq!(played.suspected(host, second..), three, "{host}");
    }
    assert_eq!(played.nominated(), [3, 0]);
    assert_eq!(report.hosts.nominations, 3);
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

/// The rounds from the owner's pause to its resume.
const SILENT: u64 = 300;

/// The hosts H3 and H5 of zone 1, which stand by for H0's shards s0 to s3 and for s5 and s7, are lost once the fleet
/// booted. H0 pauses in the first round at whose start `holds` does. The resume's round is the pause's and [`SILENT`],
/// the script's own sum. The scenario's drawn rounds are left out, so the credit lacks their witness. An episode that
/// never fires stalls the run at its horizon, and no case exercises that.
fn silent_owner(wide: bool, holds: Option<fn(&Fleet<'_>) -> bool>) -> Played {
    let mut config = Config::large(1);
    if wide {
        let shape = &mut config.shape;
        (shape.zones, shape.hosts, shape.shards) = (1, 8, 8);
    }
    let mut script = losses(&config, &[3, 5], &[]);
    script.extend(holds.map(|holds| Episode {
        trigger: Trigger::When(holds),
        scope: vec![0],
        action: Action::Pause,
        heal: Some(SILENT),
    }));
    let knobs = Knobs { wide, ..LOGGED };
    let played = play(&config, knobs, script, |fleet| fleet.cycles.kinds.clear());
    let report = &played.report;
    let verdicts = &report.verdicts;
    let verdicts = [&verdicts.one_owner, &verdicts.retained, &verdicts.settles];
    assert_eq!(verdicts, [&Verdict::Pass; 3]);
    assert_eq!(report.credit(), Verdict::Unrun(hosts::CYCLE_ROUNDS));
    played
}

/// The first round `ROUNDS` or more behind H3's stop.
fn behind_the_loss<const ROUNDS: u64>(fleet: &Fleet<'_>) -> bool {
    let lost = &fleet.hosts[3];
    lost.up == Up::Down && fleet.round >= lost.stopped + ROUNDS
}

fn four_in_flight(fleet: &Fleet<'_>) -> bool {
    (0..4).all(|at| in_flight(fleet, at))
}

/// `starts`, each a shard and its host, in one round.
fn at(round: u64, starts: &[(u32, u64)]) -> Vec<(u64, u32, u64)> {
    let starts = starts.iter();
    starts.map(|&(shard, host)| (round, shard, host)).collect()
}

fn of_h0(played: &Played, kind: Kind) -> Vec<(u64, u32, u64)> {
    let mut steps = steps(played, kind);
    steps.retain(|step| step.2 == H0);
    steps
}

/// The ticks of zone 1's loop.
fn ticks(played: &Played) -> impl Iterator<Item = &TickRow> {
    played.ticks.iter().filter(|row| row.reconciler == 0)
}

/// The count of starts in flight, at each round of `span` in which it changed.
fn units(played: &Played, span: Range<u64>) -> Vec<(u64, usize)> {
    let units = ticks(played).map(|row| (row.round, row.inflight.expect("a census")));
    let mut units: Vec<_> = units.collect();
    units.dedup_by_key(|row| row.1);
    units.retain(|row| span.contains(&row.0));
    units
}

/// The states of `shards`, at each round of `span` in which one of them changed.
fn states(played: &Played, shards: &[u32], span: Range<u64>) -> Vec<(u64, Vec<ShardState>)> {
    let of = |row: &TickRow| {
        let states = row.states.iter().filter(|row| shards.contains(&row.0));
        (row.round, states.map(|row| row.1).collect())
    };
    let mut states: Vec<(u64, Vec<ShardState>)> = ticks(played).map(of).collect();
    states.dedup_by(|next, kept| next.1 == kept.1);
    states.retain(|row| span.contains(&row.0));
    states
}

fn unreserved(host: u64) -> ShardState {
    ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: Host::new(host).expect("a nonzero host"),
    }
}

/// Each of `shards` reads `LossUnconfirmed` until the loop reads its standby lost, and then the blockers `named`, each
/// from its first round to the round it ends in.
fn blocked(played: &Played, shards: &[u32], named: &[(Blocker, u64, u64)]) {
    let ahead = [(Blocker::LossUnconfirmed, 20, 32)];
    let named = ahead.iter().chain(named);
    let named: Vec<_> = named.map(|&(by, from, to)| (by, from, Some(to))).collect();
    let runs = &played.report.recon.runs;
    for shard in shards {
        let of_shard = runs.iter().filter(|run| run.0 == *shard);
        let of_shard: Vec<_> = of_shard.map(|&(_, by, from, to)| (by, from, to)).collect();
        assert_eq!(of_shard, named, "shard {shard}");
    }
}

/// H0 paused in round `pause`. Each tick from round `from` to the resume reads the zone's host hold, and no other
/// does. No standby takes a shard over. Returns the resume's round.
fn held_from(played: &Played, pause: u64, from: u64) -> u64 {
    let resumed = pause + SILENT;
    assert_eq!(played.report.hosts.fired, [Some(1), Some(pause)]);
    let held: Vec<u64> = (from..resumed).step_by(TICK_ROUNDS as usize).collect();
    assert_eq!(played.held().collect::<Vec<_>>(), held);
    assert_eq!(taken(&played.report), []);
    resumed
}

/// H0's shards s0 to s3, and the hosts that the loop names for them on the two layouts.
const OWNED: [u32; 4] = [1, 2, 3, 4];
const ON_LARGE: [(u32, u64); 4] = [(1, H2), (2, H4), (3, H2), (4, H4)];
const ON_WIDE: [(u32, u64); 4] = [(1, H2), (2, H4), (3, H6), (4, H7)];
/// H0 stands by for no shard, so the loop gives it the standby roles of s5 and s7 first.
const ON_H0: [(u32, u64); 2] = [(6, H0), (8, H0)];

/// The loop starts four replacements at a time. A start gives its unit back once its pair is enrolled, and its
/// designation waits for the new standby's own report. So s5 and s7 start in round 38, two rounds ahead of the
/// designations of H0's four shards. No tick reads the zone's host hold.
fn replaced_with_no_hold(wide: bool, starts: &[(u32, u64)]) {
    let played = silent_owner(wide, None);
    let report = &played.report;
    assert_eq!(report.hosts.fired, [Some(1)]);
    let reserved = [at(32, starts), at(38, &ON_H0)].concat();
    assert_eq!(steps(&played, Kind::Reserve), reserved);
    let designated = [at(40, starts), at(50, &ON_H0)].concat();
    assert_eq!(steps(&played, Kind::Designate), designated);
    let mut named = report.recon.designations.iter();
    assert!(named.all(|named| named.repair == Repair::Need(Need::Standby)));
    let ahead = [(0, 0), (34, 4), (38, 0)];
    let designating = [(40, 4), (42, 2), (44, 0), (50, 2), (52, 0)];
    assert_eq!(
        units(&played, 0..u64::MAX),
        [&ahead[..], &designating].concat()
    );
    assert_eq!(played.held_ticks(), 0);
    assert_eq!(taken(report), []);
}

#[test]
fn control_the_two_lost_standby_hosts_of_a_running_owner_are_replaced_with_no_hold() {
    replaced_with_no_hold(false, &ON_LARGE);
}

/// H0 pauses behind its four reservations, and its report ages out behind their designations. Three hosts of six then
/// read lost or unknown, which raises the hold. H0 stands in the slots of s5 and s7, its attaches requested in round
/// 42, and holds two units. A slot's clock runs 120 rounds: the loop ends both entries in round 162, and the hold bars
/// every other host. The entries are released behind two settled listings, in round 212. The slots still name H0, whose
/// second clock has run since round 166, so they ask for their units again until it passes in round 286. A host that
/// failed a slot ranks last for it, so H1 and H2 take the two roles behind the resume. H0's own shards keep their new
/// standbys, which suspect themselves and nominate nobody.
#[test]
fn an_owner_silent_with_four_starts_in_flight_loses_its_own_two_starts_to_their_clocks() {
    let played = silent_owner(false, Some(four_in_flight));
    let resumed = held_from(&played, 33, 52);
    let moved = [(6, H1), (8, H2)];
    let reserved = [at(32, &ON_LARGE), at(38, &ON_H0), at(resumed + 1, &moved)];
    assert_eq!(steps(&played, Kind::Reserve), reserved.concat());
    let designated = [at(40, &ON_LARGE), at(resumed + 17, &moved)].concat();
    assert_eq!(steps(&played, Kind::Designate), designated);
    assert_eq!(of_h0(&played, Kind::Attach), at(42, &ON_H0));
    assert_eq!(of_h0(&played, Kind::End), at(162, &ON_H0));
    assert_eq!(of_h0(&played, Kind::ReleaseAttach), at(212, &ON_H0));

    let span = 52..resumed;
    let counted = [(164, 0), (214, 2), (286, 0)];
    assert_eq!(
        units(&played, 42..resumed),
        [&[(42, 2)][..], &counted].concat()
    );
    let barred = || vec![unreserved(H1); 2];
    let unconfirmed = || vec![ShardState::NoCandidate; 2];
    let course = [
        (52, unconfirmed()),
        (162, vec![ShardState::Closed; 2]),
        (164, barred()),
        (214, unconfirmed()),
        (286, barred()),
    ];
    assert_eq!(states(&played, &[6, 8], span), course);
    let named = [
        (Blocker::LossUnconfirmed, 52, 162),
        (Blocker::AttachClosed, 162, 164),
        (Blocker::NoEligibleHost, 164, 214),
        (Blocker::LossUnconfirmed, 214, 286),
        (Blocker::NoEligibleHost, 286, resumed + 1),
    ];
    blocked(&played, &[6, 8], &named);
    let kept = [(42, vec![ShardState::Protected; 4])];
    assert_eq!(states(&played, &OWNED, 42..resumed), kept);
    blocked(&played, &OWNED, &[(Blocker::SelfSuspect, 52, resumed + 1)]);
}

/// H0 reads unknown in the round that reads its two standby hosts lost, round 32. The loop starts nothing for an owner
/// it cannot confirm. The hold bars the starts of s5 and s7, and such a start of a standby names `NoEligibleHost`.
/// Every start waits for the resume, and each designation for the new standby's own report.
fn silent_ahead_of_the_reading(holds: fn(&Fleet<'_>) -> bool, pause: u64, from: u64) {
    let played = silent_owner(false, Some(holds));
    let resumed = held_from(&played, pause, from);
    let reserved = [at(resumed, &ON_LARGE), at(resumed + 6, &ON_H0)].concat();
    assert_eq!(steps(&played, Kind::Reserve), reserved);
    let designated = [at(resumed + 14, &ON_LARGE), at(resumed + 20, &ON_H0)];
    assert_eq!(steps(&played, Kind::Designate), designated.concat());
    let unknown = [(32, vec![ShardState::OwnerUnknown; 4])];
    assert_eq!(states(&played, &OWNED, 32..resumed), unknown);
    blocked(&played, &OWNED, &[(Blocker::OwnerNotReady, 32, resumed)]);
    let barred = [(32, vec![unreserved(H4), unreserved(H2)])];
    assert_eq!(states(&played, &[6, 8], 32..resumed), barred);
    blocked(&played, &[6, 8], &[(Blocker::NoEligibleHost, 32, resumed)]);
}

#[test]
fn an_owner_silent_five_rounds_behind_the_loss_gets_no_start_ahead_of_its_resume() {
    silent_ahead_of_the_reading(behind_the_loss::<5>, 6, 10);
}

#[test]
fn an_owner_silent_fifteen_rounds_behind_the_loss_gets_no_start_ahead_of_its_resume() {
    silent_ahead_of_the_reading(behind_the_loss::<15>, 16, 32);
}

/// H0 pauses ahead of the round that reads its two standby hosts lost, and still reads live in it: its report ages out
/// one tick behind the four designations. By then the starts of s5 and s7 have their attach entries recorded, in round
/// 40, and no attach requested. Their slots' clock of 120 rounds passes in round 164. Both rows then read closed: a
/// volume takes three attaches, and the owner, the lost standby and H0 hold them. The hold withholds the end that would
/// free one, so it comes at the resume. H0 failed both slots, and H1 and H2 take the roles.
#[test]
fn an_owner_silent_behind_its_starts_designations_holds_two_recorded_attaches_to_its_resume() {
    let played = silent_owner(false, Some(behind_the_loss::<25>));
    let resumed = held_from(&played, 26, 42);
    let moved = [(6, H1), (8, H2)];
    let reserved = [at(32, &ON_LARGE), at(38, &ON_H0), at(resumed + 2, &moved)];
    assert_eq!(steps(&played, Kind::Reserve), reserved.concat());
    let designated = [at(40, &ON_LARGE), at(resumed + 14, &moved)].concat();
    assert_eq!(steps(&played, Kind::Designate), designated);
    assert_eq!(of_h0(&played, Kind::RecordAttach), at(40, &ON_H0));
    assert_eq!(of_h0(&played, Kind::Attach), []);
    assert_eq!(of_h0(&played, Kind::End), at(resumed, &ON_H0));

    let span = 42..resumed;
    assert_eq!(units(&played, span.clone()), [(42, 2), (164, 0)]);
    let course = [
        (42, vec![ShardState::NoCandidate; 2]),
        (164, vec![ShardState::Closed; 2]),
    ];
    assert_eq!(states(&played, &[6, 8], span.clone()), course);
    let named = [
        (Blocker::LossUnconfirmed, 42, 164),
        (Blocker::AttachClosed, 164, resumed + 2),
    ];
    blocked(&played, &[6, 8], &named);
    let kept = [(42, vec![ShardState::Protected; 4])];
    assert_eq!(states(&played, &OWNED, span), kept);
    blocked(&played, &OWNED, &[(Blocker::SelfSuspect, 42, resumed)]);
}

/// The largest of the four partitions holds three hosts, so the zone's host hold bars no start here.
#[test]
fn control_on_eight_hosts_the_two_lost_standby_hosts_are_replaced_with_no_hold() {
    replaced_with_no_hold(true, &ON_WIDE);
}

/// The same silence where no hold stands. Behind the slots' clock the loop ends H0's two recorded attaches in round 164
/// and starts s5 and s7 on H4 and H2. Their designations in round 180 take the names of H3 and H5 out of the records,
/// so the survivors count H0 alone, and the four new standbys nominate it. The loop fences H0 in round 190. Behind two
/// settled listings of its detached instance they take its shards over, in round 241 and ahead of its resume.
#[test]
fn on_eight_hosts_the_silent_owner_s_shards_are_taken_over_once_its_two_starts_moved() {
    let played = silent_owner(true, Some(behind_the_loss::<25>));
    let report = &played.report;
    assert_eq!(report.hosts.fired, [Some(1), Some(26)]);
    assert_eq!(played.held_ticks(), 0);
    let moved = [(6, H4), (8, H2)];
    let behind = [(1, H7), (2, H6), (3, H4), (4, H2)];
    let reserved = [
        at(32, &ON_WIDE),
        at(38, &ON_H0),
        at(166, &moved),
        at(242, &behind),
    ];
    assert_eq!(steps(&played, Kind::Reserve), reserved.concat());
    let designated = [at(40, &ON_WIDE), at(180, &moved), at(250, &behind)];
    assert_eq!(steps(&played, Kind::Designate), designated.concat());
    assert_eq!(of_h0(&played, Kind::RecordAttach), at(40, &ON_H0));
    assert_eq!(of_h0(&played, Kind::Attach), []);
    let fenced: Vec<_> = OWNED.iter().map(|&shard| (shard, H0)).collect();
    let ended = [at(164, &ON_H0), at(190, &fenced)].concat();
    assert_eq!(of_h0(&played, Kind::End), ended);

    let course = [
        (42, vec![ShardState::NoCandidate; 2]),
        (164, vec![ShardState::Closed; 2]),
        (166, vec![unreserved(H4), unreserved(H2)]),
    ];
    assert_eq!(states(&played, &[6, 8], 42..168), course);
    assert_eq!(units(&played, 42..168), [(42, 2), (164, 0)]);
    let named = [
        (Blocker::LossUnconfirmed, 42, 164),
        (Blocker::AttachClosed, 164, 166),
    ];
    blocked(&played, &[6, 8], &named);
    let kept = [(42, vec![ShardState::Protected; 4])];
    assert_eq!(states(&played, &OWNED, 42..242), kept);
    let named = [
        (Blocker::SelfSuspect, 42, 190),
        (Blocker::NoEligibleHost, 248, 250),
    ];
    blocked(&played, &OWNED, &named);

    let won = report.hosts.takeovers.iter();
    let won = won.filter(|row| row.refused.is_none());
    let mut won: Vec<_> = won.map(|row| (row.round, row.shard, row.host)).collect();
    won.sort_unstable();
    assert_eq!(won, at(241, &ON_WIDE));
    for host in played.survivors() {
        assert_eq!(played.last(host).census.suspected, 0, "{host}");
    }
}
