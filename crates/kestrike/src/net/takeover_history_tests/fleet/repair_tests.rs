use std::collections::BTreeSet;

use super::hosts;
use super::oracles;
use super::reconcile::{self, CrashCell, Reclaim, Refused, Repair};
use super::*;
use crate::failover::retire::Target;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::status::Blocker;

/// A reservation step of shard 1 by host 2 that the census refused with `refusal`.
fn reserve(refusal: crate::failover::standbys::Refusal) -> Refused {
    let target = Target {
        generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
        owner: crate::failover::sim::host(1),
        attempts: 1,
    };
    let step = Step::Reserve {
        shard: crate::net::ownership::Shard::new(1).unwrap(),
        host: crate::failover::sim::host(2),
        target,
    };
    Refused::Step(step, StepVerdict::Wait(Reason::Population(refusal)))
}

const H0: u64 = 1001;
const H1: u64 = 1002;
const H3: u64 = 1004;
const H5: u64 = 1006;

fn passing(config: &Config) -> Report {
    let report = run_shared(config).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    report
}

pub(super) fn taken(report: &Report) -> Vec<(u32, u64)> {
    let mut taken: Vec<(u32, u64)> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    taken.sort_unstable();
    taken
}

fn last_records(report: &Report) -> Vec<ShardRecord> {
    let histories = report.evidence.histories.iter();
    histories
        .map(|(_, versions)| *versions.last().unwrap())
        .collect()
}

/// The hosts that versions of the shard's record named standby under an unchanged owner, in version order: one entry
/// per designation write.
fn designated(report: &Report, shard: u32) -> Vec<u64> {
    let (_, versions) = &report.evidence.histories[shard as usize - 1];
    let changed = versions
        .windows(2)
        .filter(|pair| pair[0].owner == pair[1].owner && pair[0].standby != pair[1].standby);
    changed
        .filter_map(|pair| pair[1].standby.map(|host| host.get()))
        .collect()
}

fn blocked(report: &Report, shard: u32) -> Option<Blocker> {
    let mut settled = report.evidence.settled.iter();
    settled
        .find(|settled| settled.shard.get() == shard)
        .and_then(|settled| settled.blocker)
}

/// The decisions of a host run less its runnable-actor decisions, of which the run recorded one for each round since
/// its hosts started.
fn beyond_actor_turns(report: &Report) -> u64 {
    assert_eq!(
        report.actor_turns, report.degraded.end,
        "one runnable-actor decision a round since the hosts started"
    );
    report.decisions - report.actor_turns
}

/// With no fault, the loop's first survey after warm-up finds each named standby in the boot census, the settle phase
/// finds every shard served with an enrolled standby the census lists, and the loop makes no store write and no
/// mutating call from then on (LOOP-FIXPOINT).
#[test]
fn the_boot_survey_lists_every_named_standby_and_the_fleet_settles_with_six_census_entries() {
    the_boot_survey_lists_every_named_standby_and_the_fleet_settles_with_six_census_entries_on(1);
}

fn the_boot_survey_lists_every_named_standby_and_the_fleet_settles_with_six_census_entries_on(
    root: u64,
) {
    let report = passing(&Config::settle(root));
    assert_eq!(report.evidence.censuses, [6]);
    assert!(report.recon.designations.is_empty());
    assert!(report.evidence.settled.iter().all(|settled| settled.served));
    assert!(report.recon.settle.and_then(|phase| phase.turns).is_some());
    assert_eq!(report.recon.after_settle, Some((0, 0)));
    assert!(report.recon.calls > 0);
    for shard in 1..=6 {
        assert_eq!(designated(&report, shard), Vec::<u64>::new());
    }
    // The loop observes the zone host hold only before the hosts' first sealed reports arrive.
    assert!(!report.recon.zone_held_rounds.is_empty());
    assert!(
        (report.recon.zone_held_rounds.iter()).all(|&round| round < hosts::REPORT_ROUNDS),
        "a hold after the first reports: {:?}",
        report.recon.zone_held_rounds
    );
}

/// Control: one census write through loop 0's store once the fixpoint count started, and one create request through
/// loop 0's effects, each counted by the loop actuation's fold, fail LOOP-FIXPOINT by its rule text, and the quiet
/// sibling passes over its counted ticks; a run whose count covers fewer ticks reads the witness unrun.
#[test]
fn a_store_write_of_a_settled_zone_fails_the_fixpoint_rule_and_the_quiet_sibling_passes() {
    let fixpoint = "a settled zone's loop made a store write or a mutating call";
    let quiet = passing(&Config::settle(1));
    assert_eq!(quiet.recon.after_settle, Some((0, 0)));
    assert!(quiet.recon.fixpoint_ticks >= reconcile::FIXPOINT_TICKS);
    let written = planted(Config::settle(1), Plant::SettledWrite, 0);
    let writes = written.recon.after_settle.map(|(writes, _)| writes);
    assert_eq!(writes, Some(1));
    assert_eq!(hosts::expected(&written).rule(), Some(fixpoint));
    let called = planted(Config::settle(1), Plant::SettledCall, 0);
    assert_eq!(called.recon.after_settle, Some((0, 1)));
    assert_eq!(hosts::expected(&called).rule(), Some(fixpoint));
    let mut short = quiet.clone();
    short.recon.fixpoint_ticks = reconcile::FIXPOINT_TICKS - 1;
    assert_eq!(
        hosts::expected(&short),
        Verdict::Unrun(hosts::FIXPOINT_TICKS)
    );
}

/// Control: the slot move of `Config::slot_moved` leaves the profile's plant due. The move commits inside loop 0's
/// first designation after the loss, ahead of the round on which every shard reads settled, so each settled plant
/// falls due after it: the census write and the create request are each made once, counted by the loop actuation's
/// fold, and fail LOOP-FIXPOINT by its rule text in a run whose slot moved.
#[test]
fn a_settled_write_and_a_settled_call_after_a_moved_slot_fail_the_fixpoint_rule() {
    let fixpoint = "a settled zone's loop made a store write or a mutating call";
    let written = planted(Config::slot_moved(1), Plant::SettledWrite, 0);
    assert!(written.recon.slot_moved.is_some(), "the slot moved");
    let writes = written.recon.after_settle.map(|(writes, _)| writes);
    assert_eq!(writes, Some(1), "the plant's census write");
    assert_eq!(hosts::expected(&written).rule(), Some(fixpoint));
    let called = planted(Config::slot_moved(1), Plant::SettledCall, 0);
    assert!(called.recon.slot_moved.is_some(), "the slot moved");
    assert_eq!(called.recon.after_settle, Some((0, 1)), "the plant's call");
    assert_eq!(hosts::expected(&called).rule(), Some(fixpoint));
}

/// Control: the slot move of `Config::slot_moved` leaves the loss-evidence plant due. The plant waits until the
/// takeover of its lost host's shard has swept, which falls after the move's commit inside loop 0's first designation
/// after the loss. The zone double then lists s0's volume in state `error` with no volume lost by the injector, the
/// production replacement makes one volume with one create call and flips s0 to it, and fleet oracle F2 fails by its
/// host-loss rule at shard 1, which the summary line's credit names, in a run whose slot moved.
#[test]
fn a_host_loss_reported_as_volume_loss_after_a_moved_slot_fails_host_loss_keeps_volume() {
    let rule = "a host loss changed a shard's generation or provisioned a volume";
    let report = planted(Config::slot_moved(1), Plant::LossEvidence, 0);
    assert!(report.recon.slot_moved.is_some(), "the slot moved");
    let volumes = &report.volumes;
    assert!(volumes.lost.is_empty(), "the injector lost no volume");
    let replaced = (volumes.calls, volumes.made, volumes.flipped);
    assert_eq!(replaced, (1, 1, 1), "the plant's replacement");
    let failed = Verdict::Fail(rule, "shard 1".to_owned());
    assert_eq!(report.verdicts.keeps_volume, failed);
    let credit = format!("credit FAIL [{rule}] at shard 1");
    assert!(report.summary().contains(&credit), "{}", report.summary());
    let provisioned = Verdict::Fail(hosts::PROVISIONED, "1 create calls".to_owned());
    assert_eq!(hosts::expected(&report), provisioned);
}

/// Control: every reconciler actor down once the fixpoint count started counts no tick, so the settle run ends with
/// its fixpoint witness unrun.
#[test]
fn a_settle_run_whose_loops_are_all_down_counts_no_fixpoint_tick() {
    let down = planted(Config::settle(1), Plant::LoopsDown, 0);
    assert_eq!(down.recon.fixpoint_ticks, 0);
    let unrun = Verdict::Unrun("witness ticks-after-settle missing");
    assert_eq!(hosts::expected(&down), unrun);
}

/// Control: a settled zone whose loop keeps planning steps and writing never starts the fixpoint count, and the
/// settled run takes no credit, here over an altered root-1 census-full report; the unaltered report passes.
#[test]
fn a_settled_run_whose_loop_keeps_planning_takes_no_credit() {
    let full = passing(&Config::census_full(1));
    assert_eq!(hosts::expected(&full), Verdict::Pass);
    let mut planning = full.clone();
    planning.recon.sample(false, false);
    for _ in 0..2 * reconcile::FIXPOINT_TICKS {
        planning.recon.effects.0 += 1;
        planning.recon.sample(true, false);
        planning.recon.tick_after_settle();
    }
    assert_eq!(planning.recon.fixpoint_ticks, 0);
    let unrun = Verdict::Unrun("witness ticks-after-settle missing");
    assert_eq!(hosts::expected(&planning), unrun);
}

/// A fixpoint count that held a store write keeps it as a breach of LOOP-FIXPOINT when a later unsettled sample ends
/// the count, and the rule fails by name after the fleet settles again over a quiet count, and again after a second
/// unsettled sample and a second quiet count. A write a loop makes in
/// the round whose sample finds a shard unsettled answers that shard, and the rule passes.
#[test]
fn an_unsettled_sample_keeps_the_breach_its_fixpoint_count_held() {
    let fixpoint = "a settled zone's loop made a store write or a mutating call";
    let quiet = passing(&Config::settle(1));
    let resettled = |log: &mut reconcile::ReconLog| {
        log.sample(false, false);
        log.sample(true, true);
        for _ in 0..reconcile::FIXPOINT_TICKS {
            log.tick_after_settle();
        }
        assert_eq!(log.after_settle, Some((0, 0)));
    };

    let mut written = quiet.clone();
    written.recon.effects.0 += 1;
    written.recon.sample(true, false);
    assert_eq!(written.recon.after_settle, Some((1, 0)));
    resettled(&mut written.recon);
    let failed = Verdict::Fail(fixpoint, "1 writes, 0 calls".into());
    assert_eq!(hosts::expected(&written), failed);
    // A second unsettled sample over the quiet count keeps the breach the first count held.
    resettled(&mut written.recon);
    assert_eq!(hosts::expected(&written), failed, "a second interruption");

    let mut answered = quiet.clone();
    answered.recon.effects.0 += 1;
    resettled(&mut answered.recon);
    assert_eq!(hosts::expected(&answered), Verdict::Pass);
}

/// After H0's loss and the three takeovers of the host-loss case, the reconciler designates new standbys for s0, s1
/// and s2 and replaces s3's lost standby H0 under the cap, and every shard settles served with a standby.
#[test]
fn after_a_host_loss_the_reconciler_reenrolls_four_standbys_and_every_shard_settles() {
    after_a_host_loss_the_reconciler_reenrolls_four_standbys_and_every_shard_settles_on(1);
}

fn after_a_host_loss_the_reconciler_reenrolls_four_standbys_and_every_shard_settles_on(root: u64) {
    let report = passing(&Config::reenroll(root));
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    let repaired: BTreeSet<u32> = (report.recon.designations.iter())
        .filter(|d| d.after_loss && d.repair == Repair::Need(Need::Standby))
        .map(|d| d.shard)
        .collect();
    assert_eq!(repaired, BTreeSet::from([1, 2, 3, 4]));
    for record in last_records(&report) {
        let standby = record.standby.expect("a named standby").get();
        assert!(standby != H0 && standby != record.owner.get());
    }
    assert!(report.evidence.settled.iter().all(|settled| settled.served));
    assert_eq!(report.evidence.volumes, Volumes::default());
}

/// Controls of the standby-silence verdict over altered root-1 reports: a later version of s2's record naming another
/// standby, a designation and a second census version each fail SILENT-MOVED; a silence below the window reads the
/// witness unrun; the unaltered report passes.
#[test]
fn the_standby_silence_verdict_fails_each_moved_record_and_reads_a_short_silence_unrun() {
    let silent = passing(&Config::standby_silent(1));
    assert_eq!(hosts::expected(&silent), Verdict::Pass);
    let judged = |edit: &dyn Fn(&mut Report)| {
        let mut report = silent.clone();
        edit(&mut report);
        hosts::expected(&report)
    };
    let restandby = |report: &mut Report| {
        let versions = &mut report.evidence.histories[2].1;
        let mut moved = *versions.last().unwrap();
        moved.standby = Some(crate::failover::sim::host(H1));
        versions.push(moved);
    };
    let designated = |report: &mut Report| {
        (report.recon.designations).push(reconcile::Designation {
            shard: 3,
            host: H1,
            repair: Repair::Need(Need::Standby),
            attached: false,
            after_loss: false,
            round: 0,
        });
    };
    let resized = |report: &mut Report| report.evidence.censuses.push(6);
    for edit in [&restandby as &dyn Fn(&mut Report), &designated, &resized] {
        assert_eq!(judged(edit).rule(), Some(hosts::SILENT_MOVED));
    }
    let window = reconcile::SILENT_ROUNDS / reconcile::TICK_ROUNDS;
    let short = judged(&|report: &mut Report| report.recon.paused_ticks = window as u32 - 1);
    assert_eq!(short, Verdict::Unrun(hosts::SILENT_WINDOW));
}

/// A silent tick is a tick round on which a loop ran. While H5 is paused and the zone double lists its instance
/// running with healthy checks, a tick round on which every running loop waits out a latency charge counts none,
/// and the next tick round, on which the loop runs, counts one.
#[test]
fn a_tick_round_on_which_every_loop_is_deferred_counts_no_silent_tick() {
    let config = Config::standby_silent(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = super::faults::Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut ran = false;
    let _ = fleet.play_script_with(draws, |fleet, live, _| {
        let mut rounds = 0;
        while !(hosts::booted(fleet) && fleet.round.is_multiple_of(reconcile::TICK_ROUNDS)) {
            assert!(rounds < 4 * hosts::TAIL_ROUNDS, "the fleet boots");
            fleet.turn(live);
            rounds += 1;
        }
        let running = (fleet.reconcilers.iter())
            .filter(|actor| actor.status == reconcile::Status::Running)
            .count() as u32;
        assert!(running > 0, "a running loop");
        fleet.hosts[hosts::SILENT_MEMBER].up = hosts::Up::Paused;
        let deferred = fleet.round;
        for actor in &mut fleet.reconcilers {
            actor.waits = deferred + 1;
        }
        let (silent, delayed) = (fleet.recon.paused_ticks, fleet.degraded.delayed);
        fleet.turn(live);
        assert_eq!(
            fleet.degraded.delayed,
            delayed + running,
            "each loop waited"
        );
        assert_eq!(fleet.recon.paused_ticks, silent, "no loop ran");
        for _ in 1..reconcile::TICK_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.round, deferred + reconcile::TICK_ROUNDS);
        assert_eq!(fleet.recon.paused_ticks, silent, "no tick round since");
        fleet.turn(live);
        assert_eq!(fleet.degraded.delayed, delayed + running, "no loop waited");
        assert_eq!(fleet.recon.paused_ticks, silent + 1, "a loop ran");
        ran = true;
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert!(ran, "the fleet booted");
}

/// Control: H4 paused past the window beside a two-round pause of H5 counts no silent tick past H5's own pause, so
/// H5's silence witness reads only H5. Both pauses fire, and H5 reads paused at the loops' turn of two consecutive
/// rounds, one of them a tick round: the count is that one tick.
#[test]
fn another_hosts_pause_counts_no_silent_tick_of_the_silent_standby() {
    use super::faults::{Action, Episode, Trigger};
    let pause = |member: usize, rounds: u64| Episode {
        trigger: Trigger::When(hosts::booted),
        scope: vec![member],
        action: Action::Pause,
        heal: Some(rounds),
    };
    let script = vec![
        pause(hosts::SILENT_MEMBER, 2),
        pause(4, hosts::PAUSE_ROUNDS),
    ];
    let config = Config::standby_silent(1);
    let report = super::host_tests::scripted(&config, script);
    let fired = &report.hosts.fired;
    assert!(matches!(fired[..], [Some(_), Some(_)]), "{fired:?}");
    let silent = u64::from(report.recon.paused_ticks) * reconcile::TICK_ROUNDS;
    assert_eq!(silent, reconcile::TICK_ROUNDS, "H5's own pause alone");
}

/// H5 stands by for s2 and s4 and owns nothing. While its reports stop and its instance runs, its slots stay; its loss
/// moves the two census slots to running hosts, each designated once, with no takeover and no tenure change, and every
/// untouched shard serves its GETs.
#[test]
fn a_lost_standby_host_moves_its_slots_to_running_hosts_with_no_takeover() {
    a_lost_standby_host_moves_its_slots_to_running_hosts_with_no_takeover_on(1);
}

fn a_lost_standby_host_moves_its_slots_to_running_hosts_with_no_takeover_on(root: u64) {
    // LOST-NEEDS-TWO-CLASSES: while H5's reports stop and the zone double lists its instance running with healthy
    // checks, past twice the loop's silence window, no census slot, shard record or designation changes.
    let silent = passing(&Config::standby_silent(root));
    assert!(
        silent.recon.silent_live,
        "a warmed survey read H5 live before its pause"
    );
    let config = reconcile::zone_config(crate::failover::standbys::Zone(1), 6, 6);
    let window = u64::from(config.silent_periods) * hosts::REPORT_ROUNDS;
    assert_eq!(
        2 * window,
        reconcile::SILENT_ROUNDS,
        "twice the loop's silence window"
    );
    assert!(
        u64::from(silent.recon.paused_ticks) * reconcile::TICK_ROUNDS >= reconcile::SILENT_ROUNDS
    );
    assert_eq!(silent.evidence.censuses, [6]);
    assert!(silent.recon.designations.is_empty());
    for shard in [3, 5] {
        let versions = &silent.evidence.histories[shard - 1].1;
        let first = versions[0];
        let kept =
            |record: &ShardRecord| (record.owner, record.standby) == (first.owner, first.standby);
        assert!(versions.iter().all(kept), "shard {shard}: {versions:?}");
        assert_eq!(first.standby.map(|host| host.get()), Some(H5));
    }
    assert_eq!((taken(&silent), silent.takeovers), (Vec::new(), 0));

    let report = passing(&Config::standby_loss(root));
    assert_eq!((taken(&report), report.takeovers), (Vec::new(), 0));
    for shard in [3, 5] {
        let hosts = designated(&report, shard);
        assert_eq!(hosts.len(), 1, "shard {shard}: {hosts:?}");
        assert_ne!(hosts[0], H5);
    }
    for shard in &report.shards {
        let at = shard.placement.shard.get();
        assert_eq!(shard.recoveries.len(), 1, "shard {at} keeps its tenure");
    }
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
}

/// With H0 and H3 lost, s0, s1 and s3 each get a fresh host that the loop attaches as the volume's third attach,
/// waits for its enrollment and designates, and whose takeover loads warm and serves the retained set, while H5 takes
/// s2 over; no volume is created and no volume record holds more than three live attaches. The loop then ends the
/// lost hosts' attaches outside the records' roles, which frees a live attach slot, and each of the three shards
/// takes a new standby.
#[test]
fn after_owner_and_standby_loss_fresh_hosts_take_the_retained_volumes_over_warm() {
    after_owner_and_standby_loss_fresh_hosts_take_the_retained_volumes_over_warm_on(1);
}

fn after_owner_and_standby_loss_fresh_hosts_take_the_retained_volumes_over_warm_on(root: u64) {
    let report = passing(&Config::double_loss(root));
    let taken = taken(&report);
    assert!(taken.contains(&(3, H5)), "{taken:?}");
    let fresh: Vec<_> = (report.recon.designations.iter())
        .filter(|d| d.repair == Repair::Need(Need::Fresh))
        .collect();
    let shards: BTreeSet<u32> = fresh.iter().map(|d| d.shard).collect();
    assert_eq!(shards, BTreeSet::from([1, 2, 4]));
    for d in &fresh {
        let at = (d.shard, d.host);
        assert!(taken.contains(&at), "{at:?}");
        let recovered = &report.shards[d.shard as usize - 1].recoveries;
        let last = recovered.last().expect("the fresh host's load");
        assert_eq!(last.host.get(), d.host);
        assert_eq!(
            last.sweep,
            Some((7, 7)),
            "the fresh host serves the retained set"
        );
    }
    assert_eq!(report.evidence.volumes.volume_writes, 0);
    assert!(report.evidence.attached.iter().all(|(_, live)| *live <= 3));
    for shard in [1, 2, 4] {
        assert!(
            (report.recon.reclaims.iter())
                .any(|&(of, phase, _)| (of, phase) == (shard, Reclaim::End)),
            "shard {shard}"
        );
        assert_eq!(blocked(&report, shard), None, "shard {shard}");
        assert_eq!(designated(&report, shard).len(), 2, "shard {shard}");
    }
    for shard in [5, 6] {
        assert_eq!(report.shards[shard - 1].recoveries.len(), 1);
    }
}

/// Above the self-suspicion threshold the partition's loss leads to five designations: s0, s1 and s2 on their new
/// owners and s3 and s5 for their lost standbys. At the agent's threshold of three (`host::agent::SELF_SUSPECT`) the
/// three hosts of `trio`'s largest partition are lost (FC12): s0 and s1, whose owners are lost, carry `SelfSuspect`, no
/// status after the hosts' first report period reads the zone host hold, every volume is retained, and no
/// nomination starts before the designation that drops the lost H2 from s2's record. With two suspects left H3 then
/// takes s0 over and H5 takes s1.
#[test]
fn a_lost_partition_takes_five_designations_above_the_threshold_and_names_self_suspicion_at_it() {
    a_lost_partition_takes_five_designations_above_the_threshold_and_names_self_suspicion_at_it_on(
        1,
    );
}

fn a_lost_partition_takes_five_designations_above_the_threshold_and_names_self_suspicion_at_it_on(
    root: u64,
) {
    let above = passing(&Config::partition_repair(root));
    assert_eq!(taken(&above), [(1, H3), (2, H3), (3, H5)]);
    let repaired: BTreeSet<u32> = (above.recon.designations.iter())
        .filter(|d| d.after_loss)
        .map(|d| d.shard)
        .collect();
    assert_eq!(repaired, BTreeSet::from([1, 2, 3, 4, 6]));

    let at = passing(&Config::partition_repair_at(root));
    assert_eq!(at.config.shape.placing, Placing::Trio);
    let suspected: BTreeSet<u32> = (at.recon.blockers.iter())
        .filter(|(_, _, blocker, _)| *blocker == Blocker::SelfSuspect)
        .map(|(_, shard, ..)| *shard)
        .collect();
    assert_eq!(suspected, BTreeSet::from([1, 2]));
    assert_eq!(taken(&at), [(1, H3), (2, H5)]);
    // The loop reads the zone host hold only on its ticks before the hosts' first reports reach it, the loss's own
    // round among them, and on none after: the loss of three hosts, the largest partition, trips no hold.
    let repaired = (at.recon.designations.iter()).map(|d| d.round).max();
    let repaired = repaired.expect("the designations after the loss");
    assert!(
        repaired >= hosts::REPORT_ROUNDS,
        "designated after the first reports"
    );
    assert!(
        !at.recon.zone_held_rounds.is_empty(),
        "the loop reads the hold before the first reports reach it"
    );
    assert!(
        (at.recon.zone_held_rounds.iter()).all(|&round| round < hosts::REPORT_ROUNDS),
        "three lost hosts equal the largest partition: {:?}",
        at.recon.zone_held_rounds
    );
    assert_eq!(at.evidence.volumes, Volumes::default());
    let s2 = (at.recon.designations.iter()).find(|d| d.shard == 3 && d.after_loss);
    let s2 = s2.expect("the designation that drops the lost H2 from s2's record");
    assert!(
        at.recon
            .first_nomination
            .is_some_and(|round| round > s2.round)
    );
    let suspect =
        "an observer that a veto or its self-suspicion bars nominated or took a shard over";
    // The hosts take their turn before the reconcilers in a round, so a nomination in the designation's own
    // round was published before the designation.
    for nominated in [s2.round - 1, s2.round] {
        let mut early = at.clone();
        early.recon.first_nomination = Some(nominated);
        assert_eq!(
            hosts::expected(&early).rule(),
            Some(suspect),
            "round {nominated}"
        );
    }
    let mut after = at.clone();
    after.recon.first_nomination = Some(s2.round + 1);
    assert_eq!(hosts::expected(&after), Verdict::Pass);
}

/// Census full on `small` with cap 5: the loop's status reports the cap below the six shards. s5 starts unlisted
/// while H4 serves it, and its `Standby` need reads `CensusFull`; after H4's loss its `Fresh` need reads `CensusFull`
/// too. When another shard's entry is released, s5 is admitted, because the plan keeps the place a tick frees for a
/// `Fresh` need the census refused (FRESH-FIRST in `zone_loop::plan`): the loop designates a fresh host for s5, that
/// host takes s5 over warm on its retained volume at the same generation, no volume is created, and the census never
/// lists more than five shards. F4 and F5 pass, and the scenario's credit passes with its fresh-host witness.
#[test]
fn a_full_census_refuses_s5_both_needs_and_admits_it_on_a_released_entry_to_recover_warm() {
    a_full_census_refuses_s5_both_needs_and_admits_it_on_a_released_entry_to_recover_warm_on(1);
}

/// Two reconcilers of one zone whose tick statuses differ: reconciler 0's reports the cap below the shards and the
/// zone host hold on every tick, and reconciler 1's, on the tick after each of reconciler 0's, reports neither. The log
/// keeps each reconciler's latest cap warning and hold count apart: reconciler 0 reads (5, 6) and one more held tick a
/// round up to [`reconcile::RETIRE_TICKS`], reconciler 1 reads none and zero, and the longest hold of any reconciler
/// reaches the operator's retirement count, while every held tick's round stands in `zone_held_rounds`. Reconciler 1
/// then reports both for three ticks: it reads the warning and three held ticks, and the longest hold stays
/// reconciler 0's count, which a sum of the two counts exceeds. One tick of reconciler 0 that reports neither then
/// removes its warning and returns its count to zero, while reconciler 1 keeps its warning and its three ticks, now
/// the longest hold.
#[test]
fn two_reconcilers_statuses_stand_apart_in_the_cap_warning_and_the_hold_count() {
    use crate::failover::zone_loop::config::CapBelowShards;
    use crate::failover::zone_loop::observe::Completeness;
    use crate::failover::zone_loop::status::{Holds, ZoneStatus};
    let status = |below: bool, held: bool| ZoneStatus {
        shards: Vec::new(),
        census: Some(5),
        cap: 5,
        cap_below: below.then_some(CapBelowShards { cap: 5, shards: 6 }),
        inflight: Some(0),
        holders: Some(Vec::new()),
        holds: Holds {
            zone_host: held,
            ..Holds::default()
        },
        verdicts: None,
        complete: Completeness {
            reports: true,
            instances: true,
            volumes: true,
            store: true,
        },
        unnamed: Some(0),
        gate: None,
        owed: 0,
        tick: 1,
        started_us: 0,
    };
    let (warned, quiet) = (status(true, true), status(false, false));
    let mut log = reconcile::ReconLog::default();
    for round in 0..u64::from(reconcile::RETIRE_TICKS) {
        log.cap_below_by(0, &warned);
        log.held_by(0, &warned, 2 * round);
        log.cap_below_by(1, &quiet);
        log.held_by(1, &quiet, 2 * round + 1);
    }
    let read = (
        (log.cap_below_of(0), log.cap_below_of(1)),
        (log.held_ticks_of(0), log.held_ticks_of(1)),
        log.held_ticks(),
    );
    let held = reconcile::RETIRE_TICKS;
    assert_eq!(
        read,
        ((Some((5, 6)), None), (held, 0), held),
        "warnings, hold counts, longest hold"
    );
    let rounds: Vec<u64> = (0..u64::from(reconcile::RETIRE_TICKS))
        .map(|round| 2 * round)
        .collect();
    assert_eq!(log.zone_held_rounds, rounds);

    let later = 2 * u64::from(held);
    for round in later..later + 3 {
        log.cap_below_by(1, &warned);
        log.held_by(1, &warned, round);
    }
    let counts = |log: &reconcile::ReconLog| {
        let each = [log.held_ticks_of(0), log.held_ticks_of(1)];
        (each, log.held_ticks())
    };
    assert_eq!(counts(&log), ([held, 3], held), "the longer of two holds");

    log.cap_below_by(0, &quiet);
    log.held_by(0, &quiet, later + 3);
    let warnings = (log.cap_below_of(0), log.cap_below_of(1));
    assert_eq!(warnings, (None, Some((5, 6))), "a warning that cleared");
    assert_eq!(counts(&log), ([0, 3], 3), "a hold that ended");
}

/// The rounds since the hosts started past which [`stalled_on_reconciler_1`] stops its run of the exhausted-attach
/// case on root 1, below the host loop's horizon. It is above the round at which the operator retires the lost hosts
/// with reconciler 1 ticking alone. It is also above the round in which the last recovery's sweep of that run ends:
/// a sweep's turns run inside one pass of the host loop, which reads its horizon once a pass, so the stall comes in
/// the first round past this bound. In that run the last sweep ends at round 224.
const ALONE_HORIZON: u64 = 200 + FENCE_ROUNDS;

/// The fence's bound in rounds on the fleet loop's clock: two detach settles (`detach_settle_us`, the settle floor
/// plus one round) and one tick.
const FENCE_ROUNDS: u64 = 2 * (reconcile::SETTLE_FLOOR_US + super::super::ROUND_US)
    / super::super::ROUND_US
    + reconcile::TICK_ROUNDS;

/// `config` on two reconcilers of its zone with reconciler 0 down from the hosts' start, so that every tick of the
/// run is reconciler 1's. The settle phase waits for every reconciler to run, so the run never settles: it stops
/// stalled at its settle in the first round past [`ALONE_HORIZON`], and the report is the fleet's as the stall left
/// it.
fn stalled_on_reconciler_1(mut config: Config) -> Report {
    config.shape.reconcilers = 2;
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let _inline = Inline::set();
    let mut stalled = None;
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.reconcilers[0].status = reconcile::Status::Down { until: u64::MAX };
        fleet.horizon = ALONE_HORIZON;
        match fleet.run_hosts(live, slots) {
            Err(Stopped::Stalled(stall)) => {
                stalled = Some((stall.waited, stall.round - fleet.host_start));
                Ok(())
            }
            other => other,
        }
    });
    let past = ("the host scenario's settle", ALONE_HORIZON + 1);
    assert_eq!(
        stalled,
        Some(past),
        "the stall and its round: each of the three takeovers waits for the fence's mark of its shard, so the \
         last sweep ends at round 224"
    );
    report.expect("the stalled fleet's report")
}

/// The fleet's turns write the log under the reconciler that ticked, and the operator's retirement reads the longest
/// hold of any reconciler. In the full census with a second loop under the cap plus one ([`Plant::WideCap`]),
/// reconciler 0's status reports the cap below the shards and reconciler 1's reports none: the log ends with
/// reconciler 0's warning alone. On two reconcilers under the cap of five, the log ends with the warning of each. In
/// the exhausted-attach case on two reconcilers, each counts the zone host hold; with reconciler 0 down and
/// reconciler 1 ticking alone, the hold is counted under reconciler 1 alone, and the operator retires the three lost
/// hosts on that count.
#[test]
fn the_fleet_logs_each_reconciler_s_status_under_its_own_index_and_retires_on_the_longest_hold() {
    let wide = planted(Config::census_full(1), Plant::WideCap, 0);
    let warned = (wide.recon.cap_below_of(0), wide.recon.cap_below_of(1));
    assert_eq!(warned, (Some((5, 6)), None), "caps 5 and 6");
    let mut both = Config::census_full(1);
    both.shape.reconcilers = 2;
    let both = run_shared(&both).expect("a run inside the limits");
    let warned = (both.recon.cap_below_of(0), both.recon.cap_below_of(1));
    assert_eq!(warned, (Some((5, 6)), Some((5, 6))), "cap 5 twice");

    let counted =
        |report: &Report| -> Vec<usize> { report.recon.zone_held.keys().copied().collect() };
    let mut both = Config::attach_closed(1);
    both.shape.reconcilers = 2;
    let both = run_shared(&both).expect("a run inside the limits");
    assert_eq!(counted(&both), [0, 1], "each reconciler counts the hold");
    let alone = stalled_on_reconciler_1(Config::attach_closed(1));
    assert_eq!(counted(&alone), [1], "reconciler 1 alone counts the hold");
    assert!(alone.recon.zone_held_rounds.len() >= reconcile::RETIRE_TICKS as usize);
    let retired: BTreeSet<u64> = alone.recon.retired.iter().copied().collect();
    assert_eq!(retired, BTreeSet::from([H0, H1, H5]));
}

/// Controls of the census-full witnesses over altered root-1 reports: s5's fresh designation and takeover credited to
/// s1 read the fresh-host witness unrun, and s5's `CensusFull` rows removed read the refusal witness unrun.
#[test]
fn the_census_full_witnesses_read_only_s5() {
    let full = passing(&Config::census_full(1));
    assert_eq!(hosts::expected(&full), Verdict::Pass);
    let s5 = hosts::CENSUS_FULL_SHARD;
    let mut elsewhere = full.clone();
    let fresh = Repair::Need(Need::Fresh);
    for designation in &mut elsewhere.recon.designations {
        if designation.shard == s5 && designation.repair == fresh {
            designation.shard = 2;
        }
    }
    for takeover in &mut elsewhere.hosts.takeovers {
        if takeover.shard == s5 {
            takeover.shard = 2;
        }
    }
    assert_eq!(
        hosts::expected(&elsewhere),
        Verdict::Unrun(hosts::FRESH_HOSTS)
    );
    let mut unrefused = full.clone();
    unrefused.recon.fulls.retain(|full| full.0 != s5);
    assert!(unrefused.recon.refused_full >= 2);
    assert_eq!(
        hosts::expected(&unrefused),
        Verdict::Unrun(hosts::REFUSED_FULL)
    );
}

fn a_full_census_refuses_s5_both_needs_and_admits_it_on_a_released_entry_to_recover_warm_on(
    root: u64,
) {
    let report = run_shared(&Config::census_full(root)).expect("a run inside the limits");
    assert_eq!(report.credit(), Verdict::Pass);
    assert_eq!(report.verdicts.census, Some(Verdict::Pass));
    assert_eq!(report.verdicts.settles, Verdict::Pass);
    let recon = &report.recon;
    assert_eq!(recon.cap_below_of(0), Some((5, 6)));
    assert!(report.evidence.censuses.iter().all(|&len| len <= 5));
    assert!(recon.refused_full >= 2);
    let s5: Vec<_> = recon.fulls.iter().filter(|full| full.0 == 6).collect();
    let standby = Repair::Need(Need::Standby);
    assert_eq!(
        s5.first(),
        Some(&&(6, standby, true, 5)),
        "s5 refused while H4 serves"
    );
    let fresh = Repair::Need(Need::Fresh);
    assert!(
        s5.contains(&&(6, fresh, false, 5)),
        "s5 refused after H4's loss: {s5:?}"
    );
    // The designation of a fresh host for s5 once another shard's entry is released, and that host's warm takeover.
    let designated = (recon.designations.iter())
        .find(|d| d.shard == 6 && d.repair == fresh && d.after_loss)
        .expect("a fresh host designated for s5");
    assert!(taken(&report).contains(&(6, designated.host)));
    let recovered = report.shards[5].recoveries.last().unwrap();
    assert_eq!(recovered.host.get(), designated.host);
    assert!(recovered.after_crash);
    assert!(
        recovered
            .sweep
            .is_some_and(|(of, served)| of > 0 && of == served),
        "s5 recovers warm: {:?}",
        recovered.sweep
    );
    let first = report.evidence.histories[5].1[0];
    let s5 = last_records(&report)[5];
    assert_eq!(
        (s5.generation, s5.active, s5.owner.get()),
        (first.generation, first.active, designated.host)
    );
    assert_eq!(report.evidence.volumes, Volumes::default());
    assert_eq!(report.volumes.calls, 0);
}

/// Exhausted attach slots: s2's volume holds the attaches of H0, H5 and H1. With H0 and H5 lost the loop
/// designates H1 again, ranked first on its live attach, and H1 takes s2 over. With H1 lost too the loop ends H1's
/// attach, which frees a slot, and a fresh host takes s2 over warm once the zone host hold ends.
#[test]
fn a_volume_at_three_attaches_redesignates_its_surviving_attached_host_or_closes() {
    a_volume_at_three_attaches_redesignates_its_surviving_attached_host_or_closes_on(1);
}

fn a_volume_at_three_attaches_redesignates_its_surviving_attached_host_or_closes_on(root: u64) {
    let survivor = passing(&Config::attach_survivor(root));
    assert!(taken(&survivor).contains(&(3, H1)));
    let again = (survivor.recon.designations.iter())
        .find(|d| d.shard == 3)
        .expect("s2's designation");
    assert!(again.attached && again.host == H1);
    assert!(
        survivor
            .evidence
            .attached
            .iter()
            .all(|(_, live)| *live <= 3)
    );

    // With H1 lost too, the loop ends H1's attach, the one attach outside the record's roles, which frees a live
    // attach slot. Three lost hosts of six are above the largest partition, so the zone host hold withholds the fresh
    // host's start until the operator retires the lost hosts in the directory; H2 then attaches, enrolls, is
    // designated and takes s2 over warm, with no volume created.
    let closed = passing(&Config::attach_closed(root));
    assert!(closed.recon.reclaims.contains(&(3, Reclaim::End, H1)));
    let retired: BTreeSet<u64> = closed.recon.retired.iter().copied().collect();
    assert_eq!(retired, BTreeSet::from([H0, H1, H5]));
    let fresh = (closed.recon.designations.iter())
        .find(|d| d.shard == 3 && d.repair == Repair::Need(Need::Fresh))
        .expect("s2's fresh host");
    assert!(!fresh.attached);
    assert!(taken(&closed).contains(&(3, fresh.host)));
    let last = closed.shards[2]
        .recoveries
        .last()
        .expect("the fresh host's load");
    assert_eq!((last.host.get(), last.sweep), (fresh.host, Some((7, 7))));
    assert_eq!(closed.evidence.volumes, Volumes::default());
    let (first, s2) = (closed.evidence.histories[2].1[0], last_records(&closed)[2]);
    assert_eq!(
        (s2.owner.get(), s2.generation),
        (fresh.host, first.generation)
    );
    assert!(closed.evidence.attached.iter().all(|(_, live)| *live <= 3));
    assert_ne!(blocked(&closed, 3), Some(Blocker::AttachClosed));
    // The third-attach witness reads s2's seeded record from the history row that names s2: a copy with that row
    // in another place among the rows is judged as the run is.
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let mut moved = closed.clone();
    moved.evidence.histories.swap(0, hosts::ATTACH_CELL);
    assert_eq!(hosts::expected(&moved), Verdict::Pass);
}

/// An unknown registrant on s0's reservation makes the owner withdraw with a flip request; s0 carries
/// `RetirementRequested`, nothing flips, nothing is created, and the summary names the hostile profile. The tenure
/// ends `Retire` through its teardown with its parts returned, and its process parks with that exit and publishes
/// the tenure's last status as parked, which carries the flip request.
#[test]
fn a_foreign_registrant_raises_retirement_requested_with_no_flip_and_no_create() {
    a_foreign_registrant_raises_retirement_requested_with_no_flip_and_no_create_on(1);
}

fn a_foreign_registrant_raises_retirement_requested_with_no_flip_and_no_create_on(root: u64) {
    let report = run_shared(&Config::foreign(root)).expect("a run inside the limits");
    assert!(report.planted);
    let volumes = report.evidence.volumes;
    let created = (volumes.flips, volumes.volume_writes, volumes.receipts);
    assert_eq!((created, volumes.flip_requests), ((0, 0, 0), 1));
    assert_eq!(blocked(&report, 1), Some(Blocker::RetirementRequested));
    assert_eq!(report.verdicts.settles, Verdict::Pass);
    assert_eq!(
        report.verdicts.census,
        Some(Verdict::Unrun(oracles::NO_RESERVATION))
    );
    let first = report.evidence.histories[0].1[0];
    let s0 = last_records(&report)[0];
    let kept = (s0.generation, s0.active, s0.owner);
    assert_eq!(kept, (first.generation, first.active, first.owner));
    assert!(
        report
            .summary()
            .ends_with("; profile hostile:foreign-registrant")
    );
    assert_eq!(report.credit().rule(), Some(oracles::FLIP_REQUEST));
    // The catalog's entry, whose configuration on this root is the run's, requires the flip-request failure and the
    // retirement blocker of the same run: a copy whose log names no such blocker keeps the failure as its credit and
    // does not meet the entry, and the entry's credit of the copy names the witness it missed. A copy whose credit
    // fails by another rule names that credit.
    let entry = (super::catalog::catalog().into_iter()).find(|entry| entry.name == "foreign");
    let entry = entry.expect("the catalog's foreign entry");
    assert_eq!(
        entry.on(root),
        Config::foreign(root),
        "the shared run is of the entry's own configuration"
    );
    assert_eq!(
        entry.required,
        super::catalog::Required::Fails(oracles::FLIP_REQUEST)
    );
    assert!(entry.met(&report));
    let mut unrequested = report.clone();
    (unrequested.recon.blockers).retain(|blocker| blocker.2 != Blocker::RetirementRequested);
    assert_eq!(unrequested.credit().rule(), Some(oracles::FLIP_REQUEST));
    assert_eq!(
        hosts::expected(&unrequested),
        Verdict::Unrun(hosts::RETIREMENT)
    );
    assert!(!entry.met(&unrequested));
    let missed = entry.credited(&unrequested, &Ok(unrequested.clone()));
    assert_eq!(missed, Err(format!("unrun [{}]", hosts::RETIREMENT)));
    let mut owned_twice = report.clone();
    owned_twice.verdicts.one_owner = Verdict::Fail(oracles::TWO_OWNERS, "shard 1".into());
    let other = entry.credited(&owned_twice, &Ok(owned_twice.clone()));
    let credit = format!("FAIL [{}] at shard 1", oracles::TWO_OWNERS);
    assert_eq!(other, Err(credit));
    // A copy that fails a second rule behind the flip request keeps the flip request as its credit and does not
    // meet the entry, and the entry's credit of the copy names the second failure.
    let mut unserved = report.clone();
    unserved.verdicts.retained = Verdict::Fail(oracles::UNSERVED, "shard 1".into());
    assert_eq!(unserved.credit().rule(), Some(oracles::FLIP_REQUEST));
    assert!(hosts::expected(&unserved).passed());
    assert!(!entry.met(&unserved));
    let second = entry.credited(&unserved, &Ok(unserved.clone()));
    let failure = format!("FAIL [{}] at shard 1", oracles::UNSERVED);
    assert_eq!(second, Err(failure));
    // A required failure is all the run falls short by: every other verdict the credit would read has passed. A copy
    // with the retained-set verdict inconclusive, and one with the host-share verdict unrun, keeps the flip request
    // as its credit and every witness and does not meet the entry, and the entry's credit of the copy names the
    // open verdict.
    let mut undecided = report.clone();
    undecided.verdicts.retained = Verdict::Inconclusive(oracles::INCONCLUSIVE);
    assert_eq!(undecided.credit().rule(), Some(oracles::FLIP_REQUEST));
    assert!(hosts::expected(&undecided).passed());
    assert!(!entry.met(&undecided), "beside an inconclusive verdict");
    let open = entry.credited(&undecided, &Ok(undecided.clone()));
    let inconclusive = format!("inconclusive [{}]", oracles::INCONCLUSIVE);
    assert_eq!(open, Err(inconclusive));
    let mut uncharged = report.clone();
    uncharged.verdicts.within_share = Verdict::Unrun(oracles::UNCHARGED);
    assert_eq!(uncharged.credit().rule(), Some(oracles::FLIP_REQUEST));
    assert!(hosts::expected(&uncharged).passed());
    assert!(!entry.met(&uncharged), "beside an unrun verdict");
    let open = entry.credited(&uncharged, &Ok(uncharged.clone()));
    assert_eq!(open, Err(format!("unrun [{}]", oracles::UNCHARGED)));
    // A copy with a second failure and an open verdict names the failure.
    let mut failed_and_open = unserved.clone();
    failed_and_open.verdicts.within_share = Verdict::Unrun(oracles::UNCHARGED);
    let both = entry.credited(&failed_and_open, &Ok(failed_and_open.clone()));
    assert_eq!(both, second);
    // The run leaves two verdicts unrun that its scenario does not judge and its credit therefore never reads, the
    // untouched shards' with no recovery behind the boots and the census's with no reservation, and meets the entry.
    let unjudged = [
        ("untouched shards", oracles::NO_NEIGHBOUR),
        ("census cap", oracles::NO_RESERVATION),
    ];
    for (name, why) in unjudged {
        assert!(!report.config.scenario.judges(name), "{name}");
        let named = report.verdicts.named();
        let verdict = named.iter().find(|(verdict, _)| *verdict == name);
        assert_eq!(verdict.map(|(_, read)| *read), Some(&Verdict::Unrun(why)));
    }
    // s0's serving tenure ends `Retire` through its teardown, with its owner's parts returned, and its process parks
    // with that exit; the parked process publishes the status that carries the flip request.
    let (shard, tenure, exit, _) = report.duties.exits.first().expect("s0's exit").clone();
    assert!(matches!(exit, crate::host::Exit::Retire(_)), "{exit:?}");
    assert_eq!(report.duties.torn, [(shard, tenure, true)]);
    let park = report
        .hosts
        .parks
        .first()
        .expect("the retired process's park");
    assert_eq!((park.shard, &park.exit, &park.left), (shard, &exit, &None));
    assert!(park.periods > 0 && park.published > 0);
}

/// The retired-park control's fast witness: the foreign-registrant run's report altered so that s0 enters no
/// `RetirementRequested` and ends unserved with no blocker, as with its parked process publishing no status, fails F5
/// unsettled. The scheduled case runs the live control ([`retired_park_unpublished_on`]) on root 1.
#[test]
fn a_foreign_registrant_report_whose_s0_ends_unserved_with_no_blocker_fails_f5_unsettled() {
    let report = run_shared(&Config::foreign(1)).expect("a run inside the limits");
    assert_eq!(blocked(&report, 1), Some(Blocker::RetirementRequested));
    assert_eq!(rejudged(&report, |_| {}).1, Verdict::Pass);
    let unpublished = rejudged(&report, |report| {
        report.recon.blockers.retain(|(_, shard, ..)| *shard != 1);
        unsettle(report, 1);
    });
    let unsettled = "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound";
    assert_eq!(unpublished.1, Verdict::Fail(unsettled, "shard 1".into()));
}

/// The foreign-registrant run on `root` with `knob` set on its fleet before it plays.
fn retired_park_run(root: u64, knob: fn(&mut Fleet<'_>)) -> Report {
    let config = Config::foreign(root);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    knob(&mut fleet);
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    fleet.play_script(draws).expect("a run inside the limits")
}

/// What the retired-park controls read: s0's blocker, F5's verdict judged from the report's evidence
/// ([`Report::judged`]), and the statuses the park of s0's `Retire` exit sent its agent, `None` with no such park.
fn retired_park(report: &Report) -> (Option<Blocker>, Verdict, Option<u32>) {
    let retired = |park: &&super::handoff::Park| {
        park.shard == 1 && matches!(park.exit, crate::host::Exit::Retire(_))
    };
    let park = report.hosts.parks.iter().find(retired);
    let published = park.map(|park| park.published);
    (blocked(report, 1), report.judged().settles, published)
}

/// The retired-park control on `root`: with its parked process publishing no status, the retired s0 raises no
/// `RetirementRequested`, F5 fails it unsettled, and s0's `Retire` park sent its agent no status.
pub(super) fn retired_park_unpublished_on(root: u64) {
    let report = retired_park_run(root, |fleet| fleet.park_unpublished = true);
    let unsettled = Verdict::Fail(oracles::UNSETTLED, "shard 1".into());
    assert_eq!(retired_park(&report), (None, unsettled, Some(0)));
}

/// Control of the retired-park control: the foreign-registrant run's report altered as a park that publishes
/// `Parked` with no entry leaves it, s0 with no flip flag and so no `RetirementRequested`, unserved with no blocker,
/// while its `Retire` park sent its agent each status, reads the blocker and F5 verdict of the unpublished park and
/// fails its check that the park sent none.
#[test]
fn a_retired_park_that_sent_its_statuses_fails_the_unpublished_park_check() {
    let report = run_shared(&Config::foreign(1)).expect("a run inside the limits");
    let mut entryless = report.clone();
    entryless
        .recon
        .blockers
        .retain(|(_, shard, ..)| *shard != 1);
    unsettle(&mut entryless, 1);
    let (blocker, settles, published) = retired_park(&entryless);
    let unsettled = Verdict::Fail(oracles::UNSETTLED, "shard 1".into());
    assert_eq!((blocker, settles), (None, unsettled));
    assert!(published.is_some_and(|rounds| rounds > 0), "{published:?}");
}

/// The catalog's zone-paused entry is met on root 1 by its required outcome, a legal pass with every witness reached.
#[test]
fn the_catalogs_zone_paused_entry_is_met_by_its_required_outcome() {
    let mut catalog = super::catalog::catalog().into_iter();
    let entry = catalog.find(|entry| entry.name == "zone-paused");
    let entry = entry.expect("the catalog's zone-paused entry");
    let report = run(&entry.on(1)).expect("a run inside the limits");
    assert!(entry.met(&report), "{}", report.summary());
}

/// Two reconcilers after H0's loss: reconciler 1's actuation inside reconciler 0's census read of its first
/// reservation makes 0's exact-version census write lose its version condition; reconciler 1's designation over a
/// survey a round old is refused by TICK-ORDER before any effect; each shard takes at most one designation, and the
/// census stays under its cap. Each order of the two reconcilers in a round is one recorded decision beyond the
/// host-loss run's, with each round's runnable-actor decision left out of both counts.
#[test]
fn two_reconcilers_over_one_census_converge_on_one_designation_per_need() {
    two_reconcilers_over_one_census_converge_on_one_designation_per_need_on(1);
}

fn two_reconcilers_over_one_census_converge_on_one_designation_per_need_on(root: u64) {
    let report = passing(&Config::racing(root));
    let recon = &report.recon;
    assert!(recon.condition >= 1 && recon.stale() >= 1);
    assert!(recon.raced && recon.race_shard.is_some());
    let unrepaired = beyond_actor_turns(&passing(&Config::host_loss(root)));
    assert!(recon.orders >= 1);
    assert_eq!(
        beyond_actor_turns(&report),
        unrepaired + u64::from(recon.orders)
    );
    let stale = (recon.refusals.iter())
        .any(|(_, _, refused)| matches!(refused, Refused::Discarded(Step::Designate { .. }, _)));
    assert!(stale, "{:?}", recon.refusals);
    assert!(
        recon.contended >= 1,
        "reconciler 1 works a need after the loss"
    );
    for shard in 1..=4 {
        let hosts = designated(&report, shard);
        assert_eq!(hosts.len(), 1, "shard {shard}: {hosts:?}");
    }
    for shard in 5..=6 {
        assert_eq!(designated(&report, shard), Vec::<u64>::new());
    }
}

/// Control of the stale-designation witness over an altered root-1 racing report: reconciler 1's held designations
/// discarded as `Superseded` in place of `Overrun` read the witness unrun; the unaltered report passes.
#[test]
fn a_held_designation_discarded_for_another_reason_reads_the_stale_witness_unrun() {
    use crate::failover::zone_loop::actuate::Discard;
    let racing = passing(&Config::racing(1));
    assert_eq!(hosts::expected(&racing), Verdict::Pass);
    assert!(racing.recon.expired() >= 1);
    let mut superseded = racing.clone();
    for (_, _, refused) in &mut superseded.recon.refusals {
        if let Refused::Discarded(_, discard) = refused {
            *discard = Discard::Superseded;
        }
    }
    assert!(superseded.recon.stale() >= 1);
    assert_eq!(
        hosts::expected(&superseded),
        Verdict::Unrun(hosts::STALE_DESIGNATION)
    );
}

/// The crash boundary sits above the tally: a dead incarnation's read and write reach neither the tally nor the
/// store, while each request of a live incarnation counts once in the tally and once in the store's own request
/// count. A committed census version that holds the value of the version before it counts as a rewrite: an
/// acknowledged write, one that committed with an unknown reply, and a delayed one that applies at the incarnation's
/// next read; a changed census and an unchanged write that never commits count none.
#[test]
fn a_dead_incarnation_reaches_no_tally_and_a_committed_unchanged_census_counts_as_a_rewrite() {
    use crate::failover::standbys::{Census, Zone};
    use crate::storage::store::sim::{Arm, Armed, Shared};
    use crate::storage::store::{Key, Outcome, Store, Write};
    use reconcile::{Counted, Crashing, Effected};
    let shared = Shared::new();
    let tally = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::new()));
    let effects = std::rc::Rc::new(std::cell::RefCell::new(Effected::default()));
    let mut crashing = Crashing {
        store: Counted {
            inner: shared.clone(),
            counts: tally.clone(),
        },
        effects: effects.clone(),
    };
    let key = Key::Standbys(Zone(1));
    let census = Census::empty(Zone(1)).encode();
    let rewrites = || reconcile::unchanged_versions(&shared, &key, 0);
    let created = crashing.write(&key, &Write::Create(census.clone()));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let version = |shared: &Shared| shared.0.borrow().current(&key).map(|item| item.version);
    let same = |shared: &Shared| Write::Exact {
        expect: version(shared).expect("the census"),
        value: census.clone(),
    };
    crashing.write(&key, &same(&shared));
    assert_eq!(rewrites(), 1, "an acknowledged rewrite");
    let armed = |crashing: &mut Crashing, arm: Arm, write: &Write| {
        let held = Armed::arm_next(crashing, arm);
        let outcome = crashing.write(&key, write);
        Armed::disarm(crashing, held);
        outcome
    };
    let unknown = armed(&mut crashing, Arm::Timeout { commit: true }, &same(&shared));
    assert_eq!(unknown, Outcome::Unknown);
    assert_eq!(
        rewrites(),
        2,
        "a rewrite that committed with an unknown reply"
    );
    let delayed = armed(&mut crashing, Arm::Delay, &same(&shared));
    assert_eq!(delayed, Outcome::Unknown);
    assert_eq!(rewrites(), 2, "a delayed rewrite before it applies");
    assert!(crashing.read(&key).is_ok());
    assert_eq!(rewrites(), 3, "a delayed rewrite applied at the next read");
    // The lost write carries the value the key holds, so a count of unchanged requests would count it.
    let lost = armed(
        &mut crashing,
        Arm::Timeout { commit: false },
        &same(&shared),
    );
    assert_eq!(lost, Outcome::Unknown);
    let changed = Write::Exact {
        expect: version(&shared).expect("the census"),
        value: Census::empty(Zone(2)).encode(),
    };
    let written = crashing.write(&key, &changed);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    assert_eq!(
        rewrites(),
        3,
        "an uncommitted unchanged write and a changed census count none"
    );
    let counted = tally.borrow().get(&key).copied();
    let requests = shared.0.borrow().requests(&key);
    assert_eq!((counted, requests), (Some(7), 7), "the live requests");
    effects.borrow_mut().dead = true;
    assert!(crashing.read(&key).is_err());
    assert_eq!(crashing.write(&key, &same(&shared)), Outcome::Unknown);
    assert_eq!(
        tally.borrow().get(&key).copied(),
        counted,
        "the tally after the crash"
    );
    assert_eq!(
        shared.0.borrow().requests(&key),
        requests,
        "the store after the crash"
    );
}

/// A reservation arm fires on a census write of its zone that names a new host in its shard's slot, and on no other
/// census write: a write that names another shard's slot alone, one over a prior value that decodes as no census, and
/// one whose census belongs to another zone each leave the arm aimed.
#[test]
fn a_reservation_arm_fires_only_on_its_shards_new_slot_in_its_zones_census() {
    use crate::failover::standbys::{Census, Zone, tests::listing};
    use crate::net::ownership::Shard;
    use crate::storage::store::sim::{Arm, Shared};
    use crate::storage::store::{Key, Store, Write};
    use reconcile::{Aim, Counted, Crashing, Effected};
    let (zone, s1, s2) = (Zone(1), Shard::new(1).unwrap(), Shard::new(2).unwrap());
    let entry = |owner: u64, standby: u64| crate::failover::standbys::Entry {
        target: Target {
            generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
            owner: crate::failover::sim::host(owner),
            attempts: 1,
        },
        host: crate::failover::sim::host(standby),
    };
    let key = Key::Standbys(zone);
    let aimed = |seed: Vec<u8>, value: Vec<u8>| {
        let shared = Shared::new();
        let effects = std::rc::Rc::new(std::cell::RefCell::new(Effected {
            aim: Some((Aim::Reserve(zone, s1), Arm::Pass)),
            ..Effected::default()
        }));
        let mut crashing = Crashing {
            store: Counted {
                inner: shared.clone(),
                counts: std::rc::Rc::default(),
            },
            effects: effects.clone(),
        };
        Store::write(&mut shared.clone(), &key, &Write::Create(seed));
        let version = shared
            .0
            .borrow()
            .current(&key)
            .expect("the seeded value")
            .version;
        crashing.write(
            &key,
            &Write::Exact {
                expect: version,
                value,
            },
        );
        effects.borrow().dead
    };
    let empty = Census::empty(zone).encode();
    let s1_slot = listing(zone, s1, entry(1, 2)).encode();
    assert!(
        aimed(empty.clone(), s1_slot.clone()),
        "the shard's new slot"
    );
    assert!(
        !aimed(empty.clone(), listing(zone, s2, entry(3, 4)).encode()),
        "another shard's slot"
    );
    assert!(
        !aimed(b"no census".to_vec(), s1_slot.clone()),
        "a prior value that is no census"
    );
    let other = listing(Zone(2), s1, entry(1, 2)).encode();
    assert!(!aimed(empty, other), "a census of another zone");
}

/// A loop incarnation's crash boundary aimed at `aim` with a passing arm, over an empty store of its own, and its
/// effect state.
fn crash_boundary(
    aim: reconcile::Aim,
) -> (
    reconcile::Crashing,
    std::rc::Rc<std::cell::RefCell<reconcile::Effected>>,
) {
    use crate::storage::store::sim::{Arm, Shared};
    let effects = std::rc::Rc::new(std::cell::RefCell::new(reconcile::Effected {
        aim: Some((aim, Arm::Pass)),
        ..reconcile::Effected::default()
    }));
    let crashing = reconcile::Crashing {
        store: reconcile::Counted {
            inner: Shared::new(),
            counts: std::rc::Rc::default(),
        },
        effects: effects.clone(),
    };
    (crashing, effects)
}

/// Whether a crash boundary aimed at `aim` fires its arm on one write of `value` to `key`: a write at the version of
/// `seed`, which the store holds under the key, or a create where no seed is given.
fn arm_fires(
    aim: reconcile::Aim,
    key: crate::storage::store::Key,
    seed: Option<Vec<u8>>,
    value: Vec<u8>,
) -> bool {
    use crate::storage::store::{Outcome, Store, Write};
    let (mut crashing, effects) = crash_boundary(aim);
    let write = match seed {
        Some(seed) => {
            let seeded = Store::write(
                &mut crashing.store.inner.clone(),
                &key,
                &Write::Create(seed),
            );
            let Outcome::Committed(expect) = seeded else {
                panic!("the seeded value: {seeded:?}");
            };
            Write::Exact { expect, value }
        }
        None => Write::Create(value),
    };
    crashing.write(&key, &write);
    effects.borrow().dead
}

/// The record of volume `vol-0a` with the attach entry of H1's instance, and the record a write that adds the attach
/// entry of H2's instance proposes.
fn attach_records() -> (VolumeRecord, VolumeRecord) {
    use crate::failover::records::{AttachmentEvent, ERA, EventKind, VolumeState};
    use crate::failover::sim::{host, instance};
    let mut before = crate::failover::poll_tests::volume(VolumeState::Active, host(1));
    before.events[0].instance = Some(instance(1));
    let mut after = before.clone();
    after.events.push(AttachmentEvent {
        seq: after.next,
        kind: EventKind::Attach,
        host: host(2),
        era: ERA,
        instance: Some(instance(2)),
    });
    after.next += 1;
    (before, after)
}

/// An attach-record arm fires on a write of its volume's record that adds an attach entry, over the record the
/// store holds or over no record, and on no other write: one that adds no entry, one over a prior value that decodes
/// as no volume record, one over a prior record of another volume, and one whose record belongs to another volume
/// each leave the arm aimed.
#[test]
fn an_attach_record_arm_fires_only_on_a_new_attach_entry_of_its_volumes_record() {
    use crate::storage::store::Key;
    let (before, after) = attach_records();
    let volume = before.volume;
    let other = crate::failover::records::VolumeId::new("vol-0b").expect("a volume id");
    let of_other = |record: &VolumeRecord| VolumeRecord {
        volume: other,
        ..record.clone()
    };
    let fires = |seed: Option<Vec<u8>>, value: &VolumeRecord| {
        let aim = reconcile::Aim::AttachRecord(volume);
        arm_fires(aim, Key::Volume(volume), seed, value.encode())
    };
    let held = Some(before.encode());
    assert!(fires(held.clone(), &after), "the volume's new attach entry");
    assert!(fires(None, &after), "an attach entry of a created record");
    assert!(!fires(held.clone(), &before), "a write that adds no entry");
    assert!(
        !fires(Some(b"no volume record".to_vec()), &after),
        "a prior value that is no volume record"
    );
    assert!(
        !fires(Some(of_other(&before).encode()), &after),
        "a prior record of another volume"
    );
    assert!(!fires(held, &of_other(&after)), "another volume's record");
}

/// A designation arm fires on a write of its shard's record that names a standby the record does not name, over the
/// record the store holds or over no record, and on no other write: one that keeps the standby, one over a prior
/// value that decodes as no shard record, one over a prior record of another shard, and one whose record belongs to
/// another shard each leave the arm aimed.
#[test]
fn a_designation_arm_fires_only_on_a_new_standby_of_its_shards_record() {
    use crate::failover::standbys::tests::shard_record;
    use crate::storage::store::Key;
    let shard = crate::net::ownership::Shard::new(1).unwrap();
    let (plain, named) = (shard_record(1, 11, None), shard_record(1, 11, Some(12)));
    let fires = |seed: Option<Vec<u8>>, value: &ShardRecord| {
        let aim = reconcile::Aim::Designation(shard);
        arm_fires(aim, Key::Shard(shard), seed, value.encode())
    };
    let held = Some(plain.encode());
    assert!(fires(held.clone(), &named), "the shard's new standby");
    assert!(fires(None, &named), "a standby of a created record");
    assert!(
        !fires(Some(named.encode()), &named),
        "a write that keeps the standby"
    );
    assert!(
        !fires(Some(b"no shard record".to_vec()), &named),
        "a prior value that is no shard record"
    );
    assert!(
        !fires(Some(shard_record(2, 11, None).encode()), &named),
        "a prior record of another shard"
    );
    assert!(
        !fires(held, &shard_record(2, 11, Some(12))),
        "another shard's record"
    );
}

/// While an attach aim stands, the boundary lists the attach entry of a write that committed and of a write whose
/// reply is unknown, which can still apply, and lists none for a write the store refused on its version condition.
#[test]
fn an_attach_aim_lists_the_attach_entry_of_no_write_the_store_refused() {
    use crate::failover::sim::instance;
    use crate::storage::store::sim::{Arm, Armed};
    use crate::storage::store::{Key, Outcome, Refusal, Store, Write};
    let (before, after) = attach_records();
    let (volume, key) = (before.volume, Key::Volume(before.volume));
    // The reply to a write of the record with the new entry at the first version, over a store that holds `seeds`
    // versions of the record without it, under `arm`, and the entries the boundary lists after it.
    let listed = |seeds: usize, arm: Option<Arm>| {
        let (mut crashing, effects) = crash_boundary(reconcile::Aim::Attach(volume));
        let mut store = crashing.store.inner.clone();
        let first = Store::write(&mut store, &key, &Write::Create(before.encode()));
        let Outcome::Committed(expect) = first else {
            panic!("the seeded record: {first:?}");
        };
        let mut last = expect;
        for _ in 1..seeds {
            let value = before.encode();
            let next = Store::write(
                &mut store,
                &key,
                &Write::Exact {
                    expect: last,
                    value,
                },
            );
            let Outcome::Committed(version) = next else {
                panic!("the record's next version: {next:?}");
            };
            last = version;
        }
        if let Some(arm) = arm {
            crashing.arm_next(arm);
        }
        let value = after.encode();
        let reply = crashing.write(&key, &Write::Exact { expect, value });
        let effects = effects.borrow();
        assert!(effects.aim.is_some() && !effects.dead, "the aim stands");
        (reply, effects.recorded.clone())
    };
    let entry = vec![(volume, instance(2))];
    let (reply, recorded) = listed(1, None);
    assert!(matches!(reply, Outcome::Committed(_)), "{reply:?}");
    assert_eq!(recorded, entry, "a committed write");
    let (reply, recorded) = listed(1, Some(Arm::Delay));
    assert_eq!(reply, Outcome::Unknown);
    assert_eq!(recorded, entry, "a write with an unknown reply");
    let (reply, recorded) = listed(2, None);
    assert_eq!(reply, Outcome::NotCommitted(Refusal::Condition));
    assert_eq!(recorded, [], "a refused write");
}

/// The serving duties' drop list holds the pairs of each drop the store committed inside the drop's own call,
/// whatever the reply. A drop that commits under an unknown reply lists its pair. A repeat of that drop at the
/// version it replaced, a drop acknowledged at a version the store never committed, and a drop refused in a call
/// that applied another writer's held write each list none. A drop the store held lists its pair once, in the call
/// of the same write that applied it.
#[test]
fn a_duties_drop_lists_its_pairs_by_the_stores_commit_of_its_own_write() {
    use crate::failover::records::{AttachmentEvent, ERA, EventKind, VolumeState};
    use crate::failover::sim::{host, instance_of_host};
    use crate::storage::store::Refusal;
    use crate::storage::store::sim::{Arm, Armed};
    let entry = |seq: u32, of: u64, kind| AttachmentEvent {
        seq,
        kind,
        host: host(of),
        era: ERA,
        instance: Some(instance_of_host(host(of))),
    };
    let pinned = |of: u64, attach: u32| RecordedPair {
        host: host(of),
        pair: Pair {
            exhid: crate::failover::identity::Exhid::new([of as u8; 16]).expect("an EXHID"),
            key: crate::failover::records::attachment_key(attach).expect("the entry's key"),
        },
        attach,
        limits: None,
    };
    let (first, second) = (pinned(2, 1), pinned(3, 2));
    let record = VolumeRecord {
        next: 3,
        events: vec![
            entry(0, 1, EventKind::Attach),
            entry(1, 2, EventKind::Ended),
            entry(2, 3, EventKind::Ended),
        ],
        pairs: vec![first, second],
        ..crate::failover::poll_tests::volume(VolumeState::Active, host(1))
    };
    // The record with `pairs` alone and, when `attached`, H4's attach entry after its three.
    let with = |pairs: &[RecordedPair], attached: bool| {
        let mut record = VolumeRecord {
            pairs: pairs.to_vec(),
            ..record.clone()
        };
        if attached {
            record.events.push(entry(record.next, 4, EventKind::Attach));
            record.next += 1;
        }
        record.encode()
    };
    let shared = Shared::new();
    let key = Key::Volume(record.volume);
    let committed = |reply: Outcome| match reply {
        Outcome::Committed(version) => version,
        reply => panic!("{reply:?}"),
    };
    let seeded = committed(Store::write(
        &mut shared.clone(),
        &key,
        &Write::Create(record.encode()),
    ));
    let mut duties = super::DutyCounted {
        inner: shared.clone(),
        counts: std::rc::Rc::default(),
        hosts: std::rc::Rc::default(),
        commits: std::rc::Rc::default(),
        drops: std::rc::Rc::default(),
        moves: std::rc::Rc::default(),
        unknowns: std::rc::Rc::default(),
        stale: super::StaleRead::default(),
        ends: std::rc::Rc::default(),
        fault: std::rc::Rc::default(),
        host: None,
        cell: None,
    };
    let drops = duties.drops.clone();
    let listed = || drops.borrow().get(&key).cloned().unwrap_or_default();
    let current = || shared.0.borrow().current(&key).expect("the record").clone();
    let exact = |expect, value: Vec<u8>| Write::Exact { expect, value };

    duties.arm_next(Arm::Timeout { commit: true });
    let drop_first = exact(seeded, with(&[second], false));
    assert_eq!(duties.write(&key, &drop_first), Outcome::Unknown);
    assert_eq!(
        current().value,
        with(&[second], false),
        "the drop committed"
    );
    assert_eq!(
        listed(),
        (1, vec![first]),
        "a commit under an unknown reply"
    );

    let refused = Outcome::NotCommitted(Refusal::Condition);
    assert_eq!(duties.write(&key, &drop_first), refused);
    assert_eq!(
        listed(),
        (2, vec![first]),
        "a repeat at the replaced version"
    );

    let dropped = current().version;
    duties.arm_next(Arm::LostWrite);
    let reply = duties.write(&key, &exact(dropped, with(&[], false)));
    assert!(matches!(reply, Outcome::Committed(_)), "{reply:?}");
    assert_eq!(current().version, dropped, "the store committed nothing");
    assert_eq!(listed(), (3, vec![first]), "a reply with no commit");

    let mut other = shared.clone();
    other.arm_next(Arm::Delay);
    let attach = exact(dropped, with(&[second], true));
    assert_eq!(Store::write(&mut other, &key, &attach), Outcome::Unknown);
    let reply = duties.write(&key, &exact(dropped, with(&[], false)));
    assert_eq!(reply, refused);
    assert_eq!(current().value, with(&[second], true), "the held write");
    assert_eq!(listed(), (4, vec![first]), "another writer's commit");

    let drop_second = exact(current().version, with(&[], true));
    duties.arm_next(Arm::Delay);
    assert_eq!(duties.write(&key, &drop_second), Outcome::Unknown);
    assert_eq!(listed(), (5, vec![first]), "a held drop");
    assert_eq!(duties.write(&key, &drop_second), refused);
    assert_eq!(current().value, with(&[], true), "the held drop committed");
    assert_eq!(listed(), (6, vec![first, second]), "the held drop's pair");
}

/// `Crashing` and `DutyCounted` propagate an unavailable shard read and retain the stale-read aim for the next read
/// that yields a value for that shard.
#[test]
fn an_aimed_stale_read_keeps_an_unavailable_reply_and_the_aim() {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::sim::{Arm, Shared};
    use crate::storage::store::{Key, Store, Write};
    use reconcile::{Counted, Crashing, Effected};
    let shared = Shared::new();
    let record = restart_tests::shard_record(4);
    let key = Key::Shard(record.shard);
    let mut writer = shared.clone();
    writer.write(&key, &Write::Create(record.encode()));
    let first = shared.0.borrow().current(&key).expect("the record").version;
    let next = ShardRecord {
        attempts: record.attempts + 1,
        ..record
    };
    let value = next.encode();
    writer.write(
        &key,
        &Write::Exact {
            expect: first,
            value,
        },
    );
    let effects = std::rc::Rc::new(std::cell::RefCell::new(Effected::default()));
    let mut crashing = Crashing {
        store: Counted {
            inner: shared.clone(),
            counts: std::rc::Rc::default(),
        },
        effects: effects.clone(),
    };
    let decoded = |item: Option<crate::storage::store::Item>| {
        ShardRecord::decode(&item.expect("the record").value).expect("a shard record")
    };
    for stale in [super::Stale::Record, super::Stale::Namespace] {
        effects.borrow_mut().stale = Some((record.shard, stale));
        shared.schedule(Arm::Unavailable);
        assert!(
            crashing.read(&key).is_err(),
            "{stale:?}: the unavailable reply"
        );
        assert_eq!(
            effects.borrow().stale,
            Some((record.shard, stale)),
            "{stale:?}"
        );
        assert!(!effects.borrow().stale_served, "{stale:?}");
        let served = decoded(crashing.read(&key).expect("a read"));
        match stale {
            super::Stale::Record => assert_eq!(served.attempts, record.attempts),
            _ => assert_eq!(served.namespace, super::OTHER_NAMESPACE),
        }
        assert!(std::mem::take(&mut effects.borrow_mut().stale_served));
    }
    let mut duties = super::DutyCounted {
        inner: shared.clone(),
        counts: std::rc::Rc::default(),
        hosts: std::rc::Rc::default(),
        commits: std::rc::Rc::default(),
        drops: std::rc::Rc::default(),
        moves: std::rc::Rc::default(),
        unknowns: std::rc::Rc::default(),
        stale: super::StaleRead::default(),
        ends: std::rc::Rc::default(),
        fault: std::rc::Rc::default(),
        host: None,
        cell: None,
    };
    for stale in [super::Stale::Record, super::Stale::Namespace] {
        duties.stale = super::StaleRead::default();
        duties.stale.aim(record.shard, stale);
        shared.schedule(Arm::Unavailable);
        assert!(
            duties.read(&key).is_err(),
            "{stale:?}: the unavailable reply"
        );
        assert!(!duties.stale.served(), "{stale:?}");
        let served = decoded(duties.read(&key).expect("a read"));
        match stale {
            super::Stale::Record => assert_eq!(served.attempts, record.attempts),
            _ => assert_eq!(served.namespace, super::OTHER_NAMESPACE),
        }
        assert!(duties.stale.served(), "{stale:?}");
    }
}

#[test]
fn the_duties_counting_store_counts_one_move_for_each_second_shard_read_of_a_client_s_views() {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::sim::MemLog;
    use crate::storage::store::{Client, Key, Outcome, Store, Write};
    let (record, volume) = (
        restart_tests::shard_record(4),
        restart_tests::volume_record(),
    );
    let (of_volume, of_shard) = (volume.volume, record.shard);
    let keys = (Key::Volume(of_volume), Key::Shard(of_shard));
    let shared = restart_tests::store(record, volume);
    let duties = super::DutyCounted {
        inner: shared.clone(),
        counts: std::rc::Rc::default(),
        hosts: std::rc::Rc::default(),
        commits: std::rc::Rc::default(),
        drops: std::rc::Rc::default(),
        moves: std::rc::Rc::default(),
        unknowns: std::rc::Rc::default(),
        stale: super::StaleRead::default(),
        ends: std::rc::Rc::default(),
        fault: std::rc::Rc::default(),
        host: None,
        cell: None,
    };
    let (counts, moves) = (duties.counts.clone(), duties.moves.clone());
    let seen = || {
        let counts = counts.borrow();
        let reads = |key: &Key| counts.get(key).map_or(0, |count| count.0);
        let moved = moves.borrow().count(&keys.0);
        (reads(&keys.1) - reads(&keys.0), moved)
    };
    let mut other = shared.clone();
    let mut rewritten = || {
        let held = shared.0.borrow().current(&keys.0).cloned();
        let held = held.expect("the volume record");
        let write = Write::Exact {
            expect: held.version,
            value: held.value,
        };
        assert!(matches!(
            other.write(&keys.0, &write),
            Outcome::Committed(_)
        ));
    };
    let mut client = Client::open(duties, MemLog::default()).unwrap();
    let two_calls = |client: &mut Client<super::DutyCounted, MemLog>| {
        client.read_volume(of_volume).unwrap();
        client.read::<ShardRecord>(keys.1).unwrap();
    };
    let pair = |client: &mut Client<super::DutyCounted, MemLog>| {
        let (volume, shard) = client.read_view(of_volume, of_shard, 0);
        shard.unwrap();
        volume.unwrap()
    };
    two_calls(&mut client);
    assert_eq!(seen(), (0, 0), "a view of two calls");
    pair(&mut client);
    assert_eq!(seen(), (0, 0), "a pair over the version the client read");
    rewritten();
    pair(&mut client);
    assert_eq!(seen(), (1, 1), "a pair behind another writer's commit");
    let held = pair(&mut client);
    assert_eq!(seen(), (1, 1), "the next pair, over the version it read");
    client.replace(&held, held.value().clone()).unwrap();
    pair(&mut client);
    assert_eq!(seen(), (1, 1), "a pair behind the client's own commit");
    rewritten();
    two_calls(&mut client);
    pair(&mut client);
    assert_eq!(
        seen(),
        (1, 1),
        "a pair behind a view of two calls that read the commit"
    );
}

/// One crash-table cell: the reconciler crashed once at the cell's effect, with the written key one commit further
/// for an acknowledged or committed ending and unchanged for a lost one, and restarted once, F4 held after every
/// tick, the repaired shard took one designation for each need (a `Fresh` cell's fresh host and then its standby),
/// only releases shrank the census, the volume keeps the repair's attach among its three, and the run replays to an
/// equal report.
fn crash_cell_converges(cell: CrashCell) -> String {
    let name = cell.name();
    let config = Config::crash(1, cell);
    let report = passing(&config);
    assert_eq!(report.recon.crashed, std::slice::from_ref(&name));
    let wrote = usize::from(cell.ending != reconcile::Ending::Lost);
    let [(before, at_crash)] = report.recon.crash_writes[..] else {
        panic!("{name}: {:?}", report.recon.crash_writes);
    };
    assert_eq!(
        at_crash,
        before + wrote,
        "{name}: the crash follows the call's write as the cell names its ending"
    );
    assert_eq!(report.recon.restarts, 1, "{name}");
    assert_eq!(report.verdicts.census, Some(Verdict::Pass), "{name}");
    let needs = 1 + usize::from(cell.fresh);
    assert_eq!(designated(&report, 1).len(), needs, "{name}");
    let versions = report.evidence.censuses.windows(2);
    let dropped = versions.filter(|pair| pair[1] < pair[0]).count() as u32;
    assert!(
        dropped <= report.recon.releases,
        "{name}: only a release drops an entry"
    );
    let volume = &report.evidence.attached[0];
    assert_eq!(volume.1, 3, "{name}: the repair's attach stays recorded");
    let (_, listing) = &report.evidence.listed[0];
    let mut once = listing.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(
        once.len(),
        listing.len(),
        "{name}: the zone double lists each attachment once"
    );
    let standby = last_records(&report)[0].standby.expect("s0's standby");
    let instance = crate::failover::sim::instance_of_host(standby);
    assert!(
        listing.iter().any(|id| id == instance.as_str()),
        "{name}: the zone double lists s0's standby's attach: {listing:?}"
    );
    let need = if cell.fresh {
        Need::Fresh
    } else {
        Need::Standby
    };
    assert_eq!(
        report.recon.crash_aim,
        Some((1, need)),
        "{name}: the cut effect belongs to s0's repair"
    );
    assert!(
        requests_as_planned(cell, &report),
        "{name}: one attach request per candidate, and a retry only after a lost one: {:?}, planned {:?}",
        report.evidence.requests[0].1,
        requests_of(cell, &report)
    );
    assert!(
        (report.evidence.standby_local.iter()).any(|&(shard, held)| shard.get() == 1 && held),
        "{name}: s0's standby holds the local record of its enrolled pair"
    );
    assert_eq!(replay(&config, &report.recording()), Ok(report), "{name}");
    name
}

/// The attach requests a converged crash cell's s0 volume takes, each instance with its count in first-request
/// order. The instances are those of the hosts `report`'s record history designates standby of s0, in designation
/// order: the cut need's candidate first, requested twice after a lost attach request, and a `Fresh` cell's standby
/// once after it.
fn requests_of(cell: CrashCell, report: &Report) -> Vec<(String, usize)> {
    let lost_attach =
        cell.call == reconcile::Call::Attach && cell.ending == reconcile::Ending::Lost;
    let cut = 1 + usize::from(lost_attach);
    let counts = if cell.fresh { vec![cut, 1] } else { vec![cut] };
    let candidates = designated(report, 1);
    assert_eq!(candidates.len(), counts.len(), "one candidate per need");
    let instance = |host: u64| {
        let host = Host::new(host).expect("a host");
        crate::failover::sim::instance_of_host(host)
            .as_str()
            .to_owned()
    };
    let instances = candidates.into_iter().map(instance);
    instances.zip(counts).collect()
}

/// Whether the attach requests `report` logged on s0's volume are the ones [`requests_of`] gives for `cell`.
fn requests_as_planned(cell: CrashCell, report: &Report) -> bool {
    report.evidence.requests[0].1 == requests_of(cell, report)
}

/// Whether `cell` is one of the fast tier's enrollment cells: one cell of each call, the ending turning with the
/// call and the fresh flag alternating, so the five fast cells reach all three endings and both layouts.
fn fast_cell(cell: &CrashCell) -> bool {
    let call = cell.call as usize;
    cell.ending as usize == call % 3 && cell.fresh == (call % 2 == 1)
}

/// Runs the fast cell of `call`; the scheduled case runs the other cells.
fn crash_cells_converge(call: reconcile::Call) {
    let cells: Vec<String> = (CrashCell::all().into_iter())
        .filter(|cell| cell.call == call && fast_cell(cell))
        .map(crash_cell_converges)
        .collect();
    assert_eq!(cells.len(), 1, "{cells:?}");
}

/// A crash cell's cleanup withdraws its own armed write and leaves the write arms an episode queued for the
/// enrolling host. The enrollment crash cell runs with no, one and two episodes that arm H3's next write to time out
/// uncommitted. H3 is the host the cell enrolls: each armed timeout meets one enrollment write, which leaves H3
/// unenrolled for the next scan, and the cell's own arm meets the write after them. So each episode delays the last
/// designation after the loss by one scan, every episode's arm is taken, and the cell crashes once and converges each
/// time: every run earns the scenario's credit, which judges the settle rule.
#[test]
fn a_crash_cells_cleanup_leaves_the_write_arms_an_episode_queued_for_the_enrolling_host() {
    use super::faults::{Action, Episode, Faults, Trigger};
    use crate::storage::store::sim::Arm;
    const ENROLLING: usize = 3;
    let cell = CrashCell {
        fresh: false,
        call: reconcile::Call::Enroll,
        ending: reconcile::Ending::Lost,
    };
    let rounds = |timeouts: usize| {
        let config = Config::crash(1, cell);
        let mut script = config.scenario.episodes(false);
        script.extend((0..timeouts).map(|_| Episode {
            trigger: Trigger::AtTime(0),
            scope: vec![ENROLLING],
            action: Action::StoreWrite(Arm::Timeout { commit: false }),
            heal: None,
        }));
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(script, fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let mut queued = 0;
        let ran = fleet.play_script_with(draws, |fleet, live, slots| {
            let ran = fleet.run_hosts(live, slots);
            queued = fleet.faults.store.borrow().queued(ENROLLING as u32);
            ran
        });
        let report = ran.expect("a run inside the limits");
        assert_eq!(
            queued, 0,
            "{timeouts} timeouts: every armed write was taken"
        );
        assert_eq!(report.recon.crashed, [cell.name()], "{timeouts} timeouts");
        assert_eq!(report.recon.crash_writes.len(), 1, "{timeouts} timeouts");
        assert_eq!(
            report.verdicts.census,
            Some(Verdict::Pass),
            "{timeouts} timeouts"
        );
        assert_eq!(
            report.credit(),
            Verdict::Pass,
            "{timeouts} timeouts: {}",
            report.lines().join("\n")
        );
        // The last designation after the loss follows H3's enrollment; the run's end follows the reclaims as well.
        let designated = (report.recon.designations.iter()).filter(|d| d.after_loss);
        designated
            .map(|d| d.round)
            .max()
            .expect("a designation after the loss")
    };
    let (none, one, two) = (rounds(0), rounds(1), rounds(2));
    let scan = one - none;
    assert!(
        scan > 0,
        "a timed-out enrollment write costs a scan: designated at rounds {none} and {one}"
    );
    assert_eq!(
        two,
        one + scan,
        "the second episode's arm met the second enrollment write"
    );
}

#[test]
fn one_crash_cell_after_a_reservation_is_reached_and_converges() {
    crash_cells_converge(reconcile::Call::Reserve);
}

#[test]
fn one_crash_cell_after_an_attach_record_is_reached_and_converges() {
    crash_cells_converge(reconcile::Call::Record);
}

#[test]
fn one_crash_cell_after_an_attach_request_is_reached_and_converges() {
    crash_cells_converge(reconcile::Call::Attach);
}

/// Control: an unchanged write of s0's record while the designation cell's aim stands leaves the arm to the
/// designation, so the crash's cut version names a standby the version before it did not.
#[test]
fn an_unchanged_write_of_the_aimed_record_leaves_the_crash_arm_to_the_designation() {
    let cell = CrashCell {
        fresh: false,
        call: reconcile::Call::Designate,
        ending: reconcile::Ending::Committed,
    };
    let report = planted(Config::crash(1, cell), Plant::AimedRewrite, 0);
    assert_eq!(report.recon.crashed, [cell.name()]);
    let [(before, at_crash)] = report.recon.crash_writes[..] else {
        panic!("{:?}", report.recon.crash_writes);
    };
    assert_eq!(at_crash, before + 1);
    let versions = &report.evidence.histories[0].1;
    let (earlier, cut) = (versions[at_crash - 2], versions[at_crash - 1]);
    assert!(
        cut.standby.is_some() && cut.standby != earlier.standby,
        "the cut version names a new standby: {earlier:?} then {cut:?}"
    );
}

/// Control: the crash cells' request check judges a passing report altered two ways. Two attach requests to a later
/// candidate beside the lost attach's retry leave the largest per-instance count at two and fail the check. The lost
/// attach's two requests sent to an instance other than the designated standby's keep every count and fail it by the
/// instance.
#[test]
fn two_requests_to_a_later_candidate_fail_the_crash_cells_request_counts() {
    let cell = CrashCell {
        fresh: false,
        call: reconcile::Call::Attach,
        ending: reconcile::Ending::Lost,
    };
    let report = passing(&Config::crash(1, cell));
    assert!(requests_as_planned(cell, &report));
    let counts = |report: &Report| -> Vec<usize> {
        let requests = report.evidence.requests[0].1.iter();
        requests.map(|(_, count)| *count).collect()
    };
    let owner = last_records(&report)[0].owner;
    let other = crate::failover::sim::instance_of_host(owner)
        .as_str()
        .to_owned();
    let requested = report.evidence.requests[0].1.iter();
    assert!(
        requested
            .into_iter()
            .all(|(instance, _)| *instance != other)
    );
    let mut later = report.clone();
    later.evidence.requests[0].1.push((other.clone(), 2));
    assert_eq!(counts(&later).iter().max(), counts(&report).iter().max());
    assert!(!requests_as_planned(cell, &later));
    let mut misdirected = report.clone();
    misdirected.evidence.requests[0].1[0].0 = other;
    assert_eq!(counts(&misdirected), counts(&report));
    assert!(!requests_as_planned(cell, &misdirected));
}

#[test]
fn one_crash_cell_after_an_enrollment_is_reached_and_converges() {
    crash_cells_converge(reconcile::Call::Enroll);
}

#[test]
fn one_crash_cell_after_a_designation_is_reached_and_converges() {
    crash_cells_converge(reconcile::Call::Designate);
}

pub(super) fn planted(config: Config, plant: Plant, at: u32) -> Report {
    let report = run(&config.hostile(plant, at)).expect("a run inside the limits");
    assert!(report.planted, "{plant:?} changed the run");
    report
}

/// Fast witnesses of the census and settle controls, each an altered copy of a passing root-1 report judged again
/// by F4 and F5: a census version above the cap fails F4 by its first rule and an uncovered named standby by its
/// second; s0 left with no standby and no blocker in the re-enrollment run, and s3 left so with its blockers removed
/// in the full-census run, which ends it under `CensusFull`, fail F5 by `UNSETTLED`; a `CensusFull` entered with no
/// refusal fails F5 by `UNBACKED`.
/// The scheduled case runs the live controls ([`census_and_settle_controls_on`]) on roots 1 and 2, and the stranded-s5
/// control and the unplanted siblings ([`census_and_settle_siblings_on`]) on roots 1 and 2.
#[test]
fn census_and_settle_controls_fail_f4_and_f5_by_name() {
    let over_cap = "a zone's census lists more shards than its cap";
    let uncovered = "a shard record names a designated standby with no census entry";
    let unsettled = "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound";
    let unbacked = "a blocker was recorded with no typed refusal behind it";
    let full = passing(&Config::census_full(1));
    assert_eq!(rejudged(&full, |_| {}), (Verdict::Pass, Verdict::Pass));
    let wide = rejudged(&full, |report| report.evidence.censuses.push(6));
    assert_eq!(wide.0.rule(), Some(over_cap));

    let reenrolled = passing(&Config::reenroll(1));
    let stranded = rejudged(&reenrolled, |report| unsettle(report, 1));
    assert_eq!(stranded.1, Verdict::Fail(unsettled, "shard 1".into()));

    assert_eq!(blocked(&full, 4), Some(Blocker::CensusFull));
    let silent = rejudged(&full, |report| {
        report.recon.blockers.retain(|(_, shard, ..)| *shard != 4);
        unsettle(report, 4);
    });
    assert_eq!(silent.1, Verdict::Fail(unsettled, "shard 4".into()));

    let unbacked_entry = rejudged(&full, |report| {
        report.recon.block(1, Blocker::CensusFull, None);
    });
    let at = "shard 1 CensusFull".to_owned();
    assert_eq!(unbacked_entry.1, Verdict::Fail(unbacked, at));

    let settled = passing(&Config::settle(1));
    let unaltered = rejudged(&settled, |_| {});
    assert_eq!(
        (Some(unaltered.0), unaltered.1),
        (
            settled.verdicts.census.clone(),
            settled.verdicts.settles.clone()
        )
    );
    let dropped = rejudged(&settled, |report| report.recon.uncovered = Some((1, 1)));
    assert_eq!(dropped.0.rule(), Some(uncovered));
}

/// F4 and F5 over `report` after `edit` altered a copy of it, judged as the run judges them ([`Report::judged`]).
fn rejudged(report: &Report, edit: impl FnOnce(&mut Report)) -> (Verdict, Verdict) {
    let mut report = report.clone();
    edit(&mut report);
    let verdicts = report.judged();
    let census = verdicts.census.expect("a reconciler run's census verdict");
    (census, verdicts.settles)
}

/// Ends `shard` in `report` unserved with no blocker, as a shard with no standby and no entered blocker ends.
fn unsettle(report: &mut Report, shard: u32) {
    let at = (report.evidence.settled.iter_mut()).find(|of| of.shard.get() == shard);
    let settled = at.expect("the shard's settle state");
    settled.served = false;
    settled.blocker = None;
}

/// The census and settle controls on `root`, each failing by its rule.
fn census_and_settle_controls_on(root: u64) {
    use oracles::{
        OVER_CAP as over, UNBACKED as unbacked, UNCOVERED as uncovered, UNSETTLED as unsettled,
    };
    let wide = planted(Config::census_full(root), Plant::WideCap, 0);
    assert_eq!(wide.verdicts.census.unwrap().rule(), Some(over));
    assert!(wide.evidence.censuses.iter().any(|&len| len > 5));

    let dropped = planted(Config::reenroll(root), Plant::DropNeed, 0);
    let judged = &dropped.verdicts.settles;
    assert_eq!(judged, &Verdict::Fail(unsettled, "shard 1".into()));

    let silent = planted(Config::census_full(root), Plant::SilentBlocker, 3);
    let judged = &silent.verdicts.settles;
    assert_eq!(judged, &Verdict::Fail(unsettled, "shard 4".into()));
    assert!(!(silent.recon.blockers.iter()).any(|(_, shard, ..)| *shard == 4));

    let entered = planted(Config::census_full(root), Plant::UnbackedBlocker, 0);
    let judged = &entered.verdicts.settles;
    let at = "shard 1 CensusFull".to_owned();
    assert_eq!(judged, &Verdict::Fail(unbacked, at));

    let dropped = planted(Config::settle(root), Plant::UncoveredEntry, 0);
    let judged = dropped.verdicts.census.expect("the census verdict");
    assert_eq!(judged.rule(), Some(uncovered));
    assert!(dropped.evidence.censuses.iter().all(|&len| len <= 6));
}

/// The unplanted census-full and re-enrollment runs pass F4 and F5 on `root`, and removing s5's enrollment steps in
/// the full census, which strands s5 with no designation, fails F5 by `oracles::UNSETTLED`. The scheduled
/// case runs this on roots 1 and 2; the fast tier's census-full and re-enrollment cases pass the same siblings on root
/// 1.
fn census_and_settle_siblings_on(root: u64) {
    for sibling in [Config::census_full(root), Config::reenroll(root)] {
        let report = run_shared(&sibling).expect("a run inside the limits");
        assert_eq!(report.verdicts.census, Some(Verdict::Pass));
        assert_eq!(report.verdicts.settles, Verdict::Pass);
    }
    let stranded = planted(Config::census_full(root), Plant::DropNeed, 5);
    let judged = &stranded.verdicts.settles;
    assert_eq!(judged, &Verdict::Fail(oracles::UNSETTLED, "shard 6".into()));
    assert!(!(stranded.recon.designations.iter()).any(|d| d.shard == 6));
}

/// The dropped standby need's fast witness: the standby-loss run's report altered so that s2 ends with no running
/// standby and no blocker, as with its `Standby` need skipped after its standby host H5 is lost, fails F5 by
/// `UNSETTLED`. The scheduled case runs the live control ([`standby_need_dropped_on`]) on roots 1 and 2.
#[test]
fn a_standby_loss_report_whose_s2_ends_with_no_standby_and_no_blocker_fails_f5_unsettled() {
    let unsettled = "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound";
    let lost = passing(&Config::standby_loss(1));
    let dropped = rejudged(&lost, |report| unsettle(report, 3));
    assert_eq!(dropped.1, Verdict::Fail(unsettled, "shard 3".into()));
}

/// Control: with s2's `Standby` need skipped after its standby host H5 is lost, s2 keeps serving beside a lost
/// standby that its volume enrolls and the census lists, and F5 fails by `UNSETTLED` on `root`.
fn standby_need_dropped_on(root: u64) {
    let lost = planted(Config::standby_loss(root), Plant::DropNeed, 2);
    let judged = &lost.verdicts.settles;
    assert_eq!(judged, &Verdict::Fail(oracles::UNSETTLED, "shard 3".into()));
}

/// Hand-built inputs reach every rule of F4 and F5 by name, and each oracle reads `Unrun` when its event never
/// happened.
#[test]
fn the_census_and_settle_oracles_fail_each_rule_by_name_and_read_a_missing_event_unrun() {
    // Each unserved shard here ends under a blocker outside the two volume-side ones, so F5 reads an empty volume
    // log.
    let unfaulted = (
        &super::volumes::VolumeLog::default(),
        &oracles::EndFaults::default(),
    );
    let over_cap = "a zone's census lists more shards than its cap";
    let uncovered_rule = "a shard record names a designated standby with no census entry";
    let unsettled_rule = "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound";
    let unbacked_rule = "a blocker was recorded with no typed refusal behind it";
    use super::reconcile::{ReconLog, SettlePhase};
    let mut log = ReconLog::default();
    log.reservations = 1;
    let uncovering = oracles::census(&[1, 2, 2], (2, 1), &log);
    assert_eq!(
        uncovering,
        Verdict::Unrun("witness boot-coverage missing"),
        "no boot survey found every named standby listed, so the covers rule judged nothing"
    );
    log.covered.insert(1);
    assert_eq!(oracles::census(&[1, 2, 2], (2, 1), &log), Verdict::Pass);
    let one_of_two = oracles::census(&[1, 2, 2], (2, 2), &log);
    assert_eq!(
        one_of_two,
        Verdict::Unrun(oracles::NO_COVERAGE),
        "F4 needs a boot survey's coverage in each zone"
    );
    log.covered.insert(2);
    assert_eq!(oracles::census(&[1, 2, 2], (2, 2), &log), Verdict::Pass);
    let over = oracles::census(&[1, 2, 3], (2, 1), &log);
    assert_eq!(
        over,
        Verdict::Fail(over_cap, "version 3 lists 3 of 2".into())
    );
    log.uncovered = Some((4, 17));
    let uncovered = oracles::census(&[1], (2, 1), &log);
    assert_eq!(
        uncovered,
        Verdict::Fail(uncovered_rule, "shard 4 at round 17".into())
    );
    let unrun = oracles::census(&[], (2, 1), &ReconLog::default());
    assert_eq!(unrun, Verdict::Unrun(oracles::NO_RESERVATION));

    let shard = crate::net::ownership::Shard::new(1).unwrap();
    let served = [oracles::Settled {
        shard,
        served: true,
        blocker: None,
    }];
    let held = [oracles::Settled {
        served: false,
        blocker: Some(Blocker::CensusFull),
        ..served[0]
    }];
    let silent = [oracles::Settled {
        blocker: None,
        ..held[0]
    }];
    let mut log = ReconLog::default();
    assert_eq!(
        oracles::settled(&served, &log, unfaulted),
        Verdict::Unrun(oracles::NO_SETTLE)
    );
    log.settle = Some(SettlePhase {
        started: 0,
        turns: Some(3),
    });
    assert_eq!(oracles::settled(&served, &log, unfaulted), Verdict::Pass);
    let unsettled = Verdict::Fail(unsettled_rule, "shard 1".into());
    assert_eq!(oracles::settled(&silent, &log, unfaulted), unsettled);
    let full = Refused::row(Blocker::CensusFull);
    let mut backed = log.clone();
    backed.enter(1, full.clone(), Blocker::CensusFull);
    assert_eq!(oracles::settled(&held, &backed, unfaulted), Verdict::Pass);
    let mut unbacked = log.clone();
    unbacked.enter(
        1,
        Refused::row(Blocker::RetirementRequested),
        Blocker::CensusFull,
    );
    let judged = oracles::settled(&held, &unbacked, unfaulted);
    assert_eq!(
        judged,
        Verdict::Fail(unbacked_rule, "shard 1 CensusFull".into())
    );
    let census_full = Verdict::Fail(unbacked_rule, "shard 1 CensusFull".into());
    let mut elsewhere = log.clone();
    elsewhere.refusals.push((1, 2, full.clone()));
    elsewhere
        .blockers
        .push((2, 1, Blocker::CensusFull, Some(1)));
    let judged = oracles::settled(&held, &elsewhere, unfaulted);
    assert_eq!(judged, census_full, "another shard's refusal");
    let mut after = log.clone();
    after.blockers.push((1, 1, Blocker::CensusFull, Some(2)));
    after.refusals.push((2, 1, full.clone()));
    let judged = oracles::settled(&held, &after, unfaulted);
    assert_eq!(judged, census_full, "a later refusal");
    let closed = [oracles::Settled {
        blocker: Some(Blocker::AttachClosed),
        ..held[0]
    }];
    let judged = oracles::settled(&closed, &backed, unfaulted);
    let at = "shard 1 Some(AttachClosed)".to_owned();
    assert_eq!(judged, Verdict::Fail(unbacked_rule, at));
    let stale = [oracles::Settled {
        served: true,
        ..held[0]
    }];
    let stale_rule = "a shard that serves with an enrolled standby carries a blocker";
    let at = "shard 1 Some(CensusFull)".to_owned();
    assert_eq!(
        oracles::settled(&stale, &backed, unfaulted),
        Verdict::Fail(stale_rule, at)
    );
    // The settle phase samples `Settled::settled`; its per-shard result must agree with `oracles::settled` for a
    // single shard.
    for (state, log) in [(&served, &log), (&held, &backed)] {
        assert!(state[0].settled(), "{state:?}");
        assert_eq!(oracles::settled(state, log, unfaulted), Verdict::Pass);
    }
    for state in [&silent, &stale] {
        assert!(!state[0].settled(), "{state:?}");
        assert!(matches!(
            oracles::settled(state, &backed, unfaulted),
            Verdict::Fail(..)
        ));
    }
    let bound = reconcile::REPAIR_SETTLE_ROUNDS;
    let mut within = log.clone();
    within.settle = Some(SettlePhase {
        started: 0,
        turns: Some(bound),
    });
    assert_eq!(oracles::settled(&served, &within, unfaulted), Verdict::Pass);
    for turns in [Some(bound + 1), None] {
        let mut late = log.clone();
        late.settle = Some(SettlePhase { started: 0, turns });
        assert_eq!(
            oracles::settled(&served, &late, unfaulted).rule(),
            Some(unsettled_rule),
            "{turns:?}"
        );
    }
}

/// Each blocker entry names its own earlier refusal of its shard.
#[test]
fn each_blocker_names_a_refusal_of_its_own() {
    // Each unserved shard here ends under a blocker outside the two volume-side ones, so F5 reads an empty volume
    // log.
    let unfaulted = (
        &super::volumes::VolumeLog::default(),
        &oracles::EndFaults::default(),
    );
    use super::reconcile::{ReconLog, SettlePhase};
    use crate::failover::standbys::Refusal as P;
    let held = |blocker| {
        [oracles::Settled {
            shard: crate::net::ownership::Shard::new(1).unwrap(),
            served: false,
            blocker: Some(blocker),
        }]
    };
    let full = held(Blocker::CensusFull);
    let unbacked_rule = "a blocker was recorded with no typed refusal behind it";
    let unbacked = Verdict::Fail(unbacked_rule, "shard 1 CensusFull".into());
    let mut log = ReconLog::default();
    log.settle = Some(SettlePhase {
        started: 0,
        turns: Some(3),
    });
    let mut once = log.clone();
    once.enter(1, reserve(P::Full), Blocker::CensusFull);
    assert_eq!(once.blockers, [(2, 1, Blocker::CensusFull, Some(1))]);
    assert_eq!(oracles::settled(&full, &once, unfaulted), Verdict::Pass);

    for (refusal, case) in [
        (Some(1), "the first blocker's refusal"),
        (None, "no refusal"),
        (Some(9), "a sequence number no refusal carries"),
    ] {
        let mut again = once.clone();
        again.blockers.push((3, 1, Blocker::CensusFull, refusal));
        assert_eq!(
            oracles::settled(&full, &again, unfaulted),
            unbacked,
            "{case}"
        );
        // Only the matching refusal at the sequence number the blocker names can back that entry.
        again.refusals.push((3, 1, reserve(P::Full)));
        again.blockers[1].0 = 4;
        assert_eq!(
            oracles::settled(&full, &again, unfaulted),
            unbacked,
            "{case}, spare"
        );
    }
    let mut twice = once.clone();
    twice.refusals.push((3, 1, reserve(P::Full)));
    twice.blockers.push((4, 1, Blocker::CensusFull, Some(3)));
    assert_eq!(oracles::settled(&full, &twice, unfaulted), Verdict::Pass);

    // A blocker can name an earlier matching refusal even when later entries exist for the same shard.
    let mut delayed = log.clone();
    delayed.refusals.push((1, 1, reserve(P::Headroom)));
    delayed.refusals.push((2, 1, reserve(P::Closed)));
    delayed
        .refusals
        .push((3, 1, Refused::row(Blocker::RetirementRequested)));
    let retirement = Blocker::RetirementRequested;
    delayed.blockers.push((4, 1, retirement, Some(3)));
    delayed.refusals.push((5, 1, reserve(P::Headroom)));
    let closed = Blocker::AttachClosed;
    delayed.blockers.push((6, 1, closed, Some(2)));
    assert_eq!(
        oracles::settled(&held(closed), &delayed, unfaulted),
        Verdict::Pass
    );

    let report = run_shared(&Config::census_full(1)).expect("a run inside the limits");
    let shards = &report.evidence.settled;
    let faults = (&report.volumes, &report.end_faults());
    assert!(!report.recon.blockers.is_empty());
    assert_eq!(
        oracles::settled(shards, &report.recon, faults),
        Verdict::Pass
    );
    for entry in 0..report.recon.blockers.len() {
        let mut edited = report.recon.clone();
        edited.blockers[entry].3 = None;
        let judged = oracles::settled(shards, &edited, faults);
        assert_eq!(judged.rule(), Some(unbacked_rule), "entry {entry}");
    }
}

/// F5 gives `STALE_BLOCKER` and `UNBACKED` precedence over `UNSETTLED` from either of its sources: an unserved shard
/// with `blocker: None`, and a settle count past the bound, which reads `None` where the phase's last sample found a
/// shard unsettled and a count above the bound where the settled rounds began late. An unserved shard with
/// `blocker: None` yields `UNSETTLED` even when `ReconLog` records a blocker for that shard. When the double-loss
/// report lacks prober quorum, `credit()` gives `STALE_BLOCKER` and `UNBACKED` precedence over
/// `Verdict::Unrun("premise prober-quorum missing")`, which takes precedence over `UNSETTLED`.
#[test]
fn f5_judges_a_blocker_sound_before_it_judges_the_shards_settled() {
    // Each unserved shard here ends under a blocker outside the two volume-side ones, so F5 reads an empty volume
    // log.
    let unfaulted = (
        &super::volumes::VolumeLog::default(),
        &oracles::EndFaults::default(),
    );
    use super::reconcile::{ReconLog, SettlePhase};
    let shard = |n| crate::net::ownership::Shard::new(n).unwrap();
    let silent = oracles::Settled {
        shard: shard(1),
        served: false,
        blocker: None,
    };
    let serving = oracles::Settled {
        served: true,
        ..silent
    };
    let stale = oracles::Settled {
        shard: shard(2),
        served: true,
        blocker: Some(Blocker::CensusFull),
    };
    let held = oracles::Settled {
        served: false,
        ..stale
    };
    let stale_rule = "a shard that serves with an enrolled standby carries a blocker";
    let unbacked_rule = "a blocker was recorded with no typed refusal behind it";
    assert_eq!(
        (stale_rule, unbacked_rule),
        (oracles::STALE_BLOCKER, oracles::UNBACKED)
    );
    let stale_at = "shard 2 Some(CensusFull)";
    let mut log = ReconLog::default();
    log.settle = Some(SettlePhase {
        started: 0,
        turns: Some(3),
    });
    let mut backed = log.clone();
    backed.enter(2, Refused::row(Blocker::CensusFull), Blocker::CensusFull);
    let mut unbacked = log.clone();
    unbacked.blockers.push((1, 2, Blocker::CensusFull, None));
    let mut closed = backed.clone();
    closed.enter(
        2,
        Refused::row(Blocker::AttachClosed),
        Blocker::AttachClosed,
    );
    // A copy of a log with its settle count past the bound, in the count's two forms: `None`, and a count one above
    // the bound.
    let past = |log: &ReconLog, turns| {
        let mut late = log.clone();
        late.settle = Some(SettlePhase { started: 0, turns });
        late
    };
    let over = Some(reconcile::REPAIR_SETTLE_ROUNDS + 1);
    let late = [past(&backed, None), past(&backed, over)];
    let unbacked_late = [past(&unbacked, None), past(&unbacked, over)];
    let closed_late = [past(&closed, None), past(&closed, over)];
    let entry = "shard 2 CensusFull";
    let cases = [
        ([silent, stale], &backed, stale_rule, stale_at),
        ([silent, held], &unbacked, unbacked_rule, entry),
        ([silent, held], &closed, unbacked_rule, stale_at),
        // No shard below ends unserved with no blocker, so the count past the bound is the one source of `UNSETTLED`
        // left. Beside each form of it the stale row, the entry with no refusal and the final blocker that is not
        // the last one entered each fail by their own rule.
        ([serving, stale], &late[0], stale_rule, stale_at),
        ([serving, stale], &late[1], stale_rule, stale_at),
        ([serving, held], &unbacked_late[0], unbacked_rule, entry),
        ([serving, held], &unbacked_late[1], unbacked_rule, entry),
        ([serving, held], &closed_late[0], unbacked_rule, stale_at),
        ([serving, held], &closed_late[1], unbacked_rule, stale_at),
    ];
    for (case, (shards, log, rule, at)) in cases.iter().enumerate() {
        let judged = oracles::settled(shards, log, unfaulted);
        let expected = Verdict::Fail(rule, (*at).into());
        assert_eq!(judged, expected, "case {case}: {shards:?} {:?}", log.settle);
    }
    let mut entered = backed.clone();
    entered.enter(1, Refused::row(Blocker::CensusFull), Blocker::CensusFull);
    let judged = oracles::settled(&[silent, held], &entered, unfaulted);
    assert_eq!(judged, Verdict::Fail(oracles::UNSETTLED, "shard 1".into()));

    let double = passing(&Config::double_loss(1));
    let rejudged = |shards: &[oracles::Settled], log: &ReconLog| {
        let mut report = double.clone();
        report.recon.settle = log.settle;
        report.recon.refusals = log.refusals.clone();
        report.recon.blockers = log.blockers.clone();
        report.recon.premise_failed = true;
        // One settled row for each of the report's six shards, as the shard-row rule requires of a run whose
        // reconcilers run: the case's rows of shards 1 and 2, then the run's own rows of the other four.
        let kept = &double.evidence.settled[shards.len()..];
        report.evidence.settled = [shards, kept].concat();
        let rows = report.evidence.settled.iter().map(|row| row.shard);
        let placed = report.shards.iter().map(|row| row.placement.shard);
        assert!(rows.eq(placed), "{:?}", report.evidence.settled);
        let faults = report.end_faults();
        report.verdicts.settles = oracles::settled(
            &report.evidence.settled,
            &report.recon,
            (&report.volumes, &faults),
        );
        report.credit()
    };
    for (case, (shards, log, rule, at)) in cases.iter().enumerate() {
        let expected = Verdict::Fail(rule, (*at).into());
        assert_eq!(rejudged(shards, log), expected, "case {case}");
    }
    let premise = Verdict::Unrun("premise prober-quorum missing");
    assert_eq!(rejudged(&[silent, held], &backed), premise);
}

/// `backs` matches each blocker to a status row that names it and to the reservation step the census refused with
/// the population refusal that names it, and to no other refusal: the rows after the status rows are a discarded
/// reservation, a reservation that waits on an unknown reply and an attach step under the census-full refusal, and
/// they back no blocker.
#[test]
fn each_blocker_is_backed_by_its_own_typed_refusal_alone() {
    use crate::failover::standbys::Refusal as P;
    use crate::failover::zone_loop::actuate::Discard;
    let Refused::Step(
        step @ Step::Reserve {
            shard,
            host,
            target,
        },
        full,
    ) = reserve(P::Full)
    else {
        unreachable!("`reserve` builds the refusal of a reservation step");
    };
    let attach = Step::Attach {
        shard,
        host,
        target,
    };
    let unbacking = [
        Refused::Discarded(step, Discard::Superseded),
        Refused::Step(step, StepVerdict::Wait(Reason::Unknown)),
        Refused::Step(attach, full),
    ];
    let refusals: Vec<Refused> = [
        reserve(P::Full),
        reserve(P::Closed),
        reserve(P::Headroom),
        reserve(P::Taken),
        reserve(P::Ineligible),
    ]
    .into_iter()
    .chain(Blocker::ALL.into_iter().map(Refused::row))
    .chain(unbacking)
    .collect();
    let populations = |blocker| match blocker {
        Blocker::CensusFull => vec![0],
        Blocker::AttachClosed => vec![1],
        Blocker::Headroom => vec![2],
        Blocker::NoEligibleHost => vec![3, 4],
        _ => vec![],
    };
    for (at, blocker) in Blocker::ALL.into_iter().enumerate() {
        let backed: Vec<usize> = (0..refusals.len())
            .filter(|&of| reconcile::backs(blocker, &refusals[of]))
            .collect();
        let mut backing = populations(blocker);
        backing.push(5 + at);
        assert_eq!(backed, backing, "{blocker:?}");
    }
}

/// A repair run of two reconcilers draws their order beyond the host-loss run's decisions, and a run of one
/// reconciler draws as many decisions as the host-loss run, each round's runnable-actor decision left out of both
/// counts, on root 1; the scheduled case replays both runs to equal reports and refuses a tape one byte short.
#[test]
fn a_repair_run_draws_its_reconcilers_order_beyond_the_host_loss_decisions() {
    a_repair_run_draws_its_reconcilers_order_beyond_the_host_loss_decisions_on(1);
}

fn a_repair_run_draws_its_reconcilers_order_beyond_the_host_loss_decisions_on(root: u64) {
    let unrepaired = beyond_actor_turns(&passing(&Config::host_loss(root)));
    for config in [Config::racing(root), Config::double_loss(root)] {
        let report = passing(&config);
        let reconcilers = config.shape.reconcilers;
        let drawn_here = beyond_actor_turns(&report);
        assert_eq!(
            drawn_here > unrepaired,
            reconcilers > 1,
            "two reconcilers draw their order"
        );
        let drawn = u64::from(report.recon.orders);
        assert_eq!(drawn_here, unrepaired + drawn);
    }
}

/// The checks of the test above on one root, then each run replayed to an equal report and a tape one byte short
/// refused.
pub(super) fn a_repair_run_replays_its_recording_and_a_short_tape_is_refused_on(root: u64) {
    a_repair_run_draws_its_reconcilers_order_beyond_the_host_loss_decisions_on(root);
    for config in [Config::racing(root), Config::double_loss(root)] {
        let report = passing(&config);
        assert_eq!(replay(&config, &report.recording()), Ok(report.clone()));
        let mut short = report.recording();
        short.tape.truncate(short.tape.len() - 1);
        let refused = replay(&config, &short);
        assert!(matches!(refused, Err(Stopped::Choice(_))), "{refused:?}");
    }
}

/// Each new required outcome and witness of a repair scenario fails or reads `Unrun` by its own rule when its
/// report is altered, and the unaltered report passes: a volume record above three live attaches, a takeover after
/// a standby-only loss, a fresh host designated without its prober quorum, whose `Unrun` the settle verdict's
/// failure gives way to, and the missing witnesses of the double loss and the two-reconciler case.
/// `Unrun(PROBER_PREMISE)` replaces only the settle verdict's `UNSETTLED` failure: an `UNBACKED` or `STALE_BLOCKER`
/// failure of that verdict keeps the credit, because a missing quorum accounts only for `UNSETTLED`. A blocked
/// takeover causes no failure of the scenario's outcomes either, so each of them fails a report with a failed
/// premise by its own rule: an unmodeled wait exit, a displaced rerun, a second volume, a receipt's unprovided
/// volume, a wave check, a create before the hold's release, a stranded volume, a write into a stopped zone and a
/// boundary's transient count.
#[test]
fn each_repair_outcome_fails_by_its_rule_and_the_unaltered_run_passes() {
    let double = passing(&Config::double_loss(1));
    assert_eq!(hosts::expected(&double), Verdict::Pass);
    let rule = |report: &Report, edit: fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        hosts::expected(&report)
    };
    let over = "a volume record holds more live attaches than MAX_ATTACHED";
    let four = rule(&double, |report| report.evidence.attached[0].1 = 4);
    assert_eq!(four.rule(), Some(over));
    let early = "an attach request preceded its attach record or a detach preceded its pair's drop";
    let unrecorded = rule(&double, |report| {
        report.recon.unordered = 1;
        report.recon.breaks = vec!["attach of i-1 to vol-1 before its entry".into()];
    });
    assert_eq!(unrecorded.rule(), Some(early));
    let create = "create of a-token before its issue write";
    let unissued = rule(&double, |report| {
        report.recon.unordered = 1;
        report.recon.breaks = vec!["create of a-token before its issue write".into()];
    });
    assert_eq!(
        unissued,
        Verdict::Fail(hosts::UNISSUED_CREATE, create.into())
    );
    let again = "a reconciler's census write committed the census it found";
    let rewritten = rule(&double, |report| report.recon.rewrites = 1);
    assert_eq!(rewritten.rule(), Some(again));
    let premise = Verdict::Unrun("premise prober-quorum missing");
    assert_eq!(
        rule(&double, |report| report.recon.premise_failed = true),
        premise
    );
    // `WAIT_UNMODELED` and `RERUN_DISPLACED` each fail the run ahead of the prober-premise `Unrun`.
    let unmodeled = rule(&double, |report| {
        report.recon.premise_failed = true;
        report.shards[0]
            .unmodeled_waits
            .push("Idle Rerun(Takeover)".into());
    });
    assert_eq!(unmodeled.rule(), Some(hosts::WAIT_UNMODELED));
    let displaced = rule(&double, |report| {
        report.recon.premise_failed = true;
        report.hosts.rerun_displaced = 1;
    });
    assert_eq!(displaced.rule(), Some(hosts::RERUN_DISPLACED));
    // So does each outcome below the health rule: the edit alone fails its rule, and beside a failed premise the
    // same rule fails. Each case that reads the premise's `Unrun` in place of its rule is listed.
    type Edit = fn(&mut Report);
    let outranking: [(&str, Edit); 6] = [
        (hosts::SECOND_VOLUME, |report| {
            report.volumes.made = report.volumes.lost.len() + 1;
        }),
        (oracles::WAVE_UNRESTARTED, |report| {
            report.waves.unrestarted.push((1, 1, 1, 1));
        }),
        (hosts::CREATE_BEFORE_RELEASE, |report| {
            report.volumes.calls_at_release = Some(1);
        }),
        (hosts::STRANDED, |report| {
            let volume = report.shards[0].placement.volume;
            report.volumes.stranded.push(volume);
        }),
        (hosts::DOWN_ZONE_WRITE, |report| {
            report.zones.down_writes = 1
        }),
        (oracles::CYCLE_TRANSIENT, |report| {
            report.cycles.samples.push(super::cycles::Boundary {
                round: 0,
                shard: 1,
                transients: Some([1, 0, 0, 0, 0, 0]),
                tables: crate::net::observe::Tables::Conserved,
            });
        }),
    ];
    let beside_premise = |report: &Report, edit: Edit| {
        let mut report = report.clone();
        edit(&mut report);
        report.recon.premise_failed = true;
        hosts::expected(&report)
    };
    let mut masked = Vec::new();
    for (outranks, edit) in outranking {
        assert_eq!(rule(&double, edit).rule(), Some(outranks));
        let judged = beside_premise(&double, edit);
        if judged.rule() != Some(outranks) {
            masked.push((outranks, judged));
        }
    }
    // A receipt's volume the provider did not make, on the correlated loss, whose run holds a created receipt.
    let correlated = passing(&Config::correlated(1));
    let unprovided: Edit = |report| report.volumes.provided.clear();
    assert_eq!(
        rule(&correlated, unprovided).rule(),
        Some(hosts::UNPROVIDED)
    );
    let judged = beside_premise(&correlated, unprovided);
    if judged.rule() != Some(hosts::UNPROVIDED) {
        masked.push((hosts::UNPROVIDED, judged));
    }
    assert_eq!(masked, []);
    let mut quorumless = double.clone();
    quorumless.recon.premise_failed = true;
    quorumless.verdicts.settles = Verdict::Fail(oracles::UNSETTLED, "shard 1".into());
    assert_eq!(quorumless.credit(), premise);
    for rule in [oracles::UNBACKED, oracles::STALE_BLOCKER] {
        let mut unsound = quorumless.clone();
        unsound.verdicts.settles = Verdict::Fail(rule, "shard 1".into());
        assert_eq!(unsound.credit().rule(), Some(rule));
    }
    quorumless.verdicts.one_owner = Verdict::Fail(oracles::TWO_OWNERS, "shard 1".into());
    assert_eq!(quorumless.credit().rule(), Some(oracles::TWO_OWNERS));

    let standby = passing(&Config::standby_loss(1));
    let survived = "a shard whose owner survived was taken over";
    let taken_over = |report: &mut Report| {
        let attempt = super::hosts::Attempt {
            shard: 3,
            host: H5,
            refused: None,
            commands: Vec::new(),
            round: 0,
            firings: 0,
            consumed: None,
        };
        report.hosts.takeovers.push(attempt);
    };
    assert_eq!(rule(&standby, taken_over).rule(), Some(survived));

    let racing = passing(&Config::racing(1));
    let contended = Verdict::Unrun("witness second-reconciler-after-loss missing");
    assert_eq!(
        rule(&racing, |report| report.recon.contended = 0),
        contended
    );
    let conflicted = |report: &mut Report| {
        for (_, _, refused) in &mut report.recon.refusals {
            if let Refused::Discarded(step, _) = refused {
                *refused = Refused::Step(*step, StepVerdict::Wait(Reason::Unknown));
            }
        }
    };
    let stale = Verdict::Unrun("witness stale-designation-refused missing");
    assert_eq!(
        rule(&racing, conflicted),
        stale,
        "a designation that waits on an unknown write is no stale-tenure refusal"
    );
}

/// Of the dependency-fault judgments, the prober premise's `Unrun` replaces the unrecovered shard and a judgment
/// that reads `Unrun`, and no other failure: a blocked takeover leaves its shard unserved, and it sends no request
/// and closes no window. On the store outage's run, a shard that ends unserved with no blocker fails `UNRECOVERED`,
/// a judged tick whose plan holds a replacement step reads `Unrun(UNTABLED)`, and a window with no closing counts
/// fails `UNCOUNTED`. Beside a failed premise the first two read `Unrun(PROBER_PREMISE)` and the third still fails
/// `UNCOUNTED`.
#[test]
fn the_prober_premise_replaces_an_unrecovered_shard_and_no_other_dependency_fault_failure() {
    use super::degraded::Kind;
    use super::faults::Close;
    let store = passing(&Config::store_outage(1));
    assert_eq!(hosts::expected(&store), Verdict::Pass);
    type Edit = fn(&mut Report);
    let judged = |edit: Edit, premise_failed: bool| {
        let mut report = store.clone();
        edit(&mut report);
        report.recon.premise_failed = premise_failed;
        hosts::expected(&report)
    };
    let premise = Verdict::Unrun(hosts::PROBER_PREMISE);
    let unserved: Edit = |report| {
        let settled = &mut report.evidence.settled[0];
        (settled.served, settled.blocker) = (false, None);
    };
    assert_eq!(judged(unserved, false).rule(), Some(oracles::UNRECOVERED));
    assert_eq!(judged(unserved, true), premise);
    let untabled: Edit = |report| {
        let window = &report.degraded.windows[0];
        let outage = window.fired..window.healed().expect("the heal");
        let mut ticks = report.degraded.ticks.iter_mut();
        let tick = ticks.find(|tick| outage.contains(&tick.round));
        let tick = tick.expect("a tick inside the outage");
        tick.steps.push((Kind::Replace, tick.shards[0]));
    };
    assert_eq!(judged(untabled, false), Verdict::Unrun(oracles::UNTABLED));
    assert_eq!(judged(untabled, true), premise);
    let uncounted: Edit = |report| report.degraded.windows[0].close = Close::Open;
    assert_eq!(judged(uncounted, false).rule(), Some(oracles::UNCOUNTED));
    assert_eq!(judged(uncounted, true).rule(), Some(oracles::UNCOUNTED));
    // The unrecovered shard gives way alone. The judgment reads the shards that end unserved in their order and stops
    // at the first failure, so an unrecovered shard stands ahead of a later shard whose blocker's fault is no longer
    // in force. Beside a failed premise that later shard's `UNEXCUSED` fails the run, and two unrecovered shards
    // read the premise. With no failed premise the report reads the first shard's `UNRECOVERED`.
    let lapsed: Edit = |report| {
        let settled = &mut report.evidence.settled;
        (settled[0].served, settled[0].blocker) = (false, None);
        (settled[1].served, settled[1].blocker) = (false, Some(Blocker::VolumeImpaired));
    };
    let later = store.evidence.settled[1].shard.get();
    let unexcused = Verdict::Fail(oracles::UNEXCUSED, format!("shard {later} VolumeImpaired"));
    assert_eq!(judged(lapsed, false).rule(), Some(oracles::UNRECOVERED));
    assert_eq!(judged(lapsed, true), unexcused);
    let both: Edit = |report| {
        for settled in &mut report.evidence.settled[..2] {
            (settled.served, settled.blocker) = (false, None);
        }
    };
    assert_eq!(judged(both, false).rule(), Some(oracles::UNRECOVERED));
    assert_eq!(judged(both, true), premise);
    // A judgment that reads `Unrun` stands ahead of the shards that end unserved, with or without a failed premise:
    // the lapsed blocker behind it is not read, and the premise replaces that `Unrun`.
    let mut behind = store.clone();
    untabled(&mut behind);
    lapsed(&mut behind);
    assert_eq!(hosts::expected(&behind), Verdict::Unrun(oracles::UNTABLED));
    behind.recon.premise_failed = true;
    assert_eq!(hosts::expected(&behind), premise);
}

/// Preflight: a shape the scenario cannot run is refused before any draw, by its tenure budget, its zone count, its
/// reconciler count or its layout, and an episode the profile refuses is refused before any draw too.
#[test]
fn a_repair_shape_the_scenario_cannot_run_is_refused_before_any_draw() {
    use super::bounds::Refused;
    use super::hosts::Scenario;
    let refused = |config: Config| play(&config, || panic!("a draw preceded the refusal"));
    let mut two_zones = Config::settle(1);
    two_zones.shape = Config::dense(1).shape;
    assert_eq!(refused(two_zones), Err(Stopped::Shape(Refused::Zones(2))));
    let one = Config::repair(1, Scenario::Racing);
    assert_eq!(refused(one), Err(Stopped::Shape(Refused::Reconcilers(1))));
    for cell in CrashCell::all() {
        let mut two = Config::crash(1, cell);
        two.shape.reconcilers = 2;
        let refusal = Err(Stopped::Shape(Refused::Reconcilers(2)));
        assert_eq!(refused(two), refusal, "{}", cell.name());
    }
    for cell in super::volumes::ReplaceCell::all() {
        let mut two = Config::replace(1, cell);
        two.shape.reconcilers = 2;
        let refusal = Err(Stopped::Shape(Refused::Reconcilers(2)));
        assert_eq!(refused(two), refusal, "{}", cell.name());
    }
    let tiny = Config {
        scenario: Scenario::CensusFull,
        ..Config::tiny(1)
    };
    assert_eq!(
        refused(tiny),
        Err(Stopped::Shape(Refused::Placing(Placing::Tiny)))
    );
    let mut wide = Config::settle(1);
    wide.shape = Shape {
        placing: Placing::Drawn,
        partitions: 4,
        hosts: 16,
        shards: 32,
        cap: 32,
        ..wide.shape
    };
    assert_eq!(refused(wide), Err(Stopped::Shape(Refused::Tenures(160))));
    let mut crowded = Config::settle(1);
    crowded.shape = Shape {
        placing: Placing::Drawn,
        partitions: 4,
        hosts: 13,
        shards: 13,
        cap: 13,
        ..crowded.shape
    };
    assert_eq!(
        refused(crowded),
        Err(Stopped::Shape(Refused::Hosts(13))),
        "a zone of 13 hosts exceeds the 12 placements a host's detector accepts"
    );
    let legal = Config::foreign(1).arm_legal();
    let inadmissible = refused(legal);
    assert!(
        matches!(inadmissible, Err(Stopped::Inadmissible(_))),
        "{inadmissible:?}"
    );
}

/// A boot census under a cap of five cannot list s5's named standby. The loop plans nothing for a shard whose record
/// names a live standby, so s5 carries no blocker, F4 reads no reservation and no coverage, and F5 reads s5
/// unsettled.
#[test]
fn a_named_standby_the_boot_census_cannot_list_leaves_its_shard_uncovered_and_unsettled() {
    let mut config = Config::settle(1);
    config.shape.cap = 5;
    let report = run(&config).expect("a run that ends");
    assert_eq!(report.evidence.censuses, [5]);
    assert_eq!(blocked(&report, 6), None);
    assert!(report.recon.covered.is_empty() && report.recon.booted.contains(&1));
    assert_eq!(
        report.verdicts.census,
        Some(Verdict::Unrun(oracles::NO_RESERVATION)),
        "the loop reserves nothing for a shard whose record names a live standby"
    );
    assert_eq!(report.verdicts.settles.rule(), Some(oracles::UNSETTLED));
}

/// A forced decision records its index, and a replay that forces another index over the same candidates is refused
/// before the decision applies.
#[test]
fn a_replayed_forced_decision_holds_the_recorded_index() {
    use super::draws::{self, Draws, Tag};
    let mut recorded = Draws::record(1);
    let values = [0, 1];
    assert_eq!(
        recorded.forced(draws::RECONCILER, Tag::Actor, &values, 1),
        Ok(1)
    );
    let tape = recorded.finish().expect("a finished tape");
    let mut same = Draws::replay(tape.clone());
    assert_eq!(
        same.forced(draws::RECONCILER, Tag::Actor, &values, 1),
        Ok(1)
    );
    let mut other = Draws::replay(tape);
    let refused = other.forced(draws::RECONCILER, Tag::Actor, &values, 0);
    assert_eq!(refused.map_err(|refusal| refusal.applied), Err(0));
}

/// The scheduled roots of the repair, host, dependency-fault and successive-owner scenarios; the case runs them in
/// the order of its `checks` table. Root 2 of the thirteen repair and host scenario tests whose fast-tier case runs root 1 (the nine above,
/// three in `host_tests` and one in `tests`); the census and settle controls and the dropped standby need's control
/// on roots 1 and 2; the census and settle siblings with the stranded-s5 control on roots 1 and 2; on root 1 the live
/// planted controls whose fast tests judge altered reports (the retired park's unpublished status, the three handoff
/// controls, the untouched-shard controls, the `WholeShare` controls of the reconciler runs, and the host loss's
/// retention, host-share and twin-start controls); the pinned runs of root 2; on root 1 the committed sibling of the
/// takeover whose swap reply is unknown; the planned handoff and its ended-target form on root 2; on root 1 the
/// unplanted siblings of three fast tests (the `EmitOnce` and role-read controls, and the actor decision's equal
/// replay with its sibling) and the Held status in a host scenario, a whole test with no planted control; on root 1
/// the live `UnrefusedHold` control of the restart that succeeds with a kept command, under which the fleet keeps no
/// hold and the run stalls at the settle; and the two declared-hold cases with their controls on root 1.
/// The reconciler's and the control plane's dependency faults:
/// root 2 of the control-plane outage, of the reconciler's store outage and of its store latency, whose fast-tier
/// cases run root 1, the control of a call sent during the control-plane outage on root 1, and the stuck enrollment
/// whose attach the loop ends and detaches, with its controls, on root 1. The serving phase under a store outage,
/// latency and unknown replies of the serving duties on root 2, with the hit-read controls of latency and unknown
/// replies and the plants past the last cell on root 1. The restart cells on root 2 (outage, latency, the unknown
/// bump that committed, the kill arms) and the unknown bump that did not commit on roots 1 and 2; the reconciler's
/// store outage and the control-plane outage that never heal, and the restart controls with the takeover cells'
/// latency and unhealed controls (restart-controls), on root 1. The takeover cells
/// on root 2 (outage, latency, the unknown swap that committed) and the unknown swap that did not commit on roots 1
/// and 2; the live planted controls of the restart and the takeover cells on root 1. The five successive-owner cells
/// on root 2 with their live planted controls on root 1, the deposed-stale-view cell on roots 1 and 2 with its
/// DroppedFence control on root 1, the live controls of the rerun and retake rules on root 1, and the restart whose
/// step-1 record read fails after its role read passed on roots 1 and 2 with its DroppedRerun control on root 1.
/// Then, on root 1, the four store-result cells of the serving duties the fast tier leaves out; on root 2, every
/// store-result cell and both regressed reads; and on root 1 the 25 enrollment crash cells the fast tier leaves out.
/// Each check and each cell that passes prints one line, and the last line counts the checks and the cells.
#[test]
#[ignore = "repair, host, dependency-fault and successive-owner scenarios and their controls on their scheduled roots and the enrollment crash cells of the scheduled tier; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn the_repair_and_host_scenarios_pass_on_their_scheduled_roots() {
    use super::host_tests;
    use super::hosts::Unknown;
    /// A scenario's name, the root it runs on and the check that runs it on a root.
    type Check = (&'static str, u64, fn(u64));
    let checks: [Check; 79] = [
        (
            "settle",
            2,
            the_boot_survey_lists_every_named_standby_and_the_fleet_settles_with_six_census_entries_on,
        ),
        (
            "reenroll",
            2,
            after_a_host_loss_the_reconciler_reenrolls_four_standbys_and_every_shard_settles_on,
        ),
        (
            "standby-loss",
            2,
            a_lost_standby_host_moves_its_slots_to_running_hosts_with_no_takeover_on,
        ),
        (
            "double-loss",
            2,
            after_owner_and_standby_loss_fresh_hosts_take_the_retained_volumes_over_warm_on,
        ),
        (
            "partition-repair",
            2,
            a_lost_partition_takes_five_designations_above_the_threshold_and_names_self_suspicion_at_it_on,
        ),
        (
            "census-full",
            2,
            a_full_census_refuses_s5_both_needs_and_admits_it_on_a_released_entry_to_recover_warm_on,
        ),
        (
            "attach-cap",
            2,
            a_volume_at_three_attaches_redesignates_its_surviving_attached_host_or_closes_on,
        ),
        (
            "foreign",
            2,
            a_foreign_registrant_raises_retirement_requested_with_no_flip_and_no_create_on,
        ),
        (
            "racing",
            2,
            two_reconcilers_over_one_census_converge_on_one_designation_per_need_on,
        ),
        (
            "partition-loss",
            2,
            host_tests::a_lost_partition_takes_over_above_the_threshold_and_suspects_itself_at_it_on,
        ),
        (
            "false-suspicion",
            2,
            host_tests::a_false_suspicion_is_vetoed_and_its_isolated_sibling_nominates_on,
        ),
        (
            "deposed-owner",
            2,
            host_tests::a_paused_or_isolated_owner_withdraws_each_deposed_tenure_on,
        ),
        (
            "dense",
            2,
            super::tests::hosts_that_own_several_shards_in_two_zones_restart_them_warm_on,
        ),
        ("census-and-settle-controls", 1, census_and_settle_controls_on),
        ("census-and-settle-controls", 2, census_and_settle_controls_on),
        ("census-and-settle-siblings", 1, census_and_settle_siblings_on),
        ("census-and-settle-siblings", 2, census_and_settle_siblings_on),
        ("standby-need-dropped", 1, standby_need_dropped_on),
        ("standby-need-dropped", 2, standby_need_dropped_on),
        ("retired-park-unpublished", 1, retired_park_unpublished_on),
        ("pinned", 2, super::tests::pinned_runs_repeat_their_digests),
        ("takeover-unknown-committed", 1, |_| {
            host_tests::a_takeover_whose_swap_reply_is_unknown_recovers_on(true)
        }),
        (
            "plane-outage",
            2,
            super::degraded_tests::a_control_plane_outage_over_a_host_loss_takes_over_by_enrolled_standbys_and_repairs_after_the_heal_on,
        ),
        (
            "store-outage",
            2,
            super::degraded_tests::a_reconciler_store_outage_names_store_unavailable_and_repairs_after_the_heal_on,
        ),
        (
            "store-latency",
            2,
            super::degraded_tests::reconciler_store_latency_defers_its_ticks_and_the_repair_completes_later_on,
        ),
        ("plane-call-control", 1, |root| {
            let rule = "a zone loop planned or sent an attach, detach or create during its control-plane outage";
            super::degraded_tests::a_call_sent_during_a_control_plane_outage_fails_the_plane_attempt_rule_on(root, rule)
        }),
        ("stuck-enroll-detach", 1, |root| {
            let rule = "a host inside its store outage sent a request that passed its reach or more than one request a tick of its enrollment wait, or the loop designated it standby of the shard its attach waits for";
            super::degraded_tests::a_store_outage_of_an_attached_host_holds_its_enrollment_and_the_loop_detaches_its_instance_on(root, rule)
        }),
        (
            "serving-outage",
            2,
            super::serving_tests::serving_outage_on,
        ),
        (
            "serving-latency",
            2,
            super::serving_tests::serving_latency_on,
        ),
        (
            "serving-unknown",
            2,
            super::serving_tests::serving_unknown_on,
        ),
        (
            "serving-hit-read-controls",
            1,
            super::serving_tests::hit_read_controls_on,
        ),
        (
            "serving-plant-index",
            1,
            super::serving_tests::plants_past_the_last_cell_plant_nothing_on,
        ),
        (
            "restart-outage",
            2,
            super::restarting_tests::restart_outage_on,
        ),
        (
            "restart-latency",
            2,
            super::restarting_tests::restart_latency_on,
        ),
        ("restart-unknown-committed", 2, |root| {
            super::restarting_tests::restart_unknown_on(root, true)
        }),
        ("restart-unknown-lost", 1, |root| {
            super::restarting_tests::restart_unknown_on(root, false)
        }),
        ("restart-unknown-lost", 2, |root| {
            super::restarting_tests::restart_unknown_on(root, false)
        }),
        ("restart-kill", 2, super::restarting_tests::kill_cells_on),
        ("store-outage-unhealed", 1, |root| {
            let during = "a faulted reconciler sent more than one request of a record per intended operation during its fault";
            let unrecovered = "a shard did not serve with an enrolled standby when a dependency-fault run ended";
            super::degraded_tests::a_store_outage_that_never_heals_is_bounded_to_the_end_of_the_run_on(root, (during, unrecovered))
        }),
        (
            "plane-outage-unhealed",
            1,
            super::degraded_tests::a_control_plane_outage_that_never_heals_fails_the_recovery_judgment_and_is_judged_to_the_end_of_the_run_on,
        ),
        (
            "restart-controls",
            1,
            super::restarting_tests::scheduled_controls_on,
        ),
        (
            "takeover-outage",
            2,
            super::restarting_tests::takeover_outage_on,
        ),
        (
            "takeover-latency",
            2,
            super::restarting_tests::takeover_latency_on,
        ),
        ("takeover-cas-unknown-committed", 2, |root| {
            super::restarting_tests::takeover_unknown_on(root, true)
        }),
        ("takeover-cas-unknown-lost", 1, |root| {
            super::restarting_tests::takeover_unknown_on(root, false)
        }),
        ("takeover-cas-unknown-lost", 2, |root| {
            super::restarting_tests::takeover_unknown_on(root, false)
        }),
        (
            "restart-planted-controls",
            1,
            super::restarting_tests::restart_planted_controls_on,
        ),
        (
            "takeover-planted-controls",
            1,
            super::restarting_tests::takeover_planted_controls_on,
        ),
        ("handoff", 2, |root| {
            let _ = super::handoff_tests::an_admitted_transfer_s_target_reads_its_role_and_serves_through_its_lineage_arm_on(root);
        }),
        (
            "handoff-ended",
            2,
            super::handoff_tests::a_transfer_to_an_ended_target_parks_it_and_the_designated_host_takes_the_shard_over_warm_on,
        ),
        (
            "handoff-target-unwaited",
            1,
            super::handoff_tests::target_unwaited_on,
        ),
        ("handoff-unscaled-grace", 1, super::handoff_tests::unscaled_grace_on),
        (
            "handoff-parked-withdraws",
            1,
            super::handoff_tests::parked_withdraws_on,
        ),
        ("untouched-controls", 1, host_tests::untouched_controls_on),
        ("whole-share", 1, whole_share_on),
        (
            "host-loss-retention-controls",
            1,
            host_tests::host_loss_retention_controls_on,
        ),
        ("host-share-controls", 1, host_tests::host_share_controls_on),
        (
            "emit-once-sibling",
            1,
            host_tests::an_agent_that_resends_a_kept_nomination_takes_the_retaken_shard_within_the_horizon_on,
        ),
        (
            "role-read-sibling",
            1,
            host_tests::a_restart_after_a_crash_and_return_activates_from_its_own_bump_on,
        ),
        (
            "held-status",
            1,
            host_tests::a_held_restart_publishes_its_held_status_in_a_host_scenario_on,
        ),
        (
            "held-unrefused-control",
            1,
            host_tests::an_unrefused_hold_the_fleet_drops_stalls_the_settle_on,
        ),
        ("actor-replay-siblings", 1, host_tests::actor_replay_siblings_on),
        (
            "declared-two-held",
            1,
            host_tests::two_held_hosts_and_a_silent_one_at_a_threshold_of_three_nominate_the_silent_one_on,
        ),
        ("declared-two-held-control", 1, |root| {
            let rule = "two standing declarations and a silent host put the observers in self-suspicion";
            host_tests::the_two_held_case_fails_when_declarations_count_on(root, rule)
        }),
        (
            "declared-three",
            1,
            host_tests::three_declaring_hosts_nominate_none_on_declared_evidence_on,
        ),
        ("declared-three-control", 1, |root| {
            let rule = "a detector nominated while three declarations stood";
            host_tests::the_three_declarations_case_fails_without_the_brake_on(root, rule)
        }),
        (
            "isolated-old-owner",
            2,
            super::successive_tests::isolated_on,
        ),
        (
            "old-host-returns",
            2,
            super::successive_tests::returning_on,
        ),
        ("successor-stopped-before-preempt", 2, |root| {
            super::successive_tests::stopped_on(root, false)
        }),
        ("successor-stopped-after-preempt", 2, |root| {
            super::successive_tests::stopped_on(root, true)
        }),
        (
            "third-host-recovery",
            2,
            super::successive_tests::third_host_on,
        ),
        (
            "deposed-stale-view",
            1,
            super::successive_tests::stale_view_on,
        ),
        (
            "deposed-stale-view",
            2,
            super::successive_tests::stale_view_on,
        ),
        ("deposed-fence-control", 1, |root| {
            let rule = "a deposed tenure published a FILL or acknowledged an INVALIDATE after its successor's preempt";
            assert_eq!(super::oracles::SUCCESSIVE_DEPOSED_ACK, rule);
            super::successive_tests::dropped_fence_on(root)
        }),
        ("successive-controls", 1, |root| {
            let rule = "two competing writes of a shard record won: its owner changed at a version whose attempt is not above the version before it, a version's attempt is below the version before it, or a shard has other than one record history";
            assert_eq!(super::oracles::SUCCESSIVE_TWO_WINNERS, rule);
            let fenced = "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
            assert_eq!(crate::oracle::ownership::O1, fenced);
            super::successive_tests::successive_controls_on(root)
        }),
        ("rerun-and-retake-controls", 1, |root| {
            let rerun = "an incarnation of a restart cell's restarting process for its shard ran as a takeover; or the cell's host returned other than once, at or before its first incarnation, and once more after it where the cell's script returns the host twice; or an incarnation after the first ran other than one round after one a failed record read ended, and other than on that second return; or the host returned after an incarnation a failed record read ended and at or before the next one; or the fleet counted other than one rerun for each incarnation that followed a failed record read; or the last incarnation was one such a read ended in a cell whose store window healed, or in a cell with no store window, other than one of the lost-write cell that ran in the round of the host loop's last check for a due rerun";
            assert_eq!(super::oracles::RESTART_RERUN, rerun);
            let retake = "in the takeover cell whose compare-and-swap did not commit, the shard logged no takeover refused with its reply unknown, or that takeover left the record's attempt count other than it read it or returned a target; or after it and the successor's standby wait, the successor's next takeover did not take the shard over from the predecessor's record and serve, or ran no later than that wait, the first reply to its read of the shard's record was other than the last version of that record at the attempt count it read or that version named another standby than its host or another generation than the target it returned, the target it returned named another tenure or host than the one it served, the shard's activations after its boot tenure were other than that takeover's tenure on its host, or the shard's takeover attempts with their commands were other than the refused one and that takeover, or its incarnations over every host and process of the log were other than the refused takeover, that wait and that takeover; or from that wait's round to before that takeover's round, that host's agent addressed it no nomination witness for the shard that names the target of the record that takeover read, or that agent addressed it none that names that target before the refused takeover's round, or the rows of the witnesses the agents addressed numbered other than the hosts' count of them";
            assert_eq!(super::oracles::TAKEOVER_RETAKEN, retake);
            super::restarting_tests::rerun_and_retake_controls_on(root)
        }),
        (
            "restart-record-read-fails",
            1,
            super::restarting_tests::restart_record_read_fails_on,
        ),
        (
            "restart-record-read-fails",
            2,
            super::restarting_tests::restart_record_read_fails_on,
        ),
        (
            "record-read-control",
            1,
            super::restarting_tests::record_read_control_on,
        ),
    ];
    for (name, root, check) in checks {
        check(root);
        println!("fleet: scheduled repair-and-host {name} root {root}: pass");
    }
    // The store-result cells the fast tier leaves out, each printed under the name of the cell it ran.
    let unknown: Vec<Unknown> = (Unknown::all().into_iter())
        .filter(|cell| !host_tests::FAST_UNKNOWN.contains(cell))
        .collect();
    for &cell in &unknown {
        host_tests::store_unknown_cell_retries_in_place(1, cell);
        println!(
            "fleet: scheduled repair-and-host {} root 1: pass",
            cell.name()
        );
    }
    // Every store-result cell and both regressed reads on their second root.
    let second = Unknown::all();
    for &cell in &second {
        host_tests::store_unknown_cell_retries_in_place(2, cell);
        println!(
            "fleet: scheduled repair-and-host {} root 2: pass",
            cell.name()
        );
    }
    host_tests::a_regressed_read_withdraws_the_tenure_and_the_hosts_report_carries_the_regression_alarm_on(2);
    println!("fleet: scheduled repair-and-host regressed-reads root 2: pass");
    let cells: Vec<String> = (CrashCell::all().into_iter())
        .filter(|cell| !fast_cell(cell))
        .map(crash_cell_converges)
        .collect();
    for name in &cells {
        println!("fleet: scheduled repair-and-host {name} root 1: pass");
    }
    println!(
        "fleet: scheduled repair-and-host: {} checks and {} crash cells passed",
        checks.len() + unknown.len() + second.len() + 1,
        cells.len()
    );
}

/// The scheduled row's `repair-and-host <cell> root 1` members are exactly the enrollment crash cells the fast tier
/// leaves out, by the names the scheduled case prints.
#[test]
fn the_scheduled_row_lists_each_enrollment_crash_cell_the_fast_tier_leaves_out() {
    let members = super::tests::inventory_members("search-nightly", "fleet-scheduled-roots");
    let mut listed: Vec<&str> = (members.iter())
        .map(String::as_str)
        .filter(|member| {
            let cell = ["repair-and-host enroll-", "repair-and-host fresh-"];
            cell.iter().any(|kind| member.starts_with(kind)) && member.ends_with(" root 1")
        })
        .collect();
    let mut scheduled: Vec<String> = (CrashCell::all().into_iter())
        .filter(|cell| !fast_cell(cell))
        .map(|cell| format!("repair-and-host {} root 1", cell.name()))
        .collect();
    listed.sort_unstable();
    scheduled.sort_unstable();
    assert_eq!(listed, scheduled);
    let fast = CrashCell::all().into_iter().filter(fast_cell);
    let endings: BTreeSet<u8> = fast.clone().map(|cell| cell.ending as u8).collect();
    let layouts: BTreeSet<bool> = fast.map(|cell| cell.fresh).collect();
    assert_eq!((endings.len(), layouts.len()), (3, 2));
}

/// F6 in a reconciler scenario divides each recovery share over the shape's static roles bound and compares it with
/// each host's round-sampled peak of roles: the re-enrollment run passes, and its evidence altered to a share built over one
/// owner on the standby that takes s0 and s1 over, and the double loss's altered so on the fresh host its reconciler
/// designated and that took its shard over, fail by the roles rule. The scheduled case runs the live `WholeShare` controls ([`whole_share_on`]) on root 1.
#[test]
fn a_reconciler_run_judges_the_host_share_over_the_roles_bound_and_the_peak_roles() {
    let roles = "a host's roles exceed the owners its recovery share divides over";
    let report = passing(&Config::reenroll(1));
    assert_eq!(report.verdicts.within_share, Verdict::Pass);
    let whole = |report: &Report, at: usize| {
        let shard = &report.shards[at];
        let recovered = shard.recoveries.last();
        let host = recovered.expect("a recovery of the shard").host;
        let took = (shard.placement.shard.get(), host.get());
        assert!(taken(report).contains(&took), "no takeover {took:?}");
        let mut evidence = report.evidence.clone();
        assert_eq!(oracles::within_share(&evidence.host_use), Verdict::Pass);
        let used = (evidence.host_use.iter_mut()).find(|used| used.host == host);
        let used = used.expect("the taking host's share");
        used.shares.iter_mut().for_each(|share| share.owners = 1);
        let judged = oracles::within_share(&evidence.host_use);
        let Verdict::Fail(rule, location) = judged else {
            panic!("{judged:?}");
        };
        let named = format!("host {} roles ", host.get());
        assert!(location.starts_with(&named), "{location}");
        rule
    };
    assert_eq!(whole(&report, 0), roles);
    let double = passing(&Config::double_loss(1));
    let fresh = (double.recon.designations.iter())
        .find(|d| d.after_loss && d.repair == Repair::Need(Need::Fresh))
        .expect("a fresh host's designation after the double loss");
    let at = fresh.shard as usize - 1;
    let recovered = double.shards[at]
        .recoveries
        .last()
        .expect("the fresh host's load");
    assert_eq!(
        recovered.host.get(),
        fresh.host,
        "the designated fresh host took its shard over"
    );
    assert_eq!(whole(&double, at), roles);
    // H0 held four roles until its loss and holds none at the end: its roles are the sampled peak, and a share built
    // over three owners fails by the roles rule through that peak alone.
    let mut evidence = double.evidence.clone();
    let used = (evidence.host_use.iter_mut()).find(|used| used.host.get() == H0);
    let used = used.expect("H0's share");
    assert_eq!(used.roles, 4, "H0's sampled peak");
    assert!(!used.shares.is_empty());
    used.shares.iter_mut().for_each(|share| share.owners = 3);
    let judged = oracles::within_share(&evidence.host_use);
    assert_eq!(judged.rule(), Some(roles), "{judged:?}");
}

/// The live `WholeShare` controls on `root`: a share built over one owner fails by the roles rule on H3, the standby
/// that takes s0 and s1 over, and on a fresh host that takes a shard over after a double loss. The plant's index
/// names a host by member index.
fn whole_share_on(root: u64) {
    let whole = planted(Config::reenroll(root), Plant::WholeShare, 3);
    assert_eq!(whole.verdicts.within_share.rule(), Some(oracles::ROLES));
    let fresh = planted(Config::double_loss(root), Plant::WholeShare, 2);
    assert_eq!(fresh.verdicts.within_share.rule(), Some(oracles::ROLES));
}

/// `Reconciler::designate` reads the census after the shard record and writes the shard record on that read's
/// version alone. Inside the census read of loop 0's first designation after H0's loss, a simulated second writer
/// moves that shard's slot to another running host. The designation commits the planned host, so the
/// shard names a standby whose census slot names another host. Under SLOT-HOST the census entry selects the
/// candidate: the loop resumes the slot host's enrollment and designates it over the named standby, so the record
/// and the census name one host, no blocker stands, and F4 and F5 pass. The run does not reach SLOT-HOST's other
/// settled outcome, a slot host that stays refused with no attach request for `attach_stuck_us`, after which the
/// named standby takes the slot back; `failover::zone_loop::tests::slot_host` covers it. The simulated writer's move
/// stands outside the fleet's actors, so the run reads planted from its commit on, and the re-enrollment run, its
/// legal sibling, reads unplanted.
#[test]
fn a_slot_moved_inside_a_designation_designates_the_slot_s_host_over_the_named_standby_and_settles()
{
    let report = run(&Config::slot_moved(1)).expect("a run inside the limits");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert!(report.planted, "the injected move is a plant");
    let sibling = passing(&Config::reenroll(1));
    assert!(!sibling.planted, "the re-enrollment run reads unplanted");
    let (shard, planned, moved) = report.recon.slot_moved.expect("the slot moved");
    assert_ne!(planned, moved);
    assert_eq!(designated(&report, shard), [planned, moved]);
    let record = last_records(&report)[shard as usize - 1];
    assert_eq!(record.standby.map(|host| host.get()), Some(moved));
    let slot = report.evidence.slots[shard as usize - 1].1;
    assert_eq!(slot.map(|host| host.get()), Some(moved));
    assert_eq!(report.verdicts.census, Some(Verdict::Pass));
    assert_eq!(blocked(&report, shard), None);
    assert_eq!(report.verdicts.settles, Verdict::Pass);
}

/// A repairing fleet reads a member's instance from its zone's double: with no double for the member's zone in a
/// fleet that holds a zone double, the read panics, and the member's loss reads from no fallback listing.
#[test]
#[should_panic(expected = "a repairing fleet's zone double")]
fn a_repairing_fleet_with_no_double_for_a_members_zone_reads_no_loss() {
    let config = Config::zone_loss(1);
    let mut draws = super::draws::Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, super::WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    let removed = fleet.topology.members[0].zone;
    fleet.zones.retain(|double| double.zone != removed);
    let zones: Vec<_> = fleet.zones.iter().map(|double| double.zone).collect();
    let unlisted = (fleet.topology.members.iter()).find(|of| !zones.contains(&of.zone));
    let host = unlisted.expect("a member of a zone with no double").host;
    assert!(!zones.is_empty(), "the fleet holds a zone double");
    fleet.lost(host);
}

/// `config`'s started fleet, which holds a zone double, less the double of its first member's zone.
fn less_the_first_members_double(config: &Config) -> Fleet<'_> {
    let mut draws = super::draws::Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, super::WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    let removed = fleet.topology.members[0].zone;
    fleet.zones.retain(|double| double.zone != removed);
    assert!(!fleet.zones.is_empty(), "the fleet holds a zone double");
    assert!(fleet.repairs(), "the fleet runs a loop");
    fleet
}

/// A repairing fleet reads whether a member's instance is listed healthy from its zone's double: with no double for
/// the member's zone in a fleet that holds a zone double, the read panics and reads no unlisted instance.
#[test]
#[should_panic(expected = "a repairing fleet's zone double")]
fn a_repairing_fleet_with_no_double_for_a_members_zone_reads_no_healthy_listing() {
    let config = Config::zone_loss(1);
    let fleet = less_the_first_members_double(&config);
    fleet.listed_healthy(0);
}

/// A repairing fleet reads the loop's requests into a zone at its double's index: with no double for the zone in a
/// fleet that holds a zone double, the read panics and reads no zeros.
#[test]
#[should_panic(expected = "a repairing fleet's zone double")]
fn a_repairing_fleet_with_no_double_for_a_zone_reads_no_zone_requests() {
    let config = Config::zone_loss(1);
    let fleet = less_the_first_members_double(&config);
    fleet.zone_requests_of(fleet.topology.members[0].zone);
}

/// A repairing fleet reads a zone's logged requests from its double: with no double for the zone in a fleet that
/// holds a zone double, the read panics and reads no empty log.
#[test]
#[should_panic(expected = "a repairing fleet's zone double")]
fn a_repairing_fleet_with_no_double_for_a_zone_reads_no_zone_events() {
    let config = Config::zone_loss(1);
    let fleet = less_the_first_members_double(&config);
    fleet.events(fleet.topology.members[0].zone);
}

/// A repairing fleet reads the volumes attached to a member's instance from its zone's double: with no double for the
/// member's zone in a fleet that holds a zone double, the read panics and the headroom takes no unavailable count.
#[test]
#[should_panic(expected = "a repairing fleet's zone double")]
fn a_repairing_fleet_with_no_double_for_a_members_zone_reads_no_unbound_attachment() {
    let config = Config::zone_loss(1);
    let fleet = less_the_first_members_double(&config);
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    fleet.attached_unbound(0, &live);
}

/// A fleet with no zone double, which runs no loop, reads no logged request of a zone and no request into it: the
/// zone outage of a host run reads both beside its provider calls.
#[test]
fn a_fleet_with_no_zone_double_reads_no_zone_event_and_no_zone_request() {
    let config = Config::host_loss(1);
    let mut draws = super::draws::Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, super::WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    assert!(fleet.zones.is_empty(), "a host run holds no zone double");
    let zone = fleet.topology.members[0].zone;
    assert!(fleet.events(zone).is_empty());
    assert_eq!(fleet.zone_requests_of(zone), [0; 3]);
    assert_eq!(fleet.zone_provider_calls(zone), 0);
}

fn standby_step(step: &Step) -> Option<(u32, u64)> {
    match *step {
        Step::Reserve { shard, host, .. }
        | Step::RecordAttach { shard, host, .. }
        | Step::Attach { shard, host, .. }
        | Step::Designate { shard, host, .. } => Some((shard.get(), host.get())),
        _ => None,
    }
}

/// The loop defers s0's standby steps until `ReleaseAttach` marks the deposed owner H0's ended entry gone, and s0's
/// status reads `AttachClosed` in a blocker run whose start round falls in the inclusive range from the `End` of H0's
/// attach to that `ReleaseAttach`. After the gone mark the loop returns H0 to s0 as standby through `Reserve`,
/// `RecordAttach`, `Attach` and `Designate`, in that order.
#[test]
fn a_deposed_owner_that_is_its_shards_one_candidate_is_named_standby_once_its_ended_entry_is_gone()
{
    use super::degraded::Kind;
    let report = run_shared(&Config::deposed_candidate(1)).expect("a run inside the limits");
    let versions = hosts::history_at(&report, 0).expect("s0's record history");
    let (first, last) = (versions[0], *versions.last().expect("a version"));
    let (h0, h1) = (first.owner, first.standby.expect("s0's seeded standby"));
    assert_eq!((h0.get(), h1.get()), (H0, H1));
    assert_eq!((last.owner, last.standby), (h1, Some(h0)));
    let shard = first.shard;
    let outcomes = &report.recon.outcomes;
    let first_at = |from: u64, wanted: Step| {
        let rows = outcomes
            .iter()
            .filter(|row| row.advanced() && row.round >= from);
        rows.filter(|row| row.step == wanted)
            .map(|row| row.round)
            .next()
    };
    let end = first_at(
        0,
        Step::End {
            shard,
            host: h0,
            fenced: true,
        },
    )
    .expect("the loop ends H0's attach");
    let marked = first_at(end, Step::ReleaseAttach { shard, host: h0 }).expect("the fence's mark");
    let gone =
        first_at(marked + 1, Step::ReleaseAttach { shard, host: h0 }).expect("the gone mark");
    assert!(
        end < marked && marked < gone,
        "the fence's End of H0's attach at round {end} opens the hold, the fence's mark at round {marked} lets \
         H1's takeover commit, and the second ReleaseAttach of H0 at round {gone} marks its ended entry gone"
    );
    let of_s0 = |row: &&reconcile::Stepped| {
        standby_step(&row.step).is_some_and(|(of, _)| of == shard.get())
    };
    let held: Vec<&reconcile::Stepped> = (outcomes.iter())
        .filter(of_s0)
        .filter(|row| (end..=gone).contains(&row.round))
        .collect();
    assert_eq!(
        held,
        Vec::<&reconcile::Stepped>::new(),
        "steps of s0's standby from H0's end at round {end} to its gone mark at round {gone}"
    );
    let runs: Vec<(Blocker, u64, Option<u64>)> = (report.recon.runs.iter())
        .filter(|run| run.0 == shard.get())
        .map(|&(_, blocker, from, to)| (blocker, from, to))
        .collect();
    let closed = |&(blocker, from, _): &(Blocker, u64, Option<u64>)| {
        blocker == Blocker::AttachClosed && (end..=gone).contains(&from)
    };
    assert!(runs.iter().any(closed), "{runs:?}");
    let blockers = [Blocker::PerHostCap, Blocker::AttachClosed];
    assert!(runs.iter().all(|run| blockers.contains(&run.0)), "{runs:?}");
    let named: BTreeSet<u64> = (outcomes.iter())
        .filter(of_s0)
        .filter_map(|row| standby_step(&row.step))
        .map(|(_, host)| host)
        .collect();
    assert_eq!(named, BTreeSet::from([H0]));
    let back: Vec<(Kind, u64)> = (outcomes.iter())
        .filter(|row| row.advanced())
        .filter(of_s0)
        .map(|row| (Kind::of(&row.step), row.round))
        .collect();
    let kinds: Vec<Kind> = back.iter().map(|(kind, _)| *kind).collect();
    let order = [
        Kind::Reserve,
        Kind::RecordAttach,
        Kind::Attach,
        Kind::Designate,
    ];
    assert_eq!(kinds, order, "{back:?}");
    assert!(back.iter().all(|&(_, round)| round > gone), "{back:?}");
    let phases: Vec<Reclaim> = (report.recon.reclaims.iter())
        .filter(|&&(of, _, host)| (of, host) == (shard.get(), H0))
        .map(|&(_, phase, _)| phase)
        .collect();
    assert_eq!(phases, [Reclaim::End, Reclaim::Detach, Reclaim::Release]);
    let volume = report.shards[0].placement.volume;
    let records = oracles::versions_of(&report.evidence.volume_histories, volume);
    assert!(
        oracles::attach_ended(records, h0),
        "H0's attach ends in place"
    );
    assert!(
        oracles::ended_pair_dropped(records, h0),
        "H1 drops H0's pair"
    );
    assert!(
        oracles::ended_entry_gone(records, h0),
        "H0's entry turns gone"
    );
    let ended = |record: &VolumeRecord| {
        let kind = crate::failover::records::EventKind::Ended;
        (record.events.iter()).any(|event| event.host == h0 && event.kind == kind)
    };
    let beside = (records.iter()).find(|(_, record)| record.live(h0).is_some() && ended(record));
    assert_eq!(
        beside, None,
        "a version holds a live attach of H0 beside its ended entry"
    );
    let seeded = records[0].1.live(h0).expect("H0's seeded attach");
    let (_, latest) = records.last().expect("a committed version");
    let seq = latest.live(h0).expect("H0's new attach");
    assert!(
        seq > seeded,
        "H0's new attach entry {seq}, its seeded one {seeded}"
    );
    let pair = latest.enrolled(h0).expect("H0's enrolled pair");
    assert_eq!(
        Some(pair.key),
        crate::failover::records::attachment_key(seq)
    );
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    assert_eq!(report.alarms(), Verdict::Pass);
}

fn standby_silent_counts(report: &Report) -> Vec<u64> {
    use crate::failover::report::alarm_tests::Input;
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    let mut counts: Vec<u64> = Vec::new();
    for input in &inputs {
        let Input::Record { source, view, .. } = input else {
            continue;
        };
        let count = view["zones"][0]["blockers"][alarms::CAUSED].as_u64();
        if let Some(count) = count.filter(|_| *source == "status")
            && counts.last() != Some(&count)
        {
            counts.push(count);
        }
    }
    counts
}

fn silent_runs(report: &Report) -> Vec<(u32, u64, Option<u64>)> {
    let silent = (report.recon.runs.iter()).filter(|run| run.1 == Blocker::StandbySilent);
    silent
        .map(|&(shard, _, from, until)| (shard, from, until))
        .collect()
}

/// `MARK_ROUNDS` bounds the delay from the fence's mark of the deposed owner to the standby's takeover.
const MARK_ROUNDS: u64 = 200;

fn retaken(report: &Report) -> Vec<(u32, u64, u64)> {
    // The test treats the last advanced `ReleaseAttach` for the shard and deposed owner at or before takeover as
    // the fence's mark.
    (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .filter_map(|attempt| {
            let owner = attempt.consumed?.nomination.3.owner;
            let mut marks = (report.recon.outcomes.iter()).filter(|row| {
                row.advanced()
                    && row.round <= attempt.round
                    && matches!(row.step, Step::ReleaseAttach { shard, host }
                        if shard.get() == attempt.shard && host == owner)
            });
            Some((attempt.shard, marks.next_back()?.round, attempt.round))
        })
        .collect()
}

#[test]
fn two_hosts_that_stand_for_each_other_and_each_hold_a_shard_take_each_other_s_shard_over_with_no_successor_ahead()
 {
    let report = passing(&Config::held_ring(1));
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.alarms(), Verdict::Pass);
    let [(first, h0), (second, h3)] = hosts::RING;
    let held: Vec<(u64, u32)> = (report.hosts.held.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect();
    assert_eq!(held, [(h0, first), (h3, second)]);
    let moved = |shard: u32| {
        let mut acquired = (report.hosts.takeovers.iter())
            .filter(|attempt| attempt.shard == shard && attempt.refused.is_none());
        let attempt = acquired.next().expect("the shard's takeover");
        (attempt.host, attempt.round)
    };
    for (shard, standby) in [(first, h3), (second, h0)] {
        let (owner, taken) = moved(shard);
        assert!(
            owner == standby && taken <= hosts::RING_ROUNDS,
            "shard {shard}: host {owner} takes the shard over in round {taken}"
        );
        let ahead: Vec<&reconcile::Stepped> = (report.recon.outcomes.iter())
            .filter(|row| row.round < taken)
            .filter(|row| matches!(row.step, Step::Reserve { shard: of, .. } if of.get() == shard))
            .collect();
        assert_eq!(ahead, [] as [&reconcile::Stepped; 0], "shard {shard}");
    }
    let runs = silent_runs(&report);
    let [(2, from, until)] = runs[..] else {
        panic!("the served shard that names H3 alone reads its standby silent: {runs:?}");
    };
    let named = (report.recon.designations.iter())
        .find(|designation| designation.shard == 2)
        .expect("the served shard's successor");
    assert!(
        ![h0, h3].contains(&named.host)
            && from < named.round
            && until == Some(named.round + reconcile::TICK_ROUNDS),
        "shard 2: the blocker stands from round {from} to {until:?}, and host {} is named in round {}",
        named.host,
        named.round
    );
    assert_eq!(standby_silent_counts(&report), [0, 1, 0]);
}

#[test]
fn control_with_no_wait_for_a_takeover_two_holding_hosts_yield_their_roles_and_successors_take_both_shards()
 {
    use crate::failover::zone_loop::UNWAITED;
    UNWAITED.set(true);
    let report = run(&Config::held_ring(1));
    UNWAITED.set(false);
    let report = report.expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.alarms(), Verdict::Pass);
    let [(first, h0), (second, h3)] = hosts::RING;
    let held: Vec<(u64, u32)> = (report.hosts.held.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect();
    assert_eq!(held, [(h0, first), (h3, second)]);
    let runs = silent_runs(&report);
    let named = |shard: u32| {
        let designated = (report.recon.designations.iter())
            .find(|designation| designation.shard == shard)
            .expect("the shard's successor");
        (designated.host, designated.round)
    };
    let yielded: Vec<u32> = runs.iter().map(|&(shard, ..)| shard).collect();
    assert_eq!(yielded, [first, 2, second], "the shards that name H3 or H0");
    for &(shard, from, until) in &runs {
        let (successor, round) = named(shard);
        assert!(
            ![h0, h3].contains(&successor)
                && from < round
                && until == Some(round + reconcile::TICK_ROUNDS),
            "shard {shard}: the blocker stands from round {from} to {until:?}, and host {successor} is named \
             in round {round}"
        );
    }
    let moved = |shard: u32| {
        let mut acquired = (report.hosts.takeovers.iter())
            .filter(|attempt| attempt.shard == shard && attempt.refused.is_none());
        let attempt = acquired.next().expect("the shard's takeover");
        (attempt.host, attempt.round)
    };
    for shard in [first, second] {
        let ((successor, round), (owner, taken)) = (named(shard), moved(shard));
        assert!(
            owner == successor && round < taken && taken <= hosts::RING_ROUNDS,
            "shard {shard}: host {successor} is named in round {round}, and host {owner} takes the shard over \
             in round {taken}"
        );
    }
    let retaken = retaken(&report);
    let mut marked: Vec<u32> = retaken.iter().map(|&(shard, ..)| shard).collect();
    marked.sort_unstable();
    assert!(
        marked == [first, second]
            && (retaken.iter()).all(|&(_, marked, taken)| taken - marked <= MARK_ROUNDS),
        "a standby retries its takeover at the fence's mark and takes the shard within {MARK_ROUNDS} rounds of \
         it, as (shard, mark, takeover): {retaken:?}"
    );
    assert_eq!(standby_silent_counts(&report), [0, 3, 0]);
}

#[test]
fn control_a_successor_s_unnamed_wait_whose_fencer_holds_a_device_ends_fault_and_enrolls_nothing() {
    let [(first, _), (second, _)] = hosts::RING;
    let cell = first as usize - 1;
    let report = run(&Config::held_ring(1).hostile(Plant::WaitDevice, cell as u32));
    let report = report.expect("a run inside the limits");
    assert!(report.planted);
    let unmodeled = &report.shards[cell].unmodeled_waits;
    assert!(
        !unmodeled.is_empty() && (unmodeled.iter()).all(|wait| wait.starts_with("Unnamed Fault(")),
        "{unmodeled:?}"
    );
    let named: Vec<u32> = (report.recon.designations.iter())
        .map(|designation| designation.shard)
        .collect();
    assert!(
        !named.contains(&first) && named.contains(&second),
        "{named:?}"
    );
    let moved: Vec<u32> = (taken(&report).iter()).map(|&(shard, _)| shard).collect();
    assert!(
        !moved.contains(&first) && moved.contains(&second),
        "{moved:?}"
    );
}

#[test]
fn a_successor_whose_wait_runs_ahead_of_its_attachment_enrolls_behind_it_and_takes_its_shard_over()
{
    let [(first, _), (second, _)] = hosts::RING;
    let ahead = owners::Ahead::run(first as usize - 1);
    crate::failover::zone_loop::UNWAITED.set(true);
    let report = run(&Config::held_ring(1));
    crate::failover::zone_loop::UNWAITED.set(false);
    let (enrolled, withheld) = (owners::Ahead::enrolled(), owners::Ahead::withheld());
    drop(ahead);
    let report = report.expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.alarms(), Verdict::Pass);
    let named = (report.recon.designations.iter())
        .find(|designation| designation.shard == first)
        .expect("the shard's successor");
    let successor = named.host;
    let stepped = (withheld.iter())
        .find(|(_, host)| *host == successor)
        .map(|(round, _)| *round);
    let stepped =
        stepped.expect("a view period of the successor while the double listed no attachment");
    let own: Vec<_> = (enrolled.iter())
        .filter(|(_, host, _)| *host == successor)
        .collect();
    let [&(enrolled, _, true)] = own[..] else {
        panic!("host {successor} enrolls once, behind its listed attachment: {own:?}");
    };
    let attach = |outcome: &&reconcile::Stepped| {
        outcome.verdict == StepVerdict::Advance
            && matches!(outcome.step, Step::Attach { shard, host, .. }
                if shard.get() == first && host.get() == successor)
    };
    let requested = report.recon.outcomes.iter().find(attach);
    let requested = requested.expect("the successor's attach request").round;
    assert!(
        stepped < requested && requested <= enrolled && enrolled < named.round,
        "host {successor} waits from round {stepped}, its attach is requested in round {requested}, it enrolls \
         in round {enrolled} and it is named in round {}",
        named.round
    );
    let moved = |shard: u32| {
        let mut acquired = (report.hosts.takeovers.iter())
            .filter(|attempt| attempt.shard == shard && attempt.refused.is_none());
        let attempt = acquired.next().expect("the shard's takeover");
        (attempt.host, attempt.round)
    };
    let (owner, taken) = moved(first);
    assert!(
        owner == successor && named.round < taken && taken <= hosts::RING_ROUNDS,
        "host {owner} takes shard {first} over in round {taken}"
    );
    assert!(moved(second).1 <= hosts::RING_ROUNDS);
}

#[test]
fn a_successor_that_enrolls_with_no_device_reading_is_attached_ahead_of_its_designation_and_takes_its_shard_over()
 {
    let [(first, _), _] = hosts::RING;
    let ahead = owners::Ahead::unread(first as usize - 1);
    crate::failover::zone_loop::UNWAITED.set(true);
    let report = run(&Config::held_ring(1));
    crate::failover::zone_loop::UNWAITED.set(false);
    let enrolled = owners::Ahead::enrolled();
    drop(ahead);
    let report = report.expect("a run inside the limits");
    let named = (report.recon.designations.iter())
        .find(|designation| designation.shard == first)
        .expect("the shard's successor");
    let successor = named.host;
    let own = enrolled.iter().find(|(_, host, _)| *host == successor);
    let Some(&(round, _, false)) = own else {
        panic!(
            "host {successor}'s pair commits while the double lists no attachment: {enrolled:?}"
        );
    };
    let attach = |outcome: &&reconcile::Stepped| {
        outcome.verdict == StepVerdict::Advance
            && matches!(outcome.step, Step::Attach { shard, host, .. }
                if shard.get() == first && host.get() == successor)
    };
    let requested = report.recon.outcomes.iter().find(attach);
    let requested = requested.expect("the successor's attach request").round;
    assert!(
        round < requested && requested < named.round,
        "host {successor} enrolls in round {round} with no attachment listed, its attach is requested in round \
         {requested} and it is named in round {}",
        named.round
    );
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.alarms(), Verdict::Pass);
    let mut acquired = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == first && attempt.refused.is_none());
    let taken = acquired.next().expect("the shard's takeover");
    assert!(
        taken.host == successor && named.round < taken.round && taken.round <= hosts::RING_ROUNDS,
        "host {} takes shard {first} over in round {}",
        taken.host,
        taken.round
    );
}

#[test]
fn a_standby_whose_host_returns_writes_its_shard_record_back_in_its_first_view_period_and_in_no_other()
 {
    let config = Config::restart(1, restarting::Cell::Outage);
    let report = run(&config).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    let mut started = 0;
    for shard in &report.shards {
        for (at, &counts) in shard.waits.iter().enumerate() {
            let bound = match shard.starts.contains(&at) {
                true => (3, 1),
                false => (2, 0),
            };
            let name = shard.placement.shard.get();
            assert!(
                counts.0 <= bound.0 && counts.1 == bound.1,
                "shard {name} period {at}: {counts:?}"
            );
        }
        started += shard.starts.len();
        let counted = oracles::Waits::of(&shard.waits);
        assert_eq!(counted.writes, shard.starts.len() as u64);
    }
    assert!(started > 0, "no standby's host returned in the run");
}

#[test]
fn control_without_the_unhealthy_count_a_holding_standby_keeps_its_role_for_the_shard_its_owner_serves()
 {
    use crate::failover::zone_loop::UNCOUNTED;
    UNCOUNTED.set(true);
    let report = run(&Config::held_ring(1));
    UNCOUNTED.set(false);
    let report = report.expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let [(first, h0), (second, h3)] = hosts::RING;
    let held: Vec<(u64, u32)> = (report.hosts.held.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect();
    assert_eq!(held, [(h0, first), (h3, second)]);
    let moved = taken(&report);
    assert!(
        moved.contains(&(first, h3)) && moved.contains(&(second, h0)),
        "each holding standby takes the other's shard: {moved:?}"
    );
    assert_eq!(silent_runs(&report), []);
    assert_eq!(standby_silent_counts(&report), [0]);
    let named: Vec<u32> = (report.recon.designations.iter())
        .filter(|named| named.round < moved_round(&report, first))
        .map(|named| named.shard)
        .collect();
    assert_eq!(named, [0u32; 0], "shard 2 keeps H3 while H3 holds");
    let missing = "missing [\"standby-silent\"] extra []";
    assert_eq!(
        report.alarms(),
        Verdict::Fail(alarms::ALARM_SET, missing.to_owned())
    );
}

fn moved_round(report: &Report, shard: u32) -> u64 {
    let mut acquired = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == shard && attempt.refused.is_none());
    acquired.next().expect("the shard's takeover").round
}

const STOPPED: u64 = 40;
const TAKEOVER_ROUNDS: u64 = crate::failover::zone_loop::config::FENCE_PERIODS
    * (reconcile::SETTLE_FLOOR_US / super::super::ROUND_US + 1)
    + reconcile::SILENT_PERIODS as u64 * hosts::REPORT_ROUNDS;
const _: () = assert!(TAKEOVER_ROUNDS == 93);

#[test]
fn a_standby_that_nominates_and_stops_inside_its_takeover_s_wait_gets_its_successor_within_the_bound()
 {
    use super::faults::{Action, Episode, Trigger};
    let config = Config::held_ring(1);
    let _guards = guards(&config);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.faults.push(Episode {
        trigger: Trigger::AtTime(STOPPED),
        scope: vec![3],
        action: Action::Crash,
        heal: None,
    });
    let report = fleet.play_script(draws).expect("a run inside the limits");
    let [(first, h0), (_, h3)] = hosts::RING;
    let advanced = |wanted: &dyn Fn(&Step) -> bool| {
        let mut rows = (report.recon.outcomes.iter()).filter(|row| row.advanced());
        rows.find(|row| wanted(&row.step)).map(|row| row.round)
    };
    let ended = advanced(
        &|step| matches!(step, Step::End { shard, host, .. } if shard.get() == first && host.get() == h0),
    );
    assert!(
        ended.is_some_and(|round| round < STOPPED),
        "H3's nomination ends H0's attach ahead of H3's stop: {ended:?}"
    );
    let reserved =
        advanced(&|step| matches!(step, Step::Reserve { shard, .. } if shard.get() == first));
    let bound = TAKEOVER_ROUNDS;
    assert!(
        reserved.is_some_and(|round| STOPPED < round && round <= STOPPED + bound),
        "the loop reserves shard {first}'s successor in round {reserved:?}, within {bound} rounds of the stop"
    );
    let named = (report.recon.designations.iter())
        .find(|designation| designation.shard == first)
        .expect("the shard's successor");
    assert!(![h0, h3].contains(&named.host), "{named:?}");
    let mut acquired = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == first && attempt.refused.is_none());
    let taken = acquired.next().expect("the shard's takeover");
    assert!(
        taken.host == named.host && named.round < taken.round,
        "host {} takes shard {first} over in round {}",
        taken.host,
        taken.round
    );
}
