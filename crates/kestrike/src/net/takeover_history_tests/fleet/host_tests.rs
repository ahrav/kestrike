use std::collections::BTreeSet;

use super::super::{Event, Left};
use super::faults::{Action, Episode, Faults, Hostile, Kind, Trigger};
use super::hosts::{self, HELD_RERUN_ROUNDS, Scenario};
use super::oracles;
use super::*;
use crate::failover::report::Gauge;
use crate::storage::store::sim::Arm;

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

fn hostile(config: Config, plant: Plant, at: u32) -> Report {
    let report = run(&config.hostile(plant, at)).expect("a run inside the limits");
    assert!(report.planted, "{plant:?} changed the run");
    report
}

/// The last committed version of each shard's record, in shard order.
fn last_records(report: &Report) -> Vec<ShardRecord> {
    let histories = report.evidence.histories.iter();
    histories
        .map(|(_, versions)| *versions.last().unwrap())
        .collect()
}

fn hosted(config: &Config) -> (Fleet<'_>, Draws) {
    let (mut fleet, draws) = hosted_unstarted(config);
    fleet.start_hosts();
    (fleet, draws)
}

/// `config`'s seeded fleet under its scenario's fault script, before its hosts start, and its recording draws.
pub(super) fn hosted_unstarted(config: &Config) -> (Fleet<'_>, Draws) {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    (seeded.expect("a recorded topology"), draws)
}

/// Runs `config`'s fleet under `script` in place of its scenario's episodes.
pub(super) fn scripted(config: &Config, script: Vec<Episode>) -> Report {
    played(config, script).expect("a run inside the limits")
}

/// The run of `config`'s fleet under `script`, held under the guards a fleet run holds (`super::guards`), or the
/// limit that stopped it.
fn played(config: &Config, script: Vec<Episode>) -> Result<Report, Stopped> {
    played_over(config, script, |_| {})
}

/// [`played`] with the fleet's rerun arm set to `rounds`: `Some` queues the next incarnation of each process that
/// ends `Exit::Held` that many rounds behind its end, and `None` is the switch off, whatever the scenario states.
pub(super) fn played_rerunning(
    config: &Config,
    script: Vec<Episode>,
    rounds: Option<u64>,
) -> Result<Report, Stopped> {
    played_over(config, script, |fleet| fleet.held_rerun_rounds = rounds)
}

pub(super) fn played_racing(
    config: &Config,
    script: Vec<Episode>,
    rerun_first: bool,
) -> Result<Report, Stopped> {
    played_over(config, script, |fleet| {
        fleet.rerun_first = rerun_first;
        fleet.held_rerun_rounds = Some(hosts::HELD_RERUN_ROUNDS);
    })
}

/// [`played`] over the seeded fleet as `arm` leaves it.
pub(super) fn played_over(
    config: &Config,
    script: Vec<Episode>,
    arm: impl FnOnce(&mut Fleet<'_>),
) -> Result<Report, Stopped> {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    arm(&mut fleet);
    let _guards = super::guards(config);
    fleet.play_script(draws)
}

/// [`scripted`] with the duties of every tenure of cell `at` built with no capture policy and no roll cap
/// ([`Fleet::plain`]): an owner that publishes no checkpoint, so a replacement's record names none for the whole
/// run.
fn scripted_plain(config: &Config, script: Vec<Episode>, at: usize) -> Report {
    played_over(config, script, |fleet| fleet.plain = vec![at]).expect("a run inside the limits")
}

/// A plant that alters a zone double's listing, a report's delivery to a zone loop or a reconciler's read plants
/// nothing on a host run, which has no zone double and no reconciler: the host-loss run's script with each scenario's
/// episodes added at the start, under that scenario's plant, leaves the run unplanted.
#[test]
fn a_zone_plant_on_a_host_run_plants_nothing() {
    let cases = [
        (Scenario::ForeignAttach, Plant::ForeignUnlisted, 0),
        (
            Scenario::Forged,
            Plant::ForgeUndelivered,
            hosts::FORGED_MEMBER,
        ),
        (
            Scenario::ReconcilerNamespace,
            Plant::ReconcilerReadUnaimed,
            0,
        ),
        (
            Scenario::LostAlone,
            Plant::LostListedHealthy,
            hosts::FAULTED,
        ),
    ];
    for (scenario, plant, at) in cases {
        let config = Config::host_loss(1).hostile(plant, at as u32);
        let mut script = Scenario::HostLoss.episodes(false);
        let at_once = |episode: Episode| Episode {
            trigger: Trigger::AtTime(0),
            ..episode
        };
        script.extend(scenario.episodes(false).into_iter().map(at_once));
        let report = played(&config, script).expect("a run inside the limits");
        assert!(!report.planted, "{plant:?}: {}", report.summary());
    }
}

/// `Plant::LostProbersCounted` arms a control that the zone loop's plan alone reads, so it counts as planted for the
/// whole run of a fleet that runs a reconciler and plants nothing on a fleet that runs none: the quorum loss under
/// the plant reads planted, the host loss under it, which runs no reconciler, reads unplanted, and the quorum loss
/// under no plant reads unplanted.
#[test]
fn the_lost_probers_plant_counts_as_planted_only_where_a_reconciler_runs() {
    let under = |config: Config| config.hostile(Plant::LostProbersCounted, 0);
    let planted = |config: &Config| {
        let report = run_shared(config).expect("a run inside the limits");
        (report.recon.calls > 0, report.planted)
    };
    assert_eq!(
        planted(&under(Config::quorum_loss(1))),
        (true, true),
        "a reconciler run under the plant"
    );
    assert_eq!(
        planted(&under(Config::host_loss(1))),
        (false, false),
        "a host run under the plant"
    );
    assert_eq!(
        planted(&Config::quorum_loss(1)),
        (true, false),
        "a reconciler run under no plant"
    );
}

/// Before any tenure serves, each host's headroom counts the volumes attached to its instance unbound and the
/// shards whose record names it owner or standby as its roles of the role budget, holds no recovery slot and reads
/// the procfs and device gauges unavailable. H3 of the host-loss layout holds three attaches in three roles; H1 of
/// the attach-survivor layout holds two attaches, s5's standby and s2's third attach, in one role, so neither gauge
/// can stand for the other; and under the census-full layout H1 holds no role, since s5's record names no standby.
#[test]
fn a_host_with_no_serving_tenure_counts_each_live_attach_unbound_and_its_roles_of_the_role_budget()
{
    let host_loss = Config::host_loss(1);
    let survivor = Config::attach_survivor(1);
    let full = Config::census_full(1);
    for (config, host, attachments, roles) in [
        (&host_loss, H3, 3, 3),
        (&survivor, H1, 2, 1),
        (&full, H1, 0, 0),
    ] {
        let (fleet, _) = hosted(config);
        let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let member = (fleet.member_of(Host::new(host).unwrap())).expect("the host's member");
        let headroom = fleet.headroom(&live, member);
        let scenario = config.scenario;
        assert_eq!(
            headroom.attachments,
            Gauge::known(attachments, 64),
            "{scenario:?}"
        );
        let workers = Gauge::known(roles, u64::from(ROLES_MAX));
        assert_eq!(headroom.workers, workers, "{scenario:?}");
        assert_eq!(headroom.recovery, Gauge::known(0, 1), "{scenario:?}");
        let unavailable = [
            headroom.ram,
            headroom.cpu_load,
            headroom.iops,
            headroom.bandwidth,
        ];
        assert_eq!(unavailable, [Gauge::Unavailable; 4], "{scenario:?}");
    }
}

/// A host lost in several roles hands its three shards to their named standbys warm, on roots 1 and 2, and each
/// takeover's load reads, of the checkpoint slots, the units of the checkpoint its record named alone. Root 2's
/// report is the shared run that `host_loss_under_the_4_mib_share_fails_the_limiter_check_with_no_refused_charge`
/// reads, so the second root adds no fleet run to the fast tier. The scheduled case runs root 2 as well.
#[test]
fn a_host_lost_in_several_roles_hands_its_shards_to_their_named_standbys_warm() {
    for root in [1, 2] {
        a_host_lost_in_several_roles_hands_its_shards_to_their_named_standbys_warm_on(root);
    }
}

pub(super) fn a_host_lost_in_several_roles_hands_its_shards_to_their_named_standbys_warm_on(
    root: u64,
) {
    let report = passing(&Config::host_loss(root));
    the_lost_host_s_shards_are_served_warm_by_their_standbys(&report);
    each_takeover_s_load_reads_its_named_checkpoint_alone(&report);
}

/// The check of the takeovers' checkpoint reads in a host loss: for each of the three lost shards, the units of the
/// checkpoint slots that the reads of its takeover's load touched ([`ShardReport::slot_reads`]) are the units of the
/// checkpoint that the shard's record named in the version which first names the taker owner. The device double's own
/// capture tells the reads, so a load that reads a unit of another slot fails here whatever it installs, and a
/// capture that overflowed tells nothing and fails too.
///
/// A read that one earlier write of the attach covers whole is left out of those units, as a read-back of the taker's
/// own capture pass, and the check holds it to that: such reads are none, or they cover each unit once, whole and in
/// order, of the checkpoint that the taker's tenure captured and a later version of the record names. Any further
/// read behind a write fails, also one of a unit of that capture.
fn each_takeover_s_load_reads_its_named_checkpoint_alone(report: &Report) {
    let failed = failed_reads(report).into_iter().map(|(_, said)| said);
    let failed: Vec<String> = failed.collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The two checks of [`each_takeover_s_load_reads_its_named_checkpoint_alone`] on one takeover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    /// The load's reads of the checkpoint slots.
    Load,
    /// The reads behind a write that covers them.
    Back,
}

/// Each of the two checks that fails on a takeover of `report`, with its shard and what it says, in the order of the shards.
fn failed_reads(report: &Report) -> Vec<((u32, Reads), String)> {
    use crate::failover::records::{FIRST_SLOT_UNIT, NamedCheckpoint};
    let mut failed = Vec::new();
    let units = |checkpoint: NamedCheckpoint| {
        let first = FIRST_SLOT_UNIT as u32 + checkpoint.slot * layout().slot_units;
        first..first + checkpoint.units
    };
    for (at, (shard, versions)) in report.evidence.histories.iter().take(3).enumerate() {
        let row = &report.shards[at];
        let last = row.recoveries.last().expect("a takeover");
        let taken = versions.iter().find(|version| version.owner == last.host);
        let named = taken.and_then(|version| version.checkpoint);
        let named = named.expect("a takeover's record names a checkpoint");
        let mut checkpoints = versions.iter().filter_map(|version| version.checkpoint);
        let own = checkpoints.find(|own| own.session == degraded::fence_of(last.tenure));
        let own = own.expect("a later version names the taker's own capture");
        assert_eq!(row.slot_reads.len(), row.recoveries.len());
        let (load, back) = (row.slot_reads.last().cloned().flatten()).unzip();
        let named = Some(units(named).collect());
        if load != named {
            let said = format!(
                "a takeover's load reads, of the checkpoint slots, the units of its named checkpoint alone: shard {}: \
                 {load:?} for {named:?}",
                shard.get()
            );
            failed.push(((shard.get(), Reads::Load), said));
        }
        let back = back.expect("a capture that holds every read");
        let whole = last.pass_bytes == back.len() as u64 * crate::storage::IO_UNIT as u64;
        if !(whole && (back.is_empty() || back.iter().copied().eq(units(own)))) {
            let said = format!(
                "a takeover's reads behind a write that covers them read its own capture back, each unit once: shard {}: \
                 units {back:?}, {} bytes",
                shard.get(),
                last.pass_bytes
            );
            failed.push(((shard.get(), Reads::Back), said));
        }
    }
    failed
}

/// Runs the check on a control's `report`, where `alone`, one of its two checks on one shard, fails and no other does.
fn fails_alone(report: &Report, alone: (u32, Reads)) {
    let failed: Vec<_> = (failed_reads(report).into_iter())
        .map(|(pair, _)| pair)
        .collect();
    assert_eq!(failed, [alone], "the control fails one check of one shard");
    each_takeover_s_load_reads_its_named_checkpoint_alone(report);
}

/// The control of [`each_takeover_s_load_reads_its_named_checkpoint_alone`]: the host loss on root 1 in which each
/// device double built for a process of s0 accepts one read more, of the first unit of the slot beside the one s0's
/// record names ([`Cell::stray_read`](super::Cell)). H3's takeover of s0 runs on such a double, and the read stands
/// ahead of every write of that attach, so it is no read-back. The run keeps its credit and every other assertion of
/// the case under that read, and the check fails.
#[test]
#[should_panic(
    expected = "a takeover's load reads, of the checkpoint slots, the units of its named checkpoint alone: shard 1"
)]
fn control_a_takeover_whose_device_reads_a_unit_of_another_slot_fails_the_check_of_its_reads() {
    a_host_loss_whose_taker_s_device_reads_a_unit_of_another_slot(false);
}

/// The same read behind a write that covers it, both ahead of every command in the capture that tells the reads of
/// H3's takeover of s0. The read then counts as a read-back, and the load's reads are the named checkpoint's alone.
/// H3's capture pass of s0 has read nothing back where the sweep starts on root 1, so the one unit is no read-back of
/// its capture, though that capture comes to hold the unit. The run keeps its credit and every other assertion of the
/// case, and the check fails.
#[test]
#[should_panic(
    expected = "a takeover's reads behind a write that covers them read its own capture back, each unit once: shard 1: units [12]"
)]
fn control_a_takeover_whose_device_reads_a_unit_of_another_slot_behind_a_write_fails_the_check_of_its_reads()
 {
    a_host_loss_whose_taker_s_device_reads_a_unit_of_another_slot(true);
}

/// The read-back of a part of each unit: the passing host loss on root 1, in whose report s1's whole read-back, of two
/// units, stands replaced by what [`device_reads`](super::device_reads) tells of one read of a sector in each
/// of the same units. The units are alike, since a read touches the whole unit it reads a part of, and the check
/// fails on the bytes alone.
#[test]
#[should_panic(
    expected = "a takeover's reads behind a write that covers them read its own capture back, each unit once: shard 2: units [12, 13], 1024 bytes"
)]
fn control_a_read_back_of_one_sector_of_each_unit_fails_the_check_of_a_takeover_s_reads() {
    let mut report = passing(&Config::host_loss(1));
    let row = &mut report.shards[1];
    let (_, back) = (row.slot_reads.last_mut().and_then(Option::as_mut)).expect("a whole capture");
    let pairs = (back.iter()).flat_map(|&unit| super::owners::written_and_read(unit, 512));
    let events = pairs.collect();
    let (_, bytes, reads) = super::device_reads(Capture {
        events,
        ..Capture::default()
    });
    *back = reads.expect("a whole capture").1;
    row.recoveries.last_mut().expect("a takeover").pass_bytes = bytes;
    fails_alone(&report, (2, Reads::Back));
}

/// The host loss on root 1 with the stray read of both controls, behind a write of the unit where `behind_write` says
/// so, and then the case's two checks, of which that of s0's load or that of s0's read-backs fails alone.
fn a_host_loss_whose_taker_s_device_reads_a_unit_of_another_slot(behind_write: bool) {
    use crate::failover::records::FIRST_SLOT_UNIT;
    let config = Config::host_loss(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let named = fleet.record_now(0).checkpoint.expect("a seeded checkpoint");
    let other = (named.slot + 1) % layout().slots;
    let unit = FIRST_SLOT_UNIT as u32 + other * layout().slot_units;
    fleet.cells[0].stray_read = Some((unit, behind_write));
    let _guards = super::guards(&config);
    let report = fleet.play_script(draws).expect("a run inside the limits");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    the_lost_host_s_shards_are_served_warm_by_their_standbys(&report);
    let check = if behind_write {
        Reads::Back
    } else {
        Reads::Load
    };
    fails_alone(&report, (1, check));
}

fn the_lost_host_s_shards_are_served_warm_by_their_standbys(report: &Report) {
    assert_eq!(taken(report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!((report.takeovers, report.crashes), (3, 1));
    for attempt in &report.hosts.takeovers {
        let at = |command| attempt.commands.iter().position(|c| *c == command);
        // The named standby preempts the recorded lineage it read (`PreemptLineage`).
        let (register, preempt) = (at("register"), at("lineage"));
        assert!(
            register.is_some() && register < preempt,
            "the named standby registers before it preempts: {:?}",
            attempt.commands
        );
    }
    let log = &report.hosts;
    assert_eq!(log.host_losses, 1);
    assert!(log.loads_beside_service >= 1);
    assert!(
        log.served_beside_load >= 1,
        "a shard of a loading host serves a GET while the load runs"
    );
    assert_eq!((log.lapsed, log.stale_hits, log.exempt.len()), (0, 0, 0));
    assert_eq!((log.refused, log.stale_replies), (0, 0));
    assert!(log.reports > 0);
    // H3's first sealed report counts s3, which it serves, through its bind mapping and the standby attaches
    // of s0 and s1 unbound, so a served volume counted twice or left out reads other than 3; its reports read
    // the recovery slot held while a takeover's load runs and free once the loads end.
    let (used, roles) = (Gauge::known, u64::from(ROLES_MAX));
    let h3 = log.sealed(H3);
    assert_eq!(h3[0], [used(3, 64), used(3, roles), used(0, 1)]);
    assert!(
        h3.iter()
            .all(|gauges| gauges[..2] == [used(3, 64), used(3, roles)])
    );
    assert!(h3.iter().any(|gauges| gauges[2] == used(1, 1)), "{h3:?}");
    assert_eq!(h3.last().map(|gauges| gauges[2]), Some(used(0, 1)));
    assert_eq!(report.evidence.volumes, Volumes::default());
    for (shard, versions) in &report.evidence.histories {
        let first = versions.first().expect("a seeded record");
        let seeded = first.checkpoint.expect("a seeded checkpoint");
        let at = (shard.get() - 1) as usize;
        let recovered = &report.shards[at].recoveries;
        let own = (at < 3).then(|| crate::failover::records::NamedCheckpoint {
            slot: 1,
            session: degraded::fence_of(recovered.last().expect("a takeover").tenure),
            capture: 1,
            units: 2,
        });
        let mut published = false;
        for version in versions {
            let kept = (version.generation, version.active);
            assert_eq!(kept, (first.generation, first.active));
            published |= own.is_some() && version.checkpoint == own;
            let named = if published { own } else { Some(seeded) };
            assert_eq!(
                version.checkpoint,
                named,
                "shard {} names the seeded checkpoint, then its takeover's first capture",
                shard.get()
            );
        }
        let captures = &report.evidence.captures[at];
        let rows: Vec<_> = (captures.iter())
            .map(|&(named, entries, _)| (named, entries))
            .collect();
        assert_eq!(
            published,
            at < 3,
            "a takeover whose load omitted object 1 publishes at its open, and a boot tenure does not: shard {}",
            shard.get()
        );
        match own {
            Some(own) => assert_eq!(
                rows,
                [(seeded, 8), (own, 7)],
                "shard {}: the eight seeded entries less object 1",
                shard.get()
            ),
            None => assert_eq!(rows, [(seeded, 8)], "shard {}", shard.get()),
        }
        assert_eq!(
            (&report.shards[at].invalidated, &report.shards[at].unserved),
            (&BTreeSet::from([1]), &Vec::new()),
            "shard {} acknowledges the INVALIDATE of object 1, and each sweep serves every object it counts",
            shard.get()
        );
        if at < 3 {
            let last = recovered.last().expect("a takeover");
            assert_eq!(last.host, report.shards[at].standby);
            assert_eq!(last.sweep, Some((7, 7)), "the invalidated object misses");
            assert_eq!(last.tenure.a, recovered[0].tenure.a + 2);
            assert!(
                last.read_bytes > 0,
                "the device double counted the load's reads"
            );
        } else {
            assert_eq!(recovered.len(), 1, "shard {} keeps its tenure", shard.get());
        }
    }
}

/// F3 over a recovery from a checkpoint the serving duties published. In the host-loss run, s0's boot tenure on H0
/// runs its duties under a capture policy and publishes a checkpoint of its own tenure before H0 is lost; its World
/// records that capture as a cut of its own, and H3's takeover of the record that names it activates that cut, restores its members from it and
/// serves them, so the history oracle decides F3 and passes the run's retention, and the ownership monitor finds
/// the successor's cut equal to the one the record made durable. The published capture holds the boot tenure's
/// resident set, object 1 still among its slots, and H3 restores every member but the INVALIDATEd object 1, which
/// the coverage pages exclude and the retained set leaves out. In the planted control every restore of the run names
/// the seeded cut in place of the activated one, and F3 fails at s0, whose activation named the published cut: a
/// restore names a cut other than its tenure's activation.
#[test]
fn a_takeover_from_a_checkpoint_the_duties_published_is_judged_against_that_capture() {
    const CAPTURING: usize = 0;
    let config = Config::host_loss(1);
    let play = |planted: bool| {
        let (mut fleet, draws) = hosted_unstarted(&config);
        fleet.capturing = vec![CAPTURING];
        fleet.alarms.scripted = true;
        if planted {
            for cell in &mut fleet.cells {
                cell.world.restore_from = Some(super::super::CUT);
            }
        }
        let _guards = super::guards(&config);
        fleet.play_script(draws).expect("a run inside the limits")
    };
    let report = play(false);
    let (shard, versions) = &report.evidence.histories[CAPTURING];
    let seeded = versions.first().expect("a seeded record").checkpoint;
    let h3 = Host::new(H3).unwrap();
    let taken = versions.iter().find(|version| version.owner == h3);
    let named = taken.expect("H3's takeover").checkpoint;
    let boot = report.shards[CAPTURING].recoveries[0].tenure;
    assert_ne!(named, seeded, "shard {}: the duties published", shard.get());
    let session = named.expect("a named checkpoint").session;
    assert_eq!(
        tenure_of(session),
        boot,
        "H3 took over the boot tenure's checkpoint"
    );
    let last = report.shards[CAPTURING]
        .recoveries
        .last()
        .expect("a takeover");
    assert_eq!(
        (last.host, last.sweep),
        (Host::new(H3).unwrap(), Some((7, 7)))
    );
    assert_eq!(
        report.verdicts.retained,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.one_owner,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    let control = play(true);
    let unnamed = "a recorded restore from a checkpoint the store did not name";
    assert_eq!(
        control.verdicts.retained,
        Verdict::Fail(unnamed, "shard 1".into()),
        "{}",
        control.summary()
    );
}

/// The checkpoint rule admits a published checkpoint of a shard whose duties hold a capture policy, in a scenario
/// that takes no planned request. In the host-loss run with s0's capture passes due at each tenure's open, s0's boot
/// tenure publishes a checkpoint of its own before H0 is lost and H3's takeover publishes another: the record's
/// versions name the seeded checkpoint, then capture 1 of the boot tenure, then capture 1 of H3's tenure, each of a
/// session a tenure of s0 activated, and the scenario's outcome and the run's credit pass.
///
/// Controls, on copies of the report, each failing the host checks by the rule: s0 listed among the shards whose
/// duties hold no capture policy, which keep the seeded checkpoint; the last version's checkpoint dropped; that
/// checkpoint renamed to a session no tenure of s0 activated, to a later capture of its own session and to capture
/// 0 of it, neither of which the history recorded; the run's own record under a report that lists no activation
/// of the tenure that published the last checkpoint; and the first version of H3's tenure that names another
/// checkpoint than the one it took over, renamed to a recorded capture 2 of the boot tenure's session, a later
/// checkpoint that the version's own tenure did not publish.
#[test]
fn a_published_checkpoint_passes_the_checkpoint_rule_where_the_duties_hold_a_capture_policy() {
    const CAPTURING: usize = 0;
    let config = Config::host_loss(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.capturing = vec![CAPTURING];
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let report = fleet.play_script(draws).expect("a run inside the limits");
    let (shard, versions) = &report.evidence.histories[CAPTURING];
    let (boot, taken) = (Tenure { g: 3, a: 10 }, Tenure { g: 3, a: 12 });
    let mut named: Vec<Option<(Tenure, u32)>> = (versions.iter())
        .map(|version| version.checkpoint)
        .map(|named| named.map(|named| (tenure_of(named.session), named.capture)))
        .collect();
    named.dedup();
    let seeded = named[0];
    assert_eq!(named, [seeded, Some((boot, 1)), Some((taken, 1))]);
    assert_eq!(report.duties.plain, [0u32; 0]);
    // Each published capture is recorded with the entries its checkpoint holds: the boot tenure's with every
    // seeded object of the shard, and H3's with the objects its takeover's sweep counted as retained.
    let sweep = report.shards[CAPTURING]
        .recoveries
        .last()
        .map(|last| last.sweep);
    let swept = sweep.flatten().map(|(eligible, _)| eligible as usize);
    let counts: Vec<(Tenure, u32, usize)> = (report.evidence.captures[CAPTURING].iter().skip(1))
        .map(|(named, entries, _)| (tenure_of(named.session), named.capture, *entries))
        .collect();
    let objects = config.shape.objects as usize;
    assert_eq!(swept, Some(objects - 1), "the invalidated object misses");
    assert_eq!(counts, [(boot, 1, objects), (taken, 1, objects - 1)]);
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let rule = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(hosts::CHECKPOINT, rule);
    let failed = Verdict::Fail(rule, format!("shard {}", shard.get()));
    let judged = |edit: fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        hosts::expected(&report)
    };
    assert_eq!(
        judged(|report| report.duties.plain = vec![1]),
        failed,
        "a shard whose duties hold no capture policy"
    );
    fn last(report: &mut Report) -> &mut ShardRecord {
        let versions = &mut report.evidence.histories[CAPTURING].1;
        versions.last_mut().expect("a committed version")
    }
    assert_eq!(
        judged(|report| last(report).checkpoint = None),
        failed,
        "a dropped checkpoint"
    );
    let unactivated = |report: &mut Report| {
        let named = last(report)
            .checkpoint
            .as_mut()
            .expect("a named checkpoint");
        named.session += 2;
    };
    assert_eq!(judged(unactivated), failed, "a session no tenure activated");
    // The published checkpoint as the run named it, under a report that lists no activation of the tenure whose
    // session it carries: the recorded capture and the version's own tenure stand, and the activation alone
    // decides.
    let unlisted = |report: &mut Report| {
        let named = last(report).checkpoint.expect("a named checkpoint");
        let id = report.shards[CAPTURING].placement.shard;
        let publisher = tenure_of(named.session);
        let activated = &mut report.evidence.activations;
        let listed = activated.len();
        activated.retain(|(of, tenure, ..)| (*of, *tenure) != (id, publisher));
        assert_eq!(
            activated.len() + 1,
            listed,
            "the publishing tenure's activation"
        );
    };
    assert_eq!(
        judged(unlisted),
        failed,
        "a checkpoint of a session whose activation the report does not list"
    );
    let later = |report: &mut Report| {
        let named = last(report).checkpoint.as_mut();
        named.expect("a named checkpoint").capture += 1;
    };
    assert_eq!(
        judged(later),
        failed,
        "a capture its tenure did not publish"
    );
    let never = |report: &mut Report| {
        let named = last(report).checkpoint.as_mut();
        named.expect("a named checkpoint").capture = 0;
    };
    assert_eq!(judged(never), failed, "capture 0 of an activated session");
    // The recorded capture is matched whole: another slot or other units under the published session and capture,
    // in every version that names the checkpoint, names a checkpoint the history recorded no capture of.
    fn renamed(report: &mut Report, edit: fn(&mut crate::failover::records::NamedCheckpoint)) {
        let versions = &mut report.evidence.histories[CAPTURING].1;
        let published = versions.last().and_then(|version| version.checkpoint);
        for version in versions
            .iter_mut()
            .filter(|version| version.checkpoint == published)
        {
            edit(version.checkpoint.as_mut().expect("a named checkpoint"));
        }
    }
    assert_eq!(
        judged(|report| renamed(report, |named| named.slot += 1)),
        failed,
        "another slot than the recorded capture's"
    );
    assert_eq!(
        judged(|report| renamed(report, |named| named.units += 1)),
        failed,
        "other units than the recorded capture's"
    );
    let foreign = |report: &mut Report| {
        let taken = Tenure { g: 3, a: 12 };
        let versions = &mut report.evidence.histories[CAPTURING].1;
        let own = |version: &ShardRecord| {
            (version.checkpoint).is_some_and(|named| tenure_of(named.session) == taken)
        };
        let first = versions.iter().position(own).expect("H3's publication");
        let before = versions[first - 1].checkpoint.expect("a named checkpoint");
        assert_eq!(tenure_of(before.session), Tenure { g: 3, a: 10 });
        let renamed = crate::failover::records::NamedCheckpoint {
            capture: before.capture + 1,
            ..before
        };
        versions[first].checkpoint = Some(renamed);
        // The added capture landed one store version ahead of the version that names it.
        let published = report.evidence.shard_versions[CAPTURING].1[first];
        report.evidence.captures[CAPTURING].push((renamed, 0, Some(published - 1)));
    };
    assert_eq!(
        judged(foreign),
        failed,
        "a later checkpoint of another tenure's session"
    );
}

/// The `trio` layout holds the three properties the at-threshold partition arms rest on: its first partition holds
/// three hosts and is the zone's largest, so the zone loop's host hold, which counts lost hosts
/// beyond the largest partition, stays off at its loss; every shard with a host in it keeps its other host outside
/// it; and every survivor keeps probers in two partitions other than the lost one.
#[test]
fn the_trio_layout_loses_its_largest_partition_of_three_with_every_shard_and_prober_kept_outside() {
    use super::topology::Topology;
    let shape = Config::trio(1).shape;
    assert_eq!(shape.check(), Ok(()));
    let topology = Topology::draw(&shape, &mut Draws::record(1)).expect("a fixed layout");
    let lost = Placing::TRIO_LOST;
    let partition = |at: usize| topology.members[at].partition;
    let lost_partition = partition(lost[0]);
    assert!(lost.iter().all(|&at| partition(at) == lost_partition));
    let size = |p| {
        (0..topology.members.len())
            .filter(|&at| partition(at) == p)
            .count()
    };
    assert_eq!(size(lost_partition), lost.len());
    assert_eq!(lost.len(), crate::host::agent::SELF_SUSPECT);
    for at in 0..topology.members.len() {
        assert!(
            size(partition(at)) <= lost.len(),
            "H{at}'s partition is no larger"
        );
        let in_lost = partition(at) == lost_partition;
        assert_eq!(in_lost, lost.contains(&at), "H{at}");
    }
    for placement in &topology.placements {
        let (owner, standby) = (placement.owner, placement.standby);
        assert!(
            !(lost.contains(&owner) && lost.contains(&standby)),
            "shard {} keeps one host outside the lost partition",
            placement.shard.get()
        );
    }
    let survivors: Vec<usize> = (0..topology.members.len())
        .filter(|at| !lost.contains(at))
        .collect();
    for &at in &survivors {
        let probing: BTreeSet<u32> = (survivors.iter())
            .filter(|&&peer| peer != at)
            .map(|&peer| partition(peer).0)
            .filter(|&p| p != lost_partition.0)
            .collect();
        assert!(probing.len() >= 2, "H{at} keeps probers in {probing:?}");
    }
    let standby_only = (topology.placements.iter()).all(|p| p.owner != 2) && topology.roles(2) == 1;
    assert!(standby_only, "H2 holds s2's standby role alone");
}

#[test]
fn a_lost_partition_takes_over_above_the_threshold_and_suspects_itself_at_it() {
    a_lost_partition_takes_over_above_the_threshold_and_suspects_itself_at_it_on(1);
}

pub(super) fn a_lost_partition_takes_over_above_the_threshold_and_suspects_itself_at_it_on(
    root: u64,
) {
    let above = passing(&Config::partition_loss(root));
    assert_eq!(taken(&above), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(
        (above.hosts.host_losses, above.hosts.repair_demands),
        (2, 0)
    );
    let records = last_records(&above);
    assert_eq!(
        records[3].standby,
        Some(Host::new(H0).unwrap()),
        "s3's standby is lost"
    );
    assert_eq!(
        records[5].standby,
        Some(Host::new(H1).unwrap()),
        "s5's standby is lost"
    );

    let at = passing(&Config::partition_loss_at(root));
    assert_eq!((taken(&at).len(), at.hosts.nominations), (0, 0));
    assert_eq!(at.hosts.host_losses, 3);
    assert!(at.hosts.repair_demands >= 1);
    assert_eq!(at.evidence.volumes, Volumes::default());
    assert_eq!(at.takeovers, 0);
}

#[test]
fn a_false_suspicion_is_vetoed_and_its_isolated_sibling_nominates() {
    a_false_suspicion_is_vetoed_and_its_isolated_sibling_nominates_on(1);
}

pub(super) fn a_false_suspicion_is_vetoed_and_its_isolated_sibling_nominates_on(root: u64) {
    let config = Config::false_suspicion(root);
    let report = passing(&config);
    assert_eq!(replay(&config, &report.recording()).as_ref(), Ok(&report));
    assert!(report.hosts.vetoes >= 1);
    assert!(
        report.hosts.contested >= 1,
        "an ALIVE reply met a DEAD reply to one probe"
    );
    assert_eq!((report.hosts.nominations, report.takeovers), (0, 0));
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    for shard in &report.shards[..2] {
        assert_eq!(shard.recoveries.len(), 1);
        assert_eq!(shard.owner.get(), H0);
    }

    let isolated = passing(&Config::owner_isolation(root));
    assert!(isolated.hosts.nominations >= 1, "the probers read DEAD");
    assert_eq!(taken(&isolated), [(1, H3), (2, H3), (3, H5)]);
}

#[test]
fn a_paused_or_isolated_owner_withdraws_each_deposed_tenure() {
    a_paused_or_isolated_owner_withdraws_each_deposed_tenure_on(1);
}

pub(super) fn a_paused_or_isolated_owner_withdraws_each_deposed_tenure_on(root: u64) {
    for config in [Config::owner_pause(root), Config::owner_isolation(root)] {
        let report = passing(&config);
        assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
        let log = &report.hosts;
        let mut shards: Vec<u32> = log.withdrawals.iter().map(|(shard, _)| *shard).collect();
        shards.sort_unstable();
        assert_eq!(shards, [1, 2, 3], "{:?}", config.scenario);
        assert_eq!(log.unwithdrawn, 0);
        // Each withdrawn tenure ends as `serve` ends a deposed process: torn down, its owner's parts returned.
        let torn = report.duties.torn.iter();
        let mut torn: Vec<(u32, bool)> = torn.map(|&(shard, _, shut)| (shard, shut)).collect();
        torn.sort_unstable();
        assert_eq!(
            torn,
            [(1, true), (2, true), (3, true)],
            "{:?}",
            config.scenario
        );
    }
}

#[test]
fn each_required_outcome_of_a_host_scenario_fails_by_its_rule_and_the_unaltered_run_passes() {
    let legal = passing(&Config::host_loss(1));
    assert_eq!(hosts::expected(&legal), Verdict::Pass);
    let rule = |edit: fn(&mut Report)| {
        let mut report = legal.clone();
        edit(&mut report);
        hosts::expected(&report).rule()
    };
    let stale = "a later tenure served an object an acknowledged INVALIDATE covered";
    assert_eq!(rule(|report| report.hosts.stale_hits = 1), Some(stale));
    let mut serial = legal.clone();
    serial.hosts.overlapped = 0;
    assert_eq!(hosts::expected(&serial), Verdict::Unrun(hosts::TWO_LOADS));
    let unwithdrawn = "a deposed owner kept serving to the end of the run";
    assert_eq!(
        rule(|report| report.hosts.unwithdrawn = 1),
        Some(unwithdrawn)
    );
    let unnamed = "a lost shard recovered on a host other than its named standby";
    let elsewhere = |report: &mut Report| {
        let versions = &mut report.evidence.histories[0].1;
        let seeded = versions[0].owner;
        let taken = versions.iter_mut().find(|record| record.owner != seeded);
        taken.unwrap().owner = Host::new(H5).unwrap();
    };
    assert_eq!(rule(elsewhere), Some(unnamed));
    let checkpoint = "a shard record dropped or replaced its named checkpoint";
    let dropped = |report: &mut Report| {
        let versions = &mut report.evidence.histories[0].1;
        versions.last_mut().unwrap().checkpoint = None;
    };
    assert_eq!(rule(dropped), Some(checkpoint));
    let refused = "a detector, a report writer or the report reader refused a host's own input";
    assert_eq!(rule(|report| report.hosts.refused = 1), Some(refused));
    let mut starved = legal.clone();
    starved.hosts.served_beside_load = 0;
    let beside = Verdict::Unrun("witness load-while-serving-own-shard missing");
    assert_eq!(hosts::expected(&starved), beside);
    let suspect =
        "an observer that a veto or its self-suspicion bars nominated or took a shard over";
    let suspecting = passing(&Config::partition_loss_at(1));
    let mut barred = suspecting;
    barred.hosts.nominations = 1;
    assert_eq!(hosts::expected(&barred).rule(), Some(suspect));
    let vetoed = passing(&Config::false_suspicion(1));
    assert_eq!(hosts::expected(&vetoed), Verdict::Pass);
    let mut nominated = vetoed.clone();
    nominated.hosts.nominations = 1;
    assert_eq!(hosts::expected(&nominated).rule(), Some(suspect));
    let mut uncontested = vetoed;
    uncontested.hosts.contested = 0;
    let veto = Verdict::Unrun("witness veto missing");
    assert_eq!(hosts::expected(&uncontested), veto);
}

/// A copy of `report`, a passing run of the outage takeover cell, without the taken shard's refused takeovers of
/// `rounds`: their incarnations are out of the log, and the one stopped read of the volume record each sent is off
/// the taker's counts of the whole run and of the store window's two closing snapshots. Panics where `rounds`
/// holds no takeover of the taken shard.
fn without_refused_takeovers(report: &Report, rounds: std::ops::Range<u64>) -> Report {
    use super::faults::Close;
    use super::restarting::owner_actor;
    let taken = hosts::TAKEN as u32 + 1;
    let mut widened = report.clone();
    let log = &mut widened.degraded.restarts;
    let logged = log.incarnations.len();
    (log.incarnations)
        .retain(|of| !(of.takeover && of.shard == taken && rounds.contains(&of.round)));
    let removed = (logged - log.incarnations.len()) as u64;
    assert!(removed > 0, "a refused takeover in rounds {rounds:?}");
    // The outage stopped each removed takeover at its one read of the volume record.
    let taker = owner_actor(hosts::TAKER);
    let read = (
        taker,
        Key::Volume(report.shards[hosts::TAKEN].placement.volume),
    );
    let total = log.totals.iter_mut().find(|(of, _)| *of == read);
    let total = &mut total.expect("the taker's whole-run reads").1;
    (total.reads, total.stopped) = (total.reads - removed, total.stopped - removed);
    let mut windows = widened.degraded.windows.iter_mut();
    let window = windows.find(|window| window.reach.holds(taker));
    let Some(Close::Healed {
        counts,
        after: Some(after),
        ..
    }) = window.map(|window| &mut window.close)
    else {
        panic!("the taker's store window, healed and past its first recovery window");
    };
    for snapshot in [counts, after] {
        let sent = snapshot.get_mut(&read).expect("the taker's reads");
        (sent.reads, sent.stopped) = (sent.reads - removed, sent.stopped - removed);
    }
    widened
}

/// A sweep row fills the one longer gap between the outage's refused takeovers
/// (`takeover-refused-in-store-outage`) only for a takeover the report bears out whole. On root 1 the gap holds the
/// sweeps of s0 and s1, each the recovery sweep of H3's takeover of that shard, and the run passes. Four copies each
/// change one fact of s1's takeover and read the witness missing. `twice` logs the takeover a second time a round
/// later, with a returned row of its own in the hosts' log and its requests added to its actor's whole-run counts,
/// and splits its sweep row in two, so two takeovers returned one tenure. `unactivated` removes that tenure from s1's activations. `misreturned` raises by one the attempt count
/// of the target the takeover's recovery returned, the fact that ties the tenure it served to its one write of the
/// shard record: the target keeps its generation, which the record clause of the row's judgment reads
/// (`oracles::admitted`), so the copy stops at the write clause alone. `elsewhere` files the tenure's recovery
/// under H0, the lost host, where the takeover ran on H3. One clause of the row's judgment
/// (`oracles::recovery_sweep`) reads each fact, and each copy passes every rule of the outcome and stops at the
/// witness.
#[test]
fn a_sweep_row_fills_the_refused_takeovers_gap_only_for_a_takeover_the_report_bears_out_whole() {
    use super::restarting::{Ending, Takeover};
    let report = passing(&Config::takeover(1, Takeover::Outage));
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let [(1, ..), (2, then, to)] = report.hosts.sweeps[..2] else {
        panic!("the sweeps of s0 and s1: {:?}", report.hosts.sweeps);
    };
    let mut incarnations = report.degraded.restarts.incarnations.iter();
    let taking = incarnations.position(|of| of.takeover && of.shard == 2);
    let taking = taking.expect("the takeover of s1");
    let take = &report.degraded.restarts.incarnations[taking];
    let Ending::Tenure { tenure, .. } = take.ending else {
        panic!("a takeover that served: {take:?}");
    };
    assert_eq!(take.host, H3);

    let mut twice = report.clone();
    let log = &mut twice.degraded.restarts;
    for (key, sent) in &take.sent {
        let mut totals = log.totals.iter_mut();
        let total = totals.find(|(of, _)| *of == (take.actor, *key));
        let total = &mut total.expect("the takeover's whole-run count").1;
        total.reads += sent.reads;
        total.writes += sent.writes;
        total.stopped += sent.stopped;
    }
    // The second log stands a round later with a returned row of its own, logged after the window's firing: the
    // firing judgment binds one run that acquired a tenure to one returned row of its round, shard and host, so a
    // copy at the takeover's own round stops there, ahead of the sweep row's judgment.
    let mut again = take.clone();
    again.round += 1;
    log.incarnations.push(again);
    let of_s1 = (take.round, take.shard, take.host);
    let mut rows = report.hosts.takeovers.iter();
    let row = rows.find(|row| row.refused.is_none() && (row.round, row.shard, row.host) == of_s1);
    let returned = hosts::Attempt {
        round: take.round + 1,
        firings: report.degraded.firings.len(),
        ..row.expect("the returned takeover of s1").clone()
    };
    twice.hosts.takeovers.push(returned);
    let half = then + (to - then) / 2;
    assert!(then < half && half < to);
    (twice.hosts.sweeps).splice(1..2, [(2, then, half), (2, half, to)]);

    let mut unactivated = report.clone();
    let activations = &mut unactivated.evidence.activations;
    let activated = activations.len();
    activations.retain(|(shard, at, _, _)| (shard.get(), *at) != (2, tenure));
    assert_eq!(activations.len() + 1, activated);
    assert_eq!(hosts::publishers(&unactivated, 2), [tenure]);
    hosts::carry_publish(&mut unactivated, 2, tenure, None);
    assert_eq!(hosts::publishers(&unactivated, 2), []);
    let mut unpublished = report.clone();
    hosts::carry_publish(&mut unpublished, 2, tenure, None);
    assert_eq!(
        hosts::expected(&unpublished),
        Verdict::Pass,
        "the takeover's Publish taken out alone keeps the witness"
    );

    let mut misreturned = report.clone();
    let returned = &mut misreturned.degraded.restarts.incarnations[taking].returned;
    returned
        .as_mut()
        .expect("the target s1's takeover returned")
        .attempts += 1;

    let mut elsewhere = report.clone();
    let mut recoveries = elsewhere.shards[1].recoveries.iter_mut();
    let recovery = recoveries.find(|of| of.tenure == tenure);
    let recovery = recovery.expect("the recovery of s1's takeover");
    assert_eq!(recovery.host.get(), H3);
    recovery.host = Host::new(H0).unwrap();

    let copies = [
        ("twice", twice),
        ("unactivated", unactivated),
        ("misreturned", misreturned),
        ("elsewhere", elsewhere),
    ];
    let missing = Verdict::Unrun(hosts::TAKEOVER_REFUSED);
    let read = copies
        .iter()
        .map(|(copy, report)| (*copy, hosts::expected(report)));
    let other: Vec<_> = read.filter(|(_, verdict)| *verdict != missing).collect();
    assert!(
        other.is_empty(),
        "copies whose sweep row still fills the gap: {other:?}"
    );
}

/// A sweep row fills the gap between the outage's refused takeovers only for a takeover whose own read returned
/// the record that names its host standby. On root 1 the first reply to the read of s1's record that H3's takeover
/// sent carried a record that names H3 standby, and the run passes. `unreplied` clears that reply and its store
/// version, as a takeover whose every read of the record the store stopped logs them. `renamed` leaves a reply
/// that names H5 standby, another record than the version of s1's history the takeover read. Neither copy changes
/// another fact, the row's judgment reads the reply by one clause (`oracles::admitted` in
/// `oracles::recovery_sweep`), and each copy passes every rule of the outcome and stops at the witness.
#[test]
fn a_sweep_row_fills_the_refused_takeovers_gap_only_under_the_record_its_takeover_read() {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Outage));
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let [(1, ..), (2, ..)] = report.hosts.sweeps[..2] else {
        panic!("the sweeps of s0 and s1: {:?}", report.hosts.sweeps);
    };
    let mut incarnations = report.degraded.restarts.incarnations.iter();
    let taking = incarnations.position(|of| of.takeover && of.shard == 2);
    let taking = taking.expect("the takeover of s1");
    let take = &report.degraded.restarts.incarnations[taking];
    let standby = take.replied.as_ref().and_then(|read| read.standby);
    assert_eq!(standby.map(|host| host.get()), Some(H3));
    assert_eq!(take.host, H3);

    let mut unreplied = report.clone();
    let of = &mut unreplied.degraded.restarts.incarnations[taking];
    (of.replied, of.replied_version) = (None, None);

    let mut renamed = report.clone();
    let of = &mut renamed.degraded.restarts.incarnations[taking];
    let reply = of
        .replied
        .as_mut()
        .expect("the reply to the takeover's read");
    reply.standby = Host::new(H5);

    let copies = [("unreplied", unreplied), ("renamed", renamed)];
    let missing = Verdict::Unrun(hosts::TAKEOVER_REFUSED);
    let read = copies
        .iter()
        .map(|(copy, report)| (*copy, hosts::expected(report)));
    let other: Vec<_> = read.filter(|(_, verdict)| *verdict != missing).collect();
    assert!(
        other.is_empty(),
        "copies whose sweep row still fills the gap: {other:?}"
    );
}

/// The gap between the outage's refused takeovers stays open under takeovers and sweep rows made by hand. With the
/// refused takeovers of root 1 from the fourth one to twelve rounds past the gap removed, and their stopped reads
/// taken off the taker's counts of the whole run and of the store window's two closing snapshots, the one gap is
/// wider than the sweeps of s0 and s1, and the witness `takeover-refused-in-store-outage` is missing. `partitioned`
/// replaces s0's row in that report with four rows that divide the wider gap and logs s0's takeover three times
/// more, each copy with an empty request list, a round after the one before it and with a returned row of its own
/// in the hosts' log, so every row has a takeover at its place. `foreign` renames s1's
/// row of the passing report to s5, which H4 serves for the whole run, and adds a takeover of s5 on its standby,
/// H1, with an empty request list, its returned row in the hosts' log with a witness addressed for it, and the
/// recovery of its tenure on that host. Each made row lasts at most the
/// rounds a sweep may. Both copies read the witness missing.
#[test]
fn the_refused_takeovers_gap_stays_open_under_takeovers_and_sweep_rows_made_by_hand() {
    use super::restarting::{Ending, Takeover, owner_actor};
    const S5: usize = 5;
    const H4: u64 = 1005;
    let report = passing(&Config::takeover(1, Takeover::Outage));
    let missing = Verdict::Unrun(hosts::TAKEOVER_REFUSED);
    let [(1, ..), (2, ..)] = report.hosts.sweeps[..2] else {
        panic!("the sweeps of s0 and s1: {:?}", report.hosts.sweeps);
    };
    let taken = hosts::TAKEN as u32 + 1;
    let ran = |of: &&super::restarting::Incarnation| of.takeover && of.shard == taken;
    let incarnations = report.degraded.restarts.incarnations.iter();
    let rounds: Vec<u64> = incarnations.filter(ran).map(|of| of.round).collect();
    let mut longer = rounds.windows(2).filter(|pair| pair[1] - pair[0] > 2);
    let (Some(gap), None) = (longer.next(), longer.next()) else {
        panic!("one longer gap: {rounds:?}");
    };
    let kept = rounds[2];
    assert!(kept < gap[0]);
    let resumed = (rounds.iter().copied()).find(|&round| round >= gap[1] + 12);
    let resumed = resumed.expect("a refused takeover twelve rounds past the gap");

    let widened = without_refused_takeovers(&report, kept + 1..resumed);
    assert_eq!(hosts::expected(&widened), missing);

    let served = |of: &super::restarting::Incarnation, shard: u32| {
        of.takeover && of.shard == shard && matches!(of.ending, Ending::Tenure { .. })
    };
    let take_of = |shard: u32| {
        let mut incarnations = report.degraded.restarts.incarnations.iter();
        let take = incarnations.find(|of| served(of, shard));
        take.expect("a takeover that served").clone()
    };
    let bound = (u64::from(report.config.shape.objects) + 1) * super::degraded::SETTLE_ROUNDS;
    let mut partitioned = widened.clone();
    let (first, step) = (kept + 1, (resumed - kept - 1) / 4);
    let rows = [0, 1, 2, 3].map(|part| {
        let to = match part {
            3 => resumed,
            _ => first + (part + 1) * step,
        };
        (1, first + part * step, to)
    });
    assert!(
        rows.iter().all(|&(_, from, to)| to - from <= bound),
        "{rows:?}"
    );
    partitioned.hosts.sweeps.splice(0..1, rows);
    // Each copy stands a round after the one before it with a returned row of its own, logged after the window's
    // firing: the firing judgment binds one run that acquired a tenure to one returned row of its round, shard and
    // host.
    let mut copy = take_of(1);
    copy.sent.clear();
    let of_s0 = (copy.round, copy.shard, copy.host);
    let mut rows = report.hosts.takeovers.iter();
    let row = rows.find(|row| row.refused.is_none() && (row.round, row.shard, row.host) == of_s0);
    let row = row.expect("the returned takeover of s0");
    for _ in 0..3 {
        copy.round += 1;
        partitioned.hosts.takeovers.push(hosts::Attempt {
            round: copy.round,
            firings: report.degraded.firings.len(),
            ..row.clone()
        });
        (partitioned.degraded.restarts.incarnations).push(copy.clone());
    }

    let mut foreign = report.clone();
    let (standby, host) = (
        report.shards[S5].placement.standby,
        report.shards[S5].standby,
    );
    assert_eq!((report.shards[S5].owner.get(), host.get()), (H4, H1));
    let mut made = take_of(2);
    let Ending::Tenure { tenure, .. } = made.ending else {
        unreachable!("a takeover that served");
    };
    made.shard = report.shards[S5].placement.shard.get();
    (made.host, made.actor) = (host.get(), owner_actor(standby));
    made.volume = report.shards[S5].placement.volume;
    made.sent.clear();
    foreign.hosts.sweeps[1].0 = made.shard;
    // The made takeover's returned row, logged after the window's firing as the cell's third is, and a witness
    // addressed on its host by its round, counted as the fleet counts each witness it writes a row for: the firing
    // judgment binds each takeover that acquired a tenure to a returned row, and each returned row to a witness.
    let of_s1 = (made.round, 2, H3);
    let mut rows = report.hosts.takeovers.iter();
    let row = rows.find(|row| row.refused.is_none() && (row.round, row.shard, row.host) == of_s1);
    let returned = hosts::Attempt {
        shard: made.shard,
        host: made.host,
        firings: report.degraded.firings.len(),
        ..row.expect("the returned takeover of s1").clone()
    };
    foreign.hosts.takeovers.push(returned);
    let mut witnesses = report.hosts.addressed_witnesses.iter();
    let witness =
        witnesses.find(|&&(at, host, shard, _)| at <= made.round && (shard, host) == (2, H3));
    let &(at, .., target) = witness.expect("a witness addressed for s1's takeover by its round");
    (foreign.hosts.addressed_witnesses).push((at, made.host, made.shard, target));
    foreign.hosts.addressed += 1;
    foreign.degraded.restarts.incarnations.push(made);
    let recoveries = &report.shards[1].recoveries;
    let recovery = recoveries.iter().find(|of| of.tenure == tenure);
    let recovery = *recovery.expect("the recovery of s1's takeover");
    (foreign.shards[S5].recoveries).push(Recovered { host, ..recovery });

    let copies = [("partitioned", partitioned), ("foreign", foreign)];
    let read = copies
        .iter()
        .map(|(copy, report)| (*copy, hosts::expected(report)));
    let other: Vec<_> = read.filter(|(_, verdict)| *verdict != missing).collect();
    assert!(
        other.is_empty(),
        "copies whose made rows fill the gap: {other:?}"
    );
}

/// The passing root-1 run of the outage takeover cell, a copy of it without the taken shard's refused takeovers
/// from the round s1's sweep ended in to the last one that ran at most four rounds past it, and that takeover's
/// round. The copy's gap between the refused takeovers is wider than the sweeps of s0 and s1, and it reads the
/// witness `takeover-refused-in-store-outage` missing.
fn outage_with_a_wider_gap() -> (Report, Report, u64) {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Outage));
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let [(1, ..), (2, _, to)] = report.hosts.sweeps[..2] else {
        panic!("the sweeps of s0 and s1: {:?}", report.hosts.sweeps);
    };
    let taken = hosts::TAKEN as u32 + 1;
    let incarnations = report.degraded.restarts.incarnations.iter();
    let ran = incarnations.filter(|of| of.takeover && of.shard == taken);
    let reached = ran.map(|of| of.round).filter(|&round| round <= to + 4);
    let resumed = reached.max().expect("a refused takeover");
    let widened = without_refused_takeovers(&report, to..resumed);
    let missing = Verdict::Unrun(hosts::TAKEOVER_REFUSED);
    assert_eq!(hosts::expected(&widened), missing);
    (report, widened, resumed)
}

/// A sweep row fills the gap between the outage's refused takeovers only when it starts in the round its recovery
/// ended in or, where that is later, in the round the row before it in the log states as its end. On root 1 the
/// recoveries of H3's takeovers of s0 and s1 ended in one round: the loop swept s0's from that round and s1's from
/// the round s0's sweep ended in, and the run passes. `relocated` moves s1's row two rounds later at its length,
/// in the copy without the refused takeovers past the row's end (`outage_with_a_wider_gap`), and s0's row keeps
/// its end.
/// In `early`, moving the takeovers one round earlier preserves `Verdict::Pass`; also moving s0's row start to `first - 1` yields `missing`.
/// Each moved row starts after its takeover and within two rounds of the
/// takeover or the sweep before it, and lasts at most the rounds a sweep may. One clause of the row's judgment
/// reads the round a sweep started in (`oracles::sweep_start` in `oracles::recovery_sweep`), and each copy passes
/// every rule of the outcome and stops at the witness.
#[test]
fn a_sweep_row_fills_the_gap_only_from_its_recoverys_end_or_the_end_the_row_before_it_states() {
    let (report, widened, _) = outage_with_a_wider_gap();
    let missing = Verdict::Unrun(hosts::TAKEOVER_REFUSED);
    let [(1, first, ended), (2, then, to)] = report.hosts.sweeps[..2] else {
        panic!("the sweeps of s0 and s1: {:?}", report.hosts.sweeps);
    };
    assert_eq!(ended, then, "s1's sweep starts as s0's ends");
    let recoveries = [0, 1].map(|at| report.shards[at].recoveries.last());
    let rounds = recoveries.map(|of| of.expect("a takeover's recovery").rounds);
    let crashed = report.hosts.fired[0].expect("the crash of H0");
    assert_eq!(rounds.map(|rounds| crashed + rounds), [first, first]);

    let mut relocated = widened;
    relocated.hosts.sweeps[1] = (2, then + 2, to + 2);

    let taken = hosts::TAKEN as u32 + 1;
    let incarnations = report.degraded.restarts.incarnations.iter();
    let ran = incarnations.filter(|of| of.takeover && of.shard == taken);
    let ran: Vec<u64> = (ran.map(|of| of.round))
        .filter(|&round| round < first)
        .collect();
    let free = ran.windows(2).rposition(|pair| pair[0] + 1 < pair[1]);
    let free = free.expect("a round with no refused takeover before the gap");
    let moved = &ran[free + 1..];
    assert_eq!(
        moved.last(),
        Some(&(first - 1)),
        "takeovers {ran:?}, sweep {first}"
    );
    let mut early = report.clone();
    let incarnations = early.degraded.restarts.incarnations.iter_mut();
    for of in incarnations.filter(|of| of.takeover && of.shard == taken) {
        of.round -= u64::from(moved.contains(&of.round));
    }
    assert_eq!(hosts::expected(&early), Verdict::Pass);
    early.hosts.sweeps[0] = (1, first - 1, ended);

    let copies = [("relocated", relocated), ("early", early)];
    let read = copies
        .iter()
        .map(|(copy, report)| (*copy, hosts::expected(report)));
    let other: Vec<_> = read.filter(|(_, verdict)| *verdict != missing).collect();
    assert!(
        other.is_empty(),
        "copies whose moved row still fills the gap: {other:?}"
    );
}

/// The limit of a sweep row's judgment. A report states the round a sweep ended in by its row alone, so a row
/// lengthened inside the rounds a sweep may last still fills the gap between the outage's refused takeovers, and
/// so does the row after it when it starts at the end the longer row states. Both copies stand on the copy
/// without the refused takeovers past s1's sweep (`outage_with_a_wider_gap`), which reads the witness missing.
/// `lengthened` ends s1's row two rounds before the first takeover that copy kept. `pushed` ends s0's row two
/// rounds later and moves s1's row to start there, at its length. Each reads `Pass`: the length bound and the
/// start of the row after it (`oracles::sweep_start`) are the clauses that read a row's end, and both hold. A
/// report the fleet writes holds the rounds its sweeps ended in. A judgment that refuses these copies needs a
/// record of a sweep's end outside its row, and this test then reads the witness missing for both.
#[test]
fn a_sweep_row_lengthened_inside_its_length_bound_still_fills_the_refused_takeovers_gap() {
    let (report, widened, resumed) = outage_with_a_wider_gap();
    let [(1, first, ended), (2, then, to)] = report.hosts.sweeps[..2] else {
        panic!("the sweeps of s0 and s1: {:?}", report.hosts.sweeps);
    };
    let bound = (u64::from(report.config.shape.objects) + 1) * super::degraded::SETTLE_ROUNDS;

    let mut lengthened = widened.clone();
    lengthened.hosts.sweeps[1].2 = resumed - 2;
    assert!(to < resumed - 2 && resumed - 2 - then <= bound);

    let mut pushed = widened;
    pushed.hosts.sweeps[0].2 = ended + 2;
    pushed.hosts.sweeps[1] = (2, then + 2, to + 2);
    assert!(ended + 2 - first <= bound);

    for (copy, report) in [("lengthened", lengthened), ("pushed", pushed)] {
        assert_eq!(hosts::expected(&report), Verdict::Pass, "{copy}");
    }
}

/// CAS-BEFORE-DEVICE control: the host that takes s0 over starts its fencer's device before its standby's view
/// period, while the record still names H0 owner and before any takeover write. The fencer's connect records that
/// record and the period's write log, and the assertion the period makes once `host::stand_by` returns, the one that
/// judges every takeover, panics.
#[test]
#[should_panic(expected = "the first device call follows its own acknowledged takeover write")]
fn a_device_command_before_the_takeover_write_fails_the_standby_periods_assertion() {
    let _ = run(&Config::host_loss(1).hostile(Plant::EarlyDevice, 0));
}

/// CAS-BEFORE-DEVICE control of the period's own write log: s5's record already names H1, its standby, owner with
/// no standby, as a takeover write that committed with an unknown reply leaves it, and H1's fencer starts its device
/// before the period of H1's next witness (plant `EarlyDevice`). The connect meets a record that names the taking
/// host, and the period has no acknowledged write of its own, so the assertion the period makes once
/// `host::stand_by` returns panics. A check of the record alone passes this call.
#[test]
#[should_panic(expected = "the first device call follows its own acknowledged takeover write")]
fn a_device_call_under_a_record_that_names_the_taker_fails_the_periods_assertion_without_its_own_acknowledged_write()
 {
    let (at, member) = (5, 1);
    let config = Config::host_loss(1).hostile(Plant::EarlyDevice, at as u32);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let _ = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let before = fleet.record_now(at);
        let taken = ShardRecord {
            owner: fleet.topology.members[member].host,
            standby: None,
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &taken);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (before.active, witness, 0))
    });
}

/// A period whose witness lapsed and whose role read ends the process clears the process's `Standby` status, as a
/// period with a fresh witness does: s5's record is rewritten to name H1, its waiting standby, owner, and a witness
/// that lapsed reaches H1's period. The period ends at its role read: the fleet counts the
/// lapse and no attempt, queues the next incarnation, and H1's `Standby` status is gone before the next host turn
/// could publish it.
#[test]
fn a_lapsed_period_that_ends_at_its_role_read_ends_the_standby_status() {
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
        let before = fleet.record_now(at);
        let taken = ShardRecord {
            owner: fleet.topology.members[member].host,
            standby: None,
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &taken);
        let lapsed = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: 0,
        };
        fleet.take_over(live, slots, member, (before.active, lapsed, 0))?;
        assert_eq!((fleet.log.lapsed, fleet.log.lapsed_acted), (1, 0));
        assert!(fleet.log.takeovers.is_empty(), "{:?}", fleet.log.takeovers);
        assert!(
            fleet.refused.contains_key(&(at, member)),
            "the next incarnation is queued"
        );
        assert_eq!(
            fleet.cells[at].waiting, None,
            "the ended process published a Standby status"
        );
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// The CAS-BEFORE-DEVICE check's directed rows: a device call follows the committed takeover
/// only when the record names the taking host owner with no standby and the period's own last write of the shard
/// record had an acknowledged `Committed` reply. A takeover write whose reply was unknown and that committed leaves
/// the record naming the host, and a device call after it fails the check, which the record alone would pass.
#[test]
fn a_device_call_after_a_committed_but_unknown_takeover_write_fails_the_cas_before_device_check() {
    use crate::failover::records::Host;
    let (host, other) = (Host::new(H5).unwrap(), Host::new(H0).unwrap());
    assert!(super::owners::follows(Some((host, None)), host, true));
    // The period's write log over a store whose next write times out with its commit: the record changes and the
    // log reads the write unacknowledged.
    use crate::storage::store::sim::{ActorFaults, Faulted, Shared};
    use crate::storage::store::{Key, Outcome, Store, Write};
    let store = Shared::new();
    let faults = std::rc::Rc::new(std::cell::RefCell::new(ActorFaults::default()));
    faults
        .borrow_mut()
        .arm_write(0, Arm::Timeout { commit: true });
    let acked = super::owners::Acked::default();
    let mut logged = super::owners::AckLogged {
        inner: Faulted {
            inner: store.clone(),
            actor: 0,
            faults,
        },
        log: &acked,
    };
    let shard = crate::net::ownership::Shard::new(1).unwrap();
    let outcome = Store::write(&mut logged, &Key::Shard(shard), &Write::Create(vec![1]));
    assert_eq!(outcome, Outcome::Unknown);
    assert!(
        store.0.borrow().current(&Key::Shard(shard)).is_some(),
        "the write committed"
    );
    assert!(!acked.last_acknowledged(shard));
    let unknown =
        "a device call followed a takeover write whose reply was unknown and that committed";
    assert!(
        !super::owners::follows(Some((host, None)), host, false),
        "{unknown}"
    );
    assert!(
        !super::owners::follows(Some((other, Some(host))), host, true),
        "the lost owner's record"
    );
    assert!(
        !super::owners::follows(Some((host, Some(other))), host, true),
        "a standby still named"
    );
    assert!(
        !super::owners::follows(None, host, true),
        "no record of the shard"
    );
}

/// A takeover that unwinds fails its standby's view period. `host::stand_by` contains the unwind of s0's standby,
/// whose store unwinds at the takeover's compare-and-swap, and ends `Rerun(Unwound)`; the period asserts outside
/// that boundary that no takeover unwound.
#[test]
#[should_panic(expected = "the takeover unwound")]
fn a_takeover_that_unwinds_inside_the_standbys_view_period_fails_the_period() {
    let config = Config::host_loss(1);
    let (fleet, _draws) = hosted(&config);
    let cell = &fleet.cells[0];
    let member = cell.placement.standby;
    let (pair, local) = cell.local_of(member).expect("the standby's local record");
    let grounds = Grounds::shared(fleet.share_on(member));
    let witness = crate::failover::detect::host::Revalidated {
        shard: cell.placement.shard,
        target: crate::failover::retire::Target::of(&fleet.record_now(0)),
        until_us: u64::MAX,
    };
    let acked = owners::Acked::default();
    let store = owners::AckLogged {
        inner: super::tests::Unwinding(fleet.store.clone()),
        log: &acked,
    };
    let log = fleet.hosts[member].log.clone();
    let mut client =
        crate::storage::store::Client::open(store, log).expect("a host's store client");
    let persist = |_| Ok(local.0.clone().expect("the standby's local record"));
    let standby = fleet.topology.members[member].host;
    assert!(super::super::fence_ahead(
        &fleet.store,
        cell.placement.shard,
        standby
    ));
    let mut plane = fleet.takeover_plane(0, member);
    let (round, run, mut settling) = fleet.period(member, 0);
    let _ = owners::stand_by(
        (cell, fleet.topology.members[member], pair),
        ((round, run, &mut settling), &fleet.store),
        &grounds,
        (&mut client, &mut plane, &local),
        (Some((witness, 0)), false, Some(&acked)),
        persist,
    );
}

/// A host scenario runs no reconciler, so its settle check stays unrun, except that a tenure no fault deposed
/// that ended with an authority other than `Serving` fails it, and the credit reads that failure.
#[test]
fn a_host_scenario_fails_a_tenure_that_stopped_serving_with_no_fault_deposing_it() {
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let unrun = Verdict::Unrun(oracles::NO_RECONCILER);
    assert_eq!(fleet.report(&live, 0, Vec::new()).verdicts.settles, unrun);
    fleet.cells[3].withdrawals = 1;
    let report = fleet.report(&live, 0, Vec::new());
    let withdrawn = Some("a tenure that no fault deposed stopped serving");
    assert_eq!(report.verdicts.settles.rule(), withdrawn);
    assert_eq!(report.credit().rule(), withdrawn);
}

/// H3's agent tracks the peers its synced records name. Once those records omit s5, H3 tracks no row for H4 and H1,
/// s5's owner and standby, which are placed in its zone and still send it heartbeats: its agent refuses them
/// `Sender` and the fleet counts none of them as a refused input. A heartbeat of H0 whose tag has one bit flipped
/// counts one, and so does a heartbeat whose sender the zone does not place, which the agent also refuses `Sender`.
/// A heartbeat that names the untracked H4 with its last byte flipped authenticates to no key and counts one, beside
/// an unplaced sender's in the same round.
#[test]
fn a_refused_heartbeat_counts_unless_a_placed_peer_the_receiver_tracks_no_row_for_sent_it() {
    use crate::failover::detect::beat::{self, BeatKey, Header};
    const H2: u64 = 1003;
    const H4: u64 = 1005;
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let host = |id: u64| Host::new(id).unwrap();
    let (h3, h4) = (host(H3), host(H4));
    let mut round = |fleet: &mut Fleet<'_>| {
        fleet.host_round(&mut live);
        fleet.round += 1;
        fleet.log.refused
    };
    let tracked = |fleet: &Fleet<'_>| -> Vec<u64> {
        let watch = fleet.hosts[3].agent.as_ref().unwrap().watch();
        let peers = fleet.topology.members.iter().map(|of| of.host);
        let tracked = peers.filter(|&peer| watch.liveness(peer).is_some());
        tracked.map(Host::get).collect()
    };
    assert_eq!(round(&mut fleet), 0);
    assert_eq!(tracked(&fleet), [H0, H1, H2, H4, H5]);
    let named = |record: &ShardRecord| record.owner == h4 || record.standby == Some(h4);
    fleet.hosts[3].records.retain(|record| !named(record));
    fleet.sync(3);
    assert_eq!(round(&mut fleet), 0);
    assert_eq!(tracked(&fleet), [H0, H2, H5], "s5's hosts lose their rows");
    let due = fleet.hosts[3].inbox.len();
    assert!(due >= 1, "H4 turned after H3: {due} heartbeats wait");
    assert_eq!(round(&mut fleet), 0, "heartbeats of H1 and H4, untracked");
    let sealed = |sender: u64| {
        let header = Header {
            host: host(sender),
            boot: [7; 16],
            booted_at_us: 1,
            sequence: 1,
            ack: 0,
            io: 0,
            completions: 0,
            pending: 0,
            ack_boot: [0; 16],
            healthy: true,
        };
        let key = BeatKey::derive(&hosts::host_key(header.host));
        let mut bytes = vec![0; beat::MAX_LEN];
        let len = beat::encode(&header, &[], h3, &key, &mut bytes).unwrap();
        bytes.truncate(len);
        bytes
    };
    // A forged heartbeat that names an untracked placed peer authenticates to no key, so it counts, and it hides no
    // other refusal of its round.
    let mut forged = sealed(H4);
    *forged.last_mut().unwrap() ^= 1;
    let at = fleet.round;
    fleet.hosts[3].inbox.push((at, forged));
    fleet.hosts[3].inbox.push((at, sealed(H5 + 1)));
    assert_eq!(
        round(&mut fleet),
        2,
        "a forged untracked peer and an unplaced sender"
    );

    let mut forged = sealed(H0);
    *forged.last_mut().unwrap() ^= 1;
    let at = fleet.round;
    fleet.hosts[3].inbox.push((at, forged));
    assert_eq!(round(&mut fleet), 3, "a heartbeat whose tag fails");

    let unplaced = H5 + 1;
    assert!(fleet.member_of(host(unplaced)).is_none());
    let at = fleet.round;
    fleet.hosts[3].inbox.push((at, sealed(unplaced)));
    assert_eq!(round(&mut fleet), 4, "a sender the zone does not place");
    assert_eq!(round(&mut fleet), 4);
}

/// The fleet's nomination queue keeps, for each standby process, the witness a production link inbox keeps. The
/// same witnesses go in the same order to `Fleet::deliver` and to one `host::link::Inbox` per volume: one that
/// expires earlier than the queued witness, one that expires with it and one that expires later, on two volumes of
/// H3 in turn. After each delivery the queue's witness for the volume equals the inbox's. An entry whose witness is
/// replaced keeps its place in the queue and takes the turn time of the new witness, and an entry whose witness
/// outlasts a later delivery keeps its own.
#[test]
fn the_nomination_queue_keeps_the_witness_a_link_inbox_keeps() {
    use crate::failover::detect::host::Revalidated;
    use crate::failover::retire::Target;
    use crate::host::link::{Inbound, Inbox};
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let records = &fleet.hosts[3].records;
    let (s0, s3) = (records[0], records[3]);
    assert_ne!(s0.active, s3.active);
    let witness = |record: &ShardRecord, until_us: u64| Revalidated {
        shard: record.shard,
        target: Target::of(record),
        until_us,
    };
    let volumes = [s0.active, s3.active];
    let inboxes = [Inbox::default(), Inbox::default()];
    // Each delivery: the volume's index, the witness, the turn time and the turn time its entry holds afterwards.
    let deliveries = [
        (0, witness(&s0, 100), 1, 1),
        (1, witness(&s3, 50), 2, 2),
        (0, witness(&s0, 90), 3, 1),
        (0, witness(&s3, 100), 4, 4),
        (1, witness(&s3, 60), 5, 5),
        (0, witness(&s0, 120), 6, 6),
        (1, witness(&s3, 55), 7, 5),
        (0, witness(&s0, 110), 8, 6),
    ];
    for (step, (at, delivered, turn, kept_turn)) in deliveries.into_iter().enumerate() {
        fleet.deliver(3, volumes[at], delivered, turn);
        assert!(inboxes[at].deliver(Inbound::Nominate(delivered)));
        let queued: Vec<_> = fleet.nominated.iter().copied().collect();
        let places: Vec<_> = queued.iter().map(|(of, on, ..)| (*of, *on)).collect();
        let expected = [(3, volumes[0]), (3, volumes[1])];
        assert_eq!(places, expected[..queued.len()], "step {step}");
        let (.., kept, held_turn) = queued[at];
        let inbox = inboxes[at].hold();
        assert_eq!(*inbox, [Inbound::Nominate(kept)], "step {step}");
        assert_eq!(held_turn, kept_turn, "step {step}");
    }
    for (at, inbox) in inboxes.iter().enumerate() {
        assert_eq!(inbox.nomination(), Some(fleet.nominated[at].2));
    }
}

/// The one-owner controls of the host loss over its root-1 evidence: a second host's activation of s0's takeover
/// tenure, as plant `TwinStart` logs it, fails by the twin-tenure rule, and the takeover's activation moved to H5
/// by the unnamed-tenure rule. The scheduled case runs the live `TwinStart` plant ([`twin_start_on`]) on root 1.
#[test]
fn host_loss_controls_fail_one_owner_by_a_twin_start_and_a_moved_activation() {
    let config = Config::host_loss(1);
    let evidence = passing(&config).evidence;
    let unaltered = oracles::one_owner(&evidence.histories, &evidence.activations);
    assert_eq!(unaltered, Verdict::Pass);

    let mut twinned = evidence.activations.clone();
    let taken = (evidence.activations.iter())
        .find(|(shard, _, host, _)| shard.get() == 1 && host.get() == H3)
        .expect("s0's takeover activation");
    twinned.push((taken.0, taken.1, Host::new(H5).unwrap(), BringUp::Served));
    let rule = oracles::one_owner(&evidence.histories, &twinned).rule();
    assert_eq!(rule, Some("two hosts activated one tenure"));

    let mut moved = evidence.activations.clone();
    let successor = (moved.iter_mut())
        .find(|(shard, _, host, _)| shard.get() == 1 && host.get() == H3)
        .expect("s0's takeover activation");
    successor.2 = Host::new(H5).unwrap();
    let rule = oracles::one_owner(&evidence.histories, &moved).rule();
    let unnamed = "a tenure activated that no record version names for its host";
    assert_eq!(rule, Some(unnamed));
}

#[test]
fn a_host_loss_log_with_a_generation_raised_after_the_loss_fails_the_volume_check() {
    let evidence = passing(&Config::host_loss(1)).evidence;
    let unaltered = oracles::keeps_volume(
        &evidence.histories,
        evidence.volumes,
        1,
        &oracles::Losses::default(),
    );
    assert_eq!(unaltered, Verdict::Pass);
    let mut raised = evidence.histories.clone();
    let last = raised[0].1.last_mut().expect("s0's record");
    let next = last.generation.get() + 1;
    last.generation = crate::net::ownership::ShardGeneration::new(next).unwrap();
    let rule =
        oracles::keeps_volume(&raised, evidence.volumes, 1, &oracles::Losses::default()).rule();
    let moved = "a generation or an active volume changed with no volume lost";
    assert_eq!(rule, Some(moved));
}

/// The host-share controls of the host loss over its root-1 evidence, at H3, which takes s0 and s1 over and holds
/// three roles: its shares built over one owner, as plant `WholeShare` builds them at member 3, fail by the roles
/// rule at H3, and its peak reads raised past twice its share, as plant `UnchargedRead` charges them at member 3,
/// fail by the reads rule at H3. The scheduled case runs the live plants ([`host_share_controls_on`]) on root 1.
#[test]
fn host_loss_controls_fail_the_host_share_by_its_roles_and_by_its_reads() {
    let report = passing(&Config::host_loss(1));
    assert_eq!(report.verdicts.within_share, Verdict::Pass);
    let judged = |edit: &dyn Fn(&mut oracles::HostUse)| {
        let mut used = report.evidence.host_use.clone();
        assert_eq!(oracles::within_share(&used), Verdict::Pass);
        let taker = used.iter_mut().find(|used| used.host.get() == H3);
        edit(taker.expect("H3's use"));
        oracles::within_share(&used)
    };
    let roles = "a host's roles exceed the owners its recovery share divides over";
    let whole = judged(&|used| used.shares.iter_mut().for_each(|share| share.owners = 1));
    assert_eq!(
        whole,
        Verdict::Fail(roles, "host 1004 roles 3 owners 1".into())
    );
    let uncharged = judged(&|used| {
        let most = used
            .shares
            .iter()
            .map(|share| share.bytes)
            .max()
            .unwrap_or(0);
        used.peak_bytes = most.saturating_mul(2) + 1;
    });
    let reads = "a host's recovery reads passed twice its share";
    assert_eq!(
        uncharged,
        Verdict::Fail(reads, "host 1004 read 8388609 of 4194304".into())
    );
}

/// The live host-share and twin-start controls of the host loss on `root`. Both host-share plants name member 3,
/// which is H3, and each fails its rule at H3.
pub(super) fn host_share_controls_on(root: u64) {
    let config = Config::host_loss(root);
    let whole = hostile(config, Plant::WholeShare, 3);
    assert_eq!(
        whole.verdicts.within_share,
        Verdict::Fail(oracles::ROLES, "host 1004 roles 3 owners 1".into())
    );
    let uncharged = hostile(config, Plant::UnchargedRead, 3);
    let Verdict::Fail(rule, at) = &uncharged.verdicts.within_share else {
        panic!("{}", uncharged.summary());
    };
    assert_eq!(*rule, oracles::READS);
    assert!(at.starts_with("host 1004 read "), "{at}");
    twin_start_on(root);
}

/// The live `TwinStart` control on `root`: a second host starts s0's takeover tenure, and the one-owner check fails by
/// the twin-tenure rule.
fn twin_start_on(root: u64) {
    let twin = hostile(Config::host_loss(root), Plant::TwinStart, 0);
    assert_eq!(twin.hosts.twin_started, 1);
    assert_eq!(twin.verdicts.one_owner.rule(), Some(oracles::TWIN_TENURE));
}

/// Fast witnesses of the host loss's retention, untouched-shard and removed-crash controls, each the root-1 report
/// altered as its plant alters a run: s1's sweep after its takeover one object short (`RestoredEntryMiss`) fails the
/// retained-set check; that sweep skipped, with the history's judgment that no GET served a retained entry
/// (`SkippedSweep`), reads the check `Unrun` and so the credit; one neighbour GET refused (`NeighborRefusal`) fails
/// the untouched-shard check; and no crash, no host loss, no takeover and no neighbour GET (`NoCrashEpisode`) reads
/// the volume check and the untouched-shard check `Unrun` and leaves the credit `Unrun` on the takeover witness,
/// which the credit reads ahead of those two. The scheduled case runs the live controls
/// ([`host_loss_retention_controls_on`]) on root 1 and asserts what each plant stores.
#[test]
fn host_loss_controls_fail_retention_and_untouched_shards_and_a_removed_crash_reads_unrun() {
    let report = passing(&Config::host_loss(1));
    let judged = |edit: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    assert_eq!(judged(&|_| {}).verdicts, report.verdicts);
    fn last_sweep(report: &mut Report) -> &mut Option<(u32, u32)> {
        let last = report.shards[1].recoveries.last_mut();
        &mut last.expect("s1's recoveries").sweep
    }
    let last = report.shards[1].recoveries.last();
    let eligible = last.and_then(|last| last.sweep).expect("s1's last sweep").0;
    let missed = judged(&|report| *last_sweep(report) = Some((eligible, eligible - 1)));
    let unserved = Verdict::Fail(
        "a retained entry was not served its exact bytes at the recovered tenure",
        format!("shard 2 served {} of {eligible}", eligible - 1),
    );
    assert_eq!(missed.verdicts.retained, unserved);
    let skipped = judged(&|report| {
        *last_sweep(report) = None;
        report.shards[1].judged = oracles::Judged::Unserved(NEVER_SERVED);
    });
    let unswept = Verdict::Unrun("the retained-set sweep did not run");
    assert_eq!(skipped.verdicts.retained, unswept);
    assert_eq!(skipped.credit(), unswept);

    let refused = judged(&|report| report.evidence.neighbour_gets[0].1 = false);
    let rule = refused.verdicts.untouched.rule();
    let unserved = "an untouched shard did not serve a request its object's bytes";
    assert_eq!(rule, Some(unserved));

    let none = judged(&|report| {
        report.hosts.takeovers.clear();
        report.hosts.host_losses = 0;
        report.takeovers = 0;
        report.crashes = 0;
        report.evidence.neighbour_gets.clear();
        report.evidence.overlapped = 0;
    });
    let no_crash = Verdict::Unrun("no crash episode ran");
    assert_eq!(none.verdicts.keeps_volume, no_crash);
    let no_neighbour = Verdict::Unrun("no request reached an untouched shard during a recovery");
    assert_eq!(none.verdicts.untouched, no_neighbour);
    assert_eq!(none.credit(), Verdict::Unrun("witness takeovers missing"));
}

/// The live retention, untouched-shard and removed-crash controls of the host loss on `root`.
pub(super) fn host_loss_retention_controls_on(root: u64) {
    let config = Config::host_loss(root);
    let missed = hostile(config, Plant::RestoredEntryMiss, 1);
    let unserved = Verdict::Fail(
        "a retained entry was not served its exact bytes at the recovered tenure",
        "shard 2 served 6 of 7".into(),
    );
    assert_eq!(missed.verdicts.retained, unserved);
    let skipped = hostile(config, Plant::SkippedSweep, 1);
    // The skipped sweep leaves s1's retained entries unserved in its history, and the check reads the sweep first.
    let never_served = oracles::Judged::Unserved(NEVER_SERVED);
    assert_eq!(skipped.shards[1].judged, never_served);
    let unswept = Verdict::Unrun("the retained-set sweep did not run");
    assert_eq!(skipped.verdicts.retained, unswept);
    assert_eq!(skipped.credit(), unswept);

    let refused = hostile(config, Plant::NeighborRefusal, 0);
    let rule = refused.verdicts.untouched.rule();
    let unserved = "an untouched shard did not serve a request its object's bytes";
    assert_eq!(rule, Some(unserved));

    let none = run(&config.hostile(Plant::NoCrashEpisode, 0)).unwrap();
    // Two verdicts stay open behind the missing takeover witness, which the credit reads first.
    let no_crash = Verdict::Unrun(oracles::NO_CRASH);
    assert_eq!(none.verdicts.keeps_volume, no_crash);
    let no_neighbour = Verdict::Unrun(oracles::NO_NEIGHBOUR);
    assert_eq!(none.verdicts.untouched, no_neighbour);
    assert_eq!(none.credit(), Verdict::Unrun("witness takeovers missing"));
    assert_eq!((none.takeovers, none.hosts.host_losses), (0, 0));
    assert_eq!(none.evidence.overlapped, 0);
}

/// A host-loss tape replayed under a shape of more objects is refused at its first changed candidate set, on root 1;
/// the scheduled case runs the host loss again on root 3, replays it to an equal report and digest, and keeps the
/// first arrival's draws in a run of one request.
#[test]
fn a_host_loss_tape_replayed_under_more_objects_is_refused_at_its_candidates() {
    a_tape_replayed_under_more_objects_is_refused_at_its_candidates(&Config::host_loss(1));
}

fn a_tape_replayed_under_more_objects_is_refused_at_its_candidates(config: &Config) {
    let report = passing(config);
    let mut fuller = *config;
    fuller.shape.objects = 9;
    let recording = Recording {
        identity: fuller.identity(),
        tape: report.tape.clone(),
    };
    match replay(&fuller, &recording) {
        Err(Stopped::Choice(refusal)) => {
            assert_eq!(refusal.error, crate::sim::choice::ChoiceError::Candidates);
        }
        other => panic!("{other:?}"),
    }
}

pub(super) fn a_host_loss_replays_its_recording_and_an_extra_arrival_moves_no_other_decision_on(
    root: u64,
) {
    let config = Config::host_loss(root);
    let report = passing(&config);
    assert_eq!(run(&config).as_ref(), Ok(&report));
    let replayed = replay(&config, &report.recording()).expect("the recording replays");
    assert_eq!((&replayed, replayed.digest()), (&report, report.digest()));
    a_tape_replayed_under_more_objects_is_refused_at_its_candidates(&config);

    let one = passing(&Config {
        requests: 1,
        ..config
    });
    let arrivals = &report.hosts.arrivals;
    assert_eq!(arrivals.len(), 2);
    assert_eq!(
        one.hosts.arrivals,
        arrivals[..1],
        "the first arrival keeps its draws"
    );
    assert_eq!(
        one.hosts.boot, report.hosts.boot,
        "the boot order keeps its draws"
    );
    assert_eq!(
        one.hosts.fired, report.hosts.fired,
        "every episode fires at its round"
    );
    assert_eq!(one.hosts.takeovers, report.hosts.takeovers);
    assert_eq!(one.evidence.histories, report.evidence.histories);
}

/// H0's isolation has no heal, so its loss ends when another tenure serves each shard H0 held. The loss then
/// stays open through the three takeovers: a GET at a takeover's load start to a shard the open loss names is
/// judged by its refusal alone, and a watch covers every other GET the untouched check judges.
#[test]
fn an_isolation_with_no_heal_keeps_its_loss_open_until_each_shard_is_taken_over() {
    let mut script = Scenario::OwnerIsolation.episodes(false);
    script[0].heal = None;
    let report = scripted(&Config::owner_isolation(1), script);
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
}

/// H0 pauses, its three shards are taken over, and H0 then crashes for good while its three deposed tenures are
/// still live. The crash drops them, so the run ends with no deposed tenure left serving and none withdrawn, and
/// the pause's heal leaves the crashed host down.
#[test]
fn a_crash_drops_the_deposed_tenures_of_its_host() {
    use super::faults::Pattern;
    let mut script = Scenario::OwnerPause.episodes(false);
    script.push(Episode {
        trigger: Trigger::After(Pattern::TakeOver, 3),
        scope: vec![0],
        action: Action::Crash,
        heal: None,
    });
    let report = scripted(&Config::owner_pause(1), script);
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    // The run carries the scripted mark, so the alarm oracle reads it as a run with no expected set.
    assert_eq!(report.alarms(), Verdict::Unrun(alarms::NOT_JUDGED));
    let log = &report.hosts;
    assert_eq!((log.unwithdrawn, log.withdrawals.len()), (0, 0));
    let withdrawn = Verdict::Unrun("witness withdrawn missing");
    assert_eq!(hosts::expected(&report), withdrawn);
}

/// A crash or a pause ends at once, a cut with a heal at its heal round whatever tenure serves, a cut with no heal
/// only when another tenure serves each lost shard, and a crash of standbys alone only once its repair settled.
#[test]
fn the_cause_of_a_loss_ends_by_its_kind() {
    use super::hosts::Ends;
    for moved in [false, true] {
        assert!(Ends::Hosts.reached(0, moved, false));
        assert!(!Ends::Heal(5).reached(4, moved, true));
        assert!(Ends::Heal(5).reached(5, moved, false));
        assert_eq!(Ends::Takeover.reached(u64::MAX, moved, !moved), moved);
        assert!(!Ends::Repair.reached(u64::MAX, moved, false));
        assert!(Ends::Repair.reached(0, moved, true));
    }
}

#[test]
fn the_legal_profile_admits_no_hostile_kind_and_a_hostile_run_names_its_kind() {
    for hostile in Hostile::ALL {
        assert!(!Kind::Hostile(hostile).admitted(Profile::Legal));
        assert!(!Kind::Hostile(hostile).admitted(Profile::Hostile(Plant::TwinTenure, 0)));
        assert!(Kind::Hostile(hostile).admitted(Profile::Arm(hostile)));
        for other in Hostile::ALL.into_iter().filter(|other| *other != hostile) {
            assert!(!Kind::Hostile(hostile).admitted(Profile::Arm(other)));
        }
    }
    let legal = [
        Kind::Crash,
        Kind::Pause,
        Kind::LinkDrop,
        Kind::Delay,
        Kind::Partition,
        Kind::Isolation,
        Kind::StoreArm,
        Kind::StoreOutage,
        Kind::Volume,
        Kind::OperatorRelease,
        Kind::StoreLatency,
        Kind::PlaneOutage,
        Kind::Handoff,
        Kind::Telemetry,
        Kind::Attachment,
    ];
    assert!(legal.iter().all(|kind| kind.admitted(Profile::Legal)));
    // The reconciler's aimed read is a kill fault of the store, refused under the legal profile at its own episode.
    for scenario in [Scenario::ReconcilerNamespace, Scenario::ReconcilerRegressed] {
        let episodes = scenario.episodes(false);
        let read = (episodes.iter())
            .position(|episode| matches!(episode.action, Action::ReconcilerRead { .. }))
            .expect("the aimed read");
        let refused = Faults::new(episodes, 6).admit(Profile::Legal);
        let kill = Kind::Hostile(Hostile::StoreKill);
        let expected = faults::Inadmissible {
            episode: read,
            kind: kill,
        };
        assert_eq!(refused.map(|_| ()), Err(expected), "{scenario:?}");
    }
    // A kill arm is a kill fault of the store under each action that carries a store arm: an armed request, an armed
    // write, and the arm of a host's next owner-process incarnation.
    for arm in [Arm::LostWrite, Arm::DoubleWin, Arm::StaleCurrentRead] {
        for action in [
            Action::Store(arm),
            Action::StoreWrite(arm),
            Action::RestartArm(arm),
        ] {
            let episode = Episode {
                trigger: Trigger::AtTime(0),
                scope: vec![0],
                action: action.clone(),
                heal: None,
            };
            let kind = Kind::Hostile(Hostile::StoreKill);
            assert_eq!(Kind::of(&episode), kind, "{action:?}");
            let faults = Faults::new(vec![episode], 6);
            let refused = faults
                .admit(Profile::Legal)
                .map_err(|refused| (refused.episode, refused.kind));
            assert_eq!(refused, Err((0, kind)), "{action:?}");
            let armed = faults.admit(Profile::Arm(Hostile::StoreKill));
            assert_eq!(armed, Ok(()), "{action:?}");
        }
    }
    // A write arm that kills nothing is a store arm, which the legal profile admits.
    let timeout = Episode {
        trigger: Trigger::AtTime(0),
        scope: vec![0],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
    };
    assert_eq!(Kind::of(&timeout), Kind::StoreArm);
    let admitted = Faults::new(vec![timeout], 6).admit(Profile::Legal);
    assert_eq!(admitted, Ok(()), "a write arm that times out");
    for scenario in [
        Scenario::HostLoss,
        Scenario::PartitionLoss,
        Scenario::FalseSuspicion,
        Scenario::OwnerPause,
    ] {
        let faults = Faults::new(scenario.episodes(false), 6);
        assert_eq!(faults.admit(Profile::Legal), Ok(()));
    }

    let report = run(&Config::host_loss(1).arm(Hostile::ForeignRegistrant)).unwrap();
    assert_eq!(report.credit(), Verdict::Unrun(HOSTILE));
    assert!(
        report
            .summary()
            .ends_with("; profile hostile:foreign-registrant")
    );
    let planted = run(&Config::host_loss(1).hostile(Plant::WholeShare, 3)).unwrap();
    assert!(planted.summary().ends_with("; plant WholeShare at 3"));
}

#[test]
fn every_host_scenario_prints_its_host_line_with_the_exempt_shards() {
    let mut report = passing(&Config::host_loss(1));
    let host_line = |report: &Report| {
        let mut lines = report.lines().into_iter();
        let line = lines.find(|line| line.contains(" hosts nominations "));
        line.expect("the host line")
    };
    assert!(report.hosts.exempt.is_empty());
    let line = host_line(&report);
    assert!(line.contains(" exempt {} "), "{line}");
    report.hosts.exempt = BTreeSet::from([2, 5]);
    let line = host_line(&report);
    assert!(line.contains(" exempt {2, 5} "), "{line}");
}

/// The fields of `log`'s `Debug` form, each with the text the form prints for it, in the form's order.
fn printed(log: &hosts::HostLog) -> Vec<(String, String)> {
    let form = format!("{log:#?}");
    let mut fields: Vec<(String, String)> = Vec::new();
    // A field's line holds its name at one indent; its value's later lines stand deeper or close a bracket.
    let lines = form.lines().filter_map(|line| line.strip_prefix("    "));
    for line in lines {
        match line.split_once(": ") {
            Some((name, value)) if name.starts_with(|c: char| c.is_ascii_lowercase()) => {
                fields.push((name.to_owned(), value.to_owned()));
            }
            _ => fields.last_mut().expect("a field's name").1.push_str(line),
        }
    }
    fields
}

/// The digest of a host run covers every field of its host log: the drawn boot order and arrivals, the round each episode fired at, the exempt shards by name, the store class of a held entry's
/// recovery and the entry's volume, the stale refusals, beside each count and
/// list the host line already held. Each field the log's `Debug` form prints has a case that edits it alone
/// ([`printed`]), so a field the form stops printing fails its case, and a field it starts printing fails the
/// comparison of the two sets until a case edits it.
#[test]
fn the_digest_of_a_host_run_changes_with_every_field_of_its_host_log() {
    let report = passing(&Config::host_loss(1));
    type Edit = fn(&mut hosts::HostLog);
    let edits: [(&str, Edit); 50] = [
        ("nominations", |log| log.nominations += 1),
        ("addressed", |log| log.addressed += 1),
        ("unmatched probes", |log| log.unmatched_probes += 1),
        ("vetoes", |log| log.vetoes += 1),
        ("contested", |log| log.contested += 1),
        ("repair demands", |log| log.repair_demands += 1),
        ("host losses", |log| log.host_losses += 1),
        ("lapsed", |log| log.lapsed += 1),
        ("lapsed-acted", |log| log.lapsed_acted += 1),
        ("overlapped", |log| log.overlapped += 1),
        ("unslotted", |log| log.unslotted += 1),
        ("rerun dropped", |log| log.rerun_dropped += 1),
        ("refused reruns", |log| log.refused_reruns += 1),
        ("rerun shards", |log| log.rerun_shards.push(1)),
        ("gray readings", |log| log.gray_readings += 1),
        ("a gray pair", |log| {
            log.gray.insert((1001, 1002));
        }),
        ("a held entry", |log| log.held.push((1, 1001, 1))),
        ("a held entry's recovery", |log| {
            log.held_recovery.push((None, None, None, None, None))
        }),
        ("unpublished waits", |log| log.unpublished_waits += 1),
        ("takeovers", |log| log.takeovers[0].commands.push("ready")),
        ("reports", |log| log.reports += 1),
        ("refused", |log| log.refused += 1),
        ("stale replies", |log| log.stale_replies += 1),
        ("an arrival's round", |log| log.arrivals[0].0 += 1),
        ("the boot order", |log| log.boot.swap(0, 1)),
        ("a firing round", |log| log.fired[0] = Some(2)),
        ("an exempt shard", |log| {
            log.exempt.insert(4);
        }),
        ("loads beside service", |log| log.loads_beside_service += 1),
        ("served beside load", |log| log.served_beside_load += 1),
        ("twins", |log| log.twin_started += 1),
        ("withdrawals", |log| log.withdrawals.push((1, 0))),
        ("unwithdrawn", |log| log.unwithdrawn += 1),
        ("stale hits", |log| log.stale_hits += 1),
        ("a sealed headroom", |log| {
            log.headrooms[0].2[2] = Gauge::known(1, 1)
        }),
        ("an unfired episode", |log| log.fired[0] = None),
        ("a publishing turn", |log| log.published.push((1, 0, 1))),
        ("an addressed witness's round", |log| {
            log.addressed_witnesses[0].0 += 1
        }),
        ("a sweep", |log| log.sweeps.push((1, 0, 0))),
        ("rerun pending", |log| log.rerun_pending += 1),
        ("rerun displaced", |log| log.rerun_displaced += 1),
        ("forged reports", |log| log.forged += 1),
        ("a sealed store entry's round", |log| {
            log.stores[0].round += 1
        }),
        ("a handoff", |log| {
            log.handoffs.push(super::handoff::Handed {
                round: 1,
                shard: 1,
                from: H0,
                to: H3,
                tenure: Tenure { g: 1, a: 0 },
                attempts: None,
                ended: false,
                committed: false,
                exit: None,
                refused: None,
            })
        }),
        ("a park", |log| {
            log.parks.push(super::handoff::Park {
                round: 1,
                shard: 1,
                host: H0,
                exit: crate::host::Exit::Stopped,
                periods: 0,
                commands: Vec::new(),
                in_periods: Vec::new(),
                left: None,
                published: 0,
            })
        }),
        ("a parked restart's status", |log| {
            log.parked_published.push((1, H0, 1))
        }),
        ("a role change", |log| log.role_changes.push((1, 1, H0))),
        ("a stale refusal", |log| log.stale_refusals.push((1, H0, 1))),
        ("a GET no watch judges", |log| log.left_out.beside += 1),
        ("a held entry's volume", |log| {
            let volume = crate::failover::records::VolumeId::new("vol-0f000000000000bbb");
            log.held_volume.push(volume.expect("a volume ID"))
        }),
        ("a hold's first report", |log| {
            log.held_slots.push(hosts::HeldSlot {
                since: 1,
                host: H0,
                shard: 1,
                round: 1,
                gauge: Gauge::known(1, 1),
                alone: true,
            })
        }),
    ];
    let before = printed(&report.hosts);
    let mut covered = BTreeSet::new();
    for (part, edit) in edits {
        let mut edited = report.clone();
        edit(&mut edited.hosts);
        assert_ne!(edited.digest(), report.digest(), "{part}");
        let after = printed(&edited.hosts);
        let changed = (before.iter().zip(&after)).filter(|(was, is)| was != is);
        let changed: Vec<&str> = changed.map(|(was, _)| was.0.as_str()).collect();
        if let [only] = changed[..] {
            covered.insert(only);
        }
    }
    let fields: BTreeSet<&str> = before.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(covered, fields, "a case edits each printed field alone");
    let exempting = |shard: u32| {
        let mut edited = report.clone();
        edited.hosts.exempt.insert(shard);
        edited.digest()
    };
    assert_ne!(exempting(4), exempting(5), "which shard is exempt");
    let holding = |store: Option<crate::failover::report::StoreClass>| {
        let mut edited = report.clone();
        let recovery = (None, None, None, None, store);
        edited.hosts.held_recovery.push(recovery);
        edited.digest()
    };
    let unknown = Some(crate::failover::report::StoreClass::Unknown);
    assert_ne!(
        holding(None),
        holding(unknown),
        "a held entry's store class"
    );
}

/// The digest covers the whole report: each oracle input, a record version's
/// checkpoint included, the drawn cycles' unserved entries and boundary records, and whether the profile's plant
/// changed the run. A boundary's record differs by its healed flag alone.
#[test]
fn the_digest_of_a_run_changes_with_its_oracle_evidence_and_its_planted_flag() {
    let report = passing(&Config::host_loss(1));
    type Edit = fn(&mut Report);
    let edits: [(&str, Edit); 7] = [
        ("a record version's checkpoint", |report| {
            let versions = &mut report.evidence.histories[0].1;
            versions.first_mut().unwrap().checkpoint = None;
        }),
        ("a record's versions", |report| {
            report.evidence.histories[5].1.pop();
        }),
        ("an activation", |report| {
            report.evidence.activations.pop();
        }),
        ("a volume count", |report| {
            report.evidence.volumes.receipts += 1
        }),
        ("the planted flag", |report| {
            report.planted = !report.planted
        }),
        ("an unserved boundary entry", |report| {
            report.cycles.unserved.push((0, 1))
        }),
        ("a boundary's record", |report| {
            report.cycles.fired_at.push((0, true))
        }),
    ];
    for (part, edit) in edits {
        let mut edited = report.clone();
        edit(&mut edited);
        assert_ne!(edited.digest(), report.digest(), "{part}");
    }
    let recorded = |healed: bool| {
        let mut edited = report.clone();
        edited.cycles.fired_at.push((0, healed));
        edited.digest()
    };
    assert_ne!(recorded(true), recorded(false), "a record's healed flag");
}

#[test]
fn each_episode_fires_once_when_its_trigger_holds_and_its_heal_undoes_it() {
    use super::faults::{Effect, Pattern};
    let episode = |trigger, scope: Vec<usize>, action, heal| Episode {
        trigger,
        scope,
        action,
        heal,
    };
    let mut faults = Faults::new(
        vec![
            episode(Trigger::AtTime(0), vec![4], Action::Drop(vec![5]), None),
            episode(Trigger::AtTime(0), vec![3], Action::Outage, Some(5)),
            episode(Trigger::AtTime(1), vec![2], Action::Crash, Some(2)),
            episode(Trigger::AtTime(2), vec![0], Action::Partition, Some(3)),
            episode(
                Trigger::After(Pattern::TakeOver, 1),
                vec![1],
                Action::Delay(vec![2], 4),
                Some(2),
            ),
            episode(
                Trigger::After(Pattern::Nominated, 1),
                vec![5],
                Action::Pause,
                Some(1),
            ),
        ],
        6,
    );
    let at = |round: u64| {
        move |trigger: &Trigger| match *trigger {
            Trigger::AtTime(time) => round >= time,
            Trigger::After(Pattern::TakeOver, _) => round >= 3,
            Trigger::After(Pattern::Nominated, _) => round >= 1,
            Trigger::When(_) => false,
        }
    };
    assert_eq!(
        faults.step(0, at(0)),
        [Effect::Cut {
            until: None,
            isolated: Vec::new(),
        }]
    );
    assert!(!faults.links.reaches(4, 5) && !faults.links.reaches(5, 4));
    let reach = |faults: &Faults, now| {
        faults.store.borrow_mut().set_now(now);
        let mut faulted = crate::storage::store::sim::Faulted {
            inner: crate::storage::store::sim::Shared::new(),
            actor: 3,
            faults: faults.store.clone(),
        };
        let key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
        crate::storage::store::Store::read(&mut faulted, &key).is_ok()
    };
    assert!(!reach(&faults, 4) && reach(&faults, 5));
    assert_eq!(faults.step(1, at(1)), [Effect::Crash(2), Effect::Pause(5)]);
    let cut = Effect::Cut {
        until: Some(5),
        isolated: vec![0],
    };
    let healed = [cut, Effect::Resume(5)];
    assert_eq!(faults.step(2, at(2)), healed);
    assert!((1..6).all(|other| !faults.links.reaches(0, other)));
    assert!(faults.links.reaches(1, 2));
    assert_eq!(faults.step(3, at(3)), [Effect::Return(2)]);
    assert_eq!((faults.links.delay(1, 2), faults.links.delay(2, 1)), (4, 4));
    assert!(!faults.settled());
    assert_eq!(faults.step(5, at(5)), [Effect::Resume(0)]);
    assert!((1..6).all(|other| faults.links.reaches(0, other)));
    assert_eq!(faults.links.delay(1, 2), 0);
    assert!(!faults.links.reaches(4, 5), "a drop with no heal stays");
    assert!(faults.settled());
    assert_eq!(faults.last_change(), Some(5));
}

/// Three delays of H1's link to H2 overlap: 4 rounds from round 0 to 10, 2 rounds from round 2 to 5 and 4 rounds
/// from round 3 to 12. The link carries the largest delay in force, and each heal takes off its own episode's
/// delay alone.
#[test]
fn a_delay_that_heals_leaves_an_overlapping_delay_in_force() {
    let delay = |from: u64, rounds: u64, heal: u64| Episode {
        trigger: Trigger::AtTime(from),
        scope: vec![1],
        action: Action::Delay(vec![2], rounds),
        heal: Some(heal),
    };
    let script = vec![
        delay(0, 4, 10),
        delay(2, 2, 3),
        delay(3, 4, 9),
        delay(12, 2, 2),
    ];
    let mut faults = Faults::new(script, 6);
    let mut delays = |round: u64| {
        let due = |trigger: &Trigger| matches!(*trigger, Trigger::AtTime(at) if round >= at);
        assert_eq!(faults.step(round, due), []);
        (faults.links.delay(1, 2), faults.links.delay(2, 1))
    };
    assert_eq!(delays(0), (4, 4));
    assert_eq!(delays(2), (4, 4), "the shorter delay began");
    assert_eq!(delays(3), (4, 4));
    assert_eq!(delays(5), (4, 4), "the shorter delay healed");
    assert_eq!(delays(10), (4, 4), "the first of two equal delays healed");
    assert_eq!(
        delays(12),
        (2, 2),
        "the last 4-round delay healed and a delay of 2 began"
    );
    assert_eq!(delays(14), (0, 0));
    assert_eq!(faults.links, super::faults::HostLinks::default());
}

/// Two crashes of H2 overlap, the second inside the first, and two pauses of H4 overlap by one round. A host goes
/// down or pauses once, at the first episode, and returns or resumes once, when the last episode on it heals.
#[test]
fn a_host_under_two_crashes_or_two_pauses_returns_when_the_last_one_heals() {
    use super::faults::Effect;
    let episode = |from: u64, member: usize, action: Action, heal: u64| Episode {
        trigger: Trigger::AtTime(from),
        scope: vec![member],
        action,
        heal: Some(heal),
    };
    let script = vec![
        episode(0, 2, Action::Crash, 10),
        episode(2, 2, Action::Crash, 3),
        episode(1, 4, Action::Pause, 3),
        episode(3, 4, Action::Pause, 4),
    ];
    let mut faults = Faults::new(script, 6);
    let mut effects = |round: u64| {
        let due = |trigger: &Trigger| matches!(*trigger, Trigger::AtTime(at) if round >= at);
        faults.step(round, due)
    };
    assert_eq!(effects(0), [Effect::Crash(2)]);
    assert_eq!(effects(1), [Effect::Pause(4)]);
    assert_eq!(effects(2), [], "H2 is down already");
    assert_eq!(effects(3), [], "H4 is paused already");
    assert_eq!(effects(4), [], "H4's first pause healed under its second");
    assert_eq!(effects(5), [], "H2's second crash healed under its first");
    assert_eq!(effects(7), [Effect::Resume(4)]);
    assert_eq!(effects(10), [Effect::Return(2)]);
}

/// A crash holds a host down through a pause or an isolation of it that begins or heals meanwhile, and a pause
/// holds a host through a crash that heals under it: the host returns paused. A host isolated twice reconnects
/// when the second cut heals.
#[test]
fn a_heal_leaves_a_host_in_the_state_its_other_episodes_hold_it_in() {
    use super::faults::Effect;
    let episode = |from: u64, member: usize, action: Action, heal: u64| Episode {
        trigger: Trigger::AtTime(from),
        scope: vec![member],
        action,
        heal: Some(heal),
    };
    let script = vec![
        episode(1, 0, Action::Crash, 10),
        episode(2, 0, Action::Pause, 3),
        episode(3, 0, Action::Partition, 4),
        episode(1, 4, Action::Pause, 10),
        episode(2, 4, Action::Crash, 3),
        episode(0, 5, Action::Partition, 9),
        episode(4, 5, Action::Partition, 2),
    ];
    let mut faults = Faults::new(script, 6);
    let mut effects = |round: u64| {
        let due = |trigger: &Trigger| matches!(*trigger, Trigger::AtTime(at) if round >= at);
        faults.step(round, due)
    };
    let cut = |until: u64, member: usize| Effect::Cut {
        until: Some(until),
        isolated: vec![member],
    };
    assert_eq!(effects(0), [cut(9, 5)]);
    assert_eq!(effects(1), [Effect::Crash(0), Effect::Pause(4)]);
    assert_eq!(
        effects(2),
        [Effect::Crash(4)],
        "H0 is down; H4 crashes paused"
    );
    assert_eq!(effects(3), [cut(7, 0)]);
    assert_eq!(effects(4), [cut(6, 5)]);
    let paused = [Effect::Return(4), Effect::Pause(4)];
    assert_eq!(effects(5), paused, "H0's pause healed under its crash");
    assert_eq!(effects(6), [], "H5's second cut healed under its first");
    assert_eq!(effects(7), [], "H0's isolation healed under its crash");
    assert_eq!(effects(9), [Effect::Resume(5)]);
    assert_eq!(effects(11), [Effect::Return(0), Effect::Resume(4)]);
}

/// A store arm's heal takes the arm off its actor's queue when no request took it, and an arm with no heal stays
/// queued. A write arm heals the same way.
#[test]
fn a_store_arm_that_heals_untaken_leaves_its_actors_queue() {
    for action in [
        Action::Store(Arm::Unavailable),
        Action::StoreWrite(Arm::Unavailable),
    ] {
        let arm = |member: usize, heal: Option<u64>| Episode {
            trigger: Trigger::AtTime(0),
            scope: vec![member],
            action: action.clone(),
            heal,
        };
        let mut faults = Faults::new(vec![arm(3, Some(2)), arm(4, None)], 6);
        let mut queued = |round: u64| {
            let due = |trigger: &Trigger| matches!(*trigger, Trigger::AtTime(at) if round >= at);
            assert_eq!(faults.step(round, due), []);
            let store = faults.store.borrow();
            (store.queued(3), store.queued(4))
        };
        assert_eq!(queued(0), (1, 1), "{action:?}");
        assert_eq!(queued(1), (1, 1), "{action:?}");
        assert_eq!(queued(2), (0, 1), "H3's arm healed untaken: {action:?}");
    }
}

/// A request takes the arm of H3's first episode before a second episode queues an equal arm. The first
/// episode's heal finds its own arm taken and leaves the second episode's arm queued. A write arm heals the same
/// way: a read passes it by, and a write takes it.
#[test]
fn a_store_arm_that_heals_taken_leaves_an_equal_arm_of_another_episode_queued() {
    use crate::storage::store::{Outcome, Store, Write};
    for action in [
        Action::Store(Arm::Unavailable),
        Action::StoreWrite(Arm::Unavailable),
    ] {
        let arm = |from: u64, heal: Option<u64>| Episode {
            trigger: Trigger::AtTime(from),
            scope: vec![3],
            action: action.clone(),
            heal,
        };
        let mut faults = Faults::new(vec![arm(0, Some(5)), arm(2, None)], 6);
        let step = |faults: &mut Faults, round: u64| {
            let due = |trigger: &Trigger| matches!(*trigger, Trigger::AtTime(at) if round >= at);
            assert_eq!(faults.step(round, due), []);
            faults.store.borrow().queued(3)
        };
        assert_eq!(step(&mut faults, 0), 1, "{action:?}");
        let mut faulted = crate::storage::store::sim::Faulted {
            inner: crate::storage::store::sim::Shared::new(),
            actor: 3,
            faults: faults.store.clone(),
        };
        let key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
        let read = faulted.read(&key);
        match action {
            Action::Store(_) => assert!(read.is_err(), "the read took the first episode's arm"),
            _ => {
                assert_eq!(read, Ok(None), "the read passed the write arm by");
                let written = faulted.write(&key, &Write::Create(vec![1]));
                assert_eq!(written, Outcome::Unknown, "the write took the arm");
            }
        }
        assert_eq!(faults.store.borrow().queued(3), 0, "{action:?}");
        assert_eq!(
            step(&mut faults, 2),
            1,
            "{action:?}: the second episode's arm"
        );
        assert_eq!(
            step(&mut faults, 5),
            1,
            "{action:?}: the first episode healed"
        );
    }
}

/// An episode with a heal of zero rounds fires and heals in one step of the script.
#[test]
fn an_episode_with_a_heal_of_zero_rounds_heals_in_the_step_it_fires_in() {
    use super::faults::Effect;
    let crash = Episode {
        trigger: Trigger::AtTime(1),
        scope: vec![2],
        action: Action::Crash,
        heal: Some(0),
    };
    let mut faults = Faults::new(vec![crash], 6);
    let due = |trigger: &Trigger| matches!(*trigger, Trigger::AtTime(1));
    assert_eq!(faults.step(1, due), [Effect::Crash(2), Effect::Return(2)]);
    assert!(faults.settled());
    assert_eq!(faults.step(2, due), []);
}

/// In the drawn cycles a shard's boot tenure acknowledges an INVALIDATE of object 1, each return of the shard does so
/// for an object of its own, and the next recovery's sweep or a GET needs an object outside them. On `large` the slot
/// ledger admits one shard ten returns: three on H2 or H4, which own two shards and have six free slots, and seven
/// on the standby that takes it alone with seven slots left. Object 1, the ten returns' objects and the one outside
/// them are the twelve of `cycles::objects`. A shape below them is refused before any draw, whether or not the run
/// draws a GET, and a shape of twelve passes the check: its replay of an empty tape is refused at the first decision.
#[test]
fn a_cycles_shape_below_the_ledgers_object_floor_is_refused_before_any_draw() {
    use crate::sim::choice::ChoiceError;
    let floor = super::cycles::objects();
    assert_eq!(floor, 12);
    assert!(Config::large(1).shape.objects >= floor);
    for requests in [Config::large(1).requests, 0] {
        for objects in 1..floor {
            let mut config = Config::large(1);
            (config.shape.objects, config.requests) = (objects, requests);
            let refused = play(&config, || panic!("a draw preceded the object check"));
            let refused = refused.map(|report| report.summary());
            let expected = Err(Stopped::Shape(bounds::Refused::Objects(objects)));
            assert_eq!(refused, expected, "{objects} objects, {requests} requests");
        }
        let mut config = Config::large(1);
        (config.shape.objects, config.requests) = (floor, requests);
        let drawn = play(&config, || Draws::replay(Vec::new())).map(|report| report.summary());
        let short = Refusal {
            applied: 0,
            error: ChoiceError::Short,
        };
        let expected = Err(Stopped::Choice(short));
        assert_eq!(drawn, expected, "{floor} objects, {requests} requests");
    }
}

/// A drawn reconciler fault names one of its zone's reconcilers, so the cycles admit one or two reconcilers a zone
/// and refuse three before any draw. With two a zone, the drawn reconciler faults name each of the four reconcilers
/// by its number, and a fault of reconciler `r` reaches the store actor and the zone loop of index `r - 1`, zone by
/// zone as the fleet numbers them.
#[test]
fn a_cycles_shape_admits_two_reconcilers_a_zone_and_its_faults_name_one() {
    use super::cycles::{Kind, Kinds};
    use super::topology::Topology;
    let mut config = Config::large(1);
    config.shape.reconcilers = 3;
    let refused = run(&config).map(|report| report.summary());
    assert_eq!(
        refused,
        Err(Stopped::Shape(bounds::Refused::Reconcilers(3)))
    );
    config.shape.reconcilers = 2;
    assert_eq!(Scenario::Cycles.admits(&config.shape), Ok(()));
    let reconciler = |kind| {
        matches!(
            kind,
            Kind::ReconcilerOutage | Kind::ReconcilerLatency | Kind::ReconcilerCrash
        )
    };
    let mut named = BTreeSet::new();
    for root in 1..=64 {
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
        let members = topology.members.len();
        let drawn = Kinds::DRAWN.with(Kind::ReconcilerCrash);
        let (episodes, rounds) = super::cycles::draw(
            (
                &topology,
                &super::roster::Roster::shaped(&super::Shape {
                    reconcilers: 2,
                    ..Config::large(root).shape
                }),
            ),
            &mut draws,
            drawn,
        )
        .expect("a drawn script");
        let mut at = 0;
        for &(kind, target) in &rounds {
            let of = &episodes[at];
            at += kind.episodes();
            if !reconciler(kind) {
                continue;
            }
            assert!(
                (1..=4).contains(&target),
                "root {root}: {}:{target}",
                kind.name()
            );
            named.insert(target);
            let index = target as usize - 1;
            match kind {
                Kind::ReconcilerCrash => assert_eq!(of.action, Action::ReconcilerCrash(index)),
                _ => assert_eq!(of.scope, [members + index]),
            }
        }
    }
    assert_eq!(named, BTreeSet::from([1, 2, 3, 4]));
}

#[test]
fn a_drawn_cycle_under_the_wide_cap_plant_targets_and_judges_the_extra_loop() {
    use super::cycles::{Kind, Kinds, Reconciled};
    use super::roster::Roster;
    use super::topology::Topology;
    let planted = |root: u64| {
        Config {
            drawn: Kinds::DRAWN.without(Kind::ReconcilerCrash),
            ..Config::large(root)
        }
        .hostile(Plant::WideCap, 0)
    };
    let roster = Roster::of(&planted(1));
    assert_eq!(roster.len(), 3);
    assert_eq!(roster.entries()[2].zone, 1);
    let extra = roster.actor(2).expect("the extra loop's actor");
    assert_eq!(oracles::loop_zone(&roster, extra), Some(1));
    assert_eq!(oracles::loop_zone(&roster, extra + 1), None);
    let fault = |kind: Kind| matches!(kind, Kind::ReconcilerOutage | Kind::ReconcilerLatency);
    let named = (1..=64).find(|&root| {
        let config = planted(root);
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&config.shape, &mut draws).expect("a placement");
        let roster = Roster::of(&config);
        let (_, rounds) = super::cycles::draw((&topology, &roster), &mut draws, config.drawn)
            .expect("a drawn script");
        let aimed = |at: u64| (rounds.iter()).any(|&(kind, target)| fault(kind) && target == at);
        // `Reconciled::reaches` needs a second loop of the fault's zone that ticks through the window, and under the
        // plant zone 2 keeps one loop, reconciler 2.
        aimed(3) && !aimed(2)
    });
    let root = named.expect(
        "a root of 1 to 64 draws a store fault of the extra loop and none of zone 2's loop",
    );
    let config = planted(root);
    let roster = Roster::of(&config);
    let report = run(&config).expect("the planted cycle runs");
    let ticked = |actor: u32| {
        (report.degraded.ticks.iter()).any(|tick| tick.actor == actor && tick.zone == 1)
    };
    assert!(ticked(extra), "root {root}: the extra loop ticks in zone 1");
    let stray = (report.degraded.ticks.iter())
        .find(|tick| oracles::loop_zone(&roster, tick.actor).is_none());
    assert_eq!(stray, None, "root {root}");
    let reconciled = Reconciled::of(&report.degraded, &report.cycles.kinds, &roster);
    let aimed = (report.cycles.kinds.iter()).filter(|&&(kind, target)| fault(kind) && target == 3);
    assert!(aimed.count() > 0, "root {root}: {:?}", report.cycles.kinds);
    assert_eq!(reconciled.ticking, 3, "root {root}: {reconciled:?}");
    assert!(reconciled.faults > 0, "root {root}: {reconciled:?}");
    assert_eq!(
        reconciled.reached, reconciled.faults,
        "root {root}: {reconciled:?}"
    );
    assert!(reconciled.complete(&roster), "root {root}: {reconciled:?}");
}

/// The drawn cycles on two reconcilers a zone run the large layout with two reconcilers a zone and draw every kind
/// of [`Kinds::DRAWN`](super::cycles::Kinds::DRAWN) but the reconciler crash, which the row's reconciler witness
/// (`Reconciled`) does not judge: the script of each of the row's roots holds no reconciler crash. The scripts of the
/// row's roots hold a reconciler store fault between them, an outage or a latency, which the row's long-run case
/// requires of its runs: a draw that leaves the roots without one, or a range of no root, fails here.
#[test]
fn the_two_reconciler_row_draws_every_drawn_kind_but_the_reconciler_crash() {
    use super::cycles::{Kind, Kinds, RECONCILER_ROOTS, reconciled_config};
    use super::topology::Topology;
    let mut faults = 0;
    for root in RECONCILER_ROOTS {
        let config = reconciled_config(root);
        assert_eq!(config.shape.reconcilers, 2, "root {root}");
        for kind in Kind::ALL {
            let expected = Kinds::DRAWN.contains(kind) && kind != Kind::ReconcilerCrash;
            assert_eq!(
                config.drawn.contains(kind),
                expected,
                "{} on root {root}",
                kind.name()
            );
        }
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&config.shape, &mut draws).expect("a placement");
        let roster = super::roster::Roster::of(&config);
        let (_, rounds) = super::cycles::draw((&topology, &roster), &mut draws, config.drawn)
            .expect("a drawn script");
        let crashes = (rounds.iter()).filter(|(kind, _)| *kind == Kind::ReconcilerCrash);
        assert_eq!(crashes.count(), 0, "root {root}: {rounds:?}");
        let fault = |kind: Kind| matches!(kind, Kind::ReconcilerOutage | Kind::ReconcilerLatency);
        faults += rounds.iter().filter(|(kind, _)| fault(*kind)).count();
    }
    assert!(faults > 0, "no root of the row draws a reconciler fault");
}

/// A host scenario's owners each acknowledge an INVALIDATE of object 1, so a shape of one object leaves a GET
/// draw no object and is refused before any draw, and a shape of two passes the check: its replay of an empty tape
/// is refused at the first decision. The shape of one object runs when the scenario draws no GET.
#[test]
fn a_host_scenario_of_one_object_is_refused_before_any_draw() {
    use crate::sim::choice::ChoiceError;
    let mut config = Config::host_loss(1);
    config.shape.objects = 1;
    let refused = play(&config, || panic!("a draw preceded the object check"));
    let refused = refused.map(|report| report.summary());
    assert_eq!(refused, Err(Stopped::Shape(bounds::Refused::Objects(1))));
    let mut two = config;
    two.shape.objects = 2;
    let drawn = play(&two, || Draws::replay(Vec::new())).map(|report| report.summary());
    let short = Refusal {
        applied: 0,
        error: ChoiceError::Short,
    };
    assert_eq!(drawn, Err(Stopped::Choice(short)), "two objects");
    config.requests = 0;
    assert!(run(&config).is_ok(), "a run with no request draws no GET");
    let planted = run(&config.hostile(Plant::RestoredEntryMiss, 1));
    let planted = planted.expect("a run inside the limits");
    assert!(!planted.planted, "no object lies outside the INVALIDATE");
    let mut restarts = Config::six(1);
    restarts.shape.objects = 1;
    assert!(
        run(&restarts).is_ok(),
        "a restart run invalidates no object"
    );
}

/// Only takeovers that returned a session advance the `Pattern::TakeOver` trigger; published nominations advance
/// `Pattern::Nominated` independently.
#[test]
fn an_after_trigger_fires_at_its_occurrence_of_committed_takeovers_and_of_nominations() {
    use super::faults::Pattern;
    use super::hosts::Attempt;
    let config = Config::host_loss(1);
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    let delay = |pattern, from: usize, to: usize| Episode {
        trigger: Trigger::After(pattern, 2),
        scope: vec![from],
        action: Action::Delay(vec![to], 3),
        heal: None,
    };
    let script = vec![
        delay(Pattern::TakeOver, 1, 2),
        delay(Pattern::Nominated, 4, 5),
    ];
    fleet.faults = Faults::new(script, fleet.hosts.len());
    fleet.alarms.scripted = true;
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let mut slots = super::Slots {
        grounds: &[],
        pools: &[],
        members: Vec::new(),
        used: Vec::new(),
    };
    let mut delays = |fleet: &mut Fleet<'_>| {
        fleet
            .episodes(&mut live, &mut slots)
            .expect("a round's episodes");
        let links = &fleet.faults.links;
        (links.delay(1, 2), links.delay(4, 5))
    };
    let attempt = |refused: Option<&str>| Attempt {
        shard: 1,
        host: H3,
        refused: refused.map(String::from),
        commands: Vec::new(),
        round: 0,
        firings: 0,
        consumed: None,
    };
    fleet.log.nominations = 1;
    fleet.log.takeovers = vec![
        attempt(Some("Standby")),
        attempt(Some("Standby")),
        attempt(None),
    ];
    assert_eq!(delays(&mut fleet), (0, 0), "one occurrence of each pattern");
    fleet.log.takeovers.push(attempt(None));
    assert_eq!(delays(&mut fleet), (3, 0), "the second committed takeover");
    fleet.log.nominations = 2;
    assert_eq!(delays(&mut fleet), (3, 3), "the second nomination");
}

/// Every tenure of a host run runs the production serving duties over an inline store lane: each one that served
/// ended its duties' open `Opened` (a View, an exact-version Confirm and a suffix reservation), each of the six boot
/// tenures acknowledged its FILL and its INVALIDATE, the latter through the duties' coverage write, no duty named an
/// exit.
#[test]
fn every_serving_tenure_runs_its_duties_and_opens_and_covers_with_no_exit() {
    let report = passing(&Config::host_loss(1));
    let recoveries: usize = report
        .shards
        .iter()
        .map(|shard| shard.recoveries.len())
        .sum();
    let duties = &report.duties;
    assert_eq!(duties.opened as usize, recoveries);
    assert_eq!(duties.acknowledged as usize, report.shards.len());
    assert_eq!(duties.exits, []);
    let boots = report.shards.len() as u64;
    assert!(
        duties.writes >= 2 * u64::from(duties.opened) + boots,
        "a Confirm and a suffix reservation a tenure and a coverage write a boot tenure: {duties:?}"
    );
    assert!(duties.reads > duties.writes);
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    let line = report
        .lines()
        .into_iter()
        .find(|line| line.contains(" duties opened "));
    assert!(line.is_some(), "the report carries the duties' line");
}

/// FC4 for the serving duties: a timeout on s4's boot Confirm, its suffix reservation or its coverage write, committed
/// or not, licenses nothing. The tenure retries in place, names no exit, runs no second
/// incarnation, acknowledges its INVALIDATE only after a coverage commit of its own, and H2's report counts the unknown
/// store result. The fast tier runs a lost Confirm and a committed coverage write on root 1; the scheduled case runs
/// the other four cells on root 1 and every cell on root 2.
#[test]
fn a_store_timeout_on_a_duty_write_retries_in_place_and_acknowledges_after_its_commit() {
    for cell in FAST_UNKNOWN {
        store_unknown_cell_retries_in_place(1, cell);
    }
}

/// The store-result cells the fast tier runs.
pub(super) const FAST_UNKNOWN: [hosts::Unknown; 2] = [
    hosts::Unknown {
        write: hosts::DutyWrite::Confirm,
        commit: false,
    },
    hosts::Unknown {
        write: hosts::DutyWrite::Page,
        commit: true,
    },
];

/// On root 1 the fast cells and the scheduled row's `repair-and-host unknown-*` members are together every
/// store-result cell, each once. On root 2 the row's members are every cell.
#[test]
fn the_fast_tier_and_the_scheduled_row_run_every_store_result_cell_once() {
    let members = super::tests::inventory_members("search-nightly", "fleet-scheduled-roots");
    let listed = |root: &str| -> Vec<String> {
        (members.iter())
            .filter_map(|member| member.strip_prefix("repair-and-host ")?.strip_suffix(root))
            .filter(|name| name.starts_with("unknown-"))
            .map(str::to_owned)
            .collect()
    };
    let mut run = listed(" root 1");
    run.extend(FAST_UNKNOWN.iter().map(|cell| cell.name()));
    run.sort_unstable();
    let mut every: Vec<String> = hosts::Unknown::all()
        .into_iter()
        .map(hosts::Unknown::name)
        .collect();
    every.sort_unstable();
    assert_eq!(run, every);
    let mut second = listed(" root 2");
    second.sort_unstable();
    assert_eq!(second, every, "the row's second root");
}

/// The checks of [`a_store_timeout_on_a_duty_write_retries_in_place_and_acknowledges_after_its_commit`] for `cell`
/// on `root`, which the scheduled case also runs.
pub(super) fn store_unknown_cell_retries_in_place(root: u64, cell: hosts::Unknown) {
    use super::hosts::DutyWrite;
    let report = passing(&Config::store_unknown(root, cell));
    let faulted = report
        .duties
        .faulted
        .clone()
        .expect("the faulted boot tenure");
    assert!(
        faulted.taken,
        "{}: the duties' write took the timeout",
        cell.name()
    );
    assert_eq!(faulted.timed_out, Some(cell.write), "{}", cell.name());
    assert_eq!(
        faulted.recoveries,
        1,
        "{}: no second incarnation",
        cell.name()
    );
    let shard = hosts::DUTY_SHARD;
    assert!(!report.duties.exits.iter().any(|(of, ..)| *of == shard));
    let acknowledged = faulted
        .acknowledged_at
        .expect("the INVALIDATE acknowledged");
    assert!(
        acknowledged > faulted.held_at,
        "{}: a coverage commit before the ack",
        cell.name()
    );
    // The shard-record writes are the Confirm and the reservation, and a boot tenure's coverage write is one page
    // write. A timed-out Confirm, committed or not, and a committed reservation each take one Confirm more after the
    // next view's re-read; a lost reservation takes a Confirm and a reservation more. A timed-out coverage write takes
    // one rewrite more, and a committed one also a write its condition refuses.
    let writes = (faulted.record_writes, faulted.page_writes);
    let expected = match (cell.write, cell.commit) {
        (DutyWrite::Confirm, _) | (DutyWrite::Reserve, true) => (3, 1),
        (DutyWrite::Reserve, false) => (4, 1),
        (DutyWrite::Page, false) => (2, 2),
        (DutyWrite::Page, true) => (2, 3),
    };
    assert_eq!(writes, expected, "{}: record and page writes", cell.name());
    let sealed = report.hosts.sealed_stores(hosts::DUTY_HOST, shard);
    assert!(
        sealed
            .clone()
            .any(|store| store.unknown.is_some_and(|n| n > 0)),
        "{}: H2's report counts the unknown result",
        cell.name()
    );
    assert!(
        sealed
            .clone()
            .all(|store| store.watermark == crate::failover::report::Watermark::Clear),
        "{}: an unknown result raises no store alarm",
        cell.name()
    );
}

/// A regression scenario's run under the store-kill profile: its scenario's outcomes pass and, as every hostile run,
/// it earns no credit.
fn store_killed(config: &Config) -> Report {
    let report = run_shared(config).expect("a run inside the limits");
    assert_eq!(
        hosts::expected(&report),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    assert_eq!(report.credit(), Verdict::Unrun(super::HOSTILE));
    assert!(report.summary().ends_with("; profile hostile:store-kill"));
    report
}

/// Under the store-kill profile, the store commits the coverage write, but the duties see a timeout. Their re-read
/// returns the page's first version, whose fence lies below the tenure's. The tenure's authority withdraws with
/// `Cause::Regression`, and the INVALIDATE stays unacknowledged. A record view that reads an older shard record
/// version than the one last observed withdraws the duties' store client and the authority with
/// `Cause::Regression`. The duties return `Rerun(Withdrawn)` in both runs, the process tears the tenure down, and its
/// next incarnation serves the shard at the next attempt. H2's sealed report includes the store regression alarm for
/// s4. The legal profile refuses each regression before any draw. The scheduled case runs root 2.
#[test]
fn a_regressed_read_withdraws_the_tenure_and_the_hosts_report_carries_the_regression_alarm() {
    a_regressed_read_withdraws_the_tenure_and_the_hosts_report_carries_the_regression_alarm_on(1);
}

pub(super) fn a_regressed_read_withdraws_the_tenure_and_the_hosts_report_carries_the_regression_alarm_on(
    root: u64,
) {
    let withdrawn = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
    let shard = hosts::DUTY_SHARD;
    let page = store_killed(&Config::page_regressed(root));
    let faulted = page
        .duties
        .faulted
        .clone()
        .expect("the faulted boot tenure");
    assert_eq!(faulted.acknowledged_at, None);
    assert!(faulted.stale_served, "the stale page read was served");
    let regression = crate::failover::serving::Cause::Regression;
    assert_eq!(
        faulted.withdrawal,
        Some(regression),
        "the authority withdrew for the regressed page"
    );
    let exits: Vec<_> = (page.duties.exits.iter())
        .map(|(at, tenure, exit, _)| (*at, *tenure, exit.clone()))
        .collect();
    assert_eq!(exits, [(shard, faulted.tenure, withdrawn.clone())]);
    // The record at the withdrawn tenure's close still names that tenure: its rerun's bump follows the close.
    assert_eq!(
        page.duties.exits[0].3.closed,
        (faulted.tenure.g, faulted.tenure.a)
    );
    reran(&page, faulted.tenure);

    let record = store_killed(&Config::record_regressed(root));
    let faulted = record
        .duties
        .faulted
        .clone()
        .expect("the faulted boot tenure");
    assert!(
        faulted.acknowledged_at.is_some(),
        "the INVALIDATE acknowledged before the stale view"
    );
    assert!(faulted.stale_served, "the stale record read was served");
    assert_eq!(
        faulted.withdrawal,
        Some(regression),
        "the authority withdrew for the regressed record"
    );
    let exits: Vec<_> = (record.duties.exits.iter())
        .map(|(at, tenure, exit, _)| (*at, *tenure, exit.clone()))
        .collect();
    assert_eq!(exits, [(shard, faulted.tenure, withdrawn)]);
    reran(&record, faulted.tenure);
    let alarmed = (record.hosts.sealed_stores(hosts::DUTY_HOST, shard))
        .any(|store| store.watermark == crate::failover::report::Watermark::Regression);
    assert!(alarmed, "{:?}", record.hosts.stores);

    for config in [Config::page_regressed(root), Config::record_regressed(root)] {
        let legal = Config {
            profile: Profile::Legal,
            ..config
        };
        let refused = run(&legal).map(|_| ()).unwrap_err();
        let kill = Kind::Hostile(Hostile::StoreKill);
        assert!(
            matches!(refused, Stopped::Inadmissible(faults::Inadmissible { kind, .. }) if kind == kill),
            "{:?}: {refused:?}",
            config.scenario
        );
    }
}

/// The faulted tenure's exit ended the process as `serve` ends it: `serve::teardown` shut the owner down with its
/// parts returned, and the next incarnation on the same host restarted the shard at the next attempt, activated that
/// tenure, swept its whole retained set and serves at the run's end.
fn reran(report: &Report, faulted: Tenure) {
    let shard = hosts::DUTY_SHARD;
    assert_eq!(report.duties.torn, [(shard, faulted, true)]);
    let recoveries = &report.shards[hosts::DUTY_CELL].recoveries;
    let rerun = recoveries.last().expect("the rerun's recovery");
    assert_eq!(
        rerun.tenure,
        Tenure {
            a: faulted.a + 2,
            ..faulted
        }
    );
    assert_eq!(
        rerun.host, recoveries[0].host,
        "the same host's next incarnation"
    );
    assert!(
        rerun
            .sweep
            .is_some_and(|(eligible, served)| eligible == served && eligible > 0)
    );
    let lined =
        (report.duties.lines.iter()).any(|&(of, tenure)| of == shard && tenure == rerun.tenure);
    assert!(
        lined,
        "the rerun's serving turn read its recovery line: {:?}",
        report.duties.lines
    );
    let activated = (report.evidence.activations.iter()).any(|(of, tenure, host, _)| {
        of.get() == shard && *tenure == rerun.tenure && *host == rerun.host
    });
    assert!(activated, "the rerun's tenure is activated");
}

/// The standby of every shard waits through the production standby wait, one `host::stand_by` view period each
/// `DUTY_VIEW_US`: in the host-loss case each period of each shard's standby wait made its role read, two record
/// reads, and wrote nothing, and every period ended `Exit::Stopped`. A standby waits only while its host runs and
/// the record names it: the standbys of s4 and s5 wait in every view period, those of the three shards H0 owned
/// until their nominations, and s3's standby, H0 itself, in none. Control: one more read of s4's shard record in
/// each period of its standby's wait fails the untouched-shard rule by the standby's bound, at s4 with three reads.
#[test]
fn a_standby_waits_with_two_record_reads_a_period_and_one_more_read_fails_the_bound() {
    let report = passing(&Config::host_loss(1));
    let waited: Vec<&Vec<(u64, u64)>> = report.shards.iter().map(|shard| &shard.waits).collect();
    let whole = waited[hosts::DUTY_CELL].len();
    assert!(
        whole > 0 && waited[hosts::DUTY_CELL + 1].len() == whole,
        "the standbys of s4 and s5 run through the whole run and wait in every view period: {waited:?}"
    );
    // H0 is lost in the hosts' first round. It is s3's standby, so s3's standby runs no period. The standbys of s0,
    // s1 and s2 wait two periods before the nominations the loss brings them, and none once they hold those shards.
    let periods: Vec<usize> = waited.iter().map(|waits| waits.len()).collect();
    assert_eq!(periods, [2, 2, 2, 0, whole, whole], "{waited:?}");
    assert!(
        waited
            .iter()
            .all(|waits| waits.iter().all(|&period| period == (2, 0))),
        "{waited:?}"
    );
    let exits: Vec<&super::owners::WaitExit> = report
        .shards
        .iter()
        .flat_map(|shard| &shard.wait_exits)
        .collect();
    assert!(exits.is_empty(), "{exits:?}");
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    let extra = hostile(
        Config::host_loss(1),
        Plant::StandbyExtraRead,
        hosts::DUTY_CELL as u32,
    );
    let bound = "an untouched shard's standby made more than two record reads or a write in a view period of its wait";
    assert_eq!(
        extra.verdicts.untouched,
        Verdict::Fail(bound, "shard 5 reads 3 writes 0".into()),
        "{}",
        extra.summary()
    );
}

#[test]
fn every_running_standby_waits_once_each_view_period() {
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    for _ in 0..2 * (DUTY_VIEW_US / ROUND_US) {
        fleet.turn(&mut live);
    }
    let waited: Vec<&Vec<(u64, u64)>> = fleet.cells.iter().map(|cell| &cell.waits).collect();
    assert!(
        waited.iter().all(|waits| waits[..] == [(2, 0), (2, 0)]),
        "{waited:?}"
    );
}

/// A standby process whose inbox holds a nomination runs its next view period with that witness, which is the
/// period `Fleet::take_over` runs: while the nominations of s4's and s5's standbys are queued,
/// `Fleet::standby_waits` runs no period for them, and every other shard's standby waits as before. The inbox is the
/// process's own: a nomination queued for s4's standby on s3's active volume holds back no period of s3's standby.
#[test]
fn a_standby_with_a_queued_nomination_runs_no_period_without_the_witness() {
    use crate::failover::detect::host::Revalidated;
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let period = DUTY_VIEW_US / ROUND_US;
    for _ in 0..period {
        fleet.turn(&mut live);
    }
    let waits = |fleet: &Fleet<'_>| -> Vec<usize> {
        fleet.cells.iter().map(|cell| cell.waits.len()).collect()
    };
    assert!(waits(&fleet).iter().all(|&periods| periods == 1));
    let queued = [hosts::DUTY_CELL, hosts::DUTY_CELL + 1];
    for at in queued {
        let record = fleet.record_now(at);
        let standby = record.standby.expect("the seeded standby");
        let member = fleet.member_of(standby).expect("a placed standby");
        let witness = Revalidated {
            shard: record.shard,
            target: Target::of(&record),
            until_us: u64::MAX,
        };
        fleet.deliver(member, record.active, witness, fleet.round);
    }
    // H5's inbox takes a nomination for s3's active volume, and s3's standby, another host, waits on.
    let s3 = fleet.record_now(3);
    let waiter = s3.standby.and_then(|host| fleet.member_of(host));
    let bystander = fleet.record_now(hosts::DUTY_CELL).standby;
    let bystander = bystander.and_then(|host| fleet.member_of(host));
    let bystander = bystander.expect("s4's standby");
    assert!(waiter.is_some_and(|waiter| waiter != bystander));
    assert_ne!(fleet.cells[3].holder, bystander);
    let witness = Revalidated {
        shard: s3.shard,
        target: Target::of(&s3),
        until_us: u64::MAX,
    };
    fleet.deliver(bystander, s3.active, witness, fleet.round);
    for _ in 0..period {
        fleet.turn(&mut live);
    }
    assert_eq!(fleet.nominated.len(), 3, "the nominations stay queued");
    let expected: Vec<usize> = (0..fleet.cells.len())
        .map(|at| if queued.contains(&at) { 1 } else { 2 })
        .collect();
    assert_eq!(waits(&fleet), expected);
}

/// A standby process whose period holds the witness it read out of its inbox (`Fleet::held_witness`) runs no
/// other period until that one ends: while s4's standby holds a witness for s4's active volume,
/// `Fleet::standby_waits` runs no period for it. The held period is one process's own: a witness the same host
/// holds for s3's active volume, and one another host holds for s4's, hold back no period of s4's standby.
#[test]
fn a_standby_whose_period_holds_a_witness_runs_no_other_period_meanwhile() {
    use crate::failover::detect::host::Revalidated;
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let period = DUTY_VIEW_US / ROUND_US;
    let at = hosts::DUTY_CELL;
    let record = fleet.record_now(at);
    let member = fleet.cells[at].placement.standby;
    let other = (0..fleet.hosts.len()).find(|&of| of != member && of != fleet.cells[at].holder);
    let other = other.expect("a host outside s4's pair");
    let elsewhere = fleet.record_now(3).active;
    assert_ne!(elsewhere, record.active);
    let witness = Revalidated {
        shard: record.shard,
        target: Target::of(&record),
        until_us: u64::MAX,
    };
    let inboxes = [
        (member, elsewhere),
        (other, record.active),
        (member, record.active),
    ];
    let mut waited = Vec::new();
    for (of, volume) in inboxes {
        fleet.held_witness = Some(((of, volume, witness, 0), fleet.round));
        for _ in 0..period {
            fleet.turn(&mut live);
        }
        waited.push(fleet.cells[at].waits.len());
    }
    assert_eq!(waited, [1, 2, 2]);
}

/// A cell that moves to another volume, as a fresh activation moves it, excuses its standby's waits on the records
/// it then holds: the two role reads of the volume record it left leave the count with that record's requests.
#[test]
fn a_cell_that_moves_to_another_volume_excuses_only_the_waits_on_the_records_it_holds() {
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    for _ in 0..2 * (DUTY_VIEW_US / ROUND_US) {
        fleet.turn(&mut live);
    }
    let at = hosts::DUTY_CELL;
    assert_eq!(fleet.cells[at].waits[..], [(2, 0), (2, 0)]);
    let before = fleet.hosts_requests(at);
    let left = Key::Volume(fleet.cells[at].placement.volume);
    let on_left = fleet.store.0.borrow().requests(&left);
    assert!(
        on_left >= 2,
        "each period's role read reads the volume record"
    );
    fleet.cells[at].placement.volume =
        crate::failover::records::VolumeId::new("vol-0f000000000000bbb").unwrap();
    // The volume record the cell left held `on_left` requests, two of them the standby's role reads.
    assert_eq!(fleet.hosts_requests(at), before - (on_left - 2));
}

/// A host's sync of its zone's shard records, which it makes at its boot and at its resume, reaches the store and
/// leaves every cell's request count for the untouched-shard rule as it was.
#[test]
fn a_host_s_record_sync_reaches_the_store_and_leaves_every_cell_s_request_count() {
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let counts = |fleet: &Fleet<'_>| -> Vec<u64> {
        (0..fleet.cells.len())
            .map(|at| fleet.hosts_requests(at))
            .collect()
    };
    let stored = |fleet: &Fleet<'_>| -> u64 {
        let shards = fleet
            .cells
            .iter()
            .map(|cell| Key::Shard(cell.placement.shard));
        shards
            .map(|key| fleet.store.0.borrow().requests(&key))
            .sum()
    };
    let (before, read) = (counts(&fleet), stored(&fleet));
    fleet.read_records(0);
    assert!(
        stored(&fleet) > read,
        "the sync reads the zone's shard records"
    );
    assert_eq!(counts(&fleet), before);
}

/// A waiting standby has a read-only budget of two reads per view period across all records. A cross-shard read
/// counts against the reader's budget and violates the target shard's request rule.
#[test]
fn a_standby_read_of_another_shards_record_fails_the_bound_and_that_shards_request_rule() {
    let bound = "an untouched shard's standby made more than two record reads or a write in a view period of its wait";
    let request =
        "an untouched shard's records took a store request other than its own record views";
    let (s4, s5) = (hosts::DUTY_CELL, hosts::DUTY_CELL + 1);
    let strayed = |reader: usize, read: usize| {
        let index = super::standby_extra_index(reader, read);
        let config = Config::host_loss(1).hostile(Plant::StandbyExtraRead, index);
        let report = run(&config).expect("a run inside the limits");
        assert!(report.planted, "the extra read changed the run");
        // The index names both cells, so the replay reads the same record and reports the same run.
        let replayed = replay(&config, &report.recording()).expect("a replay inside the limits");
        assert_eq!(replayed, report);
        let own = Config::host_loss(1).hostile(Plant::StandbyExtraRead, reader as u32);
        assert_ne!(
            config.identity(),
            own.identity(),
            "the identity names the read cell"
        );
        report
    };
    let (third, foreign) = (strayed(s4, s5), strayed(s5, s4));
    assert_eq!(
        (&third.verdicts.untouched, &foreign.verdicts.untouched),
        (
            &Verdict::Fail(bound, "shard 5 reads 3 writes 0".into()),
            &Verdict::Fail(request, "shard 5".into())
        ),
        "{}\n{}",
        third.summary(),
        foreign.summary()
    );
}

/// An exit that names a rerun while a GET to its shard is in flight still ends the process before the run does.
/// With no episode scripted the hosts are settled when s4's tenure names `Rerun(Withdrawn)` and a GET to s4 goes out:
/// the host loop waits for the GET, tears the tenure down with its parts returned and gives the rerun its turn. H2's
/// one tenure slot is taken, so the rerun is counted unslotted.
#[test]
fn an_exit_named_while_a_get_is_in_flight_is_torn_down_and_rerun_before_the_run_ends() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let mut ended = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let serving = live[at].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        ended = Some(serving.tenure);
        fleet.send(live, at, 2, Purpose::Neighbour);
        assert_eq!(fleet.flights.len(), 1, "the GET is in flight");
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    let ended = ended.expect("the ended tenure");
    assert_eq!(report.duties.torn, [(hosts::DUTY_SHARD, ended, true)]);
    assert_eq!(report.hosts.unslotted, 1, "{}", report.summary());
}

/// A rerun queued for a host that pauses before the host loop gives it its turn waits for the host's resume: a
/// paused host's processes run nothing, and the process's next incarnation starts once the host runs again. s4's
/// tenure names `Rerun(Withdrawn)` and is torn down, then H2 pauses: the host loop ends with the rerun still queued
/// and none dropped. Once H2 runs again the loop gives the rerun its turn; H2's one tenure slot is taken, so the rerun
/// is counted unslotted.
#[test]
fn a_rerun_queued_for_a_paused_host_waits_for_its_resume() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let mut ended = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let serving = live[at].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        ended = Some(serving.tenure);
        fleet.turn(live);
        assert!(fleet.reruns.contains_key(&at), "the exit queued a rerun");
        let member = fleet.cells[at].holder;
        fleet.hosts[member].up = hosts::Up::Paused;
        fleet.run_hosts(live, slots)?;
        assert_eq!(fleet.log.rerun_dropped, 0, "the paused host's rerun");
        assert!(fleet.reruns.contains_key(&at), "the rerun waits");
        fleet.hosts[member].up = hosts::Up::Running;
        fleet.run_hosts(live, slots)?;
        assert!(fleet.reruns.is_empty(), "the rerun had its turn");
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let ended = ended.expect("the ended tenure");
    assert_eq!(report.duties.torn, [(hosts::DUTY_SHARD, ended, true)]);
    let log = &report.hosts;
    assert_eq!(
        (log.rerun_dropped, log.unslotted),
        (0, 1),
        "{}",
        report.summary()
    );
}

/// A rerun whose cell a tenure serves when the host loop gives it its turn runs no incarnation. A rerun of s4's boot
/// tenure is queued while that tenure serves on H2: the loop takes the rerun from the queue and counts it dropped,
/// not unslotted, and s4 keeps its boot tenure and its boot recovery alone.
#[test]
fn a_rerun_whose_cell_a_tenure_serves_is_dropped_and_runs_no_incarnation() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let tenure = live[at].as_ref().expect("the boot tenure").tenure;
        fleet.reruns.insert(at, (member, tenure, fleet.round));
        fleet.run_hosts(live, slots)?;
        assert!(fleet.reruns.is_empty(), "the rerun had its turn");
        let serving = live[at].as_ref().map(|serving| serving.tenure);
        assert_eq!(serving, Some(tenure), "the boot tenure serves on");
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let log = &report.hosts;
    assert_eq!(
        (log.rerun_dropped, log.unslotted),
        (1, 0),
        "{}",
        report.summary()
    );
    let recoveries = &report.shards[at].recoveries;
    assert_eq!(recoveries.len(), 1, "{}", report.summary());
}

/// A rerun whose tenure the shard record no longer names runs no incarnation. s4's tenure names `Rerun(Withdrawn)`
/// and is torn down, which queues its rerun at that tenure, and the store then commits s4's record at the next
/// attempt under the same owner: the host loop takes the rerun from the queue and counts it dropped, not unslotted,
/// and s4 recovers at its boot alone.
#[test]
fn a_rerun_at_a_tenure_the_record_no_longer_names_is_dropped_and_runs_no_incarnation() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let mut ended = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let serving = live[at].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        ended = Some(serving.tenure);
        fleet.turn(live);
        let queued = fleet.reruns.get(&at).map(|&(_, tenure, _)| tenure);
        assert_eq!(queued, ended, "the exit queued a rerun at its tenure");
        let read = fleet.record_now(at);
        let bumped = ShardRecord {
            attempts: read.attempts + 1,
            ..read
        };
        commit_shard(fleet, &bumped);
        fleet.run_hosts(live, slots)?;
        assert!(fleet.reruns.is_empty(), "the rerun had its turn");
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let ended = ended.expect("the ended tenure");
    assert_eq!(report.duties.torn, [(hosts::DUTY_SHARD, ended, true)]);
    let log = &report.hosts;
    assert_eq!(
        (log.rerun_dropped, log.unslotted),
        (1, 0),
        "{}",
        report.summary()
    );
    let recoveries = &report.shards[at].recoveries;
    assert_eq!(recoveries.len(), 1, "{}", report.summary());
}

/// A tenure that names a rerun exit under a record that names another owner ends its process for its supervisor
/// at the teardown. On the host-loss layout with no fault scripted, the store commits s4's record under its
/// standby as owner, with H2 the standby, as a takeover's write leaves it, and s4's boot tenure on H2 then names
/// `Rerun(Withdrawn)`. The teardown queues no next incarnation, since the record names another owner, and the
/// supervisor of H2's process for s4 reads that child's end there, once, under the label `Rerun` and with no
/// final status. H2's next process for the cell, the wait of the standby the record names, takes a start of its
/// own from the core, with a greater incarnation and that label, and runs under no child that ended. Under a
/// record that still names H2 owner the same exit queues the rerun, and the supervisor reads no end at the
/// teardown: it reads it at the rerun's start.
#[test]
fn a_tenure_that_names_a_rerun_under_a_record_that_names_another_owner_ends_its_child_at_the_teardown()
 {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    use crate::host::{Exit, Rerun};
    let torn = |moved: bool| {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let at = hosts::DUTY_CELL;
        let mut read = None;
        let _ = fleet.play_script_with(draws, |fleet, live, _slots| {
            for _ in 0..hosts::TAIL_ROUNDS {
                fleet.turn(live);
            }
            let member = fleet.cells[at].holder;
            let host = fleet.topology.members[member].host;
            let before = supervised_on(fleet, at, member);
            let record = fleet.record_now(at);
            let taker = record.standby.expect("s4's standby");
            if moved {
                let taken = ShardRecord {
                    owner: taker,
                    standby: Some(host),
                    attempts: record.attempts + 1,
                    ..record
                };
                commit_shard(fleet, &taken);
            }
            let serving = live[at].as_mut().expect("the boot tenure");
            serving.duty_exit = Some(Exit::Rerun(Rerun::Withdrawn));
            fleet.tear_down_ended(live);
            assert!(live[at].is_none(), "the teardown took the tenure");
            let torn = supervised_on(fleet, at, member);
            let queued = fleet.reruns.contains_key(&at);
            // The takeover that writes such a record holds the cell from its commit, and the record's standby
            // then runs its wait's period.
            if moved {
                fleet.cells[at].holder = fleet.member_of(taker).expect("the taker's member");
            }
            fleet.standby_waits();
            let waited = supervised_on(fleet, at, member);
            read = Some((host, before, torn, queued, waited));
            Ok(())
        });
        read.expect("the script ran")
    };
    let (host, before, torn_at, queued, waited) = torn(true);
    let Some(&Supervised::Start {
        incarnation: first, ..
    }) = (before.iter().rev()).find(|entry| matches!(entry, Supervised::Start { .. }))
    else {
        panic!("the boot child's start: {before:?}");
    };
    assert!(!queued, "a record that names another owner queues no rerun");
    let end = Supervised::End {
        host,
        incarnation: first,
        label: Some(Ended::Rerun),
        unpublished: false,
    };
    let mut ended = before.clone();
    ended.push(end);
    assert_eq!(
        torn_at, ended,
        "the teardown gives the supervisor its child's one end"
    );
    let [
        Supervised::Start {
            incarnation: next,
            ended: Some(Ended::Rerun),
            ..
        },
    ] = waited[ended.len()..]
    else {
        panic!(
            "one start behind the end, for the wait of the standby the record names: {waited:?}"
        );
    };
    assert!(next > first, "{next:?} follows {first:?}");
    let (_, before, torn_at, queued, waited) = torn(false);
    assert!(
        queued,
        "a record that names the host owner queues the rerun"
    );
    assert_eq!(torn_at, before, "the rerun's start reads the end");
    assert_eq!(
        waited, before,
        "the owner's host waits for no shard of its own"
    );
}

/// A queued rerun that its turn drops under a record that names another owner ends its process for its
/// supervisor at the drop. On the host-loss layout with no fault scripted, s4's boot tenure on H2 names
/// `Rerun(Withdrawn)` under a record that names H2 owner: the teardown queues the rerun, and the supervisor
/// reads no end there. The store then commits s4's record under its standby as owner, with H2 the standby, and
/// the rerun's turn drops it. No next incarnation follows, so the supervisor of H2's process for s4 reads that
/// child's end at the drop, once, under the label `Rerun` and with no final status. H2's next process for the
/// cell, the wait of the standby the record names, takes a start of its own from the core, with a greater
/// incarnation and that label, and runs under no child that ended.
#[test]
fn a_rerun_dropped_under_a_record_that_names_another_owner_ends_its_child_at_the_drop() {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    use crate::host::{Exit, Rerun};
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let mut read = None;
    let _ = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let host = fleet.topology.members[member].host;
        let before = supervised_on(fleet, at, member);
        let record = fleet.record_now(at);
        let taker = record.standby.expect("s4's standby");
        let serving = live[at].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(Exit::Rerun(Rerun::Withdrawn));
        fleet.tear_down_ended(live);
        let (of, tenure, ended) = fleet.reruns.remove(&at).expect("the exit queued a rerun");
        let queued = supervised_on(fleet, at, member);
        let taken = ShardRecord {
            owner: taker,
            standby: Some(host),
            attempts: record.attempts + 1,
            ..record
        };
        commit_shard(fleet, &taken);
        fleet.rerun(live, slots, (at, of, tenure, ended))?;
        assert_eq!(fleet.log.rerun_dropped, 1, "the rerun's turn dropped it");
        let dropped = supervised_on(fleet, at, member);
        // The takeover that writes such a record holds the cell from its commit, and the record's standby
        // then runs its wait's period.
        fleet.cells[at].holder = fleet.member_of(taker).expect("the taker's member");
        fleet.standby_waits();
        let waited = supervised_on(fleet, at, member);
        read = Some((host, before, queued, dropped, waited));
        Ok(())
    });
    let (host, before, queued, dropped, waited) = read.expect("the script ran");
    let Some(&Supervised::Start {
        incarnation: first, ..
    }) = (before.iter().rev()).find(|entry| matches!(entry, Supervised::Start { .. }))
    else {
        panic!("the boot child's start: {before:?}");
    };
    assert_eq!(queued, before, "the queued rerun's start reads the end");
    let end = Supervised::End {
        host,
        incarnation: first,
        label: Some(Ended::Rerun),
        unpublished: false,
    };
    let mut ended = before.clone();
    ended.push(end);
    assert_eq!(
        dropped, ended,
        "the drop gives the supervisor its child's one end"
    );
    let [
        Supervised::Start {
            incarnation: next,
            ended: Some(Ended::Rerun),
            ..
        },
    ] = waited[ended.len()..]
    else {
        panic!(
            "one start behind the end, for the wait of the standby the record names: {waited:?}"
        );
    };
    assert!(next > first, "{next:?} follows {first:?}");
}

/// A torn-down tenure's process ended at its rerun exit, whatever becomes of the rerun the teardown queues. On
/// the host-loss layout with no fault scripted, s4's boot tenure on H2 names `Rerun(Withdrawn)` under a record
/// that names H2 owner, and the teardown queues the rerun. Two orders follow. In the first the store commits
/// s4's record under its standby as owner, with H2 the standby, and the wait of the standby the record names
/// runs its period ahead of the rerun's turn: the period does not run under the child that exited, so the
/// supervisor reads that child's end there, under the label `Rerun` and with no final status, and the wait
/// takes a start of its own from the core, with a greater incarnation and that label; the rerun's turn then
/// drops the rerun and reads no second end. In the second the rerun's turn finds no free tenure slot of H2
/// and the rerun leaves the queue: the supervisor reads the end at that turn, and the wait that later runs
/// under the moved record takes its start behind it.
#[test]
fn a_queued_rerun_s_child_is_ended_for_a_wait_ahead_of_its_turn_and_at_a_turn_with_no_free_slot() {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    use crate::host::{Exit, Rerun};
    for unslotted in [false, true] {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let at = hosts::DUTY_CELL;
        let mut read = None;
        let _ = fleet.play_script_with(draws, |fleet, live, slots| {
            for _ in 0..hosts::TAIL_ROUNDS {
                fleet.turn(live);
            }
            let member = fleet.cells[at].holder;
            let host = fleet.topology.members[member].host;
            let before = supervised_on(fleet, at, member);
            let record = fleet.record_now(at);
            let taker = record.standby.expect("s4's standby");
            let serving = live[at].as_mut().expect("the boot tenure");
            serving.duty_exit = Some(Exit::Rerun(Rerun::Withdrawn));
            fleet.tear_down_ended(live);
            let (of, tenure, ended) = fleet.reruns.remove(&at).expect("the exit queued a rerun");
            assert_eq!(
                supervised_on(fleet, at, member),
                before,
                "the teardown reads no end"
            );
            let mut dropped = None;
            if unslotted {
                // The torn-down tenure keeps its slot, and H2 holds no other.
                assert!(!slots.free(of), "H2 holds no free slot");
                let counted = fleet.log.unslotted;
                fleet.rerun(live, slots, (at, of, tenure, ended))?;
                assert_eq!(
                    fleet.log.unslotted,
                    counted + 1,
                    "the turn found no free slot"
                );
                dropped = Some(supervised_on(fleet, at, member));
            }
            let taken = ShardRecord {
                owner: taker,
                standby: Some(host),
                attempts: record.attempts + 1,
                ..record
            };
            commit_shard(fleet, &taken);
            // The takeover that writes such a record holds the cell from its commit.
            fleet.cells[at].holder = fleet.member_of(taker).expect("the taker's member");
            let periods = fleet.cells[at].waits.len();
            fleet.standby_waits();
            assert_eq!(
                fleet.cells[at].waits.len(),
                periods + 1,
                "H2's wait ran a period"
            );
            let waited = supervised_on(fleet, at, member);
            if !unslotted {
                fleet.rerun(live, slots, (at, of, tenure, ended))?;
                assert_eq!(fleet.log.rerun_dropped, 1, "the rerun's turn dropped it");
                assert_eq!(
                    supervised_on(fleet, at, member),
                    waited,
                    "the drop reads no second end"
                );
            }
            read = Some((host, before, dropped, waited));
            Ok(())
        });
        let (host, before, dropped, waited) = read.expect("the script ran");
        let Some(&Supervised::Start {
            incarnation: first, ..
        }) = (before.iter().rev()).find(|entry| matches!(entry, Supervised::Start { .. }))
        else {
            panic!("the boot child's start: {before:?}");
        };
        let end = Supervised::End {
            host,
            incarnation: first,
            label: Some(Ended::Rerun),
            unpublished: false,
        };
        let mut ended = before.clone();
        ended.push(end);
        if let Some(dropped) = dropped {
            assert_eq!(
                dropped, ended,
                "the turn with no free slot gives the supervisor its child's one end"
            );
        }
        assert_eq!(
            waited.get(..ended.len()),
            Some(&ended[..]),
            "unslotted {unslotted}: the wait does not run under the child that exited"
        );
        let [
            Supervised::Start {
                incarnation: next,
                ended: Some(Ended::Rerun),
                ..
            },
        ] = waited[ended.len()..]
        else {
            panic!("unslotted {unslotted}: one start behind the end, for the wait: {waited:?}");
        };
        assert!(next > first, "{next:?} follows {first:?}");
    }
}

/// The agent ends the turn of a run's held final status on that status, and its next report seals the held
/// load.
#[test]
fn the_agent_seals_the_held_load_of_a_final_status_as_the_one_status_of_its_turn() {
    use super::alarms::Source;
    use crate::failover::report::{Phase, Reader, ReportKey};
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let mut read = None;
    let _ = fleet.play_script_with(draws, |fleet, live, _| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let host = fleet.topology.members[member].host;
        let placement = fleet.cells[at].placement;
        let run = fleet.run_or_start(member, at);
        let record = fleet.record_now(at);
        let serving = live[at].take().expect("the boot tenure");
        fleet.cells[at].close(&serving, true);
        drop(serving);
        let held = crate::host::agent::tests::held_load_final(&record, run);
        assert_eq!(
            (held.shard, held.volume),
            (placement.shard, placement.volume)
        );
        let wire = fleet.wire(member, at);
        assert!(wire.link.status.publish(held), "the volume's cell is free");
        fleet.hosts[member].watch = Some(placement.volume);
        let sealed = fleet.alarms.sealed.len();
        // Two report periods of turns: the turn that takes the held final status, and a seal behind it.
        for _ in 0..2 * hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let watched = fleet.hosts[member].watched.clone();
        read = Some((
            host,
            placement.shard,
            run,
            watched,
            sealed,
            fleet.alarms.sealed.clone(),
        ));
        Ok(())
    });
    let (host, shard, run, watched, from, sealed) = read.expect("the script ran");
    let received: Vec<(u64, Phase)> = (watched.iter())
        .filter(|(_, status)| status.run() == run)
        .map(|(turn, status)| (*turn, status.phase))
        .collect();
    let [(_, Phase::Held)] = received[..] else {
        panic!("the held final status, once: {received:?}");
    };
    // The production reader reads every sealed report in order; the entries are those H2 sealed for the shard
    // behind the held turn.
    let mut reader = Reader::default();
    let mut entries = Vec::new();
    for (index, sealed) in sealed.iter().enumerate() {
        if sealed.source != Source::Report {
            continue;
        }
        let key = |host| Some(ReportKey::derive(&hosts::host_key(host)));
        let accepted = reader.accept(&sealed.bytes, key);
        let accepted =
            accepted.unwrap_or_else(|refused| panic!("the reader refuses a report: {refused:?}"));
        if index < from || accepted.writer.host != host {
            continue;
        }
        let own = accepted.entries.iter().filter(|entry| entry.shard == shard);
        entries.push(own.map(|entry| entry.held_load()).collect::<Vec<bool>>());
    }
    assert!(
        !entries.is_empty(),
        "H2 sealed a report behind the held turn"
    );
    let latched = entries.iter().filter(|own| **own == [true]).count();
    assert!(
        latched > 0 && entries.last() == Some(&vec![true]),
        "H2's reports carry the held load as the shard's entry: {entries:?}"
    );
}

/// The statuses a volume's incarnations announced reach the agent in the order the volume published them and
/// ahead of the status the fleet built for the volume that turn. The case constructs a turn in which H3 holds
/// both a rising tenure and a deposed tenure for s3. Two incarnations each published `Starting`: the agent
/// receives the two `Starting` statuses, the older run's first, then the deposed tenure's sample.
#[test]
fn the_starting_statuses_of_a_volume_reach_the_agent_in_their_order_ahead_of_the_status_built_for_it()
 {
    use super::alarms::Source;
    use crate::failover::report::{Phase, Reader, ReportKey};
    use crate::host::link::Status;
    use crate::host::{Exit, Rerun};
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::FAULTED;
    let mut read = None;
    let _ = fleet.play_script_with(draws, |fleet, live, slots| {
        let member = fleet.cells[at].holder;
        let host = fleet.topology.members[member].host;
        let placement = fleet.cells[at].placement;
        let (shard, volume) = (placement.shard, placement.volume);
        assert!(
            slots.free(member),
            "H3 holds a tenure slot beside its boot tenure's"
        );
        // The tenures of the shard's entries in each report the host sealed since the last read, through the
        // production reader, which reads every sealed report in order.
        let mut reader = Reader::default();
        let mut fed = 0;
        let mut reported = |fleet: &Fleet<'_>| {
            let mut reports = Vec::new();
            for sealed in &fleet.alarms.sealed[fed..] {
                if sealed.source != Source::Report {
                    continue;
                }
                let key = |host| Some(ReportKey::derive(&hosts::host_key(host)));
                let accepted = reader.accept(&sealed.bytes, key);
                let accepted = accepted
                    .unwrap_or_else(|refused| panic!("the reader refuses a report: {refused:?}"));
                if accepted.writer.host == host {
                    let own = accepted.entries.iter().filter(|entry| entry.shard == shard);
                    reports.push(own.map(|entry| entry.tenure).collect::<Vec<_>>());
                }
            }
            fed = fleet.alarms.sealed.len();
            reports
        };
        // The host seals a report every `REPORT_ROUNDS` rounds: the lead-in ends on the round ahead of a seal,
        // so the turn that receives the announced statuses seals one.
        let mut sealing = None;
        for _ in 0..hosts::TAIL_ROUNDS {
            let round = fleet.round;
            fleet.turn(live);
            if !reported(fleet).is_empty() {
                sealing = Some(round);
            }
        }
        let sealing = sealing.expect("H3 sealed a report in the lead-in");
        while !(fleet.round - sealing).is_multiple_of(hosts::REPORT_ROUNDS) {
            fleet.turn(live);
            assert!(reported(fleet).is_empty(), "a report ahead of its period");
        }
        let moved = live[at].take().expect("the boot tenure");
        live.push(Some(moved));
        fleet.depose(at, member);
        let (_, first, ended, wire) = fleet.start(member, at);
        let starting = Status {
            ended,
            ..Status::idle(shard, volume, first, Phase::Starting)
        };
        assert!(
            wire.link.status.publish(starting),
            "the volume's cell is free"
        );
        assert_eq!(wire.take(), Some(starting));
        drop(wire);
        fleet.note_exit(member, at, &Exit::Rerun(Rerun::Records));
        fleet.hosts[member].watch = Some(volume);
        let round = fleet.round;
        fleet.restart_named(live, slots, at)?;
        assert_eq!(
            fleet.round, round,
            "the restart's incarnation takes no turn"
        );
        let next = fleet.run_or_start(member, at);
        fleet.turn(live);
        let reports = reported(fleet);
        let watched = fleet.hosts[member].watched.clone();
        read = Some((first, next, watched, reports));
        Ok(())
    });
    let (first, next, watched, reports) = read.expect("the script ran");
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    let entries: Vec<bool> = (watched.iter())
        .map(|(_, status)| status.entry.is_some())
        .collect();
    assert_eq!(
        entries,
        [false, false, true],
        "the deposed tenure's sample alone carries an entry"
    );
    let received: Vec<_> = (watched.iter())
        .map(|(turn, status)| (*turn, status.run(), status.phase, status.tenure))
        .collect();
    let [
        (turn, older, Phase::Starting, None),
        (second, newer, Phase::Starting, None),
        (third, sampled, _, Some(deposed)),
    ] = received[..]
    else {
        panic!("the two Starting statuses, then the deposed tenure's sample: {received:?}");
    };
    assert_eq!([second, third], [turn; 2], "one turn holds the three");
    assert_eq!(
        [older, newer, sampled],
        [first, next, next],
        "the announced statuses stand in the order of their runs, ahead of the one the fleet built"
    );
    assert_eq!(
        reports,
        [vec![Some(deposed)]],
        "the turn's one report carries the deposed tenure's entry"
    );
}

/// A torn-down tenure ends its process for its supervisor where the teardown returned the owner's parts, and
/// a kept owner's process reads no end. On the host-loss layout with no fault scripted, s4's boot tenure on
/// H2 names `Deposed`, in its cell's slot or, withdrawn, in a deposed slot past the cells. Where the teardown
/// returns the owner's parts, the supervisor reads the boot child's end there, under the label `Deposed` and
/// with no final status. Where every teardown reads as one whose owner kept its custody
/// (`Fleet::kept_owner`), the process runs on: the supervision log gains no entry.
#[test]
fn a_teardown_that_keeps_its_owner_gives_the_supervisor_no_end_of_its_process() {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    use crate::host::Exit;
    for (kept, deposed) in [(false, false), (true, false), (false, true), (true, true)] {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let at = hosts::DUTY_CELL;
        let mut read = None;
        let _ = fleet.play_script_with(draws, |fleet, live, _| {
            for _ in 0..hosts::TAIL_ROUNDS {
                fleet.turn(live);
            }
            let member = fleet.cells[at].holder;
            let host = fleet.topology.members[member].host;
            let before = supervised_on(fleet, at, member);
            fleet.kept_owner = kept;
            let serving = live[at].as_mut().expect("the boot tenure");
            serving.duty_exit = Some(Exit::Deposed);
            if deposed {
                serving.withdrawn = true;
                let moved = live[at].take().expect("the boot tenure");
                live.push(Some(moved));
                fleet.depose(at, member);
                fleet.withdraw(live);
            } else {
                fleet.tear_down_ended(live);
            }
            let torn: Vec<bool> = fleet.torn.iter().map(|&(.., shut)| shut).collect();
            assert_eq!(torn, [!kept], "one teardown");
            read = Some((host, before, supervised_on(fleet, at, member)));
            Ok(())
        });
        let (host, before, after) = read.expect("the script ran");
        let Some(&Supervised::Start {
            incarnation: first, ..
        }) = (before.iter().rev()).find(|entry| matches!(entry, Supervised::Start { .. }))
        else {
            panic!("the boot child's start: {before:?}");
        };
        let end = Supervised::End {
            host,
            incarnation: first,
            label: Some(Ended::Deposed),
            unpublished: false,
        };
        let mut expected = before.clone();
        if !kept {
            expected.push(end);
        }
        assert_eq!(after, expected, "kept {kept}, in a deposed slot {deposed}");
    }
}

/// A tenure that names its exit on a host that then pauses waits for the resume to be torn down, as its rerun
/// does: a paused host's processes run nothing. s4's tenure names `Rerun(Withdrawn)` and H2 pauses before the round
/// that would tear it down: the round leaves the tenure in its slot, lists no teardown and queues no rerun. Once H2
/// runs again the next round tears the tenure down and queues its rerun.
#[test]
fn a_tenure_whose_host_paused_waits_for_the_resume_to_be_torn_down() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let serving = live[at].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        let member = fleet.cells[at].holder;
        fleet.hosts[member].up = hosts::Up::Paused;
        fleet.turn(live);
        assert!(live[at].is_some(), "the paused host's tenure stays");
        assert!(fleet.torn.is_empty(), "{:?}", fleet.torn);
        assert!(fleet.reruns.is_empty());
        assert!(
            !fleet.ending(live),
            "a paused host's ended tenure holds no run open"
        );
        fleet.hosts[member].up = hosts::Up::Running;
        assert!(fleet.ending(live));
        fleet.turn(live);
        assert!(live[at].is_none(), "the resumed host's tenure is torn down");
        assert_eq!(fleet.torn.len(), 1);
        assert!(
            fleet.reruns.contains_key(&at),
            "the teardown queued the rerun"
        );
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(report.hosts.rerun_pending, 0, "{}", report.summary());
}

/// A volume fault closes a tenure whose exit awaits its teardown as an uncounted withdrawal, as a host crash does:
/// its exit judges it. s3's shard record names its standby owner at the next attempt, and s3's tenure reads it and
/// names `Deposed` with its authority withdrawn; the injector's stall of s3's volume, before the turn that would tear
/// the tenure down, closes it with no withdrawal counted.
#[test]
fn a_volume_fault_closes_a_tenure_awaiting_its_teardown_uncounted() {
    let config = Config::stall(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::FAULTED;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let read = fleet.record_now(at);
        let standby = read.standby.expect("s3's standby");
        let taken = ShardRecord {
            owner: standby,
            standby: None,
            attempts: read.attempts + 1,
            ..read
        };
        commit_shard(fleet, &taken);
        let serving = live[at].as_mut().expect("the boot tenure");
        super::duties_ended(serving, &mut actors::duties);
        assert!(super::awaits_teardown(serving), "{:?}", serving.duty_exit);
        assert_ne!(serving.owner.authority_report().state, State::Serving);
        fleet.fail_volume(live, slots, at, super::volumes::Device::Stalled)?;
        assert_eq!(fleet.cells[at].withdrawals, 0, "the faulted tenure's close");
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    let volume = report.shards[at].placement.volume;
    let versions = super::oracles::versions_of(&report.evidence.volume_histories, volume);
    let (_, last) = versions.last().expect("s3's volume record");
    let record = report.evidence.histories[at].1.last().expect("s3's record");
    let owner = record.owner.get();
    let pinned: Vec<u64> = last.ended_pairs().map(|pair| pair.host.get()).collect();
    let holds =
        (report.hosts.held.iter()).any(|&(_, host, shard)| (host, shard) == (owner, at as u32 + 1));
    assert!(
        pinned.is_empty() && holds,
        "the run ends with the record's owner {owner} holding at its first Report on the stalled device and no \
         entry of the volume's record ended: pinned {pinned:?}"
    );
}

/// A replacement's first activation tears down an ended tenure of the displaced volume only while that tenure's
/// host runs: a paused host's process runs no teardown. A loss watches s3, then the zone lists s3's volume lost
/// while its device still serves and H3 pauses, so the loop replaces the volume under H3's live tenure and flips
/// s3 to a replacement that another, running host owns. The tenure withdraws and its exit reads
/// `Rerun(Withdrawn)` as that host's activation comes due. With H3 still paused the activation closes the tenure
/// and lists no teardown; with H3 running again it tears the tenure down. Either way the close counts no
/// withdrawal and the loss drops its watch of s3. The teardown ends the tenure's process for its supervisor: H3's
/// supervisor for the cell reads its boot child's end there, under the label `Rerun` and with no final status,
/// ahead of the retirement of the cell's supervisors, which would drop the child with its end unread. The paused
/// host's process runs nothing, and its supervisor reads no end.
#[test]
fn a_first_fresh_activation_tears_down_an_ended_tenure_only_on_a_running_host() {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
    for paused in [true, false] {
        let config = Config::lost_alone(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let at = hosts::FAULTED;
        let ran = fleet.play_script_with(draws, |fleet, live, slots| {
            let member = fleet.cells[at].holder;
            fleet.open_loss(live, Vec::new(), hosts::Ends::Hosts)?;
            let watches = |fleet: &Fleet<'_>| {
                let mut watched = (fleet.losses.iter()).flat_map(|open| &open.episode.before);
                watched.any(|sampled| sampled.at == at)
            };
            assert!(watches(fleet), "the loss watches s3");
            let lost = VolumeCondition {
                state: ListedVolumeState::Error,
                status: VolumeStatus::Impaired,
            };
            let (zone, volume) = (fleet.zone_of(at), fleet.cells[at].placement.volume);
            let double = fleet.double(zone).expect("the zone's double");
            double.volume(volume, lost);
            fleet.hosts[member].up = hosts::Up::Paused;
            for _ in 0..hosts::HORIZON_ROUNDS {
                if fleet.fresh_due().is_some() {
                    break;
                }
                fleet.turn(live);
            }
            assert_eq!(fleet.fresh_due(), Some(at), "the loop flipped s3");
            assert_eq!(fleet.hosts[member].up, hosts::Up::Paused);
            let owner = fleet.member_of(fleet.record_now(at).owner);
            assert_ne!(
                owner,
                Some(member),
                "the replacement's owner is another host"
            );
            let serving = live[at].as_mut().expect("the displaced volume's tenure");
            let now = serving.turn * ROUND_US;
            use crate::failover::serving::{Cause, Event};
            (serving.owner).authority_event(Event::Withdraw(Cause::Unheld), now);
            serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
            let tenure = serving.tenure;
            assert!(watches(fleet), "the loss watches s3 until the activation");
            if !paused {
                fleet.hosts[member].up = hosts::Up::Running;
            }
            let before = supervised_on(fleet, at, member);
            fleet.activate_fresh(live, slots, at)?;
            let torn: Vec<Tenure> = fleet.torn.iter().map(|&(_, of, _)| of).collect();
            let expected = if paused { Vec::new() } else { vec![tenure] };
            assert_eq!(torn, expected, "paused {paused}");
            assert_eq!(fleet.cells[at].withdrawals, 0, "paused {paused}");
            assert!(!watches(fleet), "paused {paused}: the loss dropped s3");
            let [
                Supervised::Start {
                    host,
                    incarnation: boot,
                    ..
                },
                Supervised::Starting { .. },
                Supervised::Recovered { .. },
            ] = before[..]
            else {
                panic!("H3's boot child: {before:?}");
            };
            let end = Supervised::End {
                host,
                incarnation: boot,
                label: Some(Ended::Rerun),
                unpublished: false,
            };
            let mut read = before.clone();
            if !paused {
                read.push(end);
            }
            assert_eq!(supervised_on(fleet, at, member), read, "paused {paused}");
            Ok(())
        });
        ran.expect("a run inside the limits");
    }
}

/// The outgoing tenure of a planned handoff that stopped on its transfer waits for its host's resume to be torn
/// down, as an ended tenure does. Once the gate admitted the handoff of s2 from H0 to H5 and the fleet logged the
/// transfer, the shard record names H5 owner, the tenure's exit reads `Stopped` and H0 pauses:
/// `Fleet::end_transferred` leaves the tenure in its slot, lists no teardown and leaves the transfer unstopped.
/// Once H0 runs again the same step tears the tenure down and marks the transfer stopped with it.
#[test]
fn a_stopped_outgoing_tenure_on_a_paused_host_waits_for_the_resume_to_be_torn_down() {
    let config = Config::planned_handoff(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::HANDED;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        let logged = |fleet: &Fleet<'_>| fleet.waves.log().transfers.first().copied();
        for _ in 0..hosts::HORIZON_ROUNDS {
            if logged(fleet).is_some() {
                break;
            }
            fleet.turn(live);
        }
        let transfer = logged(fleet).expect("the admitted transfer");
        let read = fleet.record_now(at);
        assert_eq!((transfer.shard, transfer.stopped), (read.shard.get(), None));
        assert_eq!(transfer.from, read.owner.get(), "the transfer is unwritten");
        let target = crate::failover::sim::host(transfer.to);
        let written = ShardRecord {
            owner: target,
            standby: None,
            ..read
        };
        commit_shard(fleet, &written);
        let member = fleet.cells[at].holder;
        let serving = live[at].as_mut().expect("the outgoing tenure");
        serving.duty_exit = Some(crate::host::Exit::Stopped);
        let tenure = serving.tenure;
        fleet.hosts[member].up = hosts::Up::Paused;
        fleet.end_transferred(live);
        assert!(live[at].is_some(), "the paused host's tenure stays");
        assert!(fleet.torn.is_empty(), "{:?}", fleet.torn);
        assert_eq!(logged(fleet).and_then(|transfer| transfer.stopped), None);
        fleet.hosts[member].up = hosts::Up::Running;
        fleet.end_transferred(live);
        assert!(live[at].is_none(), "the resumed host's tenure is torn down");
        assert_eq!(fleet.torn, [(read.shard.get(), tenure, true)]);
        let stopped = logged(fleet).and_then(|transfer| transfer.stopped);
        assert_eq!(stopped.map(|(_, of)| of), Some(tenure));
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// A tenure that withdrew and named its exit, and that a takeover then deposed while its host is paused, waits for
/// the resume as well: `Fleet::withdraw` ends a deposed tenure only on a running host. s4's tenure withdraws and
/// names `Rerun(Withdrawn)`, H2 pauses, and the tenure moves to a deposed slot as a standby's takeover moves it. The
/// next round leaves it there, lists no teardown and records no withdrawal. Once H2 runs again the next round tears
/// it down and records its withdrawal. In the run that ends with H2 still paused, the tenure closes at the run's
/// end and counts as no deposed tenure still serving.
#[test]
fn a_deposed_tenure_on_a_paused_host_waits_for_the_resume_to_be_torn_down() {
    for resumes in [true, false] {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let at = hosts::DUTY_CELL;
        let ran = fleet.play_script_with(draws, |fleet, live, _| {
            for _ in 0..hosts::TAIL_ROUNDS {
                fleet.turn(live);
            }
            let serving = live[at].as_mut().expect("the boot tenure");
            serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
            serving.withdrawn = true;
            let member = fleet.cells[at].holder;
            fleet.hosts[member].up = hosts::Up::Paused;
            let deposed = live[at].take().expect("the boot tenure");
            live.push(Some(deposed));
            fleet.deposed.push((at, member));
            let slot = live.len() - 1;
            fleet.turn(live);
            assert!(live[slot].is_some(), "the paused host's tenure stays");
            assert!(fleet.torn.is_empty(), "{:?}", fleet.torn);
            assert!(fleet.log.withdrawals.is_empty());
            if resumes {
                fleet.hosts[member].up = hosts::Up::Running;
                fleet.turn(live);
                assert!(
                    live[slot].is_none(),
                    "the resumed host's tenure is torn down"
                );
                assert_eq!(fleet.torn.len(), 1);
            }
            Ok(())
        });
        let report = ran.expect("a run inside the limits");
        let log = &report.hosts;
        assert_eq!(
            (log.withdrawals.len(), log.unwithdrawn),
            (usize::from(resumes), 0),
            "{}",
            report.summary()
        );
    }
}

/// A deposed tenure that has not withdrawn when the run ends counts as a deposed owner still serving, and the run
/// fails by name. H2 pauses while s4's boot tenure serves, and the tenure moves to a deposed slot as a standby's
/// takeover moves it, with no `Withdrawn` step emitted. The next round leaves it there. The run that ends with H2
/// still paused closes the tenure with no withdrawal counted for its shard, counts it in `HostLog::unwithdrawn`
/// and fails `UNWITHDRAWN`.
#[test]
fn a_deposed_tenure_that_has_not_withdrawn_at_the_runs_end_fails_the_run_by_name() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        fleet.hosts[member].up = hosts::Up::Paused;
        let deposed = live[at].take().expect("the boot tenure");
        assert!(!deposed.withdrawn, "the tenure emitted no Withdrawn step");
        live.push(Some(deposed));
        fleet.deposed.push((at, member));
        let slot = live.len() - 1;
        fleet.turn(live);
        assert!(live[slot].is_some(), "the paused host's tenure stays");
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let log = &report.hosts;
    assert_eq!(
        (log.withdrawals.len(), log.unwithdrawn),
        (0, 1),
        "{}",
        report.summary()
    );
    assert_eq!(
        report.evidence.settle[at].withdrawals,
        0,
        "{}",
        report.summary()
    );
    assert_eq!(
        hosts::UNWITHDRAWN,
        "a deposed owner kept serving to the end of the run"
    );
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(hosts::UNWITHDRAWN),
        "{}",
        report.summary()
    );
}

/// A deposed tenure that withdrew on a running host holds the host loop open for the turn that tears it down, as
/// a shard's current tenure that named its exit does. s4's tenure moves to a deposed slot, as a standby's takeover
/// moves it. While it serves it holds no run open, and neither does an exit its duties named: `Fleet::withdraw`
/// ends a deposed tenure by its withdrawal alone. Once it withdrew it holds no run open while H2 is paused and
/// holds one open while H2 runs. The host loop, whose quiet tail has passed with nothing else pending, then takes
/// the turn that tears the tenure down and records its withdrawal before it ends, and the report lists both.
#[test]
fn a_withdrawn_deposed_tenure_on_a_running_host_holds_the_host_loop_open_for_its_teardown() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let shard = fleet.cells[at].placement.shard.get();
    let mut ended = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let deposed = live[at].take().expect("the boot tenure");
        ended = Some(deposed.tenure);
        live.push(Some(deposed));
        fleet.deposed.push((at, member));
        let slot = live.len() - 1;
        assert!(!fleet.ending(live), "a deposed tenure that serves");
        let serving = live[slot].as_mut().expect("the deposed tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        assert!(!fleet.ending(live), "a deposed tenure's exit alone");
        live[slot].as_mut().expect("the deposed tenure").withdrawn = true;
        fleet.hosts[member].up = hosts::Up::Paused;
        assert!(!fleet.ending(live), "a paused host's withdrawn tenure");
        fleet.hosts[member].up = hosts::Up::Running;
        assert!(fleet.ending(live), "a running host's withdrawn tenure");
        let round = fleet.round;
        fleet.run_hosts(live, slots)?;
        assert_eq!(fleet.round, round + 1, "the loop took one turn");
        assert!(live[slot].is_none(), "the turn tore the tenure down");
        assert!(!fleet.ending(live));
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let log = &report.hosts;
    let withdrawn: Vec<u32> = log.withdrawals.iter().map(|&(of, _)| of).collect();
    assert_eq!((withdrawn, log.unwithdrawn), (vec![shard], 0));
    let tenure = ended.expect("the deposed tenure");
    assert_eq!(report.duties.torn, [(shard, tenure, true)]);
}

/// A run that ends with a rerun still queued for a paused host reports it pending, and a tenure still awaiting its
/// teardown there closes uncounted. s4's tenure names `Rerun(Withdrawn)` and is torn down; s3's tenure withdraws its
/// authority and names the same exit; then both their hosts pause and the host loop ends with s4's rerun queued and s3's tenure in its slot. The
/// report counts one pending rerun and no withdrawal of s3, and its host line names the count. A report whose rerun
/// was replaced before its turn fails by name.
#[test]
fn a_rerun_left_queued_at_the_runs_end_is_reported_pending() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let withdrawn = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
        live[at].as_mut().expect("the boot tenure").duty_exit = Some(withdrawn.clone());
        fleet.turn(live);
        assert!(fleet.reruns.contains_key(&at), "the exit queued a rerun");
        let s3 = live[3].as_mut().expect("s3's boot tenure");
        let now = s3.turn * ROUND_US;
        use crate::failover::serving::{Cause, Event};
        s3.owner
            .authority_event(Event::Withdraw(Cause::Unheld), now);
        s3.duty_exit = Some(withdrawn);
        for of in [at, 3] {
            let member = fleet.cells[of].holder;
            fleet.hosts[member].up = hosts::Up::Paused;
        }
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    let log = &report.hosts;
    assert_eq!(
        (log.rerun_pending, log.rerun_dropped),
        (1, 0),
        "{}",
        report.summary()
    );
    assert_eq!(
        report.evidence.settle[3].withdrawals,
        0,
        "{}",
        report.summary()
    );
    let lines = report.lines().join("\n");
    assert!(
        lines.contains(" rerun-pending 1 rerun-displaced 0 "),
        "{lines}"
    );
    assert_eq!(
        hosts::RERUN_DISPLACED,
        "a queued rerun was replaced before its turn"
    );
    let mut displaced = report.clone();
    displaced.hosts.rerun_displaced = 1;
    assert_eq!(
        hosts::expected(&displaced).rule(),
        Some(hosts::RERUN_DISPLACED)
    );
}

/// A handoff fault's crash that drops a tenure while a rerun is queued for its cell replaces that rerun, and the run
/// fails by name. A rerun is queued for s4's cell while its boot tenure serves, and the fault hook reads that tenure
/// crashed at its transfer request: `Fleet::crash_handed` drops the tenure, queues its process's next incarnation in
/// place of the queued one and counts the replaced rerun, and the report of the run that ends there fails
/// `RERUN_DISPLACED`.
#[test]
fn a_handed_crash_that_replaces_a_queued_rerun_fails_the_run_by_name() {
    use super::handoff_faults::{Boundary, HandoffFault};
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let tenure = live[at].as_ref().expect("the boot tenure").tenure;
        fleet.reruns.insert(at, (member, tenure, fleet.round));
        let shard = fleet.cells[at].placement.shard;
        let host = fleet.topology.members[member].host;
        {
            let mut hook = fleet.waves.fault.borrow_mut();
            let fault = HandoffFault::Crash(Boundary::TransferSent);
            hook.armed = Some((fault, at, shard, host, host));
            hook.crashed = true;
        }
        fleet.crash_handed(live);
        assert!(live[at].is_none(), "the crashed tenure is dropped");
        assert!(
            fleet.reruns.contains_key(&at),
            "its next incarnation is queued"
        );
        assert_eq!(fleet.log.rerun_displaced, 1);
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(report.hosts.rerun_displaced, 1, "{}", report.summary());
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(hosts::RERUN_DISPLACED),
        "{}",
        report.summary()
    );
}

/// A teardown that queues a rerun while one is queued for its cell replaces that rerun, and the run fails by name.
/// A rerun is queued for s4's cell a round earlier while its boot tenure serves, and the tenure's duties then name
/// `Rerun(Withdrawn)`: `Fleet::tear_down_ended` tears the tenure down with its owner shut, queues its process's
/// next incarnation at this round in place of the queued one and counts the replaced rerun, and the report of the
/// run that ends there fails `RERUN_DISPLACED`.
#[test]
fn a_teardown_that_replaces_a_queued_rerun_fails_the_run_by_name() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let serving = live[at].as_mut().expect("the boot tenure");
        let tenure = serving.tenure;
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        let ended = (member, tenure, fleet.round);
        let queued = (member, tenure, fleet.round - 1);
        assert_eq!(fleet.reruns.insert(at, queued), None, "no rerun is queued");
        fleet.tear_down_ended(live);
        assert!(live[at].is_none(), "the ended tenure is torn down");
        assert_eq!(
            fleet.reruns.get(&at),
            Some(&ended),
            "its next incarnation takes the queued rerun's place"
        );
        assert_eq!(fleet.log.rerun_displaced, 1);
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(report.hosts.rerun_displaced, 1, "{}", report.summary());
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(hosts::RERUN_DISPLACED),
        "{}",
        report.summary()
    );
}

/// A handoff fault's crash that drops a tenure whose duties named an exit counts no withdrawal for it, as every
/// other close of such a tenure: its exit judges it. s4's boot tenure withdraws its authority, and the fault hook
/// reads the tenure crashed at its transfer request. With the tenure's exit named `Rerun(Withdrawn)`,
/// `Fleet::crash_handed` drops it with no withdrawal counted, the run's settle check stays unrun and the listed
/// exit fails the credit. With no exit named the same crash counts one withdrawal, and the settle check fails by
/// the withdrawn rule.
#[test]
fn a_handed_crash_counts_no_withdrawal_for_a_tenure_whose_duties_named_an_exit() {
    use super::handoff_faults::{Boundary, HandoffFault};
    use crate::failover::serving::{Cause, Event};
    for named in [true, false] {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let at = hosts::DUTY_CELL;
        let ran = fleet.play_script_with(draws, |fleet, live, _| {
            for _ in 0..hosts::TAIL_ROUNDS {
                fleet.turn(live);
            }
            let serving = live[at].as_mut().expect("the boot tenure");
            let now = serving.turn * ROUND_US;
            (serving.owner).authority_event(Event::Withdraw(Cause::Unheld), now);
            if named {
                let withdrawn = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
                serving.duty_exit = Some(withdrawn);
            }
            let shard = fleet.cells[at].placement.shard;
            let host = fleet.topology.members[fleet.cells[at].holder].host;
            {
                let mut hook = fleet.waves.fault.borrow_mut();
                let fault = HandoffFault::Crash(Boundary::TransferSent);
                hook.armed = Some((fault, at, shard, host, host));
                hook.crashed = true;
            }
            fleet.crash_handed(live);
            assert!(live[at].is_none(), "the crashed tenure is dropped");
            let counted = usize::from(!named);
            assert_eq!(fleet.cells[at].withdrawals, counted, "named {named}");
            Ok(())
        });
        let report = ran.expect("a run inside the limits");
        let settles = match named {
            true => Verdict::Unrun(oracles::NO_RECONCILER),
            false => Verdict::Fail(oracles::WITHDRAWN, "shard 5 1 tenures".into()),
        };
        assert_eq!(report.verdicts.settles, settles, "named {named}");
        assert_eq!(report.duties.exits.len(), usize::from(named));
        let unscripted = hosts::unscripted_exit(&report).is_some();
        assert_eq!(unscripted, named, "{}", report.summary());
    }
}

/// A crash ends the process whose next incarnation is queued. s4's tenure names `Rerun(Withdrawn)` and is torn
/// down, and its host pauses before the host loop gives the rerun its turn; the host then crashes and returns at
/// once. The crash drops the queued rerun and counts it, and the return restarts s4 once, as the shard its host held
/// at its stop: s4 recovers at boot and at that return, and at no rerun beside it.
#[test]
fn a_crash_drops_the_rerun_queued_for_its_hosts_ended_tenure() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let at = hosts::DUTY_CELL;
    let member = fleet.cells[at].holder;
    let crash = Episode {
        trigger: Trigger::When(|fleet| {
            let paused = |member: &usize| fleet.hosts[*member].up == hosts::Up::Paused;
            fleet.reruns.values().any(|(member, ..)| paused(member))
        }),
        scope: vec![member],
        action: Action::Crash,
        heal: Some(0),
    };
    fleet.faults = Faults::new(vec![crash], fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut ended = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let serving = live[at].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        ended = Some(serving.tenure);
        fleet.turn(live);
        assert!(fleet.reruns.contains_key(&at), "the exit queued a rerun");
        fleet.hosts[member].up = hosts::Up::Paused;
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.episodes(live, slots)?;
            if fleet.faults.fired[0].is_some() {
                break;
            }
            fleet.turn(live);
        }
        assert!(fleet.faults.fired[0].is_some(), "the crash fired");
        assert!(
            fleet.reruns.is_empty(),
            "the crash dropped the queued rerun"
        );
        assert_eq!(fleet.log.rerun_dropped, 1);
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    let ended = ended.expect("the ended tenure");
    assert_eq!(report.duties.torn, [(hosts::DUTY_SHARD, ended, true)]);
    assert_eq!(report.hosts.fired.len(), 1);
    assert!(report.hosts.fired[0].is_some(), "{}", report.summary());
    assert_eq!(report.hosts.rerun_dropped, 1, "{}", report.summary());
    let recoveries = &report.shards[at].recoveries;
    assert_eq!(recoveries.len(), 2, "{}", report.summary());
    let returned: Vec<_> = (report.zones.restarts.iter())
        .map(|&(shard, _, tenure, _)| (shard, tenure))
        .collect();
    assert_eq!(returned, [(hosts::DUTY_SHARD, recoveries[1].tenure)]);
}

/// Fast witnesses of the untouched-shard rule's exact form, over H0's loss with the report altered: one extra read of
/// s4's shard record through its duties' store fails it by the reads rule, and one rewrite of that record, with the
/// read before it, by the writes rule; the unaltered run passes. The scheduled case runs the live controls ([`untouched_controls_on`]) on
/// root 1.
#[test]
fn untouched_shard_controls_fail_by_one_extra_read_and_one_duty_write() {
    let reads = "an untouched shard's reads were other than one volume-record and one shard-record read a view period and one shard-record read more behind each new version of the volume record";
    let write = "an untouched shard's serving duties wrote its records";
    let report = passing(&Config::host_loss(1));
    let judged = |edit: fn(&mut oracles::Views)| {
        let mut altered = report.clone();
        let shard = hosts::DUTY_CELL as u32 + 1;
        let watched = altered.evidence.watched.iter_mut();
        let watch = watched.into_iter().find(|watch| watch.shard.get() == shard);
        edit(&mut watch.expect("s4's watch").views);
        altered.judged().untouched
    };
    assert_eq!(judged(|_| {}), Verdict::Pass);
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    assert_eq!(judged(|views| views.shard += 1).rule(), Some(reads));
    // The `DutyRewrite` plant's rewrite reads the record before it writes it, as `Fleet::plant_views` counts both.
    let rewritten = judged(|views| {
        views.shard += 1;
        views.writes += 1;
    });
    assert_eq!(rewritten.rule(), Some(write));
}

/// The live controls of the untouched-shard rule on `root`: one extra read of s4's shard record through its duties'
/// store during H0's loss fails it by the reads rule, and one rewrite of that record by the writes rule; a plant
/// index past the last cell plants nothing, a deposed tenure's slot of the live table included.
pub(super) fn untouched_controls_on(root: u64) {
    let at = hosts::DUTY_CELL as u32;
    let read = hostile(Config::host_loss(root), Plant::ExtraRead, at);
    assert_eq!(
        read.verdicts.untouched.rule(),
        Some(oracles::VIEW_READS),
        "{}",
        read.summary()
    );
    let wrote = hostile(Config::host_loss(root), Plant::DutyRewrite, at);
    assert_eq!(
        wrote.verdicts.untouched.rule(),
        Some(oracles::VIEW_WRITE),
        "{}",
        wrote.summary()
    );
    for plant in [Plant::ExtraRead, Plant::DutyRewrite] {
        let past =
            run(&Config::owner_pause(root).hostile(plant, 6)).expect("a run inside the limits");
        assert!(!past.planted, "{plant:?} past the cells");
    }
}

/// The store-result outcomes fail by their own rules when the report is altered: a duty exit or a second recovery of
/// the faulted tenure, an acknowledgement at the hold's acknowledged page commits, and, over a regressed coverage
/// read, any acknowledgement; a missing fault, a timeout on another write than the cell's, a stale read not served, a
/// missing acknowledgement, counted result, withdrawal or alarm reads its witness `Unrun`. Run live, a coverage write
/// that acknowledges on its unknown reply (`Plant::AckOnUnknown`) fails by the acknowledgement rule.
/// A regression run whose faulted authority serves, or withdrew for a cause other than `Cause::Regression`, leaves
/// the regression-withdrawn witness `Unrun`.
#[test]
fn each_store_result_outcome_fails_by_its_rule_and_a_missing_witness_reads_unrun() {
    use super::hosts::{DutyWrite, Unknown};
    let cell = Unknown {
        write: DutyWrite::Confirm,
        commit: false,
    };
    let unknown = passing(&Config::store_unknown(1, cell));
    let rule = |report: &Report, edit: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        hosts::expected(&report)
    };
    let tenure = (unknown.duties.faulted.as_ref())
        .expect("the faulted tenure")
        .tenure;
    let shard = hosts::DUTY_SHARD;
    let rerun =
        "a store result with an unknown outcome ended the tenure's duties or reran its incarnation";
    let exited = rule(&unknown, &|r| {
        (r.duties.exits).push((
            shard,
            tenure,
            crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn),
            super::ExitRecords {
                named: Some((tenure.g, tenure.a)),
                held_by_other: false,
                version: r.evidence.shard_versions[shard as usize - 1]
                    .1
                    .last()
                    .copied(),
                closed: (tenure.g, tenure.a),
                roll_due: false,
                fenced: None,
                withdrawal: None,
                lapse_verified: false,
            },
        ));
    });
    assert_eq!(exited.rule(), Some(rerun));
    let again = rule(&unknown, &|r| {
        r.duties.faulted.as_mut().unwrap().recoveries = 2
    });
    assert_eq!(again.rule(), Some(rerun));
    let early = "a tenure acknowledged an INVALIDATE without a committed coverage write of its own";
    let at_hold = rule(&unknown, &|r| {
        let faulted = r.duties.faulted.as_mut().unwrap();
        faulted.acknowledged_at = Some(faulted.held_at);
    });
    assert_eq!(at_hold.rule(), Some(early));
    let untaken = rule(&unknown, &|r| {
        r.duties.faulted.as_mut().unwrap().taken = false
    });
    assert_eq!(untaken, Verdict::Unrun(hosts::DUTY_FAULT));
    let elsewhere = rule(&unknown, &|r| {
        r.duties.faulted.as_mut().unwrap().timed_out = Some(DutyWrite::Reserve)
    });
    assert_eq!(elsewhere, Verdict::Unrun(hosts::DUTY_FAULT));
    let unacknowledged = rule(&unknown, &|r| {
        r.duties.faulted.as_mut().unwrap().acknowledged_at = None
    });
    assert_eq!(unacknowledged, Verdict::Unrun(hosts::DUTY_ACKNOWLEDGED));
    let uncounted = rule(&unknown, &|r| {
        r.hosts
            .stores
            .retain(|store| store.unknown.is_none_or(|n| n == 0))
    });
    assert_eq!(uncounted, Verdict::Unrun(hosts::UNKNOWN_REPORTED));

    let committed = Unknown {
        write: DutyWrite::Page,
        commit: true,
    };
    let planted = Config::store_unknown(1, committed).hostile(Plant::AckOnUnknown, 0);
    let planted = run(&planted).expect("a run inside the limits");
    assert!(planted.planted, "the planted ack met an unknown reply");
    assert_eq!(hosts::expected(&planted).rule(), Some(early));
    // The plant acts on a coverage write's unknown reply alone: over a timed-out Confirm it changes nothing.
    let idle = run(&Config::store_unknown(1, cell).hostile(Plant::AckOnUnknown, 0));
    let idle = idle.expect("a run inside the limits");
    assert!(!idle.planted, "no coverage write's reply was unknown");
    assert_eq!(hosts::expected(&idle), Verdict::Pass);

    let page = store_killed(&Config::page_regressed(1));
    let acknowledged = rule(&page, &|r| {
        let faulted = r.duties.faulted.as_mut().unwrap();
        faulted.acknowledged_at = Some(faulted.held_at + 1);
    });
    assert_eq!(acknowledged.rule(), Some(early));
    let unwithdrawn = Verdict::Unrun("witness regression-withdrawn missing");
    let stayed = rule(&page, &|r| r.duties.exits.clear());
    assert_eq!(stayed, unwithdrawn);
    let caused = |report: &Report, cause| {
        rule(report, &|r| {
            r.duties.faulted.as_mut().unwrap().withdrawal = cause
        })
    };
    let other = Some(crate::failover::serving::Cause::Unverified);
    for cause in [None, other] {
        assert_eq!(caused(&page, cause), unwithdrawn, "{cause:?}");
    }
    let unserved = |report: &Report| {
        rule(report, &|r| {
            r.duties.faulted.as_mut().unwrap().stale_served = false
        })
    };
    assert_eq!(unserved(&page), Verdict::Unrun(hosts::DUTY_FAULT));
    let record = store_killed(&Config::record_regressed(1));
    assert_eq!(unserved(&record), Verdict::Unrun(hosts::DUTY_FAULT));
    for cause in [None, other] {
        assert_eq!(caused(&record, cause), unwithdrawn, "{cause:?}");
    }
    let quiet = rule(&record, &|r| {
        r.hosts
            .stores
            .retain(|store| store.watermark != crate::failover::report::Watermark::Regression);
    });
    assert_eq!(
        quiet,
        Verdict::Unrun("witness regression-alarm-reported missing")
    );
    // The regression's rerun: with the same host's next incarnation removed from the record of
    // recoveries, or its teardown kept, the rerun witness reads missing; a torn-down owner that kept its custody, or a
    // rerun that found no free slot, fails by name.
    assert_eq!(hosts::REGRESSION_RERAN, "witness regression-rerun missing");
    assert_eq!(
        hosts::TORN_KEPT,
        "a torn-down owner kept its custody past the teardown's patience"
    );
    assert_eq!(
        hosts::UNSLOTTED,
        "a rerun found no free tenure slot on its host"
    );
    let faulted = page.duties.faulted.as_ref().unwrap().tenure;
    let unrerun = rule(&page, &|r| {
        let recoveries = &mut r.shards[hosts::DUTY_CELL].recoveries;
        recoveries.retain(|recovery| recovery.tenure.a != faulted.a + 2);
    });
    assert_eq!(unrerun, Verdict::Unrun(hosts::REGRESSION_RERAN));
    // The rerun's host is read against the withdrawn tenure's own recovery: the witness reads missing with the
    // rerun's recovery alone and with the rerun on another host.
    let alone = rule(&page, &|r| {
        let recoveries = &mut r.shards[hosts::DUTY_CELL].recoveries;
        recoveries.retain(|recovery| recovery.tenure.a == faulted.a + 2);
    });
    assert_eq!(alone, Verdict::Unrun(hosts::REGRESSION_RERAN));
    let elsewhere = rule(&page, &|r| {
        let recoveries = &mut r.shards[hosts::DUTY_CELL].recoveries;
        let rerun = recoveries
            .iter_mut()
            .find(|recovery| recovery.tenure.a == faulted.a + 2);
        rerun.expect("the rerun's recovery").host = crate::failover::sim::host(H0);
    });
    assert_eq!(elsewhere, Verdict::Unrun(hosts::REGRESSION_RERAN));
    let untorn = rule(&record, &|r| r.duties.torn.clear());
    assert_eq!(untorn, Verdict::Unrun(hosts::REGRESSION_RERAN));
    let kept = rule(&page, &|r| {
        for torn in &mut r.duties.torn {
            torn.2 = false;
        }
    });
    assert_eq!(kept.rule(), Some(hosts::TORN_KEPT));
    let unslotted = rule(&page, &|r| r.hosts.unslotted = 1);
    assert_eq!(unslotted.rule(), Some(hosts::UNSLOTTED));
    // Run live with each teardown read as one whose owner kept its custody (`Fleet::kept_owner`), the run queues no
    // rerun for the withdrawn tenure, and the scenario's outcome fails TORN_KEPT.
    let config = Config::page_regressed(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.kept_owner = true;
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let kept = fleet.play_script(draws).expect("a run that ends");
    assert_eq!(
        hosts::expected(&kept).rule(),
        Some(hosts::TORN_KEPT),
        "{}",
        kept.summary()
    );
    let recoveries = &kept.shards[hosts::DUTY_CELL].recoveries;
    assert!(
        recoveries
            .iter()
            .all(|recovery| recovery.tenure.a != faulted.a + 2),
        "{recoveries:?}"
    );
}

/// A tenure's serving duties that end at an exit its scenario does not script fail the run's credit by name, in a host
/// run and in a restart run, whatever the tenure's authority reads; the scripted exits pass: a superseded tenure's,
/// and the regression scenario's withdrawal of its faulted tenure. A tenure whose duties named an exit is not served.
#[test]
fn an_unscripted_duty_exit_fails_the_credit_by_name() {
    let unscripted = "a tenure's serving duties ended at an exit its scenario does not script";
    assert_eq!(hosts::DUTY_EXIT, unscripted);
    let unwound = crate::host::Exit::Rerun(crate::host::Rerun::Unwound);
    let own = |tenure: Tenure| (tenure.g, tenure.a);
    // No row of this test is a bound roll, whose clause alone reads the store version of the exit's turn.
    let seen = |named: (u64, u64), other: bool, closed: (u64, u64)| super::ExitRecords {
        named: Some(named),
        held_by_other: other,
        version: Some(0),
        closed,
        roll_due: false,
        fenced: None,
        withdrawal: None,
        lapse_verified: false,
    };
    let exited = |report: &Report, at: u32| {
        let mut report = report.clone();
        let (_, history) = &report.evidence.histories[at as usize - 1];
        let last = history.last().expect("a shard record");
        let tenure = Tenure {
            g: last.generation.get(),
            a: u64::from(last.attempts) * 2,
        };
        report.duties.exits.push((
            at,
            tenure,
            unwound.clone(),
            seen(own(tenure), false, own(tenure)),
        ));
        report.credit()
    };
    let host_loss = passing(&Config::host_loss(1));
    assert_eq!(exited(&host_loss, 5).rule(), Some(hosts::DUTY_EXIT));
    let restarts = super::tests::passing(&Config::six(1));
    assert_eq!(exited(&restarts, 2).rule(), Some(hosts::DUTY_EXIT));
    let mut superseded = host_loss.clone();
    let earlier = Tenure { g: 1, a: 0 };
    let later = (3, 12);
    superseded
        .duties
        .exits
        .push((1, earlier, unwound.clone(), seen(later, false, later)));
    assert_eq!(
        superseded.credit().rule(),
        Some(hosts::DUTY_EXIT),
        "a superseded tenure's unwind"
    );
    let mut deposed = host_loss.clone();
    deposed.duties.exits.push((
        1,
        earlier,
        crate::host::Exit::Deposed,
        seen(later, false, later),
    ));
    assert_eq!(
        deposed.credit(),
        Verdict::Pass,
        "a superseded tenure's deposition"
    );
    // A recorded-holder exit while the record still named the tenure itself, followed by the same host's rerun bump
    // (the shard's last record names a later tenure), is no deposition: it fails by name.
    let mut reran = host_loss.clone();
    let holder = crate::host::Exit::Rerun(crate::host::Rerun::RecordedHolder);
    reran.duties.exits.push((
        1,
        earlier,
        holder.clone(),
        seen(own(earlier), false, own(earlier)),
    ));
    assert_eq!(
        reran.credit().rule(),
        Some(hosts::DUTY_EXIT),
        "an exit its own rerun superseded"
    );
    // A recorded-holder exit is the scenario's when another pair held the reservation in its turn and the record at
    // the close names the successor; a later record with the tenure's own pair holding excuses nothing, nor does a
    // `Deposed` whose turn met the tenure's own record.
    let held = |other: bool, exit: &crate::host::Exit, named: (u64, u64)| {
        let mut report = host_loss.clone();
        report
            .duties
            .exits
            .push((1, earlier, exit.clone(), seen(named, other, later)));
        report.credit()
    };
    assert_eq!(held(true, &holder, own(earlier)), Verdict::Pass);
    let boot = host_loss.shards[0].recoveries[0].tenure;
    let (_, versions) = &host_loss.evidence.histories[0];
    let names = |version: &ShardRecord| {
        (version.generation.get(), u64::from(version.attempts) * 2) == own(boot)
    };
    let first = versions.iter().position(names);
    let first = first.expect("a version that names the boot tenure");
    let named = &versions[first];
    let stored = &host_loss.evidence.shard_versions[0].1;
    let met = stored[first];
    let moved = versions.iter().position(|version| !names(version));
    let moved = stored[moved.expect("a version that names a later tenure")];
    assert!(!stored.contains(&u64::MAX));
    let mut volumes = host_loss.evidence.volume_histories.iter();
    let (_, history) = volumes
        .find(|(volume, _)| *volume == named.active)
        .expect("the history of the shard's volume record");
    let ended = |(_, record): &&(u64, VolumeRecord)| {
        let entry = record.latest_entry(named.owner);
        entry.is_some_and(|(_, entry)| entry.kind == crate::failover::records::EventKind::Ended)
    };
    let look = history.iter().find(ended);
    let look = look.expect("the fence's end of the owner's attach").0;
    let attached = history.iter().find(|version| !ended(version));
    let attached = attached.expect("the owner's live attach").0;
    let marks = |(_, record): &&(u64, VolumeRecord)| record.marked(named.owner).is_some();
    let marked = history.iter().find(marks);
    let marked = marked.expect("the fence's mark behind the ended entry").0;
    assert!(!marks(
        &&history.iter().find(ended).expect("the end").clone()
    ));
    assert!(!history.iter().any(|(version, _)| *version == u64::MAX));
    let left = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
    use crate::failover::serving::{Cause, Deposing};
    let conflict = Cause::Status(Deposing::Conflict);
    let fenced = |exit: &crate::host::Exit,
                  (version, look): (u64, Option<u64>),
                  named: (u64, u64),
                  (cause, lapse): (Option<Cause>, bool)| {
        let mut report = host_loss.clone();
        let records = super::ExitRecords {
            version: Some(version),
            fenced: look,
            withdrawal: cause,
            lapse_verified: lapse,
            ..seen(named, false, own(boot))
        };
        report.duties.exits.push((1, boot, exit.clone(), records));
        report.credit()
    };
    assert_eq!(
        fenced(&holder, (met, Some(look)), own(boot), (None, false)),
        Verdict::Pass,
        "a fenced tenure's recorded-holder exit"
    );
    assert_eq!(
        fenced(
            &left,
            (met, Some(look)),
            own(boot),
            (Some(Cause::Unverified), true)
        ),
        Verdict::Pass,
        "a fenced tenure's withdrawal on a lapse its exit's turn read verified"
    );
    assert_eq!(
        fenced(
            &left,
            (met, Some(marked)),
            own(boot),
            (Some(conflict), false)
        ),
        Verdict::Pass,
        "a fenced tenure's withdrawal on a conflict behind the fence's mark"
    );
    let last = versions.iter().rposition(names);
    let last = last.expect("the last version that names the boot tenure");
    let next = versions.get(last + 1).expect("the successor's write");
    let successor = (next.generation.get(), u64::from(next.attempts) * 2);
    let behind = stored[last + 1];
    assert_eq!(
        fenced(
            &left,
            (behind, Some(marked)),
            successor,
            (Some(conflict), false)
        ),
        Verdict::Pass,
        "a fenced tenure's withdrawal on a conflict behind its successor's write"
    );
    let no = |cause: Cause| (Some(cause), false);
    for (exit, read, named, cause) in [
        (&left, (behind, Some(look)), successor, no(conflict)),
        (
            &left,
            (behind, Some(marked)),
            successor,
            (Some(Cause::Unverified), true),
        ),
        (&left, (met, Some(marked)), successor, no(conflict)),
        (&holder, (behind, Some(marked)), successor, (None, false)),
        // A regression behind a lapse keeps the lapse's cause, and no turn read that lapse verified.
        (&left, (met, Some(look)), own(boot), no(Cause::Unverified)),
        (&left, (met, Some(marked)), own(boot), no(Cause::Unverified)),
        // A conflict ahead of the mark: the turn read the entry ended and unmarked.
        (&left, (met, Some(look)), own(boot), no(conflict)),
        (&left, (met, Some(look)), own(boot), (Some(conflict), true)),
        (&left, (met, Some(look)), own(boot), (None, false)),
        (&left, (met, Some(look)), own(boot), no(Cause::Regression)),
        (&left, (met, Some(look)), own(boot), no(Cause::Unheld)),
        (
            &left,
            (met, Some(look)),
            own(boot),
            no(Cause::RecordedHolder),
        ),
        (&left, (met, Some(look)), own(boot), no(Cause::Planned)),
        (
            &left,
            (met, Some(look)),
            own(boot),
            no(Cause::Status(Deposing::PreemptAborted)),
        ),
        (
            &left,
            (met, Some(attached)),
            own(boot),
            (Some(Cause::Unverified), true),
        ),
        (&left, (met, None), own(boot), no(conflict)),
        (
            &left,
            (met, Some(look)),
            later,
            (Some(Cause::Unverified), true),
        ),
        (&left, (moved, Some(marked)), own(boot), no(conflict)),
        (&unwound, (met, Some(look)), own(boot), (None, false)),
        (&unwound, (met, Some(marked)), own(boot), no(conflict)),
        (&holder, (met, Some(attached)), own(boot), (None, false)),
        (&holder, (met, None), own(boot), (None, false)),
        (&holder, (met, Some(look)), later, (None, false)),
        (&holder, (met, Some(u64::MAX)), own(boot), (None, false)),
        (&holder, (u64::MAX, Some(look)), own(boot), (None, false)),
        (&holder, (moved, Some(look)), own(boot), (None, false)),
    ] {
        assert_eq!(
            fenced(exit, read, named, cause).rule(),
            Some(hosts::DUTY_EXIT),
            "{exit:?} {read:?} {named:?} {cause:?}"
        );
    }
    assert_eq!(
        held(false, &holder, own(earlier)).rule(),
        Some(hosts::DUTY_EXIT)
    );
    let deposed = crate::host::Exit::Deposed;
    assert_eq!(
        held(true, &deposed, own(earlier)).rule(),
        Some(hosts::DUTY_EXIT)
    );
    let mut unnamed = host_loss.clone();
    let records = super::ExitRecords {
        named: None,
        held_by_other: false,
        version: None,
        closed: later,
        roll_due: false,
        fenced: None,
        withdrawal: None,
        lapse_verified: false,
    };
    unnamed.duties.exits.push((1, earlier, deposed, records));
    assert_eq!(
        unnamed.credit().rule(),
        Some(hosts::DUTY_EXIT),
        "an exit no duties turn named"
    );
    let page = store_killed(&Config::page_regressed(1));
    assert_eq!(hosts::unscripted_exit(&page), None);
    let mut other = page.clone();
    let faulted = other.duties.faulted.as_ref().unwrap().tenure;
    let withdrawn = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
    other.duties.exits.push((
        6,
        faulted,
        withdrawn,
        seen(own(faulted), false, own(faulted)),
    ));
    assert_eq!(
        hosts::unscripted_exit(&other).and_then(|v| v.rule()),
        Some(hosts::DUTY_EXIT),
        "another shard's boot tenure at the same (g, a)"
    );
}

/// Each clause of a script of the duty-exit rule decides alone: a passing run's exit, altered in one clause of the
/// script that admits it, fails the rule. The regression script admits `Rerun(Withdrawn)` of the faulted boot
/// tenure of the duty cell in a regression or store-instance scenario; the same row in a host-loss report, under
/// another tenure, or with another rerun exit fails. The foreign script admits a `Retire` of shard 1's tenure in a
/// foreign scenario; the same row in a host-loss report, on another shard, or with a rerun exit fails. In a
/// scenario whose duties take planned requests, a taken request scripts `Rerun(Planned)` of the tenure it names and
/// a transfer scripts `Stopped` of the tenure it stopped; each fails with another exit, on another shard, and where
/// the scenario takes no planned request, and the request's exit fails under another tenure and where the request
/// was not taken. A committed handoff scripts `Stopped` of its outgoing tenure; the row fails with another exit, on
/// another shard, under another tenure, with the handoff not committed and with the handoff's own exit unnamed. A
/// `Rerun(RecordedHolder)` is superseded only where a duties turn named it and the record at the tenure's close
/// names a later tenure.
#[test]
fn control_an_exit_one_clause_short_of_its_script_fails_the_duty_exit_rule() {
    use crate::host::{Exit, Rerun};
    let rule = "a tenure's serving duties ended at an exit its scenario does not script";
    assert_eq!(hosts::DUTY_EXIT, rule);
    let scripted = |config: &Config| {
        let report = run_shared(config).expect("a run inside the limits");
        assert_eq!(
            hosts::unscripted_exit(&report),
            None,
            "{:?}",
            config.scenario
        );
        report
    };
    let failed = |report: &Report, edit: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        hosts::unscripted_exit(&report).and_then(|verdict| verdict.rule())
    };
    let unwound = Exit::Rerun(Rerun::Unwound);
    let host_loss = scripted(&Config::host_loss(1));
    assert!(host_loss.duties.exits.is_empty());
    // `report`'s exit rows, and the evidence its scripts read, in a host-loss report: a scenario that regresses
    // nothing, holds no foreign registrant and takes no planned request.
    let elsewhere = |report: &Report| {
        let mut other = host_loss.clone();
        other.duties.exits.clone_from(&report.duties.exits);
        other.duties.faulted.clone_from(&report.duties.faulted);
        other.waves.handed.clone_from(&report.waves.handed);
        other.waves.transfers.clone_from(&report.waves.transfers);
        hosts::unscripted_exit(&other).and_then(|verdict| verdict.rule())
    };

    let page = scripted(&Config::page_regressed(1));
    let withdrawn = Exit::Rerun(Rerun::Withdrawn);
    let faulted = page.duties.faulted.as_ref().map(|faulted| faulted.tenure);
    assert!(
        matches!(&page.duties.exits[..], [(5, tenure, exit, _)] if Some(*tenure) == faulted && *exit == withdrawn)
    );
    assert_eq!(elsewhere(&page), Some(rule), "no regression scenario");
    let other_tenure = |report: &mut Report| report.duties.exits[0].1.a += 2;
    assert_eq!(
        failed(&page, &other_tenure),
        Some(rule),
        "not the faulted tenure"
    );
    let other_exit = |report: &mut Report| report.duties.exits[0].2 = unwound.clone();
    assert_eq!(failed(&page, &other_exit), Some(rule), "not the withdrawal");

    let foreign = scripted(&Config::foreign(1));
    assert!(matches!(
        &foreign.duties.exits[..],
        [(1, _, Exit::Retire(_), _)]
    ));
    assert_eq!(elsewhere(&foreign), Some(rule), "no foreign scenario");
    let other_shard = |report: &mut Report| report.duties.exits[0].0 = 2;
    assert_eq!(failed(&foreign, &other_shard), Some(rule), "not shard 1");
    assert_eq!(failed(&foreign, &other_exit), Some(rule), "no retirement");

    // The wave's first exit is shard 1's, by a request the tenure took; shard 6 holds no request.
    let wave = scripted(&Config::wave(1));
    let planned = Exit::Rerun(Rerun::Planned);
    let first = &wave.duties.exits[0];
    assert_eq!((first.0, &first.2), (1, &planned));
    let taken = |handed: &super::waves::Handed| {
        handed.taken && (handed.shard, handed.tenure) == (first.0, first.1)
    };
    assert!(wave.waves.handed.iter().any(taken) && wave.waves.transfers.is_empty());
    assert!(wave.waves.handed.iter().all(|handed| handed.shard != 6));
    assert_eq!(elsewhere(&wave), Some(rule), "no planned requests");
    assert_eq!(
        failed(&wave, &other_exit),
        Some(rule),
        "not the planned exit"
    );
    let unrequested = |report: &mut Report| report.duties.exits[0].0 = 6;
    assert_eq!(
        failed(&wave, &unrequested),
        Some(rule),
        "no request of the shard"
    );
    assert_eq!(
        failed(&wave, &other_tenure),
        Some(rule),
        "no request of the tenure"
    );
    let untaken = |report: &mut Report| {
        let handed = report.waves.handed.iter_mut();
        let of = handed.into_iter().find(|handed| handed.shard == 1);
        of.expect("shard 1's request").taken = false;
    };
    assert_eq!(failed(&wave, &untaken), Some(rule), "a request not taken");

    // The planned handoff's exit is the `Stopped` of the tenure its transfer stopped; shard 4 holds no transfer.
    let handoff = scripted(&Config::planned_handoff(1));
    let [transfer] = &handoff.waves.transfers[..] else {
        panic!("one transfer: {:?}", handoff.waves.transfers);
    };
    let stopped = transfer.stopped.map(|(_, tenure)| tenure);
    let [(shard, tenure, Exit::Stopped, _)] = &handoff.duties.exits[..] else {
        panic!("one stopped exit: {:?}", handoff.duties.exits);
    };
    assert_eq!((*shard, Some(*tenure)), (transfer.shard, stopped));
    assert_ne!(transfer.shard, 4);
    assert_eq!(elsewhere(&handoff), Some(rule), "no planned requests");
    assert_eq!(failed(&handoff, &other_exit), Some(rule), "not the stop");
    let untransferred = |report: &mut Report| report.duties.exits[0].0 = 4;
    assert_eq!(
        failed(&handoff, &untransferred),
        Some(rule),
        "no transfer of the shard"
    );

    // The host log's handoff committed and its outgoing tenure ended `Stopped`; shard 5 holds no handoff.
    let handed = scripted(&Config::handoff(1));
    let [row] = &handed.hosts.handoffs[..] else {
        panic!("one handoff: {:?}", handed.hosts.handoffs);
    };
    assert!(row.committed && row.exit == Some(Exit::Stopped) && row.shard != 5);
    let [(shard, tenure, Exit::Stopped, _)] = &handed.duties.exits[..] else {
        panic!("one stopped exit: {:?}", handed.duties.exits);
    };
    assert_eq!((*shard, *tenure), (row.shard, row.tenure));
    assert_eq!(failed(&handed, &other_exit), Some(rule), "not the stop");
    let unhanded = |report: &mut Report| report.duties.exits[0].0 = 5;
    assert_eq!(
        failed(&handed, &unhanded),
        Some(rule),
        "no handoff of the shard"
    );
    assert_eq!(
        failed(&handed, &other_tenure),
        Some(rule),
        "no handoff of the tenure"
    );
    let uncommitted = |report: &mut Report| report.hosts.handoffs[0].committed = false;
    assert_eq!(
        failed(&handed, &uncommitted),
        Some(rule),
        "a handoff not committed"
    );
    let unended = |report: &mut Report| report.hosts.handoffs[0].exit = None;
    assert_eq!(
        failed(&handed, &unended),
        Some(rule),
        "a handoff that names no exit"
    );

    // A recorded-holder exit under another pair's hold: superseded where a duties turn named it and the record at
    // the close names a later tenure, and not where no turn named it or the close names the tenure itself.
    let (earlier, later) = (Tenure { g: 1, a: 0 }, (3, 12));
    let held = |named: Option<(u64, u64)>, closed: (u64, u64)| {
        let records = ExitRecords {
            named,
            held_by_other: true,
            version: None,
            closed,
            roll_due: false,
            fenced: None,
            withdrawal: None,
            lapse_verified: false,
        };
        let holder = Exit::Rerun(Rerun::RecordedHolder);
        let mut report = host_loss.clone();
        report.duties.exits.push((1, earlier, holder, records));
        hosts::unscripted_exit(&report).and_then(|verdict| verdict.rule())
    };
    let own = (earlier.g, earlier.a);
    assert_eq!(held(Some(own), later), None);
    assert_eq!(
        held(None, later),
        Some(rule),
        "an exit no duties turn named"
    );
    assert_eq!(
        held(Some(own), own),
        Some(rule),
        "a close that names the tenure"
    );
}

/// Inside a store outage of a tenure's holder host, its serving duties' requests reach no store and take no arm of the
/// duty actor; another host's outage leaves them reaching the store, and after the window the queued arm is taken.
#[test]
fn a_holder_hosts_store_outage_stops_its_tenures_duties_and_no_other_hosts() {
    use crate::storage::store::sim::{ActorFaults, Faulted, Shared};
    use crate::storage::store::{Key, Outcome, Store, Write};
    let faults = std::rc::Rc::new(std::cell::RefCell::new(ActorFaults::default()));
    let store = Shared::new();
    let duties = |holder: u32| HostOut {
        holder: Some(holder),
        faults: faults.clone(),
        inner: Faulted {
            inner: store.clone(),
            actor: duty_actor(hosts::DUTY_CELL),
            faults: faults.clone(),
        },
    };
    let key = Key::Shard(crate::net::ownership::Shard::new(5).expect("a shard"));
    let create = Write::Create(vec![1]);
    faults.borrow_mut().outage(Some(2), 0, 10);
    faults.borrow_mut().set_now(5);
    (faults.borrow_mut()).arm_write(duty_actor(hosts::DUTY_CELL), Arm::Timeout { commit: false });
    let mut held = duties(2);
    assert_eq!(held.read(&key), Err(crate::storage::store::Unavailable));
    assert_eq!(held.write(&key, &create), Outcome::Unknown);
    assert_eq!(
        store.0.borrow().requests(&key),
        0,
        "no request reached the store"
    );
    assert_eq!(faults.borrow().queued(duty_actor(hosts::DUTY_CELL)), 1);
    assert_eq!(
        duties(3).read(&key),
        Ok(None),
        "another host's duties reach the store"
    );
    faults.borrow_mut().set_now(10);
    assert_eq!(
        held.write(&key, &create),
        Outcome::Unknown,
        "the queued timeout"
    );
    assert_eq!(faults.borrow().queued(duty_actor(hosts::DUTY_CELL)), 0);
    let none = HostOut {
        holder: None,
        ..duties(2)
    };
    faults.borrow_mut().set_now(5);
    let mut none = none;
    assert_eq!(
        none.write(&key, &create),
        Outcome::Committed(crate::storage::store::Version::FIRST)
    );
}

/// A witness consumed after it lapsed starts nothing: on the host-loss scenario the standby's period reads the run's
/// first witness out of its inbox and stalls two rounds before it reads its clock (`Fleet::witness_hold`), as a
/// production period can between `Inbox::nomination` and `Takeover::nominated`, so the period judges the witness on
/// its own host's clock past `until_us`. The witness has left the inbox, so the agent's resends queue behind it and
/// replace nothing. The period issues no device command and no write of the shard record (`lapsed` one,
/// `lapsed-acted` zero), and the agent's next witness for the same target takes the shard over, so the takeovers
/// match the unheld run's. The stall is one process's: the other two standbys' periods read their witnesses in the
/// round the hold began, and the stalled one's takeover follows when the hold ends. A hold as long as that whole
/// run keeps the host loop open until the held period ran, with the same lapse and the same takeovers. Control:
/// the same stall with the period reading the witness at its send time takes the shard over on the stale witness and
/// fails `LAPSED_ACTED` by name.
#[test]
fn a_witness_consumed_after_it_lapsed_starts_no_takeover_and_a_send_time_clock_fails_by_name() {
    let played = |rounds: u64, sent: bool| {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.witness_hold = Some((rounds, sent));
        fleet.alarms.scripted = true;
        let _guards = super::guards(&config);
        fleet.play_script(draws).expect("a run that ends")
    };
    // The round each committed takeover's period ended in, in the order the periods ran.
    let periods = |report: &Report| -> Vec<(u32, u64)> {
        let committed = (report.hosts.takeovers.iter()).filter(|attempt| attempt.refused.is_none());
        committed
            .map(|attempt| (attempt.shard, attempt.round))
            .collect()
    };
    let held = played(2, false);
    assert_eq!(held.credit(), Verdict::Pass, "{}", held.lines().join("\n"));
    assert_eq!((held.hosts.lapsed, held.hosts.lapsed_acted), (1, 0));
    assert_eq!(taken(&held), [(1, H3), (2, H3), (3, H5)]);
    let [(2, began), (3, beside), (1, ended)] = periods(&held)[..] else {
        panic!("the stalled period's takeover last: {:?}", periods(&held));
    };
    assert_eq!((beside, ended), (began, began + 2));
    // A hold as long as that whole run outlasts every round in which the host loop could end with no witness held.
    let long = held.degraded.end;
    let outlasting = played(long, false);
    let lapses = (outlasting.hosts.lapsed, outlasting.hosts.lapsed_acted);
    assert_eq!(lapses, (1, 0), "{}", outlasting.summary());
    assert_eq!(taken(&outlasting), [(1, H3), (2, H3), (3, H5)]);
    let [(2, began), (3, beside), (1, ended)] = periods(&outlasting)[..] else {
        panic!(
            "the stalled period's takeover last: {:?}",
            periods(&outlasting)
        );
    };
    assert!(beside == began && ended >= began + long, "{ended}");
    let rule = "a standby's period acted on a witness that had lapsed when the period took it";
    assert_eq!(rule, hosts::LAPSED_ACTED);
    let stale = played(2, true);
    assert_eq!(stale.hosts.lapsed_acted, 1, "{}", stale.summary());
    assert_eq!(hosts::expected(&stale).rule(), Some(rule));
}

/// A crash ends the period that holds a witness with its process: the crash of the stalled standby's host drops the
/// held witness unread and ends the hold, so the host loop holds no later witness and no longer waits for the
/// period. A crash of another host and a pause of the standby's host leave both.
#[test]
fn a_crash_of_the_stalled_standby_s_host_drops_the_held_witness_and_ends_the_hold() {
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let at = hosts::DUTY_CELL;
    let record = fleet.record_now(at);
    let member = fleet.cells[at].placement.standby;
    let other = (0..fleet.hosts.len()).find(|&of| of != member);
    let other = other.expect("another host");
    let witness = crate::failover::detect::host::Revalidated {
        shard: record.shard,
        target: crate::failover::retire::Target::of(&record),
        until_us: u64::MAX,
    };
    let held = Some(((member, record.active, witness, 0), fleet.round));
    let hold = Some((2, false));
    (fleet.held_witness, fleet.witness_hold) = (held, hold);
    for (lost, up) in [(other, hosts::Up::Down), (member, hosts::Up::Paused)] {
        let lost = fleet.lose_host(&mut live, lost, up);
        lost.expect("a loss with no GET in flight");
        assert_eq!((fleet.held_witness, fleet.witness_hold), (held, hold));
    }
    let lost = fleet.lose_host(&mut live, member, hosts::Up::Down);
    lost.expect("a crash with no GET in flight");
    assert_eq!((fleet.held_witness, fleet.witness_hold), (None, None));
}

/// A witness that a paused host's period holds waits for the host's resume: a paused host's processes run nothing, so
/// the held period neither ends at the hold's deadline nor keeps the host loop open. s4's standby holds a lapsed
/// witness under a two-round hold and its host pauses: two rounds later the host loop ends with the witness and the
/// hold as they stood and no period run. Once the host runs again the loop ends the held period, which reads the
/// witness lapsed and starts nothing.
#[test]
fn a_witness_held_by_a_paused_host_s_period_waits_for_the_host_s_resume() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let record = fleet.record_now(at);
        let member = fleet.cells[at].placement.standby;
        let witness = crate::failover::detect::host::Revalidated {
            shard: record.shard,
            target: crate::failover::retire::Target::of(&record),
            until_us: 0,
        };
        let held = Some(((member, record.active, witness, 0), fleet.round));
        let hold = Some((2, false));
        (fleet.held_witness, fleet.witness_hold) = (held, hold);
        fleet.hosts[member].up = hosts::Up::Paused;
        fleet.turn(live);
        fleet.turn(live);
        fleet.run_hosts(live, slots)?;
        assert_eq!(
            (fleet.held_witness, fleet.witness_hold),
            (held, hold),
            "the paused host's held period"
        );
        assert_eq!(fleet.log.lapsed, 0, "no period ran");
        fleet.hosts[member].up = hosts::Up::Running;
        fleet.run_hosts(live, slots)?;
        assert_eq!((fleet.held_witness, fleet.witness_hold), (None, None));
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let log = &report.hosts;
    assert_eq!(
        (log.lapsed, log.lapsed_acted),
        (1, 0),
        "{}",
        report.summary()
    );
}

/// The held witness's period is one period until it ends: while it waits for the outcome of a GET in flight to its
/// shard, its process runs no period of its wait beside it. s5's standby H1 holds a witness whose hold is over, a
/// GET to s5 is in flight, and s5's record names H1 owner at the next attempt, so any period of H1's process ends
/// at its role read. The host loop starts the held period at a round in which the standby
/// waits run, and the period waits there for the GET. The process ends once, at the held period's role read: the
/// one attempt logged is that period's, and s5 lists no exit of a wait with no witness.
#[test]
fn a_held_witness_s_period_that_waits_for_a_get_runs_no_period_of_its_process_s_wait_beside_it() {
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        // The next turn runs the standbys' waits.
        while !fleet.round.is_multiple_of(DUTY_VIEW_US / ROUND_US) {
            fleet.turn(live);
        }
        assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
        assert_eq!(fleet.cells[at].wait_exits, []);
        let before = fleet.record_now(at);
        let host = fleet.topology.members[member].host;
        let taken = ShardRecord {
            owner: host,
            standby: None,
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &taken);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.witness_hold = Some((0, false));
        fleet.held_witness = Some(((member, before.active, witness, 0), fleet.round));
        fleet.send(live, at, 0, Purpose::Neighbour);
        assert!(fleet.flights.iter().any(|flight| flight.at == at));
        let sent = fleet.round;
        fleet.run_hosts(live, slots)?;
        assert_eq!((fleet.held_witness, fleet.witness_hold), (None, None));
        let attempts: Vec<(u64, Option<&str>)> = (fleet.log.takeovers.iter())
            .map(|attempt| (attempt.host, attempt.refused.as_deref()))
            .collect();
        assert_eq!(attempts, [(host.get(), Some("Rerun(RoleUnsettled)"))]);
        let ended = fleet.host_start + fleet.log.takeovers[0].round;
        assert!(ended > sent, "the held period waited for the GET's outcome");
        assert_eq!(
            fleet.cells[at].wait_exits,
            [],
            "a wait's period of the held period's process ran beside it"
        );
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// A lost host that returns as owner after unknown takeover replies that did not commit restarts over slots of its
/// own: H0 crashes and its crash heals five rounds later, and H3's takeovers of s0 and s1 each time out at their
/// compare-and-swap with a write that did not commit (`Rerun::Takeover`). The records still name H0 owner of both when
/// H0 returns, so H0 restarts s0 and s1 and serves each warm at its next attempt, and H5 takes s2 over. The run plans
/// one return slot per role of the crashed host (`Fleet::return_slots`), since a slot that H0's dropped tenure held
/// keeps that tenure's storage state. H0's return also reads every shard record of its zone, record views that the
/// untouched-shard check counts apart (`Fleet::viewed`), so s3, whose tenure served through the loss, stays
/// untouched.
#[test]
fn a_lost_host_that_returns_as_owner_after_an_uncommitted_takeover_restarts_on_a_slot_of_its_own() {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].heal = Some(5);
    let unknown = Episode {
        scope: vec![3],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
        ..script[0].clone()
    };
    script.extend([unknown.clone(), unknown]);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let report = fleet.play_script(draws).expect("a run that ends");
    let attempts: Vec<_> = (report.hosts.takeovers.iter())
        .map(|attempt| (attempt.shard, attempt.host, attempt.refused.as_deref()))
        .collect();
    assert_eq!(
        attempts[..2],
        [(1, H3, Some("TakeOver")), (2, H3, Some("TakeOver"))],
        "{attempts:?}"
    );
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    for at in [0, 1] {
        let restarted = report.shards[at]
            .recoveries
            .last()
            .expect("the standby's retaken recovery");
        assert_eq!(restarted.host.get(), H3, "s{at}");
        let hosts: Vec<u64> = (report.shards[at].recoveries.iter())
            .map(|recovered| recovered.host.get())
            .collect();
        assert_eq!(hosts, [H0, H3], "s{at}: the fenced H0 restarts nothing");
        assert!(
            restarted
                .sweep
                .is_some_and(|(of, served)| of > 0 && of == served),
            "s{at}"
        );
    }
    let verdicts = &report.verdicts;
    assert_eq!(
        (&verdicts.one_owner, &verdicts.untouched),
        (&Verdict::Pass, &Verdict::Pass),
        "{}",
        report.summary()
    );
}

/// A takeover whose compare-and-swap reply is unknown is taken again: H0 is lost, and H5's takeover of s2 times
/// out at its compare-and-swap with a write that did not commit. The takeover ends `Rerun::Takeover`, the next
/// incarnation reads H0's record and waits as s2's standby, and the agent, which keeps the nomination while the
/// records name its target, sends its next witness within a window; H5's second takeover then commits and serves.
/// The host loop runs on while the standby waits on its retake, so the run cannot end with s2 unserved while the
/// agent still nominates its target. The scheduled case runs the committed sibling, whose next incarnation reads H5
/// named owner and serves through the restart's lineage arm, which the run records (`VolumeLog::arm`).
#[test]
fn a_takeover_whose_swap_reply_is_unknown_is_taken_again_on_the_next_witness_or_restarted() {
    a_takeover_whose_swap_reply_is_unknown_recovers_on(false);
}

/// The checks of the test above with a swap that committed (`commit`) or did not.
pub(super) fn a_takeover_whose_swap_reply_is_unknown_recovers_on(commit: bool) {
    let mut script = Scenario::HostLoss.episodes(false);
    script.push(Episode {
        scope: vec![5],
        action: Action::StoreWrite(Arm::Timeout { commit }),
        heal: None,
        ..script[0].clone()
    });
    let report = scripted(&Config::host_loss(1), script);
    assert_eq!(
        taken(&report),
        [(1, H3), (2, H3), (3, H5)],
        "commit {commit}"
    );
    let s2: Vec<_> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == 3)
        .map(|attempt| attempt.refused.as_deref())
        .collect();
    let expected: &[Option<&str>] = match commit {
        false => &[Some("TakeOver"), None],
        true => &[None],
    };
    assert_eq!(s2, expected, "commit {commit}");
    // The period whose swap reply was unknown issued no device command.
    let unknown = (report.hosts.takeovers.iter()).find(|attempt| attempt.shard == 3);
    let commands = unknown.map(|attempt| attempt.commands.clone());
    assert_eq!(commands, Some(Vec::new()), "commit {commit}");
    // The swap's write is told apart by the record: H5's owner change, and after a committed swap the next
    // incarnation's own bump one attempt above it, which a clean takeover makes no.
    let h5 = crate::failover::records::Host::new(H5).unwrap();
    let mut held: Vec<u32> = (report.evidence.histories[2].1.iter())
        .filter(|record| record.owner == h5)
        .map(|record| record.attempts)
        .collect();
    held.dedup();
    let taken = held.first().copied().expect("H5's owner change");
    let expected = match commit {
        true => vec![taken, taken + 1],
        false => vec![taken],
    };
    assert_eq!(held, expected, "commit {commit}");
    // After a committed swap the next incarnation serves through the restart's lineage arm; a second takeover
    // serves through none.
    let arms: Vec<(u32, u64)> = (report.volumes.arm.iter())
        .map(|&(shard, host, _)| (shard, host))
        .collect();
    let expected = match commit {
        true => vec![(3, H5)],
        false => Vec::new(),
    };
    assert_eq!(arms, expected, "commit {commit}");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "commit {commit}: {}",
        report.summary()
    );
}

/// The retake stays pending while the isolated owner's own tenure still fills the cell. H0 is isolated with no heal,
/// so its tenure of s2 stays live and unreachable, and H5's takeover of s2 times out at its compare-and-swap with a
/// write that did not commit. H5's next incarnation waits on its retake under H0's tenure, the host loop runs on,
/// and the agent's next witness starts the takeover that commits and serves.
#[test]
fn a_retake_under_an_isolated_owners_tenure_keeps_the_run_open_for_the_next_witness() {
    let mut script = Scenario::OwnerIsolation.episodes(false);
    script[0].heal = None;
    script.push(Episode {
        scope: vec![5],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
        ..script[0].clone()
    });
    let report = scripted(&Config::owner_isolation(1), script);
    let s2: Vec<_> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == 3)
        .map(|attempt| attempt.refused.as_deref())
        .collect();
    assert_eq!(s2, [Some("TakeOver"), None], "{}", report.summary());
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// A fresh activation whose Confirm reply is unknown ends `Rerun(Unactivated)` after its bump committed, and the
/// next incarnation reads the record at `E = 1`. s3's volume is lost alone, H0 takes the shard over, and the
/// reconciler replaces the volume and flips. H0's fresh activation commits its enrollment write and its bump, and
/// its Confirm times out. The activation stays due: the next incarnation takes the restart role over the
/// replacement, bumps to `E = 2` and serves the shard cold, the shard keeps the `Confirm` blocker of the incarnation
/// that ended, and the lone loss earns its credit.
#[test]
fn a_fresh_activation_whose_confirm_reply_is_unknown_after_its_bump_runs_again_and_serves_cold() {
    let mut script = Scenario::LostAlone.episodes(false);
    // The activation's writes are H0's next three: the enrollment, the bump and the Confirm.
    let writes = [Arm::Pass, Arm::Pass, Arm::Timeout { commit: false }];
    script.extend(writes.map(|arm| Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: vec![1],
        action: Action::StoreWrite(arm),
        heal: None,
    }));
    let report = scripted(&Config::lost_alone(1), script);
    let s3 = &report.shards[hosts::FAULTED];
    assert_eq!(s3.blockers.last().map(String::as_str), Some("Confirm"));
    let shard = hosts::FAULTED as u32 + 1;
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 2));
    let cold = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((cold.host, cold.sweep), (last.owner, Some((0, 0))));
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// A crash between a fresh activation's rerun exit and its retry leaves the retry as the one incarnation that
/// restarts the shard on the host's return. s3's volume is lost alone, H0 takes the shard over, and the reconciler
/// replaces the volume and flips. H0's fresh activation commits its bump and its Confirm times out: it ends
/// `Rerun(Unactivated)` and stays due with no hold. H0 crashes with the activation due and returns two rounds later.
/// The return restarts the three shards H0 held beside s3 and queues no restart of s3, the retry takes the restart
/// role over the replacement, bumps to `E = 2` and serves s3 cold, and the lone loss earns its credit.
#[test]
fn a_crash_of_a_fresh_activation_s_host_before_the_retry_leaves_the_retry_to_restart_the_shard() {
    let mut script = Scenario::LostAlone.episodes(false);
    // H1's fresh activation of s3 commits its bump before Confirm times out.
    let writes = [Arm::Pass, Arm::Pass, Arm::Timeout { commit: false }];
    script.extend(writes.map(|arm| Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: vec![1],
        action: Action::StoreWrite(arm),
        heal: None,
    }));
    script.push(Episode {
        trigger: Trigger::When(|fleet| {
            let cell = &fleet.cells[hosts::FAULTED];
            cell.fresh_unread.is_some() && cell.held.is_empty()
        }),
        scope: vec![1],
        action: Action::Crash,
        heal: Some(2),
    });
    let crash = script.len() - 1;
    let report = scripted(&Config::lost_alone(1), script);
    assert!(report.hosts.fired[crash].is_some(), "H1's crash fired");
    let s3 = &report.shards[hosts::FAULTED];
    assert_eq!(s3.blockers.last().map(String::as_str), Some("Confirm"));
    let shard = hosts::FAULTED as u32 + 1;
    let mut restarted: Vec<(u32, u64)> = (report.zones.restarts.iter())
        .map(|&(shard, host, ..)| (shard, host))
        .collect();
    restarted.sort_unstable();
    assert_eq!(restarted, [], "the return restarts no shard");
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 2));
    let served: Vec<_> = (s3.recoveries.iter())
        .filter(|recovery| recovery.host == last.owner)
        .map(|recovery| recovery.sweep)
        .collect();
    assert_eq!(served, [Some((0, 0))], "H1's one recovery of s3, cold");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

fn replacement_held(
    report: &Report,
    host: u64,
    shard: u32,
) -> Vec<(u64, hosts::HeldRecovery, Option<Gauge>)> {
    let history = &report.evidence.histories[shard as usize - 1].1;
    let active = history.last().expect("the shard's last record").active;
    let log = &report.hosts;
    assert_eq!(log.held.len(), log.held_recovery.len());
    assert_eq!(log.held.len(), log.held_volume.len());
    let held = (log.held.iter().zip(&log.held_recovery)).zip(&log.held_volume);
    held.filter(|(((_, of, at), _), on)| (*of, *at) == (host, shard) && **on == active)
        .map(|((&(round, ..), &recovery), _)| (round, recovery))
        .map(|(round, recovery)| {
            let gauge = (log.headrooms.iter())
                .rfind(|(at, of, _)| *of == host && *at <= round)
                .map(|(.., gauges)| gauges[2]);
            (round, recovery, gauge)
        })
        .collect()
}

/// Whether s3's owner H0 holds a fresh activation of s3 and [`reports_its_slot_held`] holds for that hold.
/// `Held::activation` identifies an activation hold across reported kinds.
fn s3_fresh_held_by_h0(fleet: &Fleet<'_>) -> bool {
    s3_fresh_held_by(fleet, 0)
}

fn s3_fresh_held_by_h1(fleet: &Fleet<'_>) -> bool {
    s3_fresh_held_by(fleet, 1)
}

fn s3_fresh_held_by(fleet: &Fleet<'_>, member: usize) -> bool {
    let held = fleet.cells[hosts::FAULTED].held.iter();
    let mut fresh = held.filter(|(of, held)| *of == member && held.activation);
    fresh.any(|(_, hold)| reports_its_slot_held(fleet, member, hold))
}

fn s3_activation_held_as(fleet: &Fleet<'_>, kind: crate::failover::report::RecoveryKind) -> bool {
    let held = fleet.cells[hosts::FAULTED].held.iter();
    let mut of_kind = held.filter(|(of, held)| *of == 1 && held.activation && held.kind == kind);
    of_kind.any(|(_, hold)| reports_its_slot_held(fleet, 1, hold))
}

fn held_in_its_report(fleet: &Fleet<'_>, at: usize, member: usize) -> bool {
    let mut held = fleet.cells[at].held.iter().filter(|(of, _)| *of == member);
    held.any(|(_, hold)| reports_its_slot_held(fleet, member, hold))
}

/// Whether the last report the fleet accepted from `member`'s present boot came at or after the round `hold`
/// began and reads one recovery slot of one taken (`HostActor::slot`).
fn reports_its_slot_held(fleet: &Fleet<'_>, member: usize, hold: &super::volumes::Held) -> bool {
    let busy = Gauge::known(1, 1);
    (fleet.hosts[member].slot).is_some_and(|(round, gauge)| round >= hold.since && gauge == busy)
}

/// The first report of each hold of `shard` on `host` (`HostLog::held_slots`) in acceptance order: the report's
/// recovery gauge and whether the hold was the host's only recovery at that report.
fn held_slots(report: &Report, (host, shard): (u64, u32)) -> Vec<(Gauge, bool)> {
    (report.hosts.held_slots.iter())
        .filter(|slot| (slot.host, slot.shard) == (host, shard))
        .map(|slot| (slot.gauge, slot.alone))
        .collect()
}

/// The [`held_slots`] reading of a hold that alone takes its host's one recovery slot in its first report.
fn slot_held() -> (Gauge, bool) {
    (Gauge::known(1, 1), true)
}

/// [`s3_fresh_held_by_h0`] requires H0's activation-marked hold on s3 and a report of H0's present boot, sealed at
/// or after the hold began, that reads its recovery slot held.
#[test]
fn the_fresh_hold_trigger_fires_only_on_h0_s_own_fresh_hold_of_s3_in_its_report() {
    use super::volumes::Held;
    use crate::host::Role;
    let fresh = Held::of_activation(Role::Fresh, None);
    let (retry, restart) = (
        Held::of_activation(Role::Restart, None),
        Held::of_restart(None),
    );
    let (busy, free) = (Some(Gauge::known(1, 1)), Some(Gauge::known(0, 1)));
    let cases = [
        (
            "H0's fresh hold in its report",
            vec![(0, fresh)],
            busy,
            true,
        ),
        (
            "H0's retry hold in its report",
            vec![(0, retry)],
            busy,
            true,
        ),
        (
            "H0's hold of kind Fresh that is no activation's",
            vec![(0, Held::of_role(Role::Fresh, None))],
            busy,
            false,
        ),
        ("H1's fresh hold", vec![(1, fresh)], busy, false),
        ("H0's held restart", vec![(0, restart)], busy, false),
        (
            "H0's fresh hold beside a report whose recovery slot is free",
            vec![(0, fresh)],
            free,
            false,
        ),
        (
            "H0's fresh hold with no accepted report",
            vec![(0, fresh)],
            None,
            false,
        ),
        (
            "H1's fresh hold beside H0's held restart",
            vec![(1, fresh), (0, restart)],
            busy,
            false,
        ),
    ];
    let config = Config::host_loss(1);
    let unread = Gauge::Unavailable;
    for (case, holds, slot, fires) in cases {
        let (mut fleet, _draws) = hosted(&config);
        let live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
        for (member, hold) in holds {
            fleet.held(hosts::FAULTED, member, hold);
        }
        if let Some(recovery) = slot {
            fleet.sealed_headroom(&live, 0, [unread, unread, recovery]);
        }
        assert_eq!(s3_fresh_held_by_h0(&fleet), fires, "{case}");
    }
    let (busy, free) = (Gauge::known(1, 1), Gauge::known(0, 1));
    let (mut fleet, _draws) = hosted(&config);
    let mut live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
    fleet.sealed_headroom(&live, 0, [unread, unread, busy]);
    fleet.round += 1;
    fleet.held(hosts::FAULTED, 0, fresh);
    assert!(
        !s3_fresh_held_by_h0(&fleet),
        "a busy report ahead of H0's hold"
    );
    assert_eq!(fleet.log.held_slots, []);
    fleet.sealed_headroom(&live, 0, [unread, unread, busy]);
    assert!(
        s3_fresh_held_by_h0(&fleet),
        "a report under H0's hold whose gauges equal those of the report ahead of it"
    );
    assert_eq!(fleet.log.headrooms.len(), 1, "{:?}", fleet.log.headrooms);
    let first = hosts::HeldSlot {
        since: 1,
        host: H0,
        shard: hosts::FAULTED as u32 + 1,
        round: 1,
        gauge: busy,
        alone: true,
    };
    assert_eq!(fleet.log.held_slots, [first]);
    fleet.round += 1;
    fleet.sealed_headroom(&live, 0, [unread, unread, free]);
    assert!(!s3_fresh_held_by_h0(&fleet), "a later report that is free");
    fleet.sealed_headroom(&live, 0, [unread, unread, busy]);
    assert!(s3_fresh_held_by_h0(&fleet));
    assert_eq!(fleet.log.held_slots, [first], "one row for the hold");
    fleet.round += 1;
    let lost = fleet.lose_host(&mut live, 0, hosts::Up::Down);
    lost.expect("H0's crash");
    assert_eq!(fleet.cells[hosts::FAULTED].held, []);
    fleet.boot_host(0);
    assert_eq!(fleet.hosts[0].slot, None);
    fleet.held(hosts::FAULTED, 0, retry);
    assert!(
        !s3_fresh_held_by_h0(&fleet),
        "the busy report of H0's boot ahead of its crash"
    );
    fleet.sealed_headroom(&live, 0, [unread, unread, busy]);
    assert!(s3_fresh_held_by_h0(&fleet), "the returned H0's report");
    let second = hosts::HeldSlot {
        since: 3,
        round: 3,
        ..first
    };
    assert_eq!(fleet.log.held_slots, [first, second]);
    let (mut fleet, _draws) = hosted(&config);
    let live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
    fleet.held(hosts::FAULTED, 0, fresh);
    fleet.held(hosts::BESIDE, 0, restart);
    fleet.sealed_headroom(&live, 0, [unread, unread, Gauge::known(2, 1)]);
    assert!(!s3_fresh_held_by_h0(&fleet), "two recoveries on H0");
    let alone: Vec<bool> = (fleet.log.held_slots.iter())
        .map(|slot| slot.alone)
        .collect();
    assert_eq!(alone, [false, false], "two holds on H0 at one report");
}

/// A hold reports the kind of the sequence its incarnation's role read chose (`Held::of_role`): `Fresh` for the fresh
/// role and `Restart` for the restart role. The production readers of the kind depend on it for a restart's
/// refusals: an unknown bump reads as the held restart's part only under kind `Restart`, and a device step of the
/// lineage arm is promoted to kind `Lineage` only from an attempt that started as a restart. The mark that a hold is
/// an activation's changes no field of the recovery the hold reports.
#[test]
fn a_hold_reports_the_kind_of_the_sequence_its_role_read_chose() {
    use super::volumes::Held;
    use crate::failover::report::{RecoveryKind, RecoveryRefusal};
    use crate::failover::restart::{Check, Failed, Lineage, Refused};
    use crate::host::Role;
    use crate::storage::store::StoreError;
    let record = crate::failover::restart::tests::shard_record(1);
    let refusal = |check: Check| {
        RecoveryRefusal::from(&Refused {
            check,
            flip: None,
            recovery: Some(crate::failover::retire::Target::of(&record)),
        })
    };
    let part = |held: Held| held.status().recovery(0);
    let kind = |held: Held| part(held).kind;
    assert_eq!(
        kind(Held::of_role(Role::Fresh, None)),
        Some(RecoveryKind::Fresh)
    );
    assert_eq!(
        kind(Held::of_role(Role::Restart, None)),
        Some(RecoveryKind::Restart)
    );
    let bump = Some(refusal(Check::Bump(StoreError::Unknown)));
    assert!(part(Held::of_role(Role::Restart, bump)).unknown_bump_hold());
    let arm = Some(refusal(Check::Lineage(Lineage::Register(Failed(None)))));
    assert_eq!(
        kind(Held::of_role(Role::Restart, arm)),
        Some(RecoveryKind::Lineage)
    );
    let holds = [
        (Role::Fresh, None),
        (Role::Restart, None),
        (Role::Restart, bump),
        (Role::Restart, arm),
    ];
    for (role, refusal) in holds {
        let (plain, marked) = (
            Held::of_role(role, refusal),
            Held::of_activation(role, refusal),
        );
        assert!(!plain.activation && marked.activation, "{role:?}");
        assert_eq!(part(plain), part(marked), "{role:?} {refusal:?}");
    }
}

/// `host::recover` runs no sequence for a waiting role, and only a sequence ends `Exit::Held`, so no hold is built
/// from such a role.
#[test]
#[should_panic(expected = "ran no sequence and holds nothing")]
fn a_hold_is_built_from_no_waiting_role() {
    let _ = super::volumes::Held::of_role(crate::host::Role::Unnamed, None);
}

/// Both scripts use `s3_fresh_held_by_h1` to trigger the rerun and the zone loop crash in the same round.
fn loop_crash_at_h1_s_hold() -> Episode {
    Episode {
        trigger: Trigger::When(s3_fresh_held_by_h1),
        scope: Vec::new(),
        action: Action::ReconcilerCrash(0),
        heal: None,
    }
}

fn a_kept_command_and_its_rerun() -> Vec<Episode> {
    let mut script = Scenario::LostAlone.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: Vec::new(),
        action: Action::KeepCommand(hosts::FAULTED),
        heal: None,
    });
    script.push(Episode {
        trigger: Trigger::When(s3_fresh_held_by_h1),
        scope: Vec::new(),
        action: Action::Rerun(hosts::FAULTED),
        heal: None,
    });
    script
}

/// The script of [`a_kept_command_and_its_rerun`] with its rerun in the round of the hold: the rerun fires where the
/// cell holds H1's activation hold of s3, ahead of any report of H1 that carries it. So the retry's bump of the
/// record's attempt stands in the round the first activation held in, and no report period stands between them.
fn a_kept_command_and_its_rerun_at_the_hold() -> Vec<Episode> {
    let mut script = Scenario::LostAlone.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: Vec::new(),
        action: Action::KeepCommand(hosts::FAULTED),
        heal: None,
    });
    script.push(Episode {
        trigger: Trigger::When(|fleet| {
            let mut held = fleet.cells[hosts::FAULTED].held.iter();
            held.any(|(of, held)| *of == 1 && held.activation)
        }),
        scope: Vec::new(),
        action: Action::Rerun(hosts::FAULTED),
        heal: None,
    });
    script
}

/// The attempt named by the first witness that H0's agent addressed for s3 with H1 as the target's owner. H0's agent
/// reads s3's record again at each commit a loop's actuation makes to it (`Fleet::reread_hosts`), and the commit
/// that names H0 the shard's standby is the loop's last ahead of that witness. So the witness names the attempt the
/// record held at that naming: the retry's where the retry's bump stands ahead of it, and the attempt the retry
/// superseded where it stands behind.
fn h0_s_first_witness_against_h1(report: &Report) -> Option<u32> {
    let shard = hosts::FAULTED as u32 + 1;
    let mut addressed = report.hosts.addressed_witnesses.iter();
    let first = addressed
        .find(|(_, from, of, target)| (*from, *of) == (H0, shard) && target.owner.get() == H1);
    first.map(|(.., target)| target.attempts)
}

/// One period of H0's standby wait over s3: its refusal, the count of reservation commands it logged, the attempt
/// of the target its consumed witness names, the owner and the attempt of the record its role read returned, and
/// the owner and the attempt of the record its write of the shard record carried, with whether the store
/// acknowledged it.
type Period<'a> = (
    Option<&'a str>,
    usize,
    u32,
    Option<(u64, u32)>,
    Option<(u64, u32, bool)>,
);

/// The rows of H0's standby periods over s3 that consumed a witness whose target names H1 owner, each as
/// [`Period`]: the periods behind the loss flip, since H1 owns s3 from that flip alone.
fn h0_s_periods_against_h1(report: &Report) -> Vec<Period<'_>> {
    let shard = hosts::FAULTED as u32 + 1;
    let rows = (report.hosts.takeovers.iter()).filter(|row| (row.host, row.shard) == (H0, shard));
    rows.filter_map(|row| {
        let took = row.consumed.as_ref()?;
        let target = took.nomination.3;
        let read = took
            .read
            .map(|record| (record.owner.get(), record.attempts));
        let wrote = took.wrote;
        let wrote = wrote.map(|(record, acked)| (record.owner.get(), record.attempts, acked));
        let refused = row.refused.as_deref();
        let period = (refused, row.commands.len(), target.attempts, read, wrote);
        (target.owner.get() == H1).then_some(period)
    })
    .collect()
}

/// A retry whose bring-up of a replacement has started when its standby takes a witness for the retry's own attempt
/// hands the replacement to that standby. H1's fresh activation of s3 holds at a kept command, and its retry starts
/// in the round of the hold (`a_kept_command_and_its_rerun_at_the_hold`), so the retry's bump to `E = 2` stands in
/// that round, ahead of the commit by which the loop names H0 the shard's standby and of the read H0 makes at it.
/// H0's witnesses then name the retry's attempt. From the retry's `Starting` status H1 reads unhealthy, H0's
/// detector declares it, and a period of H0's wait takes the shard over at `E = 3`. The retry's tenure at `E = 2`
/// has started its bring-up by then, and that bring-up ends cut off (`BringUp::Fenced` or `BringUp::Deposed`)
/// ahead of H0's: H1 never serves s3. The case reads no write of that bring-up's format. The hand-over is H0's own,
/// by its detector and its witness: the loop's count of a host's unhealthy reports (`UNHEALTHY_REPORTS`) judges the
/// host of a standby or of a census slot and takes no shard from its owner.
#[test]
fn a_first_format_that_runs_past_its_standby_s_witness_hands_the_replacement_to_its_standby() {
    let report = scripted(
        &Config::lost_alone(1),
        a_kept_command_and_its_rerun_at_the_hold(),
    );
    assert_eq!(report.recon.restarts, 0);
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    let s3 = &report.shards[hosts::FAULTED];
    assert_eq!(
        h0_s_first_witness_against_h1(&report),
        Some(2),
        "the retry's bump stands ahead of the read H0 makes at its naming"
    );
    let periods = h0_s_periods_against_h1(&report);
    let (acquired, stopped) = periods.split_last().expect("H0's periods over s3");
    let retried = Some((H1, 2));
    let (refused, commands, consumed, read, wrote) = *acquired;
    assert_eq!(
        (refused, consumed, read, wrote),
        (None, 2, retried, Some((H0, 3, true))),
        "the last period consumes a witness for the retry's attempt and its write of (H0, 3) commits: {periods:?}"
    );
    assert!(commands > 0, "the acquiring period fences: {periods:?}");
    let waited = (Some("Stopped"), 0, 2, retried, None);
    assert!(
        !stopped.is_empty() && stopped.iter().all(|row| *row == waited),
        "each period ahead of it consumes the same attempt and stops with no command and no write: {periods:?}"
    );
    // H1's retry started its bring-up of the replacement at `E = 2`, the tenure `(g, 4)`, and that bring-up was cut
    // off unserved ahead of H0's tenure at `E = 3`, `(g, 6)`.
    let replaced = last.generation.get();
    let risen: Vec<(u64, u64, BringUp)> = (report.evidence.activations.iter())
        .filter(|(of, tenure, ..)| *of == s3.placement.shard && tenure.g == replaced)
        .map(|&(_, tenure, host, ended)| (tenure.a, host.get(), ended))
        .collect();
    let [cut, taken] = risen[..] else {
        panic!("two bring-ups of the replacement: {risen:?}")
    };
    assert_eq!((cut.0, cut.1), (4, H1), "{risen:?}");
    assert!(
        matches!(cut.2, BringUp::Fenced | BringUp::Deposed),
        "H1's bring-up at E = 2 ends cut off: {risen:?}"
    );
    assert_eq!(taken, (6, H0, BringUp::Served), "{risen:?}");
    let served_by_h1 = (s3.recoveries.iter()).any(|served| served.host.get() == H1);
    assert!(
        !served_by_h1,
        "H1's bring-up serves nothing: {:?}",
        s3.recoveries
    );
    let served = s3.recoveries.last().map(|served| served.host);
    assert_eq!(
        (last.owner.get(), last.attempts, served, report.credit()),
        (H0, 3, Some(last.owner), Verdict::Pass),
        "{:?} {}",
        report.volumes.cold,
        report.summary()
    );
}

#[test]
fn a_fresh_activation_that_succeeds_with_a_kept_command_holds_and_its_rerun_serves_cold() {
    let mut script = a_kept_command_and_its_rerun();
    script.push(loop_crash_at_h1_s_hold());
    let report = scripted(&Config::lost_alone(1), script);
    assert_eq!(report.recon.restarts, 1);
    assert_eq!(replacement_held(&report, H1, 4), []);
    assert_eq!(
        held_slots(&report, (H1, 4)),
        [slot_held()],
        "the held activation holds the recovery slot: {:?}",
        report.hosts.held_slots
    );
    let s3 = &report.shards[hosts::FAULTED];
    assert!(
        s3.blockers.iter().any(|check| check.starts_with("Held")),
        "{:?}",
        s3.blockers
    );
    let shard = hosts::FAULTED as u32 + 1;
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 2));
    let served = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((served.host, served.sweep), (last.owner, Some((0, 0))));
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// Each start of `shard`'s supervision log that stands behind an end under the label `Held`, as its host, the
/// round of the start ahead of it on that host and its own round, in log order. A supervisor's clock reads the
/// round's time (`supervised`), so an incarnation over `ROUND_US` is the round its start was given in. A restart
/// and a fresh activation end in the round they start in, so the earlier round is the round the held run ended.
/// A takeover's period that held ran under its standby's child, so the start ahead of it is that child's start,
/// in the period's round or an earlier one.
pub(super) fn starts_behind_a_hold(shard: &ShardReport) -> Vec<(u64, u64, u64)> {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    let mut started = std::collections::BTreeMap::new();
    let mut behind = Vec::new();
    for entry in &shard.supervised {
        let Supervised::Start {
            host,
            incarnation,
            ended,
        } = *entry
        else {
            continue;
        };
        let round = incarnation.get() / super::super::ROUND_US;
        if let Some(held) = started.insert(host.get(), round)
            && ended == Some(Ended::Held)
        {
            behind.push((host.get(), held, round));
        }
    }
    behind
}

/// Under the fleet's rerun arm the held processes of the lost-alone script rerun with no event of the script. The
/// script is that of the case above less its `Action::Rerun`: H3's restart over the lost volume holds, and H3 starts
/// at least twice behind held ends; no start of H0, the shard's standby, stands behind a held end; and behind the
/// replacement H1's fresh activation holds at a kept command. The next incarnation of each named held process starts
/// under the arm, so the activation's retry serves s3 cold at `E = 2`, as the scripted rerun's does, and the lone
/// loss earns its credit.
///
/// The arm's count here is `ARM_ROUNDS`, a report period and the count the arm's other cases state
/// ([`HELD_RERUN_ROUNDS`]). By the runs of this script the loop names H0 standby of s3 at most one report period
/// behind the loss flip: eight rounds behind it, or at the first tick at H1's next report where no report of H1
/// falls inside those rounds. H0 reads the record at that naming. The retry starts `ARM_ROUNDS` behind the hold,
/// so its bump to `E = 2` stands behind that read: H0's witnesses name `E = 1`, the attempt the retry superseded,
/// and each period that reads one stops with no command, while H1's format runs and serves. What the case does
/// not show: at the product's own ratio, eight rounds to a report period of ten, the retry's bump and the standby's
/// read fall within one round of each other, and the phase of the replacement's report decides which host serves;
/// both ends pass every rule.
/// Each start behind a `Held` end
/// stands `ARM_ROUNDS` rounds or more behind the round the held run ended: the queue holds the entry to
/// that round, which is the earliest the host loop runs it. The host log's count of reruns reads those starts
/// and the starts behind a `Refused` end together, less one, the activation's retry, which the activation's own
/// turn runs outside the queue of refused processes. The case prints the shard's attempts beside the count and
/// holds the two to no equality: a hold ahead of the bump consumes no attempt.
#[test]
fn under_the_rerun_arm_each_held_process_reruns_with_no_script_event_and_the_activation_s_retry_serves_cold()
 {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    const ARM_ROUNDS: u64 = hosts::REPORT_ROUNDS + HELD_RERUN_ROUNDS;
    let mut script = Scenario::LostAlone.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: Vec::new(),
        action: Action::KeepCommand(hosts::FAULTED),
        heal: None,
    });
    let ran = played_rerunning(&Config::lost_alone(1), script, Some(ARM_ROUNDS));
    let report = ran.expect("a run inside the limits");
    assert_eq!(
        h0_s_first_witness_against_h1(&report),
        Some(1),
        "the read H0 makes at its naming stands ahead of the retry's bump"
    );
    let periods = h0_s_periods_against_h1(&report);
    let stale = (Some("Stopped"), 0, 1, Some((H1, 2)), None);
    assert!(
        !periods.is_empty() && periods.iter().all(|row| *row == stale),
        "each period consumes a witness for the superseded attempt against a read of the retry's, and stops with \
         no command and no write: {periods:?}"
    );
    let shard = hosts::FAULTED as u32 + 1;
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 2));
    let s3 = &report.shards[hosts::FAULTED];
    let served = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((served.host, served.sweep), (last.owner, Some((0, 0))));
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let behind = starts_behind_a_hold(s3);
    let early = |&&(_, held, next): &&(u64, u64, u64)| next < held + ARM_ROUNDS;
    assert_eq!(behind.iter().find(early), None, "{behind:?}");
    let hosts: BTreeSet<u64> = behind.iter().map(|&(host, ..)| host).collect();
    assert_eq!(hosts, BTreeSet::from([H1, H3]), "{behind:?}");
    // H3's restart over the lost volume held and reran, and a further held run on H3 reran.
    let restarts = behind.iter().filter(|&&(host, ..)| host == H3).count();
    assert!(restarts >= 2, "{behind:?}");
    // H1's fresh activation held, and its one retry started behind that hold.
    assert!(behind.iter().any(|&(host, ..)| host == H1), "{behind:?}");
    // The queue also runs the next incarnation of a process whose run ended under `Refused`, and the host log
    // counts that rerun with the held ones.
    let refused = (s3.supervised.iter())
        .filter(|entry| {
            matches!(entry, Supervised::Start { ended, .. } if *ended == Some(Ended::Refused))
        })
        .count();
    let reruns = report.hosts.refused_reruns;
    assert_eq!(behind.len() + refused, reruns as usize + 1, "{behind:?}");
    println!(
        "fleet: rerun arm: {reruns} reruns, {} starts behind a held end and {refused} starts behind a refused end; \
         shard {shard} reports attempts {}",
        behind.len(),
        s3.attempts
    );
}

/// The rerun arm queues a held restart's next incarnation for the stated round behind the round it ended in, and
/// the switch off queues none. On a seeded fleet H3's restart of s3 at its host's return holds over the stalled
/// device. With the arm on the queue holds the process's entry with the return's marker ([`Fleet::returning`]),
/// gives it no turn in the round the restart ended in nor in the rounds short of the stated one, and its turn in
/// that round: the eighth behind the end at [`HELD_RERUN_ROUNDS`], and the first at a stated one and at a stated
/// zero, which reads as one and so gives no turn in the round of the end either. A count
/// past the last round saturates: its entry stands in the queue with the return's marker and no round gives it
/// a turn. With the switch off the queue holds no entry of the process, the return stays open with the hold
/// ([`Fleet::held_returns`]) and no round gives the process a turn. Under each the hold stands and the device
/// stays stalled: the arm queues the incarnation and clears nothing.
#[test]
fn the_rerun_arm_queues_a_held_restart_s_next_incarnation_the_stated_rounds_behind_its_end() {
    use super::volumes::Device;
    let config = Config::stall(1);
    for rounds in [
        Some(HELD_RERUN_ROUNDS),
        Some(1),
        Some(0),
        Some(u64::MAX),
        None,
    ] {
        let (mut fleet, _draws) = hosted(&config);
        let at = hosts::FAULTED;
        let member = fleet.cells[at].holder;
        fleet.hosts[member].up = hosts::Up::Running;
        fleet.held_rerun_rounds = rounds;
        // The restart ends in a round above zero, so an entry that left the round out would be due at once.
        fleet.round += 3 * HELD_RERUN_ROUNDS;
        on_one_slot(&mut fleet, member, |fleet, live, slots| {
            fleet.cells[at].device = Device::Stalled;
            let (ended, process) = (fleet.round, (at, member));
            let restarted = fleet.restart_returned(live, slots, process);
            assert_eq!(restarted, Ok(()), "{rounds:?}");
            let held = |fleet: &Fleet<'_>| fleet.cells[at].held.iter().any(|(of, _)| *of == member);
            assert!(held(fleet), "{rounds:?}: the restart holds");
            assert_eq!(fleet.cells[at].device, Device::Stalled, "{rounds:?}");
            let queued = rounds.is_some();
            assert_eq!(fleet.refused.contains_key(&process), queued, "{rounds:?}");
            let markers = (
                fleet.returning.contains(&process),
                fleet.held_returns.contains(&process),
            );
            assert_eq!(markers, (queued, !queued), "{rounds:?}");
            // The entry's one turn: the stated round behind the end, a stated zero reading as one. The round of
            // the end itself, `behind` zero, gives none under any setting.
            let turn = rounds.map(|stated| stated.max(1));
            for behind in 0..=HELD_RERUN_ROUNDS {
                fleet.round = ended + behind;
                let due = (turn == Some(behind)).then_some((at, member, true));
                assert_eq!(fleet.refused_due(), due, "{rounds:?}: round {behind}");
            }
            let stands = rounds == Some(u64::MAX);
            assert_eq!(fleet.refused.contains_key(&process), stands, "{rounds:?}");
            assert!(
                held(fleet),
                "{rounds:?}: the hold stands until the next incarnation starts"
            );
        });
    }
}

/// A held entry that its turn puts back for want of a free tenure slot stays what it was, as the rule of the rerun
/// arm's field states ([`Fleet::held_rerun_rounds`]): a hold recorded inside a rerun that the queue ran is a
/// refusal that recurred and keeps no host loop open, as is a hold of an activation's retry that is queued as
/// its next retry, by the mark the retry took as it started ([`Fleet::activate_fresh`]), and every other hold is
/// a first refusal, which keeps the loop open to its rerun's turn. The case runs twice on a seeded fleet under
/// the arm: H3's restart of s3 holds over the stalled device at its host's return, and as a restart of a host
/// that did not return. The arm queues its next incarnation as a first refusal, the queue's one entry, which
/// carries the return's marker ([`Fleet::returning`]) in the first run and none in the second. That
/// entry's turn with the host's one tenure slot taken runs no incarnation and puts the entry back unmarked, so a
/// first refusal still stands open ([`Fleet::refused_first`]). Its next turn, on the free slot, runs the
/// incarnation, which holds again inside the rerun the queue ran: the entry is marked ([`Fleet::recurred`]) and
/// no first refusal stands open. That entry's turn with the slot taken again puts it back with the mark, and
/// with the return's marker where it carried one, so it still keeps no host loop open. Each turn that finds no
/// slot is counted. A turn that put the entry back without the mark it took off would read the recurred hold as
/// a first refusal again, which keeps a finished run open to the horizon; the last turn's assertions fail on it
/// in both runs, and the second run's fail on a turn that put the mark back only beside the return's marker.
#[test]
fn a_held_entry_put_back_for_want_of_a_free_slot_keeps_its_mark_of_a_refusal_that_recurred() {
    use super::volumes::{Device, Restarted};
    /// The queued entry's turn, eight rounds on, with the host's one tenure slot free or taken.
    fn turn<'w>(
        fleet: &mut Fleet<'_>,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        (at, member): (usize, usize),
        free: bool,
    ) {
        let taken = (!free).then(|| slots.take(member));
        fleet.round += HELD_RERUN_ROUNDS;
        let due = fleet.refused_due();
        assert_eq!(due, Some((at, member, true)), "slot free: {free}");
        let ran = fleet.rerun_refused(live, slots, (at, member, true));
        assert_eq!(ran, Ok(()), "slot free: {free}");
        if let Some((grounds, _)) = taken {
            slots.put_back(member, grounds);
        }
    }
    let config = Config::stall(1);
    for returned in [true, false] {
        let (mut fleet, _draws) = hosted(&config);
        let at = hosts::FAULTED;
        let member = fleet.cells[at].holder;
        let process = (at, member);
        fleet.hosts[member].up = hosts::Up::Running;
        fleet.held_rerun_rounds = Some(HELD_RERUN_ROUNDS);
        on_one_slot(&mut fleet, member, |fleet, live, slots| {
            fleet.cells[at].device = Device::Stalled;
            assert_eq!(fleet.refused.len(), 0, "the seeded queue");
            match returned {
                true => assert_eq!(fleet.restart_returned(live, slots, process), Ok(())),
                false => {
                    let restarted = fleet.restart_by(live, slots, (at, true, false), member);
                    assert!(matches!(restarted, Ok(Restarted::Held)));
                }
            }
            // What the queue reads of the process: its one entry, the entry's mark of a refusal that recurred,
            // the return's marker, whether a first refusal stands open, and the turns counted with no free slot.
            let reads = |fleet: &Fleet<'_>| {
                assert!(
                    fleet.cells[at].held.iter().any(|(of, _)| *of == member),
                    "the hold stands"
                );
                let queued: Vec<(usize, usize)> = fleet.refused.keys().copied().collect();
                assert_eq!(queued, [process], "the queue's one entry");
                (
                    fleet.recurred.contains(&process),
                    fleet.returning.contains(&process),
                    fleet.refused_first(),
                    fleet.log.unslotted,
                )
            };
            assert_eq!(
                reads(fleet),
                (false, returned, true, 0),
                "returned {returned}: the first hold"
            );
            turn(fleet, live, slots, process, false);
            assert_eq!(
                reads(fleet),
                (false, returned, true, 1),
                "returned {returned}: a first refusal put back for want of a slot stays a first refusal"
            );
            turn(fleet, live, slots, process, true);
            assert_eq!(
                reads(fleet),
                (true, returned, false, 1),
                "returned {returned}: a hold inside the queue's rerun is a refusal that recurred"
            );
            turn(fleet, live, slots, process, false);
            assert_eq!(
                reads(fleet),
                (true, returned, false, 2),
                "returned {returned}: a refusal that recurred, put back for want of a slot, keeps its mark"
            );
        });
    }
}

/// A process's first hold that stands behind a rerun exit is a refusal that recurred, as the rule of the rerun
/// arm's field states ([`Fleet::held_rerun_rounds`]): the queue ran the incarnation that holds, so the hold keeps
/// no host loop open. On a seeded fleet under the arm, with s3's device stalled, the queue takes one entry of
/// the owner's process as it is written for an exit that names a rerun ([`Fleet::queue_rerun`]): a first
/// refusal, unmarked, of a process that holds nothing. The entry's turn runs the incarnation, which holds over
/// the stalled device, and the arm queues its next incarnation where the hold is recorded. The queue reads that
/// entry marked ([`Fleet::recurred`]) and no first refusal open ([`Fleet::refused_first`]). A turn that withheld
/// the mark from a process that held nothing ahead of it would read the entry unmarked and a first refusal
/// open, and fails the last assertion.
#[test]
fn a_first_hold_behind_a_rerun_exit_is_queued_as_a_refusal_that_recurred() {
    use super::volumes::Device;
    let config = Config::stall(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = hosts::FAULTED;
    let member = fleet.cells[at].holder;
    let process = (at, member);
    fleet.hosts[member].up = hosts::Up::Running;
    fleet.held_rerun_rounds = Some(HELD_RERUN_ROUNDS);
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        fleet.cells[at].device = Device::Stalled;
        assert_eq!(fleet.refused.len(), 0, "the seeded queue");
        fleet.refuse_first(process, (fleet.round, true));
        // What the queue reads of the process: whether it holds the shard, its one entry's mark of a refusal
        // that recurred, and whether a first refusal stands open.
        let reads = |fleet: &Fleet<'_>| {
            let queued: Vec<(usize, usize)> = fleet.refused.keys().copied().collect();
            assert_eq!(queued, [process], "the queue's one entry");
            (
                fleet.cells[at].held.iter().any(|(of, _)| *of == member),
                fleet.recurred.contains(&process),
                fleet.refused_first(),
            )
        };
        assert_eq!(reads(fleet), (false, false, true), "a rerun exit's entry");
        fleet.round += 1;
        assert_eq!(fleet.refused_due(), Some((at, member, true)));
        let ran = fleet.rerun_refused(live, slots, (at, member, true));
        assert_eq!(ran, Ok(()));
        assert_eq!(
            reads(fleet),
            (true, true, false),
            "the first hold, inside the queue's rerun, is a refusal that recurred"
        );
    });
}

/// A fresh activation's retry whose marker carries the saturated round never comes due, as the entry of a held
/// restart at a count past the last round does not. On a seeded fleet a flip of s3's record makes its first
/// activation due, the replacement is installed as a first activation installs it, and the owner's activation
/// holds ([`Held::of_activation`](super::volumes::Held::of_activation)). The retry's marker is set as the rerun
/// arm sets it where the hold is recorded ([`Fleet::queue_held`]). At [`HELD_RERUN_ROUNDS`] the marker carries
/// the round before the eighth behind the hold's, and the retry is due in that eighth round, in none of the
/// seven short of it, and at the largest round less one ([`Fleet::fresh_due`]). At a count past the last round
/// the marker carries the last round, and the retry is due in none of the eight rounds and not at the largest
/// round less one. A reader that added one to the marker's round would wrap there to a retry due at once, or
/// overflow.
#[test]
fn an_activation_s_retry_whose_marker_carries_the_saturated_round_never_comes_due() {
    use super::volumes::Held;
    let config = Config::stall(1);
    for (setting, saturated) in [
        ("the stated count", false),
        ("a count past the last round", true),
    ] {
        let (mut fleet, _draws) = hosted(&config);
        let at = hosts::FAULTED;
        let member = fleet.cells[at].holder;
        let process = (at, member);
        fleet.hosts[member].up = hosts::Up::Running;
        let record = fleet.record_now(at);
        assert_eq!(fleet.member_of(record.owner), Some(member), "{setting}");
        assert_eq!(fleet.fresh_due(), None, "{setting}: a seeded fleet");
        // A flip to a replacement on the owner's host, written as the zone loop's flip writes it.
        let replacement = fleet.cells[at + 1].placement.volume;
        let spare = Some((replacement, record.owner));
        let flipped = crate::failover::flip::flipped(&ShardRecord { spare, ..record });
        let flipped = flipped.expect("a flip to the spare");
        let key = Key::Shard(record.shard);
        let expect = (fleet.store.0.borrow().current(&key)).map(|item| item.version);
        let write = Write::Exact {
            expect: expect.expect("the seeded record"),
            value: flipped.encode(),
        };
        let written = Store::write(&mut fleet.store.clone(), &key, &write);
        assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
        assert_eq!(fleet.fresh_due(), Some(at), "{setting}: the flip");
        fleet.cells[at].placement.volume = replacement;
        assert_eq!(fleet.fresh_due(), None, "{setting}: no marker");
        fleet.round += 3 * HELD_RERUN_ROUNDS;
        let ended = fleet.round;
        fleet.held(
            at,
            member,
            Held::of_activation(crate::host::Role::Fresh, None),
        );
        // The round the marker carries behind the hold, and the round behind the hold in which the retry is
        // due: the eighth at the stated count, and none at the count past the last round.
        let (carried, turn) = match saturated {
            false => (ended + HELD_RERUN_ROUNDS - 1, Some(HELD_RERUN_ROUNDS)),
            true => (u64::MAX, None),
        };
        fleet.queue_held(at, member, carried);
        let marker = Some((carried, replacement, member));
        assert_eq!(fleet.cells[at].fresh_unread, marker, "{setting}");
        assert!(!fleet.refused.contains_key(&process), "{setting}");
        for behind in 1..=HELD_RERUN_ROUNDS {
            fleet.round = ended + behind;
            let due = (turn == Some(behind)).then_some(at);
            assert_eq!(fleet.fresh_due(), due, "{setting}: round {behind}");
        }
        fleet.round = u64::MAX - 1;
        let due = turn.map(|_| at);
        assert_eq!(
            fleet.fresh_due(),
            due,
            "{setting}: the largest round less one"
        );
    }
}

/// Moves cell `at` of a seeded fleet onto a replacement: a flip of its shard's record to a volume the owner's host is
/// attached to, cell `from`'s, is committed as the zone loop's flip writes it, and the cell runs that volume as a first
/// activation places it. Returns the owner's process for the shard, by cell and member.
fn flipped_onto_a_replacement(fleet: &mut Fleet<'_>, at: usize, from: usize) -> (usize, usize) {
    let member = fleet.cells[at].holder;
    fleet.hosts[member].up = hosts::Up::Running;
    let record = fleet.record_now(at);
    let replacement = fleet.cells[from].placement.volume;
    let spare = Some((replacement, record.owner));
    let flipped = crate::failover::flip::flipped(&ShardRecord { spare, ..record });
    commit_shard(fleet, &flipped.expect("a flip to the spare"));
    fleet.cells[at].placement.volume = replacement;
    (at, member)
}

/// A seeded fleet of `config` in which the fresh activation of s3's owner holds over its replacement
/// ([`flipped_onto_a_replacement`], [`Held::of_activation`](super::volumes::Held::of_activation)). Returns the fleet
/// with the activation's process, by cell and member.
fn activation_held_over_a_replacement(config: &Config) -> (Fleet<'_>, (usize, usize)) {
    let (mut fleet, _draws) = hosted(config);
    let (at, member) = flipped_onto_a_replacement(&mut fleet, hosts::FAULTED, 0);
    let held = super::volumes::Held::of_activation(crate::host::Role::Fresh, None);
    fleet.held(at, member, held);
    (fleet, (at, member))
}

/// A seeded fleet of `config` under the rerun arm, with no episode left and [`hosts::TAIL_ROUNDS`] rounds behind its
/// hosts' start, in which the fresh activation of s3's owner holds in this round by the road of an incarnation that
/// ended there ([`Fleet::held_as_marked`]): its composition marked a first acquisition that succeeded while its fencer
/// kept a command. The arm works out the round the retry is due in. Returns the fleet with the activation's process, by
/// cell and member.
fn activation_held_under_the_arm(config: &Config) -> (Fleet<'_>, (usize, usize)) {
    use crate::failover::report::{RecoveryKind, RecoveryStatus};
    let (mut fleet, _draws) = hosted(config);
    fleet.held_rerun_rounds = Some(HELD_RERUN_ROUNDS);
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.recon.settled = true;
    fleet.round = fleet.host_start + hosts::TAIL_ROUNDS;
    let (at, member) = flipped_onto_a_replacement(&mut fleet, hosts::FAULTED, 0);
    let mut marked = RecoveryStatus::NO_ATTEMPT;
    marked.start(RecoveryKind::Fresh, fleet.detector_now());
    let host = fleet.topology.members[member].host;
    fleet.cells[at].mark(host, marked);
    let held = super::volumes::Held::of_activation(crate::host::Role::Fresh, None);
    let target = crate::failover::retire::Target::of(&fleet.record_now(at));
    fleet.held_as_marked(at, member, held, target);
    (fleet, (at, member))
}

/// The rounds in which the supervisor of `process`, by cell and member, started an incarnation, in log order.
fn starts_of(fleet: &Fleet<'_>, (at, member): (usize, usize)) -> Vec<u64> {
    use super::supervised::Supervised;
    let of = fleet.topology.members[member].host;
    let log = fleet.cells[at].supervised.borrow();
    let starts = log.iter().filter_map(|entry| match entry {
        Supervised::Start {
            host, incarnation, ..
        } if *host == of => Some(incarnation.get() / super::super::ROUND_US),
        _ => None,
    });
    starts.collect()
}

/// A due retry of an activation whose owner holds no free tenure slot keeps the host loop open although its refusal
/// is marked as one that recurred ([`Fleet::recurred`]), and each pass of the loop counts it once, as the rerun arm's
/// field states ([`Fleet::held_rerun_rounds`]). On a seeded fleet with no episode left, the retry of s3's activation
/// is the one due activation, marked, and its owner's one tenure slot is taken. The horizon stands one round past
/// the rounds played, so the loop takes three passes: the first two end in a turn, and the third, two rounds on, is
/// past the horizon and stalls. With one due activation that is a count of three, and with a second one beside it, s4's,
/// whose owner has no slot either, a pass counts both and the count is six. Behind the stall the retry is
/// still due and marked, and its hold stands, which ends where the next incarnation starts
/// ([`Fleet::activate_fresh`]). The same state with the retry's marker cleared holds nothing due, and the loop ends
/// in its first pass under the same horizon, so the stall is the retry's own.
///
/// The stall fails a loop whose end reads the mark and closes over a marked retry, and one that leaves a marked
/// retry out of the due activations. The exact count fails a pass that counts nothing, one that counts unmarked
/// activations alone and one that counts a single activation whatever stands due.
#[test]
fn a_marked_retry_of_an_activation_with_no_free_slot_is_counted_once_a_pass_and_holds_the_loop_open()
 {
    let config = Config::stall(1);
    for due in [&[hosts::FAULTED][..], &[hosts::FAULTED, 4], &[]] {
        let (mut fleet, process) = activation_held_over_a_replacement(&config);
        let (at, member) = process;
        let mut processes = vec![process];
        if due.len() == 2 {
            let (beside, owner) = flipped_onto_a_replacement(&mut fleet, 4, 1);
            let held = super::volumes::Held::of_activation(crate::host::Role::Fresh, None);
            fleet.held(beside, owner, held);
            processes.push((beside, owner));
        }
        fleet.held_rerun_rounds = Some(HELD_RERUN_ROUNDS);
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        fleet.recon.settled = true;
        let played = hosts::TAIL_ROUNDS;
        fleet.round = fleet.host_start + played;
        fleet.horizon = played + 1;
        for &(at, member) in &processes {
            fleet.queue_held(at, member, fleet.round - 1);
            fleet.recurred.insert((at, member));
        }
        if due.is_empty() {
            fleet.cells[at].fresh_unread = None;
        }
        on_one_slot(&mut fleet, member, |fleet, live, slots| {
            let _taken = slots.take(member);
            let dues = |fleet: &Fleet<'_>| fleet.fresh_dues().collect::<Vec<usize>>();
            assert_eq!(dues(fleet), due);
            assert_eq!(fleet.log.unslotted, 0, "due: {due:?}");
            let ran = fleet.run_hosts(live, slots);
            let rounds = fleet.round - fleet.host_start - played;
            if due.is_empty() {
                assert_eq!((ran, rounds), (Ok(()), 0), "nothing due");
                assert_eq!(fleet.log.unslotted, 0, "nothing due");
                return;
            }
            let Err(Stopped::Stalled(stall)) = ran else {
                panic!("the due retry holds the loop open to its horizon: {ran:?}");
            };
            let waited = (stall.shard, stall.waited);
            assert_eq!(waited, (None, "the host scenario's settle"));
            let passes = 3 * due.len() as u32;
            assert_eq!(
                (fleet.log.unslotted, rounds),
                (passes, 2),
                "one count a pass for each due activation"
            );
            assert_eq!(dues(fleet), due, "the retry stays due");
            assert!(fleet.recurred.contains(&process), "the retry stays marked");
            let holds = fleet.cells[at].held.iter().any(|(of, _)| *of == member);
            assert!(holds, "the hold stands, so no incarnation started");
        });
    }
}

/// The rounds, counted from the hold, in which the process of a held activation started once its shard left its host
/// ([`activation_held_under_the_arm`]). Four rounds behind the hold a version of the record names s3's standby host
/// owner, so the retry's marker stands for none, and with `scripted` an event of the script reruns the hold in that
/// round ([`Action::Rerun`]). The host loop runs to its end, which leaves neither the hold nor the marker.
fn starts_of_a_disowned_activation(scripted: bool) -> Vec<u64> {
    let config = Config::stall(1);
    let (mut fleet, (at, member)) = activation_held_under_the_arm(&config);
    let held = fleet.round;
    fleet.round += HELD_RERUN_ROUNDS / 2;
    if scripted {
        let rerun = Episode {
            trigger: Trigger::AtTime(fleet.round - fleet.host_start),
            scope: Vec::new(),
            action: Action::Rerun(at),
            heal: None,
        };
        fleet.faults = Faults::new(vec![rerun], fleet.topology.members.len());
        fleet.alarms.scripted = true;
    }
    let record = fleet.record_now(at);
    let standby = fleet.topology.members[fleet.cells[at].placement.standby].host;
    let taken = ShardRecord {
        owner: standby,
        standby: None,
        attempts: record.attempts + 1,
        ..record
    };
    commit_shard(&fleet, &taken);
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        assert_eq!(fleet.run_hosts(live, slots), Ok(()));
        let cell = &fleet.cells[at];
        assert_eq!((cell.held.len(), cell.fresh_unread), (0, None));
    });
    let starts = starts_of(&fleet, (at, member));
    starts.into_iter().map(|start| start - held).collect()
}

/// A held activation whose shard leaves its host inside the rerun arm's backoff restarts in the round its retry was
/// due in, as the arm's field states ([`Fleet::held_rerun_rounds`]): the eighth behind the hold, by the process's own
/// start. Without the queued restart nothing is due once the shard left, and the loop ends with the hold standing and
/// no incarnation run.
#[test]
fn a_held_activation_whose_shard_leaves_its_host_restarts_in_the_round_its_retry_was_due_in() {
    assert_eq!(starts_of_a_disowned_activation(false), [HELD_RERUN_ROUNDS]);
}

/// A script's rerun of a held activation whose shard left its host starts the process in the script's round, and once
/// ([`Fleet::rerun_held`]). The hold is a restart's by then, so the rerun ends the marker of the activation's retry. A
/// marker that stood would queue the restart again in the same pass, for the later round the retry was due in.
#[test]
fn a_script_s_rerun_of_a_held_activation_whose_shard_left_its_host_runs_in_the_script_s_round() {
    let starts = starts_of_a_disowned_activation(true);
    assert_eq!(starts, [HELD_RERUN_ROUNDS / 2]);
}

/// A volume fault over a held activation ends the activation's pending retry with its hold, as the rerun arm's field
/// states ([`Fleet::held_rerun_rounds`]). In the lost-alone run s3's fresh activation on H0 holds at a kept command, so
/// its retry is due eight rounds on. The replacement stalls inside them, and the role read of the incarnation that the
/// fault starts fails. That incarnation held nothing, so neither the hold nor the member's device hold stands behind it.
/// The process starts once more by then, for the failed read. In the first run the stall comes a round behind the hold,
/// and that start holds over the stalled device. In the second it comes six rounds behind and the device is back at
/// once, so that start's tenure rises, and a marker of the retry that stood would start the process again over the rise
/// once the retry is due. Behind each run the shard serves cold.
#[test]
fn a_volume_fault_over_a_held_activation_ends_its_pending_retry_and_its_device_hold() {
    use super::volumes::Device;
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    for (behind, back) in [(1, false), (6, true)] {
        let ran = super::tests::at_the_due_fresh_activation(&config, |fleet, live, slots| {
            // The host loop fires the round's episodes ahead of the due activation.
            fleet.episodes(live, slots)?;
            fleet.held_rerun_rounds = Some(HELD_RERUN_ROUNDS);
            let member = fleet.member_of(fleet.record_now(at).owner).expect("H0");
            let stands = |fleet: &Fleet<'_>| {
                let cell = &fleet.cells[at];
                let held = cell.held.iter().filter(|(of, _)| *of == member);
                let activations = held.map(|(_, held)| held.activation).collect::<Vec<_>>();
                (activations, cell.device_holds.contains(&member))
            };
            fleet.cells[at].keeps.set(true);
            fleet.activate_fresh(live, slots, at)?;
            assert_eq!(stands(fleet), (vec![true], true));
            let held = fleet.round;
            for _ in 0..behind {
                fleet.turn(live);
            }
            let arm = Arm::Unavailable;
            fleet.faults.store.borrow_mut().arm(member as u32, arm);
            fleet.fail_volume(live, slots, at, Device::Stalled)?;
            assert_eq!(stands(fleet), (vec![], false));
            if back {
                fleet.cells[at].device = Device::Up;
            }
            fleet.horizon = held + HELD_RERUN_ROUNDS - fleet.host_start;
            let stopped = fleet.run_hosts(live, slots);
            assert!(matches!(stopped, Err(Stopped::Stalled(_))), "{stopped:?}");
            let rounds = starts_of(fleet, (at, member)).into_iter();
            let starts: Vec<_> = rounds.map(|start| start - held).collect();
            assert_eq!(starts, [0, behind, behind + 1]);
            let left = if back { vec![] } else { vec![false] };
            assert_eq!(stands(fleet), (left, !back));
            fleet.horizon = hosts::HORIZON_ROUNDS;
            if !back {
                fleet.unstall(at);
            }
            fleet.run_hosts(live, slots)
        });
        let report = ran.expect("a run inside the limits");
        assert_eq!(report.volumes.cold, [at as u32 + 1], "{behind}");
    }
}

/// A volume fault over the held restart of a returned host keeps the return, as the rerun arm's field states
/// ([`Fleet::held_rerun_rounds`]). H0's restart of s0 at its return holds over the stalled device
/// ([`Fleet::restart_returned`]), and the volume stalls again a round later. The incarnation that the fault starts holds
/// in its place, and behind the heal the process serves s0: the zone log reads that return once. An entry of the fault's
/// hold that did not carry the return would serve as an ordinary restart, and the log would read none.
#[test]
fn a_volume_fault_over_a_returned_host_s_held_restart_keeps_its_return() {
    use super::volumes::Device;
    let (at, member) = (0, 0);
    let report = driven_under_the_arm(|fleet, live, slots| {
        let serving = live[at].take().expect("the boot tenure");
        fleet.cells[at].close(&serving, true);
        fleet.cells[at].device = Device::Stalled;
        fleet.restart_returned(live, slots, (at, member))?;
        let holds = |fleet: &Fleet<'_>| fleet.cells[at].held.iter().any(|(of, _)| *of == member);
        assert!(holds(fleet), "the returning restart");
        fleet.turn(live);
        fleet.fail_volume(live, slots, at, Device::Stalled)?;
        assert!(holds(fleet), "the fault's incarnation");
        fleet.turn(live);
        fleet.unstall(at);
        fleet.run_hosts(live, slots)
    });
    let returns: Vec<_> = (report.zones.restarts.iter())
        .map(|&(shard, host, ..)| (shard, host))
        .collect();
    assert_eq!(returns, [(1, H0)]);
}

/// The restart behind a stall's heal leaves a held activation to its pending retry, as the rerun arm's field states
/// ([`Fleet::held_rerun_rounds`]). On a seeded fleet s3's activation holds over a stalled device and its retry is due
/// eight rounds behind the hold. The heal gives the device back and queues the restart of the record's owner ahead of
/// that round. The restart's turn starts no incarnation: the process's supervisor logs no entry, neither the queue nor
/// the restarts hold one, and the hold stands with the retry's marker, which is due in its own round. A restart there
/// would end the hold and leave the marker, whose retry then runs beside the restart's own process.
#[test]
fn a_restart_behind_a_stall_s_heal_leaves_a_held_activation_to_its_pending_retry() {
    use super::volumes::Device;
    let config = Config::stall(1);
    let (mut fleet, process) = activation_held_under_the_arm(&config);
    let (at, member) = process;
    fleet.cells[at].device = Device::Stalled;
    let ended = fleet.round;
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        let stands = |fleet: &Fleet<'_>| {
            let cell = &fleet.cells[at];
            let logged = cell.supervised.borrow().len();
            let queued = (fleet.refused.contains_key(&process), fleet.restarts.len());
            (cell.held.clone(), cell.fresh_unread, logged, queued)
        };
        let held = stands(fleet);
        assert_eq!(held.3, (false, 0));
        fleet.unstall(at);
        assert_eq!(fleet.cells[at].device, Device::Up);
        assert_eq!(fleet.restarts.pop_front(), Some(at));
        assert_eq!(fleet.restart_named(live, slots, at), Ok(()));
        assert_eq!(stands(fleet), held, "the hold and the marker stand");
        assert_eq!(fleet.fresh_due(), None);
        fleet.round = ended + HELD_RERUN_ROUNDS;
        assert_eq!(fleet.fresh_due(), Some(at), "the retry's own round");
    });
}

/// A held restart that followed no loss is queued as one, and its recovery counts from the round it would have
/// counted from, as the rerun arm's field states ([`Fleet::held_rerun_rounds`]). The case hands the round in and
/// follows it through two holds; it ends no serving tenure of its own. On a seeded fleet the rerun ([`Fleet::rerun`]) of
/// a tenure of s3 that ended two rounds ago, by the case's word, holds over a device that stalled since. Its entry reads
/// that no loss came ahead of it and keeps that round
/// ([`Fleet::rerun_starts`]), and so does the entry of the next hold, inside the turn the queue gives the first. An
/// arm that queued every hold as after a loss would read `true` and no such round at both.
#[test]
fn a_held_rerun_that_followed_no_loss_is_queued_as_one_with_the_round_its_tenure_ended() {
    use super::volumes::Device;
    let config = Config::stall(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = hosts::FAULTED;
    let member = fleet.cells[at].holder;
    fleet.hosts[member].up = hosts::Up::Running;
    fleet.held_rerun_rounds = Some(HELD_RERUN_ROUNDS);
    fleet.round += 3 * HELD_RERUN_ROUNDS;
    let ended = fleet.round - 2;
    let target = crate::failover::retire::Target::of(&fleet.record_now(at));
    let tenure = super::owners::tenure_at(target);
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        fleet.cells[at].device = Device::Stalled;
        let queued = |fleet: &Fleet<'_>| {
            let entry = fleet.refused.get(&(at, member)).copied();
            (entry, fleet.rerun_starts.get(&(at, member)).copied())
        };
        let expected = |round| (Some((round + HELD_RERUN_ROUNDS - 1, false)), Some(ended));
        let ran = fleet.rerun(live, slots, (at, member, tenure, ended));
        assert_eq!(ran, Ok(()));
        assert_eq!(queued(fleet), expected(fleet.round), "the rerun's hold");
        fleet.round += HELD_RERUN_ROUNDS;
        assert_eq!(fleet.refused_due(), Some((at, member, false)));
        let ran = fleet.rerun_refused(live, slots, (at, member, false));
        assert_eq!(ran, Ok(()));
        assert_eq!(queued(fleet), expected(fleet.round), "the next hold");
    });
}

/// The host-loss layout on root 1 under the rerun arm with no episode scripted, driven by `then` once every shard has
/// served [`hosts::TAIL_ROUNDS`] rounds.
fn driven_under_the_arm(
    then: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
) -> Report {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.held_rerun_rounds = Some(HELD_RERUN_ROUNDS);
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        then(fleet, live, slots)
    });
    ran.expect("a run inside the limits")
}

/// A second fault of a volume replaces what an earlier hold of the cell's holder left, as the rerun arm's field states
/// ([`Fleet::held_rerun_rounds`]). H0's process for s0 holds with its next incarnation queued, behind a first stall
/// or at a kept command on a volume that is up. A stall one round later starts the process again: the queued
/// incarnation is dropped and counted, and what stands is the new incarnation's own. Where it holds, that is one hold
/// of this round and one entry eight rounds behind it. Where its role read fails it held nothing, so no hold stands and
/// the entry is the failed read's. A fault that started the process beside its earlier hold would count no drop, and
/// leave that hold standing behind the failed read.
#[test]
fn a_second_volume_fault_replaces_the_holder_s_hold_and_counts_its_dropped_rerun() {
    use super::volumes::{Device, Restarted};
    let (at, member) = (0, 0);
    for (kept, reads) in [(false, true), (true, true), (false, false)] {
        let mut seen = None;
        driven_under_the_arm(|fleet, live, slots| {
            let entry = |fleet: &Fleet<'_>| fleet.refused.get(&(at, member)).copied();
            let backoff = HELD_RERUN_ROUNDS - 1;
            if kept {
                let serving = live[at].take().expect("the boot tenure");
                fleet.cells[at].close(&serving, true);
                fleet.cells[at].keeps.set(true);
                let restarted = fleet.restart_by(live, slots, (at, true, false), member)?;
                assert!(matches!(restarted, Restarted::Held));
            } else {
                fleet.fail_volume(live, slots, at, Device::Stalled)?;
            }
            assert_eq!(entry(fleet), Some((fleet.round + backoff, true)));
            fleet.turn(live);
            if !reads {
                let mut store = fleet.faults.store.borrow_mut();
                store.arm(member as u32, Arm::Unavailable);
            }
            fleet.fail_volume(live, slots, at, Device::Stalled)?;
            let (round, since) = (fleet.round, fleet.round - fleet.host_start);
            let held: Vec<u64> = (fleet.cells[at].held.iter())
                .map(|(_, held)| held.since)
                .collect();
            let expected = match reads {
                true => (vec![since], Some((round + backoff, true)), 1),
                false => (vec![], Some((round, true)), 1),
            };
            seen = Some(((held, entry(fleet), fleet.log.rerun_dropped), expected));
            fleet.unstall(at);
            fleet.run_hosts(live, slots)
        });
        let (seen, expected) = seen.expect("the second fault");
        assert_eq!(seen, expected, "kept {kept}, reads {reads}");
    }
}

/// A held process runs no period of a wait ahead of its queued incarnation ([`Fleet::awaits_rerun`]), as the rerun
/// arm's field states ([`Fleet::held_rerun_rounds`]). s0's volume stalls: H0's restart holds with its next incarnation
/// queued, and H3, the standby, takes s0 over and holds over the same device as the cell's holder. A version that
/// names H0 standby again is committed and H0's host reads it. Inside H0's backoff neither an idle view period of H0's
/// wait nor a witness for that version runs a period: the record, the takeover rows, the cell's view periods and the
/// starts of H0's process stand, with its hold and its entry. The one start behind H0's held end is its queued
/// incarnation's, eight rounds or more behind that end. A period ahead of it would take that start, and with a
/// witness would take the shard over from the holder.
#[test]
fn a_held_process_runs_no_period_of_a_wait_ahead_of_its_queued_incarnation() {
    use super::supervised::Supervised;
    use super::volumes::Device;
    use crate::failover::detect::host::Revalidated;
    let (at, former, successor) = (0, 0, 3);
    let report = driven_under_the_arm(|fleet, live, slots| {
        let witness = |fleet: &Fleet<'_>| {
            let record = fleet.record_now(at);
            let witness = Revalidated {
                shard: record.shard,
                target: crate::failover::retire::Target::of(&record),
                until_us: u64::MAX,
            };
            (record.active, witness, 0)
        };
        fleet.fail_volume(live, slots, at, Device::Stalled)?;
        fleet.take_over(live, slots, successor, witness(fleet))?;
        let named = ShardRecord {
            standby: Some(Host::new(H0).unwrap()),
            ..fleet.record_now(at)
        };
        commit_shard(fleet, &named);
        fleet.read_record(former, at);
        let stands = |fleet: &Fleet<'_>| {
            let cell = &fleet.cells[at];
            let starts = (cell.supervised.borrow().iter())
                .filter(|entry| matches!(entry, Supervised::Start { host, .. } if host.get() == H0))
                .count();
            let holds: Vec<usize> = cell.held.iter().map(|(of, _)| *of).collect();
            let entry = fleet.refused.get(&(at, former)).copied();
            let periods = (fleet.log.takeovers.len(), cell.waits.len(), starts);
            (fleet.record_now(at), periods, holds, entry)
        };
        let before = stands(fleet);
        assert_eq!(fleet.cells[at].holder, successor);
        assert_eq!(
            (&before.2, before.3.is_some()),
            (&vec![former, successor], true)
        );
        fleet.standby_waits();
        assert_eq!(stands(fleet), before, "an idle view period");
        fleet.take_over(live, slots, former, witness(fleet))?;
        assert_eq!(stands(fleet), before, "a period with a witness");
        fleet.unstall(at);
        fleet.run_hosts(live, slots)
    });
    let behind = starts_behind_a_hold(&report.shards[at]);
    let own: Vec<_> = behind.iter().filter(|(host, ..)| *host == H0).collect();
    assert!(
        matches!(own[..], [&(_, held, next)] if next >= held + HELD_RERUN_ROUNDS),
        "{behind:?}"
    );
}

/// The lost-alone script in which H0's fresh activation of s3 holds at a kept command and H0 crashes once its report
/// carries the hold, returning two rounds later with no rerun of the held activation.
fn fresh_hold_then_crash() -> Vec<Episode> {
    let mut script = Scenario::LostAlone.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: Vec::new(),
        action: Action::KeepCommand(hosts::FAULTED),
        heal: None,
    });
    script.push(Episode {
        trigger: Trigger::When(|fleet| {
            s3_activation_held_as(fleet, crate::failover::report::RecoveryKind::Fresh)
        }),
        scope: vec![1],
        action: Action::Crash,
        heal: Some(2),
    });
    script
}

/// A held fresh activation whose host crashes stays due. s3's volume is lost alone, H1's fresh activation over the
/// replacement holds at a kept command. H1 reports its recovery slot as held, then crashes. The crash ends the hold
/// with the replacement never attached, so H0's return runs the activation's retry in place of a restart of s3: its
/// role read finds the restart role at `E = 1`, bumps to `E = 2` and serves the shard cold, once, and the lone loss
/// earns its credit. The zone log records no restart of s3, since H0 held no tenure of it when it stopped.
#[test]
fn a_held_fresh_activation_whose_host_crashes_retries_on_the_host_s_return_and_serves_cold() {
    let report = scripted(&Config::lost_alone(1), fresh_hold_then_crash());
    assert_eq!(replacement_held(&report, H1, 4), []);
    let slots = &report.hosts.held_slots;
    assert_eq!(held_slots(&report, (H1, 4)), [slot_held()], "{slots:?}");
    let shard = hosts::FAULTED as u32 + 1;
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 2));
    let s3 = &report.shards[hosts::FAULTED];
    let served = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((served.host, served.sweep), (last.owner, Some((0, 0))));
    let restarted = (report.zones.restarts.iter()).any(|&(of, ..)| of == shard);
    assert!(!restarted, "{:?}", report.zones.restarts);
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// Whether H1 has rebooted, holds a fresh activation of s3, and reports its recovery slot as held for that boot.
fn s3_fresh_held_by_the_returned_h1(fleet: &Fleet<'_>) -> bool {
    fleet.log.host_losses > 0
        && fleet.hosts[1].up == hosts::Up::Running
        && s3_activation_held_as(fleet, crate::failover::report::RecoveryKind::Restart)
}

/// A hold after the crash of a held fresh activation's host carries the kind of the sequence its own incarnation
/// ran. On the script of [`fresh_hold_then_crash`] the replacement's device keeps one more command while H0 is down,
/// so the retry H0's return runs holds again. That retry read the restart role at `E = 1` and ran the restart
/// sequence, so its hold reports recovery kind `Restart` where the first hold reported `Fresh`; it is still the
/// activation's hold. H0 reports its recovery slot as held, then the held process's rerun retries the activation, which bumps
/// to `E = 3` and serves s3 cold, once.
#[test]
fn a_held_fresh_activation_that_holds_again_after_its_host_s_return_reruns_as_the_activation() {
    let mut script = fresh_hold_then_crash();
    script.push(Episode {
        trigger: Trigger::When(|fleet| fleet.hosts[1].up == hosts::Up::Down),
        scope: Vec::new(),
        action: Action::KeepCommand(hosts::FAULTED),
        heal: None,
    });
    script.push(Episode {
        trigger: Trigger::When(s3_fresh_held_by_the_returned_h1),
        scope: Vec::new(),
        action: Action::Rerun(hosts::FAULTED),
        heal: None,
    });
    let report = scripted(&Config::lost_alone(1), script);
    assert_eq!(replacement_held(&report, H1, 4), []);
    let slots: Vec<&hosts::HeldSlot> = (report.hosts.held_slots.iter())
        .filter(|slot| (slot.host, slot.shard) == (H1, 4))
        .collect();
    let [first, second] = slots[..] else {
        panic!("one report for each of H1's two holds of s3: {slots:?}")
    };
    let fired = &report.hosts.fired;
    let crashed = fired[fired.len() - 3].expect("the crash fired");
    let rerun = fired[fired.len() - 1].expect("the rerun fired");
    assert!(
        first.round < crashed && crashed < second.since && second.round < rerun,
        "{slots:?} around the crash at {crashed} and the rerun at {rerun}"
    );
    for slot in slots {
        assert_eq!((slot.gauge, slot.alone), slot_held(), "{slot:?}");
    }
    let shard = hosts::FAULTED as u32 + 1;
    assert_eq!(report.volumes.cold, [shard]);
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 3));
    let s3 = &report.shards[hosts::FAULTED];
    let served = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((served.host, served.sweep), (last.owner, Some((0, 0))));
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// A retry's hold that ends at its host's crash keeps the activation due, as a first activation's hold does. The
/// script is the one of `a_fresh_activation_whose_confirm_reply_is_unknown_after_its_bump_runs_again_and_serves_cold`,
/// whose activation ends `Rerun(Unactivated)` after its bump, and the replacement's device then keeps one command of
/// the retry's fencer. The retry read the restart role at `E = 1`, so it bumps to `E = 2` and holds with kind
/// `Restart`. H0 reports its recovery slot as held, then crashes. The replacement remains detached, so H0's return two
/// rounds later runs the activation's retry in place of a restart of s3: it bumps to `E = 3` and serves the shard
/// cold, once, and the zone log records no restart of s3.
#[test]
fn a_held_retry_whose_host_crashes_retries_again_on_the_host_s_return_and_serves_cold() {
    let mut script = Scenario::LostAlone.episodes(false);
    // H1's fresh activation of s3 commits its bump before Confirm times out.
    let writes = [Arm::Pass, Arm::Pass, Arm::Timeout { commit: false }];
    script.extend(writes.map(|arm| Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: vec![1],
        action: Action::StoreWrite(arm),
        heal: None,
    }));
    script.push(Episode {
        trigger: Trigger::When(|fleet| fleet.cells[hosts::FAULTED].fresh_unread.is_some()),
        scope: Vec::new(),
        action: Action::KeepCommand(hosts::FAULTED),
        heal: None,
    });
    script.push(Episode {
        trigger: Trigger::When(|fleet| {
            s3_activation_held_as(fleet, crate::failover::report::RecoveryKind::Restart)
        }),
        scope: vec![1],
        action: Action::Crash,
        heal: Some(2),
    });
    let report = scripted(&Config::lost_alone(1), script);
    assert_eq!(replacement_held(&report, H1, 4), []);
    let slots = &report.hosts.held_slots;
    assert_eq!(held_slots(&report, (H1, 4)), [slot_held()], "{slots:?}");
    let shard = hosts::FAULTED as u32 + 1;
    let restarted = (report.zones.restarts.iter()).any(|&(of, ..)| of == shard);
    assert!(!restarted, "{:?}", report.zones.restarts);
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 3));
    let s3 = &report.shards[hosts::FAULTED];
    let served = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((served.host, served.sweep), (last.owner, Some((0, 0))));
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// A retry that holds at a refusal seals the refusal under the kind of the sequence that refused. The script is the
/// one of `a_fresh_activation_whose_confirm_reply_is_unknown_after_its_bump_runs_again_and_serves_cold` with one more
/// arm: the retry's own bump, H0's next write, times out uncommitted with its outcome unknown. The retry read the
/// restart role at `E = 1`, and a restart whose bump's reply is unknown refuses with a recovery hint, so
/// `host::recover` ends `Exit::Held`. H0's report seals the held restart's part: kind `Restart`, refused at the bump,
/// next step `Hold`, store class `Unknown`, with its recovery slot held. No refusal of the fresh sequence reads next
/// step `Hold`, so a `Fresh` label on this part is one the report's mapping never builds. Once H0's report carries the
/// hold, the held process's rerun retries the activation, which bumps to `E = 2` and serves s3 cold, once.
#[test]
fn a_retry_whose_restart_bump_is_unknown_holds_as_a_restart_and_its_rerun_serves_cold() {
    use crate::failover::report::{
        RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome, StoreClass,
    };
    let mut script = Scenario::LostAlone.episodes(false);
    // The activation's writes are H0's next three, the enrollment, the bump and the Confirm, and the retry's bump is
    // the fourth.
    let writes = [
        Arm::Pass,
        Arm::Pass,
        Arm::Timeout { commit: false },
        Arm::Timeout { commit: false },
    ];
    script.extend(writes.map(|arm| Episode {
        trigger: Trigger::When(|fleet| fleet.fresh_due().is_some()),
        scope: vec![1],
        action: Action::StoreWrite(arm),
        heal: None,
    }));
    script.push(Episode {
        trigger: Trigger::When(s3_fresh_held_by_h1),
        scope: Vec::new(),
        action: Action::Rerun(hosts::FAULTED),
        heal: None,
    });
    script.push(loop_crash_at_h1_s_hold());
    let report = scripted(&Config::lost_alone(1), script);
    assert_eq!(report.recon.restarts, 1);
    let held = replacement_held(&report, H1, 4);
    let [(_, recovery, slot)] = held[..] else {
        panic!("one start of H1's held entry for s3: {held:?}")
    };
    assert_eq!(
        recovery,
        (
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Bump),
            Some(RecoveryNext::Hold),
            Some(StoreClass::Unknown),
        )
    );
    assert_eq!(
        slot,
        Some(Gauge::known(1, 1)),
        "the held retry holds the recovery slot"
    );
    let shard = hosts::FAULTED as u32 + 1;
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H1, 2));
    let s3 = &report.shards[hosts::FAULTED];
    let served = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((served.host, served.sweep), (last.owner, Some((0, 0))));
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// H1 crashes when `trigger` holds. If `heal` is `Some(n)`, H1 returns after `n` rounds; if `heal` is `None`, H1
/// stays down.
fn lost_alone_then_h1_crashes(trigger: fn(&Fleet<'_>) -> bool, heal: Option<u64>) -> Vec<Episode> {
    lost_alone_then_crashes(1, trigger, heal)
}

fn lost_alone_then_h0_crashes(trigger: fn(&Fleet<'_>) -> bool, heal: Option<u64>) -> Vec<Episode> {
    lost_alone_then_crashes(0, trigger, heal)
}

fn lost_alone_then_crashes(
    member: usize,
    trigger: fn(&Fleet<'_>) -> bool,
    heal: Option<u64>,
) -> Vec<Episode> {
    let mut script = Scenario::LostAlone.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(trigger),
        scope: vec![member],
        action: Action::Crash,
        heal,
    });
    script
}

/// Whether the tenure a fresh activation acquired rises: the activation ran, and its bring-up has yet to end.
fn a_fresh_tenure_rises(fleet: &Fleet<'_>) -> bool {
    let fresh = |rise: &super::owners::Rise| matches!(rise.then, super::owners::Then::Fresh { .. });
    fleet.rises.iter().any(fresh)
}

/// Whether the cold start of a replacement was counted: its first tenure's session was active.
fn a_cold_start_served(fleet: &Fleet<'_>) -> bool {
    !fleet.volumes.cold.is_empty()
}

/// [`a_cold_start_served`], with a standby named in the record of s3's replacement.
fn a_cold_start_served_under_a_standby(fleet: &Fleet<'_>) -> bool {
    a_cold_start_served(fleet) && fleet.record_now(hosts::FAULTED).standby.is_some()
}

/// A recovery's tenure, its host and its sweep: the objects it requested and those it received with exact bytes.
type SweptRecovery = (Tenure, u64, Option<(u32, u32)>);

/// The tenures of s3's recoveries on its replacement, generation 4, each with its host and its sweep.
fn recoveries_on_the_replacement(report: &Report) -> Vec<SweptRecovery> {
    let recoveries = report.shards[hosts::FAULTED].recoveries.iter();
    recoveries
        .filter(|recovered| recovered.tenure.g == 4)
        .map(|recovered| (recovered.tenure, recovered.host.get(), recovered.sweep))
        .collect()
}

/// The restarts of s3 by a returning host in the zone log.
fn returning_restarts_of_s3(report: &Report) -> Vec<(u32, u64, Tenure, u32)> {
    let shard = hosts::FAULTED as u32 + 1;
    let restarts = report.zones.restarts.iter().copied();
    restarts.filter(|&(of, ..)| of == shard).collect()
}

/// A restart over a replacement whose record names no checkpoint attaches cold, as its tenure carries no warm
/// source (`WarmSource::new`). s3's owners hold no capture policy ([`scripted_plain`]), so no tenure names a
/// checkpoint on the replacement. s3's volume is lost alone and H0's fresh activation serves the replacement cold at
/// `E = 1`. H0 then crashes and returns: it held a tenure of s3 when it stopped, so its return restarts s3. The
/// restart reads the restart role, bumps to `E = 2`, rewrites the roots and serves an empty index: its sweep counts
/// no retained object, the zone log holds the restart, the cold start is counted once, by the fresh activation's
/// tenure, and the lone loss earns its credit.
#[test]
fn a_restart_over_a_replacement_with_no_named_checkpoint_attaches_cold_and_earns_credit() {
    let script = lost_alone_then_h1_crashes(a_cold_start_served, Some(2));
    let report = scripted_plain(&Config::lost_alone(1), script, hosts::FAULTED);
    let shard = hosts::FAULTED as u32 + 1;
    assert_eq!(report.duties.plain, [shard]);
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!(
        (last.owner.get(), last.attempts, last.checkpoint),
        (H1, 2, None)
    );
    let (fresh, restart) = (Tenure { g: 4, a: 2 }, Tenure { g: 4, a: 4 });
    assert_eq!(
        recoveries_on_the_replacement(&report),
        [(fresh, H1, Some((0, 0))), (restart, H1, Some((0, 0)))]
    );
    assert_eq!(returning_restarts_of_s3(&report), [(shard, H1, restart, 1)]);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// With [`scripted_plain`], the replacement record's `checkpoint` remains `None`, so the takeover attaches cold.
/// Only s3 loses its volume. H1 serves the replacement cold, and the reconciler names H0 the replacement's standby.
/// When H1 fails permanently, H0 takes over s3 at `E = 2` cold.
#[test]
fn a_takeover_over_a_replacement_with_no_named_checkpoint_attaches_cold_and_earns_credit() {
    let script = lost_alone_then_h1_crashes(a_cold_start_served_under_a_standby, None);
    let report = scripted_plain(&Config::lost_alone(1), script, hosts::FAULTED);
    let shard = hosts::FAULTED as u32 + 1;
    assert_eq!(report.volumes.cold, [shard]);
    let retry = "H0, the replacement's named standby, retries its takeover refused Unfenced at the role read that finds the fence's mark of H1, and takes s3 at E = 2";
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!(
        (last.owner.get(), last.attempts, last.checkpoint),
        (H0, 2, None),
        "{retry}"
    );
    let (fresh, taken) = (Tenure { g: 4, a: 2 }, Tenure { g: 4, a: 4 });
    assert_eq!(
        recoveries_on_the_replacement(&report),
        [(fresh, H1, Some((0, 0))), (taken, H0, Some((0, 0)))],
        "{retry}"
    );
    assert_eq!(returning_restarts_of_s3(&report), []);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

#[test]
fn a_lone_loss_whose_spare_s_host_is_lost_in_the_fence_wait_flips_its_next_attempt_on_a_live_host()
{
    use crate::failover::loss::Phase;
    use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
    let script = lost_alone_then_h1_crashes(|fleet| fleet.fencing(), None);
    let crash = script.len() - 1;
    let report = scripted(&Config::lost_alone(1), script);
    let fired = report.hosts.fired[crash].expect("H1's crash fired");
    let shard = hosts::FAULTED as u32 + 1;
    let history = &report.evidence.histories[hosts::FAULTED].1;
    let on_h1 = |record: &&ShardRecord| record.spare.is_some_and(|(_, host)| host.get() == H1);
    let abandoned = history.iter().find(on_h1).and_then(|record| record.spare);
    let (abandoned, _) = abandoned.expect("the spare named on H1");
    let last = *history.last().unwrap();
    assert_eq!(last.generation.get(), 4);
    assert_ne!(last.active, abandoned);
    assert_ne!(
        last.owner.get(),
        H1,
        "the flip names a spare on a live host"
    );
    let receipt = report.evidence.receipts[hosts::FAULTED]
        .as_ref()
        .expect("the receipt");
    assert_eq!(
        (receipt.attempt, receipt.phase),
        (2, Phase::Created(last.active))
    );
    let volumes = &report.volumes;
    assert_eq!((volumes.flipped, &volumes.cold), (1, &vec![shard]));
    let served = recoveries_on_the_replacement(&report);
    let [(tenure, host, Some(_))] = served[..] else {
        panic!("one recovery serves the replacement: {served:?}");
    };
    assert_eq!((tenure.g, host), (4, last.owner.get()));
    use crate::failover::zone_loop::plan::Step;
    let rows = (report.recon.outcomes.iter())
        .filter(|row| row.round >= fired && row.step.shard().get() == shard)
        .filter(|row| matches!(row.step, Step::Replace { .. }));
    let mut replaced: Vec<StepVerdict> = Vec::new();
    for row in rows {
        if replaced.last() != Some(&row.verdict) || row.verdict == StepVerdict::Advance {
            replaced.push(row.verdict);
        }
    }
    let waits = StepVerdict::Wait(Reason::Attacher);
    let settling = StepVerdict::Wait(Reason::Settling);
    let advance = StepVerdict::Advance;
    assert_eq!(
        replaced,
        [
            waits, advance, advance, advance, advance, advance, settling, advance
        ],
        "the spare's host reads unknown, then lost: the abandon, the create, the attach record and request, the \
         naming, the next attempt's fence and its flip"
    );
    assert_eq!(
        report.verdicts.settles,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// A crash that drops the rising tenure of a fresh activation leaves the replacement's cold start to the return's
/// restart. s3's volume is lost alone, and H0 crashes in the round its fresh activation acquired `(g 4, a 2)`,
/// before the bring-up formatted the blank volume. H0 held that tenure when it stopped, so its return restarts s3:
/// the restart reads the restart role at `E = 1`, bumps to `E = 2`, carries no warm source, formats the volume in
/// its bring-up and serves an empty index. s3's owners hold no capture policy ([`scripted_plain`]), so the record
/// names no checkpoint when the run ends. That tenure is the first that serves the replacement, so it counts the
/// cold start, once. The crash dropped the fresh activation's tenure before its client session opened, so that
/// tenure owes no sweep: the retained-set check counts the boot tenure and the restart's, which both swept, every
/// verdict passes and the lone loss earns its credit. Control: the report with the dropped tenure counted again
/// reads the retained-set check, and so the credit, `Unrun`.
#[test]
fn a_crash_that_drops_a_fresh_activation_s_rising_tenure_leaves_its_cold_start_to_the_restart() {
    let script = lost_alone_then_h1_crashes(a_fresh_tenure_rises, Some(2));
    let report = scripted_plain(&Config::lost_alone(1), script, hosts::FAULTED);
    let shard = hosts::FAULTED as u32 + 1;
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!(
        (last.owner.get(), last.attempts, last.checkpoint),
        (H1, 2, None)
    );
    let (dropped, restart) = (Tenure { g: 4, a: 2 }, Tenure { g: 4, a: 4 });
    let activated: Vec<(Tenure, u64)> = (report.activated_at(hosts::FAULTED).iter())
        .filter(|(tenure, _)| tenure.g == 4)
        .map(|&(tenure, host)| (tenure, host.get()))
        .collect();
    assert_eq!(activated, [(dropped, H1), (restart, H1)]);
    assert_eq!(
        recoveries_on_the_replacement(&report),
        [(restart, H1, Some((0, 0)))]
    );
    assert_eq!(returning_restarts_of_s3(&report), [(shard, H1, restart, 1)]);
    assert_eq!(
        hosts::expected(&report),
        Verdict::Pass,
        "{}",
        report.summary()
    );
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(verdict, &Verdict::Pass, "{name}");
    }
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let s3 = &report.shards[hosts::FAULTED];
    let entries = &report.evidence.activations;
    let ends = entries.iter().filter(|(of, ..)| *of == s3.placement.shard);
    let ends: Vec<BringUp> = ends.map(|(.., ended)| *ended).collect();
    assert_eq!(ends, [BringUp::Served, BringUp::Crashed, BringUp::Served]);
    let at = entries
        .iter()
        .position(|(.., ended)| *ended == BringUp::Crashed);
    let at = at.expect("the dropped tenure's activation");
    let unswept = Verdict::Unrun(oracles::UNSWEPT);
    let mut counted = report.clone();
    counted.evidence.activations[at].3 = BringUp::Opened;
    counted.verdicts = counted.judged();
    assert_eq!(counted.verdicts.retained, unswept);
    assert_eq!(counted.credit(), unswept);
}

/// The controls of the zone rule over a replaced shard. The report of the restart over a replacement
/// ([`a_restart_over_a_replacement_with_no_named_checkpoint_attaches_cold_and_earns_credit`]) passes the scenario's
/// outcome with the returning restart's empty sweep, and two altered copies fail `COLD_RETURN` by the zone
/// outcomes (`hosts::zone_outcome`): the restart's sweep one object short; and the record version its bump
/// committed naming a checkpoint, so that the tenure owed a retained set and served none. The history without
/// that version shows no bump of the tenure and fails `NO_BUMP`, and the report with the shard's history row in
/// another place passes as the run does. The copy whose bump names a checkpoint fails the
/// checkpoint rule in the host checks, which stand ahead of the zone outcomes: its shard's duties hold no capture
/// policy.
#[test]
fn control_a_returning_restart_over_a_replacement_fails_the_zone_rule_when_it_owes_an_object() {
    let script = lost_alone_then_h1_crashes(a_cold_start_served, Some(2));
    let legal = scripted_plain(&Config::lost_alone(1), script, hosts::FAULTED);
    assert_eq!(hosts::expected(&legal), Verdict::Pass);
    let shard = hosts::FAULTED as u32 + 1;
    let restart = Tenure { g: 4, a: 4 };
    assert_eq!(returning_restarts_of_s3(&legal), [(shard, H1, restart, 1)]);
    let judged = |edit: fn(&mut Report)| {
        let mut report = legal.clone();
        edit(&mut report);
        (
            hosts::zone_outcome(&report),
            hosts::expected(&report).rule(),
        )
    };
    let rule = "a returning owner did not serve its retained set warm";
    let cold = |swept: &str| {
        let failed = Verdict::Fail(rule, format!("shard 4 swept {swept}"));
        (Some(failed), Some(rule))
    };
    let short = |report: &mut Report| {
        let recoveries = &mut report.shards[hosts::FAULTED].recoveries;
        recoveries.last_mut().unwrap().sweep = Some((1, 0));
    };
    assert_eq!(judged(short), cold("Some((1, 0))"));
    fn bumped(version: &ShardRecord) -> bool {
        version.generation.get() == 4 && version.attempts == 2
    }
    let named = |report: &mut Report| {
        let histories = &mut report.evidence.histories;
        let checkpoint = histories[0].1[0].checkpoint;
        assert!(checkpoint.is_some(), "a seeded record names its checkpoint");
        let versions = &mut histories[hosts::FAULTED].1;
        let bump = versions
            .iter()
            .position(bumped)
            .expect("the restart's bump");
        for version in &mut versions[bump - 1..=bump] {
            version.checkpoint = checkpoint;
        }
    };
    let (zone, _) = cold("Some((0, 0))");
    assert_eq!(judged(named), (zone, Some(hosts::CHECKPOINT)));
    let unbumped = |report: &mut Report| {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        versions.retain(|version| !bumped(version));
    };
    let no_bump = "a returning owner restarted without an attempt bump";
    assert_eq!(hosts::NO_BUMP, no_bump);
    let failed = Verdict::Fail(no_bump, format!("shard {shard} host {H1}"));
    assert_eq!(judged(unbumped), (Some(failed), Some(no_bump)));
    // The bump is read from the history row that names the shard: with that row in another place the copy passes
    // as the run does. The bump names no checkpoint, so no capture row is read.
    let moved: fn(&mut Report) = |report| report.evidence.histories.swap(0, hosts::FAULTED);
    assert_eq!(judged(moved), (None, None));
}

/// Whether the record of s3's replacement names a checkpoint: its first tenure's duties published one.
fn the_replacement_names_a_checkpoint(fleet: &Fleet<'_>) -> bool {
    let record = fleet.record_now(hosts::FAULTED);
    record.generation.get() == 4 && record.checkpoint.is_some()
}

/// [`the_replacement_names_a_checkpoint`], with a standby named in the record of s3's replacement.
fn the_replacement_names_a_checkpoint_under_a_standby(fleet: &Fleet<'_>) -> bool {
    the_replacement_names_a_checkpoint(fleet) && fleet.record_now(hosts::FAULTED).standby.is_some()
}

/// [`scripted`], with the checkpoint that the warm source of cell `at`'s serving tenure named when the host loop
/// ended: `None` for a tenure that attached cold, and for a cell with no tenure then.
fn scripted_restoring(
    config: &Config,
    script: Vec<Episode>,
    at: usize,
) -> (Report, Option<crate::failover::records::NamedCheckpoint>) {
    scripted_restoring_with(config, script, at, None)
}

/// When `fails` is `Some(tenure)` and `tenure` steps unfenced at cell `at`, [`Fleet::fail_metadata_write`] injects
/// `-EIO` before one pending write executes if its starting unit lies in a checkpoint slot or delta block.
fn scripted_restoring_with(
    config: &Config,
    script: Vec<Episode>,
    at: usize,
    fails: Option<Tenure>,
) -> (Report, Option<crate::failover::records::NamedCheckpoint>) {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.metadata_fails = fails.map(|tenure| (at, tenure));
    let _guards = super::guards(config);
    let mut restored = None;
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        restored = live[at].as_ref().and_then(|serving| serving.restores);
        Ok(())
    });
    (played.expect("a run inside the limits"), restored)
}

/// The checkpoints the versions of s3's record name on its replacement, generation 4, with each version's attempt
/// counter, less the repeats of a version that names the checkpoint of the version before it.
fn checkpoints_on_the_replacement(report: &Report) -> Vec<(u32, Option<(Tenure, u32)>)> {
    let (_, versions) = &report.evidence.histories[hosts::FAULTED];
    let mut named: Vec<(u32, Option<(Tenure, u32)>)> = (versions.iter())
        .filter(|version| version.generation.get() == 4)
        .map(|version| {
            let checkpoint = version.checkpoint;
            let of = checkpoint.map(|named| (tenure_of(named.session), named.capture));
            (version.attempts, of)
        })
        .collect();
    named.dedup();
    named
}

/// A replacement's first tenure publishes a checkpoint, and a restart over the replacement loads it warm. s3's
/// volume is lost alone and H0's fresh activation serves the replacement cold at `E = 1`. Its duties hold a capture
/// policy, and the open of a cold tenure makes its first pass due (`Duties::settle`), so the record, which named no
/// checkpoint at the flip, names capture 1 of that tenure. H0 then crashes and returns. Its restart reads the
/// restart role, bumps to `E = 2` over
/// the record that names the checkpoint, carries a warm source of it and loads with no device write. The
/// checkpoint holds no entry, since the tenure cached nothing before its pass walked, so the restart's sweep counts
/// no retained object; the cold start is counted once, and every named verdict passes.
///
/// The zone rule reads a returning owner as owing a nonempty retained set where the checkpoint its bump's version
/// names holds an entry (`hosts::owes_a_retained_set`). This one holds none, so the empty sweep is the tenure's
/// whole retained set: the scenario's outcome passes and the run earns the lone loss's credit.
///
/// Controls, on copies of the report, each failing `COLD_RETURN`: the checkpoint's recorded capture holding one
/// entry, and the history with no recorded capture of the checkpoint or with one that landed in the turn of its
/// Publish, each judged by the zone outcomes (`hosts::zone_outcome`), since the checkpoint rule refuses those
/// copies ahead of them. So does a copy with the shard's capture row at another shard's number. A copy
/// with no history row of the returning shard holds no bump of the restart's tenure and fails `NO_BUMP`, whether
/// its sweep counts no object or three served ones; a copy whose history rows stand in another order, the capture
/// rows left in place, passes as the run does.
#[test]
fn a_restart_over_a_replacement_whose_tenure_published_loads_that_checkpoint_warm() {
    let script = lost_alone_then_h1_crashes(the_replacement_names_a_checkpoint, Some(2));
    let (report, restored) = scripted_restoring(&Config::lost_alone(1), script, hosts::FAULTED);
    let shard = hosts::FAULTED as u32 + 1;
    assert_eq!(report.duties.plain, [0u32; 0]);
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.cold, &volumes.fresh_refused),
        (&vec![shard], &vec![])
    );
    let (fresh, restart) = (Tenure { g: 4, a: 2 }, Tenure { g: 4, a: 4 });
    assert_eq!(
        checkpoints_on_the_replacement(&report),
        [
            (0, None),
            (1, None),
            (1, Some((fresh, 1))),
            (2, Some((fresh, 1)))
        ]
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!(last.owner.get(), H1);
    assert_eq!(restored, last.checkpoint, "the restart's warm source");
    assert_eq!(
        recoveries_on_the_replacement(&report),
        [(fresh, H1, Some((0, 0))), (restart, H1, Some((0, 0)))]
    );
    assert_eq!(returning_restarts_of_s3(&report), [(shard, H1, restart, 1)]);
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(verdict, &Verdict::Pass, "{name}");
    }
    let captures = &report.evidence.captures[hosts::FAULTED];
    let published = last.checkpoint.expect("the published checkpoint");
    let recorded = captures.last().map(|&(named, entries, _)| (named, entries));
    assert_eq!(recorded, Some((published, 0)), "it holds no entry");
    assert_eq!(
        hosts::expected(&report),
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let judged = |edit: fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        hosts::expected(&report)
    };
    let rule = "a returning owner did not serve its retained set warm";
    assert_eq!(hosts::COLD_RETURN, rule);
    let owed = Verdict::Fail(rule, "shard 4 swept Some((0, 0))".into());
    let held = |report: &mut Report| {
        let captures = &mut report.evidence.captures[hosts::FAULTED];
        captures.last_mut().expect("the published capture").1 = 1;
    };
    assert_eq!(judged(held), owed, "a checkpoint that holds an entry");
    // The checkpoint rule refuses a named checkpoint of no recorded capture ahead of the zone outcomes. The copy
    // keeps the capture of no entry as the last row, under another capture number of the same session, so the
    // rule finds the entry count by the whole checkpoint the bump names and by no other row.
    let mut unrecorded = report.clone();
    let decoy = unrecorded.evidence.captures[hosts::FAULTED].last_mut();
    let (other, entries, _) = decoy.expect("the published capture");
    assert_eq!(*entries, 0);
    other.capture += 1;
    assert_eq!(
        hosts::zone_outcome(&unrecorded),
        Some(owed.clone()),
        "a checkpoint of no recorded capture"
    );
    assert_eq!(hosts::expected(&unrecorded).rule(), Some(hosts::CHECKPOINT));
    // The capture of no entry landed below the version that publishes it. With its landing at that version, as a
    // capture whose last unit landed in the turn of its Publish, the bump's version reads no capture of the
    // checkpoint it names and the tenure owes a nonempty set; the checkpoint rule refuses the copy first.
    let mut level = report.clone();
    let versions = &level.evidence.histories[hosts::FAULTED].1;
    let first = versions
        .iter()
        .position(|version| version.checkpoint == Some(published));
    let first = first.expect("the Publish of the checkpoint");
    let at = level.evidence.shard_versions[hosts::FAULTED].1[first];
    let row = level.evidence.captures[hosts::FAULTED].last_mut();
    let (.., landed) = row.expect("the published capture");
    assert!(landed.is_some_and(|landed| landed < at), "{landed:?}");
    *landed = Some(at);
    assert_eq!(
        hosts::zone_outcome(&level),
        Some(owed.clone()),
        "a capture that landed in the turn of its Publish"
    );
    assert_eq!(hosts::expected(&level).rule(), Some(hosts::CHECKPOINT));
    // The zone rule reads the returning shard's history from the row that names the shard: a report with no such
    // row holds no bump of the restart's tenure, and one that holds the row in another place, with the capture
    // rows where the run left them, is judged as the run is.
    let mut short = report.clone();
    short.evidence.histories.truncate(hosts::FAULTED);
    let no_bump = "a returning owner restarted without an attempt bump";
    assert_eq!(hosts::NO_BUMP, no_bump);
    let unbumped = Verdict::Fail(no_bump, format!("shard {shard} host {H1}"));
    assert_eq!(
        hosts::zone_outcome(&short),
        Some(unbumped.clone()),
        "no history row of the returning shard"
    );
    // The same report with the restart's sweep counting three objects, each served: the history holds no bump of
    // the tenure, and no sweep stands in for one.
    let recoveries = &mut short.shards[hosts::FAULTED].recoveries;
    recoveries.last_mut().expect("the restart").sweep = Some((3, 3));
    assert_eq!(
        hosts::zone_outcome(&short),
        Some(unbumped),
        "no history row of the returning shard, and a whole sweep"
    );
    let mut moved = report.clone();
    moved.evidence.histories.swap(0, hosts::FAULTED);
    assert_eq!(
        hosts::zone_outcome(&moved),
        None,
        "the returning shard's history row in another place"
    );
    assert_eq!(hosts::expected(&moved), Verdict::Pass);
    // The rules take a shard's capture row by the shard's number: the report holds one row a cell in the cells'
    // order, beside history rows in that order. With the returning shard's capture row at another shard's number
    // its bump names a checkpoint of no recorded capture.
    let rows = report.evidence.histories.iter();
    let numbered: Vec<usize> = rows.map(|(shard, _)| shard.get() as usize).collect();
    assert_eq!(numbered, (1..=report.shards.len()).collect::<Vec<_>>());
    assert_eq!(report.evidence.captures.len(), report.shards.len());
    let mut misplaced = report.clone();
    misplaced.evidence.captures.swap(0, hosts::FAULTED);
    assert_eq!(
        hosts::zone_outcome(&misplaced),
        Some(owed),
        "the returning shard's capture row at another shard's number"
    );
    // `zone_outcome` returns `UNROWED` for a restart shard number outside `1..=report.shards.len() as u32`.
    for stray in [0, report.shards.len() as u32 + 1] {
        let mut unplaced = report.clone();
        unplaced.zones.restarts[0].0 = stray;
        let at = format!("a zone restart of shard {stray} host {H1}");
        let unrowed = Verdict::Fail(hosts::UNROWED, at);
        assert_eq!(hosts::zone_outcome(&unplaced), Some(unrowed));
    }
}

/// The zone rule reads a returning restart by the rows that name its shard and by the bump of its own generation.
/// The run is the warm restart over a replacement whose first tenure published a checkpoint of no entry, which
/// passes the zone outcomes. A copy with the shard rows of the returning shard and of shard 1 exchanged passes
/// them as the run does: the restart's recovery is read from the row that names shard 4, in whatever place it
/// stands. A copy whose first version, of the lost volume's generation, carries the restart's attempt passes
/// them too: that version names the seeded checkpoint, which holds entries, and the bump is the version of the
/// tenure's generation at that attempt, which names the checkpoint of no entry. So does a copy whose flip's
/// version, of the tenure's generation at another attempt, names the seeded checkpoint. Two copies fail
/// `NO_BUMP` with the bump's version in the history: the shard with no recovery at all, and the restart's
/// recovery under another tenure.
#[test]
fn a_returning_restart_is_judged_by_the_rows_of_its_shard_and_the_bump_of_its_generation() {
    let script = lost_alone_then_h1_crashes(the_replacement_names_a_checkpoint, Some(2));
    let (report, _) = scripted_restoring(&Config::lost_alone(1), script, hosts::FAULTED);
    let shard = hosts::FAULTED as u32 + 1;
    let restart = Tenure { g: 4, a: 4 };
    assert_eq!(returning_restarts_of_s3(&report), [(shard, H1, restart, 1)]);
    assert_eq!(hosts::zone_outcome(&report), None);
    let mut exchanged = report.clone();
    exchanged.shards.swap(0, hosts::FAULTED);
    let recovered = |row: &ShardReport| row.recoveries.iter().any(|r| r.tenure == restart);
    assert!(recovered(&exchanged.shards[0]) && !recovered(&exchanged.shards[hosts::FAULTED]));
    assert_eq!(
        hosts::zone_outcome(&exchanged),
        None,
        "the returning shard's row in another place"
    );
    let mut earlier = report.clone();
    let seeded = &mut earlier.evidence.histories[hosts::FAULTED].1[0];
    assert_eq!(seeded.generation.get(), 3);
    seeded.attempts = (restart.a / 2) as u32;
    let named = seeded
        .checkpoint
        .expect("the lost volume's seeded checkpoint");
    let captures = report.evidence.captures[hosts::FAULTED].iter();
    let held = captures.into_iter().find(|(of, ..)| *of == named);
    assert!(held.is_some_and(|&(_, entries, _)| entries > 0), "{held:?}");
    assert_eq!(
        hosts::zone_outcome(&earlier),
        None,
        "a version of another generation at the restart's attempt"
    );
    let mut flipped = report.clone();
    let versions = flipped.evidence.histories[hosts::FAULTED].1.iter_mut();
    let flip = versions
        .into_iter()
        .find(|version| version.generation.get() == 4);
    let flip = flip.expect("the flip's version");
    assert_eq!((flip.attempts, flip.checkpoint), (0, None));
    flip.checkpoint = Some(named);
    assert_eq!(
        hosts::zone_outcome(&flipped),
        None,
        "a version of the restart's generation at another attempt"
    );
    // The restart's recovery is one of its own tenure. The bump's version stands in the history in both copies,
    // so the recovery alone decides.
    let no_bump = "a returning owner restarted without an attempt bump";
    assert_eq!(hosts::NO_BUMP, no_bump);
    let unbumped = Some(Verdict::Fail(no_bump, format!("shard {shard} host {H1}")));
    let mut unrecovered = report.clone();
    unrecovered.shards[hosts::FAULTED].recoveries.clear();
    assert_eq!(
        hosts::zone_outcome(&unrecovered),
        unbumped,
        "no recovery of the returning shard"
    );
    let mut other = report.clone();
    let recoveries = &mut other.shards[hosts::FAULTED].recoveries;
    recoveries.last_mut().expect("the restart").tenure.a += 2;
    assert_eq!(
        hosts::zone_outcome(&other),
        unbumped,
        "the restart's recovery under another tenure"
    );
}

#[test]
fn a_returning_restart_whose_bump_or_recovery_names_another_host_fails_the_zone_rule_with_no_bump()
{
    let script = lost_alone_then_h1_crashes(the_replacement_names_a_checkpoint, Some(2));
    let (report, _) = scripted_restoring(&Config::lost_alone(1), script, hosts::FAULTED);
    let shard = hosts::FAULTED as u32 + 1;
    let restart = Tenure { g: 4, a: 4 };
    assert_eq!(returning_restarts_of_s3(&report), [(shard, H1, restart, 1)]);
    assert_eq!(hosts::zone_outcome(&report), None);
    let mut elsewhere = report.clone();
    let versions = elsewhere.evidence.histories[hosts::FAULTED].1.iter_mut();
    let bump = versions.into_iter().find(|version| {
        (version.generation.get(), u64::from(version.attempts) * 2) == (restart.g, restart.a)
    });
    let bump = bump.expect("the restart's bump");
    assert_eq!(bump.owner.get(), H1);
    bump.owner = Host::new(H0).unwrap();
    let unbumped = Verdict::Fail(hosts::NO_BUMP, format!("shard {shard} host {H1}"));
    assert_eq!(hosts::zone_outcome(&elsewhere), Some(unbumped.clone()));
    let mut rehosted = report.clone();
    let recoveries = rehosted.shards[hosts::FAULTED].recoveries.iter_mut();
    let recovered = recoveries.rev().find(|r| r.tenure == restart);
    let recovered = recovered.expect("the restart's recovery");
    assert_eq!(recovered.host.get(), H1);
    recovered.host = Host::new(H0).unwrap();
    assert_eq!(hosts::zone_outcome(&rehosted), Some(unbumped));
}

/// The standby attaches warm using the checkpoint published during the replacement's first tenure. Only s3 loses
/// its volume. H1 serves the replacement cold and publishes capture 1, and the reconciler names H0 the
/// replacement's standby. When H1 fails permanently, H0 takes over s3 at `E = 2` and loads capture 1.
///
/// Every shard of this run serves with a standby one round before the tick on which the zone loop reads H0 lost
/// and ends its four leftover attaches, on a sample that finds every plan empty and no entry ended. The end of
/// those attaches is due there (`Fleet::end_due`), so the fixpoint count starts behind the loop's `End`, `Detach`
/// and `ReleaseAttach` of each, counts no write and no call over its ticks, and the run earns the lone loss's
/// credit.
#[test]
fn a_takeover_over_a_replacement_whose_tenure_published_loads_that_checkpoint_warm() {
    let script =
        lost_alone_then_h1_crashes(the_replacement_names_a_checkpoint_under_a_standby, None);
    let (report, restored) = scripted_restoring(&Config::lost_alone(1), script, hosts::FAULTED);
    let shard = hosts::FAULTED as u32 + 1;
    assert_eq!(report.volumes.cold, [shard]);
    let (fresh, taken) = (Tenure { g: 4, a: 2 }, Tenure { g: 4, a: 4 });
    let retry = "H0, the replacement's named standby, retries its takeover refused Unfenced at the role read that finds the fence's mark of H1, and takes s3 at E = 2";
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!((last.owner.get(), last.attempts), (H0, 2), "{retry}");
    assert_eq!(
        last.checkpoint
            .map(|named| (tenure_of(named.session), named.capture)),
        Some((fresh, 1))
    );
    assert_eq!(restored, last.checkpoint, "the takeover's warm source");
    assert_eq!(
        recoveries_on_the_replacement(&report),
        [(fresh, H1, Some((0, 0))), (taken, H0, Some((0, 0)))],
        "{retry}"
    );
    assert_eq!(returning_restarts_of_s3(&report), []);
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(verdict, &Verdict::Pass, "{name}");
    }
    assert_eq!(reclaims_of(&report, H1), [2, 2, 2]);
    let (settled, ended) = settled_and_first_end_of(&report, H1);
    assert!(ended < settled, "settled at {settled}, ended at {ended}");
    assert_eq!(report.recon.after_settle, Some((0, 0)));
    assert!(report.recon.fixpoint_ticks >= super::reconcile::FIXPOINT_TICKS);
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// The zone loop's `End`, `Detach` and `ReleaseAttach` steps of H0's attaches that the run logged, by count.
fn reclaims_of_h0(report: &Report) -> [usize; 3] {
    reclaims_of(report, H0)
}

fn reclaims_of(report: &Report, lost: u64) -> [usize; 3] {
    use super::reconcile::Reclaim;
    let reclaims = &report.recon.reclaims;
    [Reclaim::End, Reclaim::Detach, Reclaim::Release].map(|phase| {
        let of_lost = |(_, of, host): &&(u32, Reclaim, u64)| *of == phase && *host == lost;
        reclaims.iter().filter(of_lost).count()
    })
}

/// The round on which every shard first read settled, and the round of the tick whose actuation first ended an
/// attach of H0, both since the hosts started.
fn settled_and_first_end_of_h0(report: &Report) -> (u64, u64) {
    settled_and_first_end_of(report, H0)
}

fn settled_and_first_end_of(report: &Report, lost: u64) -> (u64, u64) {
    use crate::failover::zone_loop::plan::Step;
    let phase = report.recon.settle.expect("the settle phase");
    let settled = phase.started + phase.turns.expect("every shard settled");
    let mut outcomes = report.recon.outcomes.iter();
    let ended = outcomes.find(|stepped| {
        matches!(stepped.step, Step::End { host, .. } if host.get() == lost) && stepped.advanced()
    });
    (
        settled,
        ended.expect("an end of the lost host's attach").round,
    )
}

/// Control: a loop that works behind its fixpoint in that run fails LOOP-FIXPOINT. Under `Plant::SettledWrite` loop
/// 0's store rewrites zone 1's census on the first reconciler round inside the fixpoint count. The count starts
/// behind the loop's twelve reclaim steps of H0's attaches, so it holds the plant's write and none of theirs: the
/// rule fails at one write and no call.
#[test]
fn control_a_store_write_behind_the_reclaim_of_the_lost_host_s_attaches_fails_the_fixpoint_rule() {
    let script =
        lost_alone_then_h0_crashes(the_replacement_names_a_checkpoint_under_a_standby, None);
    let config = Config::lost_alone(1).hostile(Plant::SettledWrite, 0);
    let (report, _) = scripted_restoring(&config, script, hosts::FAULTED);
    assert!(report.planted, "the plant's write committed");
    assert_eq!(
        reclaims_of_h0(&report),
        [4, 4, 4],
        "the fence's End, Detach and mark of H0's attaches on its three owned shards, and the End, Detach and release of its standby attach on s3's replacement"
    );
    let (settled, ended) = settled_and_first_end_of_h0(&report);
    assert!(
        ended < settled,
        "the fence's End of H0's attaches at its standbys' nominations, ahead of the takeovers that wait for the mark: settled at {settled}, ended at {ended}"
    );
    let fixpoint = "a settled zone's loop made a store write or a mutating call";
    let failed = Verdict::Fail(fixpoint, "1 writes, 0 calls".into());
    assert_eq!(hosts::expected(&report), failed, "{}", report.summary());
    assert_eq!(report.credit(), failed);
}

/// The run of `config`'s fleet under `script`, a script that loses H0 for good, in which the zone double lists H0's
/// instance running with healthy checks from the first round on which H0 is down and every shard's record names
/// another owner and a standby other than H0. H0's reports stay silent, and silence beside a running instance
/// reads unknown and never lost (LOST-NEEDS-TWO-CLASSES in `failover::zone_loop::evidence`), so the loop plans no
/// end of H0's leftover attaches for the rest of the run. Up to that round the host loop stops a round at a time,
/// at a horizon of the round it stands in.
fn played_with_h0_listed_running(config: &Config, script: Vec<Episode>, lost: u64) -> Report {
    use crate::failover::zone_loop::evidence::InstanceState;
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        let h0 = fleet.hosts.iter().position(|host| host.host.get() == lost);
        let h0 = h0.expect("H0's member");
        let moved = |fleet: &Fleet<'_>| {
            (0..fleet.cells.len()).all(|at| {
                let record = fleet.record_now(at);
                record.owner.get() != lost && record.standby.is_some_and(|host| host.get() != lost)
            })
        };
        let horizon = fleet.horizon;
        while fleet.hosts[h0].up != hosts::Up::Down || !moved(fleet) {
            fleet.horizon = fleet.round - fleet.host_start;
            let stopped = fleet.run_hosts(live, slots);
            assert!(matches!(stopped, Err(Stopped::Stalled(_))), "{stopped:?}");
        }
        assert!(fleet.end_due(), "the end of H0's leftover attaches is due");
        fleet.list_instance(h0, InstanceState::Running);
        fleet.horizon = horizon;
        fleet.run_hosts(live, slots)
    });
    played.expect("a run inside the limits")
}

/// A loop that never ends a down host's attach still meets LOOP-FIXPOINT: the end that is due for the attach holds
/// the count's start for a bounded wait and no longer. In the takeover's run the zone double lists H0's instance
/// running from the round no shard's record names H0 and each names a standby
/// ([`played_with_h0_listed_running`]), so the loop never reads H0 lost and logs no `End`, `Detach` or
/// `ReleaseAttach` of its four leftover attaches. The fixpoint count starts behind that wait, and under
/// `Plant::SettledWrite` loop 0's store rewrites zone 1's census on the first reconciler round inside it: the rule
/// fails at one write and no call.
#[test]
fn a_store_write_behind_an_attach_of_a_down_host_that_the_loop_never_ends_fails_the_fixpoint_rule()
{
    let script =
        lost_alone_then_crashes(5, the_replacement_names_a_checkpoint_under_a_standby, None);
    let config = Config::lost_alone(1).hostile(Plant::SettledWrite, 0);
    let report = played_with_h0_listed_running(&config, script, H5);
    assert_eq!(
        reclaims_of(&report, H5),
        [0, 0, 0],
        "H5, the standby of s2 and s4, owns no shard: its loss brings no nomination and no fence, and the loop, which reads H5's listed instance running, never ends its leftover attaches"
    );
    let fixpoint = "a settled zone's loop made a store write or a mutating call";
    let failed = Verdict::Fail(fixpoint, "1 writes, 0 calls".into());
    assert_eq!(hosts::expected(&report), failed, "{}", report.summary());
    assert!(report.planted, "the plant's write committed");
    assert_eq!(report.credit(), failed);
}

/// Control: the write fails that run and not the attach the loop never ends. The same run with no plant starts its
/// fixpoint count past the loss bound, over H0's four live attaches, counts no write and no call over at least
/// `FIXPOINT_TICKS` ticks, and earns the lone loss's credit with every named verdict passing.
#[test]
fn control_a_loop_that_never_ends_a_down_host_s_attach_and_writes_nothing_meets_the_fixpoint_rule()
{
    let script =
        lost_alone_then_crashes(5, the_replacement_names_a_checkpoint_under_a_standby, None);
    let report = played_with_h0_listed_running(&Config::lost_alone(1), script, H5);
    assert!(!report.planted);
    assert_eq!(
        reclaims_of(&report, H5),
        [0, 0, 0],
        "H5, the standby of s2 and s4, owns no shard: its loss brings no nomination and no fence, and the loop, which reads H5's listed instance running, never ends its leftover attaches"
    );
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(verdict, &Verdict::Pass, "{name}");
    }
    assert_eq!(report.recon.after_settle, Some((0, 0)));
    assert!(report.recon.fixpoint_ticks >= super::reconcile::FIXPOINT_TICKS);
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

#[test]
fn a_version_list_that_pairs_with_no_history_proves_no_publication_and_scripts_no_roll() {
    let _owing = super::super::Owing::set();
    let mut script = Scenario::LostAlone.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(the_replacement_s_first_tenure_rolled),
        scope: Vec::new(),
        action: Action::Drop(Vec::new()),
        heal: None,
    });
    let fresh = Tenure { g: 4, a: 2 };
    let config = Config::lost_alone(1);
    let (report, _) = scripted_restoring_with(&config, script, hosts::FAULTED, Some(fresh));
    assert_eq!(hosts::checkpoint_outcome(&report), None);
    assert_eq!(hosts::unscripted_exit(&report), None);
    let shard = hosts::FAULTED as u32 + 1;
    let (id, stored) = &report.evidence.shard_versions[hosts::FAULTED];
    assert_eq!(id.get(), shard);
    assert_eq!(
        stored.len(),
        report.evidence.histories[hosts::FAULTED].1.len()
    );
    let unpublished = Some(Verdict::Fail(hosts::CHECKPOINT, format!("shard {shard}")));
    type Edit = fn(&mut Report);
    let unpaired: [(&str, Edit); 3] = [
        ("a second version row of the shard", |report| {
            let row = report.evidence.shard_versions[hosts::FAULTED].clone();
            report.evidence.shard_versions.push(row);
        }),
        ("a gap ahead of the last store version", |report| {
            let stored = &mut report.evidence.shard_versions[hosts::FAULTED].1;
            *stored.last_mut().expect("a store version") += 1;
        }),
        ("a store version more than the history holds", |report| {
            let stored = &mut report.evidence.shard_versions[hosts::FAULTED].1;
            let next = stored.last().expect("a store version") + 1;
            stored.push(next);
        }),
    ];
    let mut proved = Vec::new();
    for (name, edit) in unpaired {
        let mut edited = report.clone();
        edit(&mut edited);
        let published = hosts::checkpoint_outcome(&edited);
        if published != unpublished {
            proved.push(format!("{name}: the checkpoint rule reads {published:?}"));
        }
        let rolled = hosts::unscripted_exit(&edited).and_then(|verdict| verdict.rule());
        if rolled != Some(hosts::DUTY_EXIT) {
            proved.push(format!("{name}: the duty-exit rule reads {rolled:?}"));
        }
    }
    let mut shifted = report.clone();
    for version in &mut shifted.evidence.shard_versions[hosts::FAULTED].1 {
        *version += 1;
    }
    let published = hosts::checkpoint_outcome(&shifted);
    if published != unpublished {
        proved.push(format!(
            "a list that starts above the store's first version: {published:?}"
        ));
    }
    assert!(proved.is_empty(), "{proved:#?}");
    let versions = &report.evidence.histories[hosts::FAULTED].1;
    let third = versions
        .iter()
        .position(|version| version.checkpoint.is_some_and(|named| named.capture == 3))
        .expect("a version that names capture 3");
    let mut short = report.clone();
    short.evidence.shard_versions[hosts::FAULTED]
        .1
        .truncate(third);
    let mut behind = report.clone();
    behind.evidence.shard_versions[hosts::FAULTED].1.pop();
    for (edited, name) in [(short, "ahead of"), (behind, "behind")] {
        let ends = format!("a version list that ends {name} the Publish of capture 3");
        assert_eq!(hosts::checkpoint_outcome(&edited), unpublished, "{ends}");
        let rolled = hosts::unscripted_exit(&edited).and_then(|verdict| verdict.rule());
        assert_eq!(rolled, Some(hosts::DUTY_EXIT), "{ends}");
    }
}

/// Whether s3's replacement has a tenure that followed a planned exit: a tenure of the cell ended its duties
/// `Rerun(Planned)`, and the restart at `(g 4, a 4)` served.
fn the_replacement_s_first_tenure_rolled(fleet: &Fleet<'_>) -> bool {
    let cell = &fleet.cells[hosts::FAULTED];
    let restart = Tenure { g: 4, a: 4 };
    cell.planned_exit()
        && cell
            .recoveries
            .last()
            .is_some_and(|last| last.tenure == restart)
}

/// A replacement's first tenure rolls at its bound, and its restart loads the last checkpoint it published. s3's
/// volume is lost alone and H0's fresh activation serves the replacement cold at `E = 1`, with the scenario's
/// script held open until the roll. The open of the cold tenure makes its first pass due (`Duties::settle`), and
/// the capture policy's time ceiling places a later pass each time the tenure has served as long as the run had
/// run then. The tenure publishes captures 1, 2 and 3 and its fourth start finds no free slot, which sets its roll
/// due.
/// The duties hold a roll cap, so they roll: they end `Rerun(Planned)`, and H0's next incarnation restarts s3 in
/// place at `E = 2` with a warm source of capture 3. The exit is scripted by the roll the duties read due and by
/// the record's versions, which name the tenure's captures in all three slots, and the lone loss earns its credit.
///
/// Controls, on copies of the report, each failing the duty-exit rule: the same exit of duties that read no roll
/// due; another rerun exit of duties that read it due; the same exit of duties that read it due over a record
/// whose versions name the tenure's captures in two slots; that exit over a record whose third slot only the
/// restart's version names, which the store committed after the turn that named the exit; that exit named in a
/// turn that met the version of capture 2, so that capture 3 is a publication behind the exit and ahead of the
/// restart's bump; that exit with no record of its turn; that exit over a history with no recorded capture of
/// capture 3; that exit with the third slot named and recorded under the seed's session; that exit of a tenure
/// whose record named no standby under its own attempt, or named one beside captures 1 and 2 and none beside
/// capture 3, the checkpoint the roll started from; and that exit with the one standby named under the lost
/// volume's generation at the tenure's attempt, or under the tenure's generation at the flip's attempt. A copy
/// with the shard's row of store versions in another place passes both rules as the run does.
///
/// Controls of the checkpoint rule on the replaced shard, each failing it: the restart's version with its
/// checkpoint dropped; that version with its checkpoint set back to capture 2; the flip's version naming the lost
/// volume's checkpoint, with every version behind it naming the same one; a version of the lost volume's
/// generation and an earlier version of the replacement's with the checkpoint dropped; the first tenure's last
/// version back at capture 2, which the order clause alone fails; the later of the first tenure's two versions
/// that name capture 3 under the flip's attempt, an earlier tenure than the one that published the checkpoint it
/// keeps, which the session bound alone fails; the restart's version at a recorded later
/// capture of the first tenure's session, which the own-tenure clause alone fails; and the later of the two
/// versions that name capture 1 at capture 2, a recorded checkpoint of the version's own session and later in
/// order, whose last unit landed with the record at that version, so that the copy names capture 2 in the turn
/// its units landed: the capture bound alone fails it (`hosts::captured_by`), and with capture 3 named one version
/// early as well and the exit named in that version's turn the duty-exit rule reads one slot filled. The bound
/// reads each capture's landing from the World's samples of the media and its Publish from the store's versions,
/// and the run meets it: each of its captures landed below the version that publishes it. Capture 2's row with
/// its landing at its Publish, one store version above the run's, fails both rules, and so do capture 3's row
/// with its landing one version behind its Publish, below the restart's version that names it too, and that row
/// with no landing. The run's record with no store version from capture 3's Publish on fails the checkpoint rule.
/// A version list one shorter than the history fails both rules: pairing history entries with store versions
/// requires equal list lengths. The
/// recorded capture of capture 3 under another slot or other units fails both rules, and capture 3 in a slot past
/// the layout's fails the duty-exit rule. One copy passes: the exit's turn at the first version that names
/// capture 3.
#[test]
fn a_replacement_s_first_tenure_rolls_at_its_fourth_capture_start_and_restarts_warm() {
    use crate::host::{Exit, Rerun};
    let _owing = super::super::Owing::set();
    let mut script = Scenario::LostAlone.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(the_replacement_s_first_tenure_rolled),
        scope: Vec::new(),
        action: Action::Drop(Vec::new()),
        heal: None,
    });
    let (fresh, restart) = (Tenure { g: 4, a: 2 }, Tenure { g: 4, a: 4 });
    let config = Config::lost_alone(1);
    let (report, restored) = scripted_restoring_with(&config, script, hosts::FAULTED, Some(fresh));
    let shard = hosts::FAULTED as u32 + 1;
    assert_eq!(
        checkpoints_on_the_replacement(&report),
        [
            (0, None),
            (1, None),
            (1, Some((fresh, 1))),
            (1, Some((fresh, 2))),
            (1, Some((fresh, 3))),
            (2, Some((fresh, 3))),
        ]
    );
    let last = *report.evidence.histories[hosts::FAULTED].1.last().unwrap();
    assert_eq!(restored, last.checkpoint, "the restart's warm source");
    // The exit's turn met the last version the record took under the tenure's own attempt, which names capture 3.
    let (_, stored) = &report.evidence.shard_versions[hosts::FAULTED];
    let versions = &report.evidence.histories[hosts::FAULTED].1;
    let met = (versions.iter())
        .rposition(|version| version.generation.get() == 4 && version.attempts == 1)
        .expect("a version of the first tenure");
    assert_eq!(versions[met].checkpoint.map(|named| named.capture), Some(3));
    let records = ExitRecords {
        named: Some((4, 2)),
        held_by_other: false,
        version: Some(stored[met]),
        closed: (4, 2),
        roll_due: true,
        fenced: None,
        withdrawal: Some(crate::failover::serving::Cause::Planned),
        lapse_verified: false,
    };
    let planned = Exit::Rerun(Rerun::Planned);
    assert_eq!(
        report.duties.exits,
        [(shard, fresh, planned.clone(), records)]
    );
    assert_eq!(
        recoveries_on_the_replacement(&report),
        [(fresh, H1, Some((0, 0))), (restart, H1, Some((0, 0)))]
    );
    assert_eq!(report.volumes.cold, [shard]);
    assert_eq!(hosts::unscripted_exit(&report), None);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let judged = |edit: fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        hosts::unscripted_exit(&report).and_then(|verdict| verdict.rule())
    };
    let rule = "a tenure's serving duties ended at an exit its scenario does not script";
    assert_eq!(hosts::DUTY_EXIT, rule);
    assert_eq!(
        judged(|report| report.duties.exits[0].3.roll_due = false),
        Some(rule),
        "a planned exit of duties whose roll was not due"
    );
    assert_eq!(
        judged(|report| report.duties.exits[0].2 = Exit::Rerun(Rerun::Withdrawn)),
        Some(rule),
        "another rerun exit of duties whose roll was due"
    );
    let slots: BTreeSet<u32> = (report.evidence.histories[hosts::FAULTED].1.iter())
        .filter_map(|version| version.checkpoint)
        .filter(|named| tenure_of(named.session) == fresh)
        .map(|named| named.slot)
        .collect();
    assert_eq!(
        slots,
        BTreeSet::from([0, 1, 2]),
        "the tenure wrote every slot of the layout"
    );
    // Each recorded capture landed ahead of its Publish: the record stood below the first version that names the
    // checkpoint when the capture's last unit reached the media. The seeded capture landed at zero, and each of
    // the tenure's captures landed at or behind the Publish of the capture before it.
    let mut before = 0;
    for &(named, _, landed) in &report.evidence.captures[hosts::FAULTED] {
        let first = versions
            .iter()
            .position(|version| version.checkpoint == Some(named));
        let first = first.expect("a version that names the recorded capture");
        let landed = landed.expect("a landing of the recorded capture");
        assert!(landed < stored[first], "capture {}", named.capture);
        assert!(before <= landed, "capture {}", named.capture);
        assert_eq!(landed == 0, named.capture == 9, "the seeded capture");
        before = if landed == 0 { 0 } else { stored[first] };
    }
    assert_eq!(report.evidence.captures[hosts::FAULTED].len(), 4);
    // The cutoff is inclusive: an exit whose turn met the first version that names capture 3 is scripted. The copy
    // judges the rule on that record; no run of the fleet ends a tenure in the turn of its Publish.
    let at_publish = |report: &mut Report| {
        let versions = &report.evidence.histories[hosts::FAULTED].1;
        let first = versions
            .iter()
            .position(|version| version.checkpoint.is_some_and(|named| named.capture == 3));
        let (_, stored) = &report.evidence.shard_versions[hosts::FAULTED];
        let met = first.map(|first| stored[first]);
        assert!(met.is_some() && met < report.duties.exits[0].3.version);
        report.duties.exits[0].3.version = met;
    };
    assert_eq!(
        judged(at_publish),
        None,
        "a planned exit whose turn met the Publish of capture 3"
    );
    let short = |report: &mut Report| {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        let named = versions.iter().filter_map(|version| version.checkpoint);
        let second = named.into_iter().find(|named| named.capture == 2);
        for version in versions.iter_mut() {
            if version.checkpoint.is_some_and(|named| named.capture == 3) {
                version.checkpoint = second;
            }
        }
    };
    assert_eq!(
        judged(short),
        Some(rule),
        "a planned exit of duties whose roll was due with a slot unwritten"
    );
    let late = |report: &mut Report| {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        let named = versions.iter().filter_map(|version| version.checkpoint);
        let second = named.into_iter().find(|named| named.capture == 2);
        for version in versions.iter_mut().filter(|version| version.attempts == 1) {
            if version.checkpoint.is_some_and(|named| named.capture == 3) {
                version.checkpoint = second;
            }
        }
    };
    assert_eq!(
        judged(late),
        Some(rule),
        "a planned exit of duties whose third slot a version after the exit's turn names"
    );
    let behind = |report: &mut Report| {
        let versions = &report.evidence.histories[hosts::FAULTED].1;
        let second = versions
            .iter()
            .rposition(|version| version.checkpoint.is_some_and(|named| named.capture == 2));
        let (_, stored) = &report.evidence.shard_versions[hosts::FAULTED];
        let met = second.map(|second| stored[second]);
        assert!(met.is_some(), "a version that names capture 2");
        report.duties.exits[0].3.version = met;
    };
    assert_eq!(
        judged(behind),
        Some(rule),
        "a planned exit whose turn met two slots, with capture 3 published behind it"
    );
    assert_eq!(
        judged(|report| report.duties.exits[0].3.version = None),
        Some(rule),
        "a planned exit no duties turn named"
    );
    // The third slot under another tenure's session, the seed's, with its capture recorded under that session too:
    // the slot, the store versions and the recorded capture stand, and the session alone decides.
    let foreign = |report: &mut Report| {
        let other = report.evidence.histories[hosts::FAULTED].1[0].checkpoint;
        let other = other.expect("the seeded checkpoint").session;
        let versions = report.evidence.histories[hosts::FAULTED].1.iter_mut();
        let named = versions.filter_map(|version| version.checkpoint.as_mut());
        let captures = report.evidence.captures[hosts::FAULTED].iter_mut();
        let recorded = captures.map(|(named, ..)| named);
        for named in named.chain(recorded).filter(|named| named.capture == 3) {
            named.session = other;
        }
    };
    assert_eq!(
        judged(foreign),
        Some(rule),
        "a planned exit whose third slot another session's checkpoint names"
    );
    let unnamed = |report: &mut Report| {
        let versions = report.evidence.histories[hosts::FAULTED].1.iter_mut();
        for version in
            versions.filter(|version| version.generation.get() == 4 && version.attempts == 1)
        {
            version.standby = None;
        }
    };
    assert_eq!(
        judged(unnamed),
        Some(rule),
        "a planned exit of a tenure whose record named no standby"
    );
    // The standby beside the checkpoint the roll started from: the tenure's versions that name captures 1 and 2
    // keep their standby, and the ones that name capture 3, which the exit's turn met, name none.
    let unviewed = |report: &mut Report| {
        let versions = report.evidence.histories[hosts::FAULTED].1.iter_mut();
        let own = versions.filter(|version| version.generation.get() == 4 && version.attempts == 1);
        let (mut cleared, mut kept) = (0, 0);
        for version in own.filter(|version| version.standby.is_some()) {
            match version.checkpoint.map(|named| named.capture) {
                Some(3) => (version.standby, cleared) = (None, cleared + 1),
                _ => kept += 1,
            }
        }
        assert!(cleared > 0 && kept > 0, "{cleared} cleared, {kept} kept");
    };
    assert_eq!(
        judged(unviewed),
        Some(rule),
        "a planned exit of a tenure whose record named no standby beside capture 3"
    );
    // The standby under the tenure's own generation and attempt alone. No version of the tenure names one, and the
    // last version the exit's turn met keeps its standby and its checkpoint, capture 3, under another tenure:
    // the lost volume's generation at the tenure's attempt, or the tenure's generation at the flip's attempt. An
    // earlier version of the tenure still publishes capture 3, so every slot stays filled.
    fn elsewhere(report: &mut Report, other: fn(&mut ShardRecord, &ShardRecord)) {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        let lost = versions[0];
        assert_eq!(lost.generation.get(), 3);
        let own = |version: &ShardRecord| version.generation.get() == 4 && version.attempts == 1;
        let third = |version: &ShardRecord| {
            own(version) && version.checkpoint.is_some_and(|named| named.capture == 3)
        };
        let last = versions.iter().rposition(own);
        let last = last.expect("a version of the first tenure");
        let standby = versions[last].standby;
        assert!(standby.is_some() && third(&versions[last]) && third(&versions[last - 1]));
        for version in versions.iter_mut().filter(|version| own(version)) {
            version.standby = None;
        }
        other(&mut versions[last], &lost);
        versions[last].standby = standby;
    }
    let lost_generation: fn(&mut Report) =
        |report| elsewhere(report, |version, lost| version.generation = lost.generation);
    assert_eq!(
        judged(lost_generation),
        Some(rule),
        "a standby named under another generation at the tenure's attempt"
    );
    let flip: fn(&mut Report) = |report| elsewhere(report, |version, _| version.attempts = 0);
    assert_eq!(
        judged(flip),
        Some(rule),
        "a standby named under the tenure's generation at another attempt"
    );
    // The store versions are read from the row that names the shard: a copy with that row in another place is
    // judged as the run is.
    let restored: fn(&mut Report) = |report| report.evidence.shard_versions.swap(0, hosts::FAULTED);
    assert_eq!(
        judged(restored),
        None,
        "the store-version row in another place"
    );
    assert_eq!(
        hosts::expected(&{
            let mut report = report.clone();
            restored(&mut report);
            report
        }),
        Verdict::Pass,
        "the store-version row in another place"
    );
    let unrecorded = |report: &mut Report| {
        let captures = &mut report.evidence.captures[hosts::FAULTED];
        captures.retain(|(named, ..)| named.capture != 3);
    };
    assert_eq!(
        judged(unrecorded),
        Some(rule),
        "a planned exit whose third slot names a checkpoint of no recorded capture"
    );
    // The checkpoint rule judges the replacement's generation as it does the seeded one.
    let lost = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(hosts::CHECKPOINT, lost);
    let checked = |edit: fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        hosts::expected(&report).rule()
    };
    // The recorded capture of capture 3 under another slot, and under other units: the row stands, and the match
    // of the whole checkpoint alone refuses the slot to the duty-exit rule and the version to the checkpoint rule.
    fn third(report: &mut Report) -> &mut crate::failover::records::NamedCheckpoint {
        let captures = report.evidence.captures[hosts::FAULTED].iter_mut();
        let recorded = captures.map(|(named, ..)| named);
        let third = recorded.into_iter().find(|named| named.capture == 3);
        third.expect("the capture of capture 3")
    }
    let near: [fn(&mut Report); 2] = [
        |report| third(report).slot = (third(report).slot + 1) % 3,
        |report| third(report).units += 1,
    ];
    for edit in near {
        assert_eq!(judged(edit), Some(rule), "a near match of capture 3");
        assert_eq!(checked(edit), Some(lost), "a near match of capture 3");
    }
    // Capture 3 in a slot past the layout's, in every version and in its recorded capture: three slot numbers
    // stand, and two of them are slots of the layout.
    let outside = |report: &mut Report| {
        let versions = report.evidence.histories[hosts::FAULTED].1.iter_mut();
        let named = versions.filter_map(|version| version.checkpoint.as_mut());
        for named in named.filter(|named| named.capture == 3) {
            named.slot = 3;
        }
        third(report).slot = 3;
    };
    assert_eq!(
        judged(outside),
        Some(rule),
        "a planned exit whose third capture names a slot the layout does not hold"
    );
    fn bump(report: &mut Report) -> &mut ShardRecord {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        versions.last_mut().expect("the restart's version")
    }
    assert_eq!((last.generation.get(), last.attempts), (4, 2));
    assert_eq!(
        checked(|report| bump(report).checkpoint = None),
        Some(hosts::CHECKPOINT),
        "the restart's version with its checkpoint dropped"
    );
    let returned = |report: &mut Report| {
        let versions = &report.evidence.histories[hosts::FAULTED].1;
        let named = versions.iter().filter_map(|version| version.checkpoint);
        let second = named.into_iter().find(|named| named.capture == 2);
        bump(report).checkpoint = second;
    };
    assert_eq!(
        checked(returned),
        Some(hosts::CHECKPOINT),
        "the restart's version back at capture 2"
    );
    let kept = |report: &mut Report| {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        let lost = versions[0].checkpoint;
        assert!(lost.is_some(), "the lost volume's seeded checkpoint");
        for version in versions
            .iter_mut()
            .filter(|version| version.generation.get() == 4)
        {
            version.checkpoint = lost;
        }
    };
    assert_eq!(
        checked(kept),
        Some(hosts::CHECKPOINT),
        "a flip that keeps the lost volume's checkpoint, and every version behind it"
    );
    // Versions other than the last: a version of the lost volume's generation, and the first version of the
    // replacement's generation that names capture 2, each with its checkpoint dropped.
    fn dropped(report: &mut Report, of: fn(&ShardRecord) -> bool) {
        let versions = report.evidence.histories[hosts::FAULTED].1.iter_mut();
        let version = versions.into_iter().find(|version| of(version));
        version.expect("a version to alter").checkpoint = None;
    }
    let seeded: fn(&mut Report) = |report| {
        dropped(report, |version| {
            version.generation.get() == 3 && version.attempts > 0
        })
    };
    let second: fn(&mut Report) = |report| {
        dropped(report, |version| {
            version.checkpoint.is_some_and(|named| named.capture == 2)
        })
    };
    assert_eq!(checked(seeded), Some(lost), "a version of the lost volume");
    assert_eq!(
        checked(second),
        Some(lost),
        "an earlier version of the replacement"
    );
    // The order clause alone: the last version of the first tenure's own attempt back at capture 2, a recorded
    // checkpoint of its own session. The own-tenure clause alone: the restart's version at a recorded capture 4 of
    // the first tenure's session, a later checkpoint that the restart's tenure did not publish.
    let back = |report: &mut Report| {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        let named = versions.iter().filter_map(|version| version.checkpoint);
        let second = named.into_iter().find(|named| named.capture == 2);
        let own = versions.iter_mut().rfind(|version| version.attempts == 1);
        own.expect("a version of the first tenure").checkpoint = second;
    };
    assert_eq!(checked(back), Some(lost), "the order clause alone");
    // The session bound alone: the later of the first tenure's two versions that name capture 3, set to the flip's
    // attempt. It keeps the checkpoint of the version before it, a recorded capture of an activated session, and
    // names a tenure earlier than the one that published it.
    let stale = |report: &mut Report| {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        let third = |version: &ShardRecord| {
            version.attempts == 1 && version.checkpoint.is_some_and(|named| named.capture == 3)
        };
        let later = versions.iter().rposition(third);
        let later = later.expect("a version of the first tenure that names capture 3");
        assert!(third(&versions[later - 1]), "an earlier version of it");
        versions[later].attempts = 0;
    };
    assert_eq!(
        checked(stale),
        Some(lost),
        "a version of an earlier tenure that keeps a later tenure's checkpoint"
    );
    let foreign_later = |report: &mut Report| {
        let named = bump(report).checkpoint.as_mut().expect("capture 3");
        named.capture = 4;
        let fourth = *named;
        let (_, stored) = &report.evidence.shard_versions[hosts::FAULTED];
        let published = *stored.last().expect("the restart's version");
        report.evidence.captures[hosts::FAULTED].push((fourth, 0, Some(published - 1)));
    };
    assert_eq!(
        checked(foreign_later),
        Some(lost),
        "the own-tenure clause alone"
    );
    // The rules read the replaced shard's captures by its number, whatever the place of its history row: a copy
    // with that row in another place passes both rules as the run does, and one whose capture row moved with it
    // fails.
    // The capture row moved with the history row, to shard 1's place, stands at another shard's number: the
    // tenure's checkpoints have no recorded capture and fill no slot.
    let paired: fn(&mut Report) = |report| {
        report.evidence.histories.swap(0, hosts::FAULTED);
        report.evidence.captures.swap(0, hosts::FAULTED);
    };
    assert_eq!(
        judged(paired),
        Some(rule),
        "the capture row beside the history row in another place"
    );
    let moved: fn(&mut Report) = |report| report.evidence.histories.swap(0, hosts::FAULTED);
    assert_eq!(judged(moved), None, "the history row in another place");
    assert_eq!(checked(moved), None, "the history row in another place");
    // A capture that landed in the turn of its Publish, or behind it: the row's landing at the store version of the
    // first version that names the checkpoint plus `behind`, where the run's lies one below that version. No slot
    // counts for it and no version may name it. One version names capture 2, so its copy stands at the bound
    // itself. Three versions name capture 3, the last of them the restart's, so its copy lands behind the
    // Publish and ahead of a later version that names the checkpoint: the Publish is the first of them.
    fn landing(report: &mut Report, capture: u32, behind: u64) {
        let versions = &report.evidence.histories[hosts::FAULTED].1;
        let names = |version: &&ShardRecord| {
            (version.checkpoint).is_some_and(|named| named.capture == capture)
        };
        let first = versions.iter().position(|version| names(&version));
        let first = first.expect("a version that names the capture");
        let named = versions.iter().filter(names).count();
        assert_eq!(named > 1, behind > 0, "the versions that name the capture");
        let stored = &report.evidence.shard_versions[hosts::FAULTED].1;
        let (published, last) = (stored[first], stored[first + named - 1]);
        let rows = report.evidence.captures[hosts::FAULTED].iter_mut();
        let row = rows
            .into_iter()
            .find(|(named, ..)| named.capture == capture);
        let (.., landed) = row.expect("the recorded capture");
        assert!(landed.is_some_and(|landed| landed < published));
        *landed = Some(published + behind);
        assert!(behind == 0 || published + behind < last);
    }
    let level: fn(&mut Report) = |report| landing(report, 2, 0);
    let late: fn(&mut Report) = |report| landing(report, 3, 1);
    for (edit, what) in [(level, "in the turn of"), (late, "behind")] {
        assert_eq!(
            checked(edit),
            Some(lost),
            "a capture that landed {what} its Publish"
        );
        assert_eq!(
            judged(edit),
            Some(rule),
            "a planned exit with a slot named by a capture that landed {what} its Publish"
        );
    }
    // A version that names a recorded capture no later than its units landed. `ahead` gives the last version that
    // names capture `capture` the checkpoint of the capture after it, a recorded checkpoint of the version's own
    // session and later in order, and returns that version's store version; an earlier version keeps naming
    // `capture`.
    fn ahead(report: &mut Report, capture: u32) -> u64 {
        let versions = &mut report.evidence.histories[hosts::FAULTED].1;
        let names = |version: &ShardRecord, capture: u32| {
            (version.checkpoint).is_some_and(|named| named.capture == capture)
        };
        let next = versions.iter().find(|version| names(version, capture + 1));
        let next = next.and_then(|version| version.checkpoint);
        let last = versions.iter().rposition(|version| names(version, capture));
        let last = last.expect("a version that names the capture");
        assert!(names(&versions[last - 1], capture), "an earlier version");
        versions[last].checkpoint = next;
        report.evidence.shard_versions[hosts::FAULTED].1[last]
    }
    // The first tenure's record took two versions that name capture 1, and capture 2's last unit landed with the
    // record at the later one. With that version at capture 2 the copy names every slot as the run does and
    // differs from it only in when capture 2 is first named: in the turn its units landed, and not behind them.
    let second = &report.evidence.captures[hosts::FAULTED][2];
    let later = versions
        .iter()
        .rposition(|version| version.checkpoint.is_some_and(|named| named.capture == 1));
    assert_eq!(second.0.capture, 2);
    assert_eq!(second.2, later.map(|later| stored[later]));
    let early: fn(&mut Report) = |report| {
        ahead(report, 1);
    };
    assert_eq!(
        checked(early),
        Some(lost),
        "a version that names capture 2 in the turn its units landed"
    );
    // That copy with the version of capture 2 at capture 3 as well, and the exit named in that version's turn: by
    // then the record names captures 2 and 3 no later than their units landed, so the tenure filled one slot.
    let filled_early: fn(&mut Report) = |report| {
        ahead(report, 1);
        let met = ahead(report, 2);
        report.duties.exits[0].3.version = Some(met);
    };
    assert_eq!(
        judged(filled_early),
        Some(rule),
        "a planned exit whose turn met captures named no later than their units landed"
    );
    // The run's record under a report that holds no store version from the first version that names capture 3 on,
    // so that no version of a store version publishes it, and under one whose capture of capture 3 holds no
    // landing: in each the versions that name capture 3 read no capture of it.
    let unstored: fn(&mut Report) = |report| {
        let versions = &report.evidence.histories[hosts::FAULTED].1;
        let first = versions
            .iter()
            .position(|version| version.checkpoint.is_some_and(|named| named.capture == 3));
        let stored = &mut report.evidence.shard_versions[hosts::FAULTED].1;
        stored.truncate(first.expect("a version that names capture 3"));
    };
    assert_eq!(
        checked(unstored),
        Some(lost),
        "a Publish of no store version"
    );
    let restart_unstored: fn(&mut Report) = |report| {
        let stored = &mut report.evidence.shard_versions[hosts::FAULTED].1;
        assert!(stored.pop().is_some(), "the restart's store version");
    };
    let behind = "a version list one shorter than the history";
    assert_eq!(judged(restart_unstored), Some(hosts::DUTY_EXIT), "{behind}");
    assert_eq!(
        checked(restart_unstored),
        Some(hosts::CHECKPOINT),
        "{behind}"
    );
    let unlanded: fn(&mut Report) = |report| {
        let captures = &mut report.evidence.captures[hosts::FAULTED];
        let third = captures.iter_mut().find(|(named, ..)| named.capture == 3);
        third.expect("the capture of capture 3").2 = None;
    };
    assert_eq!(checked(unlanded), Some(lost), "a capture of no landing");
    assert_eq!(
        judged(unlanded),
        Some(rule),
        "a planned exit whose third slot names a capture of no landing"
    );
}

/// `Fleet::rerun_held` reads a held fresh activation from the hold's mark (`Held::activation`) and the record, and
/// not from the kind the hold reports. An activation's hold of the member the record names owner, over the cell's
/// active volume, reruns as the activation's retry and queues no restart, whether its incarnation read the fresh
/// role or, as a retry after the activation's bump does, the restart role. The same hold of a member the record
/// names no owner reruns as a held process's restart, whose role read finds the role the record gives it, and so
/// does the owner's hold of kind `Fresh` that is no activation's.
#[test]
fn a_fresh_hold_reruns_as_the_activation_only_for_the_member_the_record_names_owner() {
    use super::volumes::Held;
    use crate::host::Role;
    let config = Config::host_loss(1);
    for role in [Role::Fresh, Role::Restart] {
        let (mut fleet, _draws) = hosted(&config);
        let at = 0;
        let record = fleet.record_now(at);
        let owner = fleet.member_of(record.owner).expect("the owner's member");
        assert_eq!(fleet.cells[at].placement.volume, record.active);
        fleet.round = 5;
        fleet.held(at, owner, Held::of_activation(role, None));
        fleet.rerun_held(at);
        assert_eq!(
            fleet.cells[at].fresh_unread,
            Some((4, record.active, owner)),
            "the owner's activation hold that read {role:?}"
        );
        assert!(!fleet.refused.contains_key(&(at, owner)), "{role:?}");

        let other = (owner + 1) % fleet.topology.members.len();
        fleet.cells[at].held.clear();
        fleet.cells[at].fresh_unread = None;
        fleet.held(at, other, Held::of_activation(role, None));
        fleet.rerun_held(at);
        assert_eq!(fleet.cells[at].fresh_unread, None, "{role:?}");
        assert_eq!(fleet.refused.get(&(at, other)), Some(&(4, true)));
    }

    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let record = fleet.record_now(at);
    let owner = fleet.member_of(record.owner).expect("the owner's member");
    fleet.round = 5;
    fleet.held(at, owner, Held::of_role(Role::Fresh, None));
    fleet.rerun_held(at);
    assert_eq!(
        fleet.cells[at].fresh_unread, None,
        "a hold of kind Fresh that is no activation's"
    );
    assert_eq!(fleet.refused.get(&(at, owner)), Some(&(4, true)));
}

/// H3, the owner of s3 alone, crashes and returns two rounds later, before a suspicion, under an outage of its own
/// store requests that heals 20 rounds after the crash.
fn return_under_an_outage() -> Vec<Episode> {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script[0].heal = Some(2);
    script.push(Episode {
        scope: vec![3],
        action: Action::Outage,
        heal: Some(20),
        ..script[0].clone()
    });
    script
}

/// A restart whose incarnation ends with an exit that names a rerun runs again: H3, the owner of s3 alone, crashes
/// and returns two rounds later, before a suspicion, under a store outage of its own requests. Each restart's role
/// read fails, which ends the incarnation `Rerun::Records`, and the host loop runs the next incarnation from the
/// round after, as the process's supervisor starts it. Once the outage heals, the next incarnation restarts s3 warm
/// on H3, and no takeover starts. That incarnation completes H3's return as a restart that served at once does: the
/// zone log records the restart at its tenure, and the tenure acknowledges its FILL and its INVALIDATE.
#[test]
fn a_restart_that_ends_in_a_rerun_exit_runs_again_and_serves_after_the_outage() {
    let report = scripted(&Config::host_loss(1), return_under_an_outage());
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    assert!(
        report.hosts.takeovers.is_empty(),
        "{:?}",
        report.hosts.takeovers
    );
    let reruns = report.hosts.refused_reruns;
    assert!(reruns >= 10, "one rerun a round over the outage: {reruns}");
    let s3 = &report.shards[3];
    let last = s3.recoveries.last().expect("a recovery");
    assert_eq!((s3.recoveries.len(), last.host.get()), (2, H3));
    assert!(last.after_crash);
    let returned: Vec<_> = (report.zones.restarts.iter())
        .map(|&(shard, host, tenure, _)| (shard, host, tenure))
        .collect();
    assert_eq!(returned, [(4, H3, last.tenure)]);
    assert_eq!(report.zones.acknowledged, 1);
    assert!(
        last.sweep
            .is_some_and(|(of, served)| of > 0 && of == served),
        "s3 restarts warm: {:?}",
        last.sweep
    );
    assert!(
        s3.blockers.iter().all(|check| check == "Unavailable") && !s3.blockers.is_empty(),
        "{:?}",
        s3.blockers
    );
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
}

/// A restart whose own record read fails ends with the production rerun exit and runs again: H3, the owner of s3
/// alone, crashes and returns two rounds later. Its requests take queued arms: the six record views of its boot,
/// both reads of its restart's role read and the restart's own read of the volume record pass, and the restart's
/// own first read of the shard record inside `host::recover` is unavailable. `host::recover` ends the incarnation
/// `Rerun::Records`, whose blocker names the check (`Records`, not the role read's `Unavailable`), no held entry
/// appears, the host loop counts one refused rerun, and the next incarnation restarts s3 warm on H3 with no
/// takeover.
#[test]
fn a_restart_whose_own_record_read_fails_reruns_through_its_production_exit_and_serves() {
    let report = scripted(&Config::host_loss(1), own_record_read_fails());
    assert!(
        report.hosts.takeovers.is_empty(),
        "{:?}",
        report.hosts.takeovers
    );
    assert_eq!(report.hosts.refused_reruns, 1);
    assert!(report.hosts.held.is_empty(), "{:?}", report.hosts.held);
    let s3 = &report.shards[3];
    assert_eq!(s3.blockers, ["Records"]);
    let hosts: Vec<(u64, u64)> = (s3.recoveries.iter())
        .map(|r| (r.host.get(), r.tenure.a))
        .collect();
    assert_eq!(hosts, [(H3, 10), (H3, 12)]);
    let last = s3.recoveries.last().expect("the rerun's recovery");
    assert!(
        last.sweep
            .is_some_and(|(of, served)| of > 0 && of == served),
        "{:?}",
        last.sweep
    );
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
}

/// The host-loss script in which H3, the owner of s3 alone, crashes and returns two rounds later, and its requests
/// take queued arms from the crash on: the six record views of its boot, both reads of its restart's role read and
/// the restart's own read of the volume record pass, and the restart's own first read of the shard record is
/// unavailable.
fn own_record_read_fails() -> Vec<Episode> {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script[0].heal = Some(2);
    let down =
        |fleet: &Fleet<'_>| (fleet.hosts.get(3)).is_some_and(|host| host.up == hosts::Up::Down);
    let passes = 6 + 2 + 1;
    for n in 0..=passes {
        let arm = if n == passes {
            Arm::Unavailable
        } else {
            Arm::Pass
        };
        script.push(Episode {
            trigger: Trigger::When(down),
            scope: vec![3],
            action: Action::Store(arm),
            heal: None,
        });
    }
    script
}

/// An incarnation that ended with a rerun exit and no hold counts no recovery attempt. Under the script whose
/// restart fails its own record read ([`own_record_read_fails`]), H3's crash ends its count on s3's volume, its
/// first restart after the return ends `Rerun::Records` with no hold, and the next incarnation restarts s3 and
/// serves: H3's one attempt since its host booted. A hold of H3's next incarnation then reads two attempts, the
/// recovery that served and the hold, and none for the incarnation that ended with the rerun exit.
#[test]
fn an_incarnation_that_ended_with_a_rerun_exit_and_no_hold_counts_no_recovery_attempt() {
    use crate::failover::report::RecoveryRefusal;
    use crate::failover::restart::{Check, Refused};
    use crate::storage::store::StoreError;
    const S3: usize = 3;
    let config = Config::host_loss(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.faults = Faults::new(own_record_read_fails(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        let h3 = fleet.cells[S3].holder;
        assert_eq!(fleet.topology.members[h3].host.get(), H3);
        assert_eq!(fleet.cells[S3].blockers, ["Records"]);
        assert_eq!(fleet.log.refused_reruns, 1);
        assert!(
            fleet.cells[S3].held.is_empty(),
            "the rerun exit held nothing"
        );
        let target = crate::failover::retire::Target::of(&fleet.record_now(S3));
        let refusal = RecoveryRefusal::from(&Refused {
            check: Check::Bump(StoreError::Unknown),
            flip: None,
            recovery: Some(target),
        });
        fleet.held(S3, h3, super::volumes::Held::of_restart(Some(refusal)));
        let idle: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let mut holds = fleet.holds(&idle, h3);
        let (_, held) = holds.find(|(at, ..)| *at == S3).expect("H3's hold");
        assert_eq!(
            held.status().recovery(0).attempts,
            Some(2),
            "the recovery that served and the hold"
        );
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let served: Vec<u64> = (report.shards[S3].recoveries.iter())
        .map(|r| r.host.get())
        .collect();
    assert_eq!(served, [H3, H3], "the boot and the rerun that served");
}

fn owing(report: &Report, row: &ShardReport) -> usize {
    let entries = report.evidence.activations.iter();
    let own = entries.filter(|(of, ..)| *of == row.placement.shard);
    own.filter(|(.., ended)| ended.owes_a_sweep()).count()
}

pub(super) fn crashed_inside_a_rise() -> Report {
    fn rising_on_h3(fleet: &Fleet<'_>) -> bool {
        (fleet.rises.iter()).any(|rise| fleet.cells[rise.at].holder == 3)
    }
    let mut script = Scenario::HostLoss.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(rising_on_h3),
        scope: vec![3],
        action: Action::Crash,
        heal: Some(5),
    });
    scripted(&Config::host_loss(1), script)
}

/// A crash that drops a bring-up in progress counts no withdrawal and leaves no sweep due: on the host-loss scenario
/// H3 crashes, and returns five rounds later, while its takeover load of s0 is rising. Its dropped tenure had not
/// served, so the settle verdict reads its host scenario's `Unrun` and not the withdrawn rule, and the run ends with
/// s0, s1 and s2 taken over. The crash dropped that tenure before its client session opened, so it activated nothing
/// in s0's history and owes no sweep: the retained-set check counts every other activation, each of which swept, and
/// passes. The tenure H3 served s3 under dropped in the same crash and stays counted, as do the three H0's crash
/// dropped. Control: the report with the dropped tenure counted again reads the check `Unrun`.
#[test]
fn a_crash_that_drops_a_rising_tenure_counts_no_withdrawal() {
    let report = crashed_inside_a_rise();
    assert_eq!(report.hosts.fired.len(), 2);
    assert!(
        report.hosts.fired.iter().all(Option::is_some),
        "{:?}",
        report.hosts.fired
    );
    let withdrawn = "a tenure that no fault deposed stopped serving";
    assert_ne!(
        report.verdicts.settles.rule(),
        Some(withdrawn),
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.settles,
        Verdict::Unrun(oracles::NO_RECONCILER)
    );
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(
        report.verdicts.retained,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    // s0's tenures in activation order: its boot tenure, the takeover's that the crash dropped, and the takeover's
    // that served after H3's return. The dropped one reached no recovery.
    let dropped = Tenure { g: 3, a: 12 };
    let s0 = &report.shards[0];
    let activated: Vec<Tenure> = report
        .activated(s0.placement.shard)
        .iter()
        .map(|&(tenure, _)| tenure)
        .collect();
    assert_eq!(activated[1], dropped, "{activated:?}");
    let recovered: Vec<Tenure> = s0.recoveries.iter().map(|r| r.tenure).collect();
    assert_eq!(recovered, [activated[0], activated[2]]);
    let owed: Vec<usize> = report
        .shards
        .iter()
        .map(|row| owing(&report, row))
        .collect();
    let mut logged: Vec<usize> = (report.shards.iter())
        .map(|shard| report.activated(shard.placement.shard).len())
        .collect();
    assert_eq!(logged, [3, 2, 2, 2, 1, 1]);
    logged[0] -= 1;
    assert_eq!(owed, logged);
    let mut counted = report.clone();
    let mut entries = counted.evidence.activations.iter_mut();
    let crashed = entries.find(|(.., ended)| *ended == BringUp::Crashed);
    crashed.expect("the dropped tenure's activation").3 = BringUp::Opened;
    assert_eq!(counted.judged().retained, Verdict::Unrun(oracles::UNSWEPT));
    assert_eq!(
        report.activated(s0.placement.shard)[1..],
        [(dropped, H3), (recovered[1], H3)].map(|(t, h)| (t, Host::new(h).unwrap()))
    );
    let mut refiled = report.clone();
    refiled.shards[0].recoveries[1].tenure = dropped;
    let shard = s0.placement.shard;
    let ends = |tenure: Tenure| {
        let mut entries = report.evidence.activations.iter();
        let entry = entries.find(|(of, named, ..)| (*of, *named) == (shard, tenure));
        entry.map(|(.., ended)| *ended)
    };
    assert_eq!(ends(dropped), Some(BringUp::Crashed));
    assert_eq!(ends(recovered[1]), Some(BringUp::Served));
    let served = (shard.get(), recovered[1]);
    assert!(report.duties.lines.contains(&served));
    let unbacked = Verdict::Fail(oracles::UNSERVED_RECOVERY, "shard 1".to_string());
    assert_eq!(refiled.judged().retained, unbacked);
    refiled.duties.lines.retain(|line| *line != served);
    assert_eq!(refiled.judged().retained, unbacked);
}

fn ends_of_shard_4(report: &Report) -> Vec<(u64, BringUp)> {
    let entries = report.evidence.activations.iter();
    let own = entries.filter(|(of, ..)| of.get() == 4);
    own.map(|&(_, _, host, ended)| (host.get(), ended))
        .collect()
}

#[test]
fn a_volume_stall_inside_a_rise_leaves_the_dropped_tenure_s_sweep_due() {
    fn booted(_: &Fleet<'_>) -> bool {
        true
    }
    fn rising(fleet: &Fleet<'_>) -> bool {
        (fleet.rises.iter()).any(|rise| rise.at == hosts::FAULTED && !rise.opened)
    }
    let stalls: [fn(&Fleet<'_>) -> bool; 2] = [booted, rising];
    let stall = |trigger| Episode {
        trigger: Trigger::When(trigger),
        scope: Vec::new(),
        action: Action::Stall(hosts::FAULTED),
        heal: Some(5),
    };
    let config = Config::fallback(1, hosts::Fallback::Intact);
    let report = scripted(&config, stalls.map(stall).into());
    assert!(report.hosts.fired.iter().all(Option::is_some));
    let ends = [BringUp::Served, BringUp::Rising, BringUp::Served];
    assert_eq!(ends_of_shard_4(&report), ends.map(|end| (H3, end)));
    let unswept = Verdict::Unrun(oracles::UNSWEPT);
    assert_eq!(report.verdicts.retained, unswept, "{}", report.summary());
    let mut lost = report.clone();
    lost.volumes.lost = std::mem::take(&mut lost.volumes.stalled);
    assert_eq!(lost.judged().retained, unswept);
}

#[test]
fn a_takeover_that_deposes_a_rising_tenure_leaves_no_sweep_due() {
    let (at, member) = (3, 0);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        fleet.fail_volume(live, slots, at, super::volumes::Device::Stalled)?;
        fleet.unstall(at);
        assert_eq!(fleet.restarts.pop_front(), Some(at));
        fleet.restart_named(live, slots, at)?;
        let rises: Vec<_> = (fleet.rises.iter()).map(|r| (r.at, r.opened)).collect();
        assert_eq!(rises, [(at, false)], "{:?}", fleet.cells[at].blockers);
        let before = fleet.record_now(at);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        while !fleet.rises.is_empty() {
            fleet.step_rises(live)?;
            fleet.turn(live);
        }
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let ends = [
        (H3, BringUp::Served),
        (H3, BringUp::Deposed),
        (H0, BringUp::Served),
    ];
    assert_eq!(ends_of_shard_4(&report), ends);
    assert_eq!(report.verdicts.retained, Verdict::Pass);
    let mut counted = report.clone();
    let mut entries = counted.evidence.activations.iter_mut();
    let deposed = entries.find(|(.., ended)| *ended == BringUp::Deposed);
    deposed.expect("the deposed bring-up").3 = BringUp::Opened;
    assert_eq!(counted.judged().retained, Verdict::Unrun(oracles::UNSWEPT));
    counted.volumes.stalled.clear();
    assert_eq!(counted.judged().retained, Verdict::Unrun(oracles::UNSWEPT));
}

/// The control of the dropped tenure's clause "before its client session opened". The host-loss script as above,
/// with H3's crash held until a session of its takeover loads has opened and is not yet active: by then both loads,
/// of s0 and of s1, opened theirs. Each of those tenures activated its load in its shard's history, which judges
/// its retained set, so each stays a tenure that activated and did not sweep: the retained-set check counts every
/// activation and reads `Unrun`, as it does for every such tenure.
#[test]
fn a_crash_that_drops_a_tenure_whose_session_opened_leaves_its_sweep_due() {
    fn opened_on_h3(fleet: &Fleet<'_>) -> bool {
        (fleet.rises.iter()).any(|rise| rise.opened && fleet.cells[rise.at].holder == 3)
    }
    let mut script = Scenario::HostLoss.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(opened_on_h3),
        scope: vec![3],
        action: Action::Crash,
        heal: Some(5),
    });
    let report = scripted(&Config::host_loss(1), script);
    assert!(
        report.hosts.fired.iter().all(Option::is_some),
        "{:?}",
        report.hosts.fired
    );
    let s0 = &report.shards[0];
    let activated: Vec<Tenure> = report
        .activated(s0.placement.shard)
        .iter()
        .map(|&(tenure, _)| tenure)
        .collect();
    let recovered: Vec<Tenure> = s0.recoveries.iter().map(|r| r.tenure).collect();
    assert_eq!(recovered, [activated[0], activated[2]], "{activated:?}");
    let owed: Vec<usize> = report
        .shards
        .iter()
        .map(|row| owing(&report, row))
        .collect();
    let logged: Vec<usize> = (report.shards.iter())
        .map(|shard| report.activated(shard.placement.shard).len())
        .collect();
    assert_eq!(logged, [3, 3, 2, 2, 1, 1]);
    assert_eq!(owed, logged);
    let unswept = Verdict::Unrun("the retained-set sweep did not run");
    assert_eq!(report.verdicts.retained, unswept, "{}", report.summary());
    let mut crashed = report.clone();
    let entries = crashed.evidence.activations.iter_mut();
    let opened: Vec<_> = entries
        .filter(|(.., ended)| *ended == BringUp::Opened)
        .map(|entry| entry.3 = BringUp::Crashed)
        .collect();
    assert_eq!(opened.len(), 2, "both loads opened their sessions");
    assert_eq!(crashed.judged().retained, Verdict::Pass);
}

/// The flat-progress gray owner: under plant `FlatProgress` (code 56) every tenure of H0 publishes flat device and
/// completion counters with one command pending while H0 stays healthy and no fault runs. Every other host's detector
/// reads H0 `Dead` with a gray failure, which needs a second observer class, and the fleet's probers all vote in one
/// class, so the arbiter declines with `GrayNeedsSecondClass`: no detector publishes a nomination, no takeover starts,
/// and H0 keeps its three shards. No credit is claimed for gray recovery: the counts of repair demands and of refused
/// inputs stay 0, and the credit reads the takeover witness missing, as it does only while every rule holds. Sibling:
/// H0's crash in the host-loss case nominates and takes the three shards over on the same layout.
#[test]
fn a_flat_progress_owner_reads_gray_and_no_detector_nominates_it() {
    let config = Config::host_loss(1).hostile(Plant::FlatProgress, 0);
    let report = scripted(&config, Vec::new());
    assert!(report.planted);
    let log = &report.hosts;
    assert!(log.gray_readings > 0, "{}", report.summary());
    // Each of the five other hosts reads H0 gray, and no observer reads another peer gray.
    let observers: Vec<u64> = (1002..=1006).collect();
    let gray: Vec<(u64, u64)> = observers.iter().map(|&observer| (observer, 1001)).collect();
    assert_eq!(log.gray.iter().copied().collect::<Vec<_>>(), gray);
    assert_eq!((log.nominations, log.addressed), (0, 0));
    assert!(log.takeovers.is_empty());
    assert_eq!((log.repair_demands, log.refused), (0, 0));
    assert!(log.exempt.is_empty(), "H0 stays healthy");
    for at in 0..3 {
        let recoveries = &report.shards[at].recoveries;
        assert_eq!(recoveries.len(), 1, "s{at} keeps its boot tenure");
        assert_eq!(recoveries[0].host.get(), 1001);
    }
    assert_eq!(
        report.credit(),
        Verdict::Unrun(hosts::TAKEOVERS),
        "{}",
        report.summary()
    );
}

/// The flat-progress plant changes a run only through a tenure status it publishes with frozen counters. H1 owns no
/// shard on the small layout, so the plant aimed at H1 publishes none: the run reads unplanted, no observer reads a
/// peer gray, and the run earns no credit.
#[test]
fn a_flat_progress_plant_on_a_host_with_no_tenure_changes_nothing() {
    let placing = super::topology::Placing::SMALL;
    assert!(placing.iter().all(|&(owner, _)| owner != 1));
    let config = Config::host_loss(1).hostile(Plant::FlatProgress, 1);
    let report = scripted(&config, Vec::new());
    assert!(!report.planted);
    assert!(report.hosts.gray.is_empty(), "{:?}", report.hosts.gray);
    assert!(matches!(report.credit(), Verdict::Unrun(_)));
}

/// H3's takeovers of s0 and s1 in a host-loss run, each the last recovery of its shard.
fn h3_takeovers(report: &Report) -> [Recovered; 2] {
    assert_eq!(taken(report), [(1, H3), (2, H3), (3, H5)]);
    [0, 1].map(|at| {
        let recovery = *report.shards[at].recoveries.last().unwrap();
        assert_eq!(recovery.host.get(), H3, "s{at}");
        assert_eq!(recovery.share.owners, 3, "s{at}");
        recovery
    })
}

/// Under `Config::limited` each
/// of H3's takeovers of s0 and s1 reports a share window in which its limiter refused a charge, so the limiter check
/// passes for both. Both takeovers serve their full sweeps. Roots 1 and 2 give the same result. H3's two loads
/// overlap: the second bring-up starts while the first is in progress (`overlapped`), and the round loop steps both
/// in the same rounds. Each owner's limiter drains its own part of the host's share, so each load meets its own
/// refused charges.
#[test]
fn a_recovery_load_above_its_part_of_a_small_host_share_meets_a_refused_charge_and_still_loads_warm()
 {
    const H2: u64 = 1003;
    const H4: u64 = 1005;
    const BOOT_SHARE: u64 = 32_768;
    for root in [1, 2] {
        let limited = passing(&Config::limited(root));
        assert!(limited.hosts.overlapped >= 1, "{}", limited.summary());
        let loads = h3_takeovers(&limited);
        for (at, recovery) in loads.iter().enumerate() {
            assert_eq!(recovery.share.bytes, 73_728, "root {root} s{at}");
            assert!(recovery.saturated > 0, "root {root} s{at}: {recovery:?}");
            assert!(
                recovery
                    .sweep
                    .is_some_and(|(of, served)| of > 0 && of == served),
                "root {root} s{at}: {recovery:?}"
            );
        }
        let met = oracles::meets_limiter(&loads);
        assert_eq!(met, Verdict::Pass, "root {root}");
        let within = &limited.verdicts.within_share;
        assert_eq!(within, &Verdict::Pass, "root {root}");
        let used = &limited.evidence.host_use;
        let h3 = used.iter().find(|used| used.host.get() == H3);
        assert_eq!(h3.map(|used| used.peak_bytes), Some(147_456), "root {root}");
        let most = used.iter().map(|used| used.peak_bytes).max();
        assert_eq!(most, Some(147_456), "root {root}: {used:?}");
        for (at, host) in [(4, H2), (5, H4)] {
            let boot = limited.shards[at].recoveries[0];
            let alone = (boot.host.get(), boot.share.owners);
            assert_eq!(alone, (host, 1), "root {root} s{at}");
            assert_eq!(boot.saturated, 0, "root {root} s{at}: {boot:?}");
        }
        let mut whole = Config::limited(root);
        whole.shape.share_bytes = BOOT_SHARE;
        let booted = scripted(&whole, Vec::new());
        let within = &booted.verdicts.within_share;
        assert_eq!(within, &Verdict::Pass, "root {root}");
        let retained = &booted.verdicts.retained;
        assert_eq!(retained, &Verdict::Pass, "root {root}: the boot run");
        for (at, host) in [(4, H2), (5, H4)] {
            let boot = booted.shards[at].recoveries[0];
            let alone = (boot.host.get(), boot.share.bytes, boot.share.owners);
            assert_eq!(alone, (host, BOOT_SHARE, 1), "root {root} s{at}");
            let outside = (boot.read_bytes, boot.peak_bytes, boot.saturated);
            assert_eq!(outside, (16_384, 0, 0), "root {root} s{at}: {boot:?}");
            assert!(
                boot.sweep
                    .is_some_and(|(of, served)| of > 0 && of == served),
                "root {root} s{at}: {boot:?}"
            );
        }
    }
}

#[test]
fn the_limited_share_of_72_kib_passes_the_host_share_check_that_68_kib_fails_and_its_one_owner_part_refuses_none()
 {
    const SHARE: u64 = 73_728;
    const SMALLER: u64 = 69_632;
    const TAKEOVER: u64 = 65_536;
    const BOOT: u64 = 16_384;
    const PASS: u64 = 2 * 4_096;
    assert_eq!(2 * TAKEOVER + BOOT, 2 * SHARE);
    let h3_use = |report: &Report| {
        let mut used = report.evidence.host_use.iter();
        let h3 = used.find(|used| used.host.get() == H3).expect("H3's use");
        (h3.roles, h3.peak_bytes)
    };
    let h3_boot = |report: &Report| {
        let loads = &report.shards[3].recoveries;
        assert_eq!(loads.len(), 1, "s3 loads once, at its boot");
        let boot = loads[0];
        assert_eq!((boot.host.get(), boot.read_bytes), (H3, BOOT));
        assert_eq!(boot.pass_bytes, 0, "the boot's load omits no entry");
        boot
    };
    for root in [1, 2] {
        let limited = run_shared(&Config::limited(root)).expect("a run inside the limits");
        let within = &limited.verdicts.within_share;
        assert_eq!(within, &Verdict::Pass, "root {root}");
        assert_eq!(limited.credit(), Verdict::Pass, "root {root}");
        let loads = h3_takeovers(&limited);
        for (at, load) in loads.iter().enumerate() {
            let read = (load.share.bytes, load.read_bytes);
            assert_eq!(read, (SHARE, TAKEOVER), "root {root} s{at}");
            assert!(load.saturated > 0, "root {root} s{at}: {load:?}");
            assert!(
                matches!(load.pass_bytes, 0 | PASS),
                "root {root} s{at}: the read-back of a checkpoint of two units, or none: {load:?}"
            );
        }
        let passed: u64 = loads.iter().map(|load| load.pass_bytes).sum();
        let mut used = limited.evidence.host_use.iter();
        let h3 = used.find(|used| used.host.get() == H3).expect("H3's use");
        assert_eq!(h3.pass_bytes, passed, "root {root}");
        assert!(passed <= 2 * PASS, "root {root}");
        let met = oracles::meets_limiter(&loads);
        assert_eq!(met, Verdict::Pass, "root {root}");
        assert_eq!(h3_boot(&limited).share.owners, 3, "root {root}");
        assert_eq!(h3_use(&limited), (3, 2 * SHARE), "root {root}");

        let mut smaller = Config::limited(root);
        smaller.shape.share_bytes = SMALLER;
        let failed = run(&smaller).expect("a run inside the limits");
        let loads = h3_takeovers(&failed);
        for (at, load) in loads.iter().enumerate() {
            let read = (load.share.bytes, load.read_bytes);
            assert_eq!(read, (SMALLER, TAKEOVER), "root {root} s{at}");
            assert!(load.saturated > 0, "root {root} s{at}: {load:?}");
        }
        let met = oracles::meets_limiter(&loads);
        assert_eq!(met, Verdict::Pass, "root {root}");
        assert_eq!(h3_boot(&failed).share.owners, 3, "root {root}");
        assert_eq!(h3_use(&failed), (3, 2 * SHARE), "root {root}");
        let at_h3 = format!("host {H3} read 147456 of 69632");
        let reads = Verdict::Fail(oracles::READS, at_h3);
        assert_eq!(failed.verdicts.within_share, reads, "root {root}");
        assert_eq!(failed.credit(), reads, "root {root}");

        let whole = hostile(Config::limited(root), Plant::WholeShare, 3);
        assert_eq!(taken(&whole), [(1, H3), (2, H3), (3, H5)], "root {root}");
        let alone = [0, 1].map(|at| *whole.shards[at].recoveries.last().unwrap());
        for (at, load) in alone.iter().enumerate() {
            let part = (load.host.get(), load.share.bytes, load.share.owners);
            assert_eq!(part, (H3, SHARE, 1), "root {root} s{at}");
            let used = (load.read_bytes, load.saturated);
            assert_eq!(used, (TAKEOVER, 0), "root {root} s{at}: {load:?}");
        }
        let unrefused = "a recovery load met no share window whose limiter refused a charge";
        let at_h3 = format!("host {H3} share {SHARE} over 1");
        let met = oracles::meets_limiter(&alone);
        assert_eq!(met, Verdict::Fail(unrefused, at_h3), "root {root}");
        let boot = h3_boot(&whole);
        let unrefused = (boot.share.bytes, boot.share.owners, boot.saturated);
        assert_eq!(unrefused, (SHARE, 1, 0), "root {root}: {boot:?}");
        let at_h3 = format!("host {H3} roles 3 owners 1");
        let roles = Verdict::Fail(oracles::ROLES, at_h3);
        assert_eq!(whole.verdicts.within_share, roles, "root {root}");
    }
}

#[test]
fn a_publish_at_an_open_passes_only_where_its_load_omitted_an_entry_and_its_cut_holds_the_rest() {
    let report = passing(&Config::host_loss(1));
    let rows: Vec<_> = (report.evidence.opened.iter())
        .map(|row| (row.shard.get(), row.omitted))
        .collect();
    assert_eq!(
        rows,
        [(1, 1), (2, 1), (3, 1)],
        "each takeover's load omits object 1 and no other"
    );
    for row in &report.evidence.opened {
        let captures = &report.evidence.captures[(row.shard.get() - 1) as usize];
        assert_eq!((captures[0].0, captures[0].1), (row.restored, 8));
        assert_eq!((captures[1].0, captures[1].1), (row.named, 7));
    }
    assert_eq!(hosts::checkpoint_outcome(&report), None);
    let replaced = Some(Verdict::Fail(hosts::CHECKPOINT, "shard 1".to_owned()));
    let judged = |edit: &dyn Fn(&mut Report)| {
        let mut altered = report.clone();
        edit(&mut altered);
        hosts::checkpoint_outcome(&altered)
    };
    let unowed = |r: &mut Report| {
        r.evidence.opened[0].omitted = 0;
        r.evidence.captures[0][1].1 = 8;
    };
    assert_eq!(
        judged(&unowed),
        replaced,
        "a Publish at an open of all eight restored entries, with nothing omitted"
    );
    let unlanded = |r: &mut Report| r.evidence.captures[0][0].2 = None;
    assert_eq!(
        judged(&unlanded),
        replaced,
        "a restored checkpoint whose capture never landed"
    );
    let unrecorded = |r: &mut Report| {
        r.evidence.captures[0].pop();
    };
    assert_eq!(
        judged(&unrecorded),
        replaced,
        "a replaced checkpoint of no recorded capture"
    );
}

/// The host loss of root 1, played by `play`. The takeover's load leaves object 1 out by its page and restores the other
/// seven of eight. With `recorded`, shard 1's record also names a suffix that removes one of those ([`seeded_suffix`]).
fn at_an_open(
    recorded: bool,
    play: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
) -> Report {
    let config = Config::host_loss(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let _guards = super::guards(&config);
    if recorded {
        let cell = &mut fleet.cells[0];
        let (suffix, n, _) = seeded_suffix(&cell.world.a, cell.placement.shard);
        let (label, durable) = (first(n), true);
        let removal = super::super::Event::Evict { n, label, durable };
        cell.world.events.push(removal);
        let record = ShardRecord {
            cut: suffix.start,
            ancestry: records::Ancestry::new(&[suffix]).expect("one suffix"),
            ..cell.record_read()
        };
        commit_shard(&fleet, &record);
    }
    let played = fleet.play_script_with(draws, play);
    played.expect("a run inside the limits")
}

/// The checkpoint rule's word on a run of [`at_an_open`]: how many entries of the restored checkpoint shard 1's new one
/// lacks, or the failure.
fn word(report: &Report) -> Result<u32, Verdict> {
    let row = report.evidence.opened[0];
    assert_eq!(row.shard.get(), 1, "premise: the takeover published");
    hosts::checkpoint_outcome(report).map_or(Ok(row.omitted), Err)
}

/// [`at_an_open`] with shard 1's history changed by hand behind the run.
fn changed_by_hand(edit: impl FnOnce(&mut Cell)) -> Report {
    at_an_open(false, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        edit(&mut fleet.cells[0]);
        Ok(())
    })
}

fn laid(edit: impl FnOnce(&mut Cell)) -> Result<u32, Verdict> {
    word(&changed_by_hand(edit))
}

fn ungrounded() -> Result<u32, Verdict> {
    Err(Verdict::Fail(hosts::CHECKPOINT, "shard 1".to_owned()))
}

/// Makes the new checkpoint's row of object `of`, and the row of the load that restored it, one of object 1, which the
/// page that the load read holds.
fn stands_as_object_1(cell: &mut Cell, of: u8) {
    use super::super::{CUT, Event};
    let from = activated(cell);
    for (at, event) in cell.world.events.iter_mut().enumerate() {
        match event {
            Event::Captured { n, label, cut, .. } if *n == of && *cut != CUT => {
                (*n, *label) = (1, first(1));
            }
            Event::Restore { n, label, .. } if *n == of && at > from => {
                (*n, *label) = (1, first(1));
            }
            _ => {}
        }
    }
}

/// The place of the takeover's activation among the rows of `cell`.
fn activated(cell: &Cell) -> usize {
    let activation =
        |event: &super::super::Event| matches!(event, super::super::Event::Activate { .. });
    let at = cell.world.events.iter().rposition(activation);
    at.expect("the takeover")
}

/// Takes object `of` out of the new checkpoint, and where `unloaded`, out of the load ahead of it as well.
fn lose(cell: &mut Cell, of: u8, unloaded: bool) {
    use super::super::{CUT, Event};
    let from = activated(cell);
    let mut at = 0..;
    cell.world.events.retain(|event| {
        let behind = at.next().is_some_and(|at| at > from);
        match event {
            Event::Captured { n, cut, .. } => *n != of || *cut == CUT,
            Event::Restore { n, .. } => *n != of || !behind || !unloaded,
            _ => true,
        }
    });
}

/// The takeover's tenure fills object 10 behind its checkpoint, and its teardown joins the fill to that checkpoint.
fn fill_later<'w>(fleet: &mut Fleet<'_>, live: &mut Live<'w>) {
    let mut serving = live[0].take().expect("the takeover's tenure");
    assert!(serving.fill(&mut fleet.cells[0].world, 10));
    fleet.tear_down(0, serving);
}

/// The second run is the first without the row that tells of the removal.
#[test]
fn a_checkpoint_that_lacks_one_entry_by_its_page_and_one_by_its_removal_record_passes() {
    use super::super::Event;
    let judged = |recorded: bool| {
        let report = at_an_open(true, |fleet, live, slots| {
            fleet.run_hosts(live, slots)?;
            let removal = |event: &Event| matches!(event, Event::Evict { .. });
            let events = &mut fleet.cells[0].world.events;
            events.retain(|event| recorded || !removal(event));
            Ok(())
        });
        word(&report)
    };
    assert_eq!(judged(true), Ok(2));
    assert_eq!(judged(false), ungrounded());
}

/// The load and the new checkpoint lack object 2 as well, and one row tells of a removal. All are laid by hand: this host
/// loss leaves no removal record behind, and its boot tenure fills no object of the checkpoint again.
#[test]
fn a_removal_excuses_the_entry_of_its_own_label_and_no_later_one() {
    use super::super::{Event, Left};
    let judged = |behind_the_fill: bool, row: Event| {
        laid(|cell| {
            lose(cell, 2, true);
            let at = if behind_the_fill { activated(cell) } else { 0 };
            cell.world.events.insert(at, row);
            cell.invalidated.insert(2);
        })
    };
    let removed = |n: u8, a: u64| Event::Unanswered {
        n: 2,
        label: first(n),
        tenure: Tenure { g: 3, a },
        left: Some(Left::Removed { frozen: 0 }),
    };
    let (invalidated, fails) = (Event::Invalidate { n: 2, tenure: None }, ungrounded());
    assert_eq!(judged(true, removed(2, 10)), Ok(2), "its own");
    assert_eq!(judged(true, removed(3, 10)), fails, "another label's");
    assert_eq!(judged(true, removed(2, 6)), fails, "below the cut");
    assert_eq!(judged(false, removed(2, 10)), fails, "ahead of the fill");
    assert_eq!(judged(false, invalidated), fails, "ahead of the fill");
    let stands = laid(|cell| {
        let at = activated(cell);
        cell.world.events.insert(at, removed(2, 10));
    });
    assert_eq!(stands, fails, "its own, and the entry stands");
}

/// Rows changed by hand. In the first history the numbers fit: object 1 stands in the new checkpoint and object 3 is
/// lost. The page that holds object 1 at version 0 excuses no later version of it and no entry that no row publishes.
/// The boot tenure's fill of object 9, which the new checkpoint lacks, is the old one's from the row that joins it on,
/// wherever that row stands. Then each row adds one row to a checkpoint, like the one it holds of object 3, or takes out
/// the load's. Last, object 1 is filled again at version 0 behind its INVALIDATE. Its page holds both entries of it, and
/// the numbers count an object once.
#[test]
fn a_checkpoint_at_an_open_is_judged_by_its_entries_and_not_by_their_number() {
    use super::super::{CUT, Event};
    let edited = |edit: fn(&mut Event)| laid(|cell| cell.world.events.iter_mut().for_each(edit));
    let lost = laid(|cell| lose(cell, 3, true));
    assert_eq!(lost, ungrounded());
    let stands_for_a_lost_one = laid(|cell| stands_as_object_1(cell, 3));
    assert_eq!(stands_for_a_lost_one, ungrounded());
    let later = edited(|event| {
        if let Event::Captured { n: 1, version, .. } = event {
            *version = 1;
        }
    });
    assert_eq!(later, ungrounded());
    let unpublished = edited(|event| {
        if let Event::Publish { n: 1, label, .. } = event {
            *label = first(2);
        }
    });
    assert_eq!(unpublished, ungrounded());
    let joined = |ahead: bool| {
        laid(|cell| {
            cell.world.join_unit(9, 48, CUT);
            let at = activated(cell);
            cell.world.events[at..].rotate_right(usize::from(ahead));
        })
    };
    assert_eq!(joined(true), ungrounded(), "a lost fill");
    assert_eq!(joined(false), ungrounded(), "the same, joined late");
    let added = |old: bool, as_entry: (u8, crate::oracle::Label)| {
        laid(|cell| {
            let events = &mut cell.world.events;
            let like = |event: &Event| matches!(event, Event::Captured { n: 3, cut, .. } if (*cut == CUT) == old);
            let at = events.iter().position(like).expect("its row of object 3");
            let Event::Captured {
                units,
                cut,
                version,
                ..
            } = events[at]
            else {
                unreachable!("a capture's row")
            };
            let (n, label) = as_entry;
            let row = Event::Captured {
                n,
                label,
                units,
                cut,
                version,
            };
            events.insert(at, row);
        })
    };
    let own = (3, first(3));
    assert_eq!(added(false, own), ungrounded(), "twice in the new one");
    assert_eq!(added(true, own), ungrounded(), "twice in the old one");
    let revived = added(false, (1, first(1)));
    assert_eq!(revived, ungrounded(), "object 1 beside the seven");
    let unloaded = added(false, (3, first(2)));
    assert_eq!(unloaded, ungrounded(), "an entry no load restored");
    let left_out = laid(|cell| {
        let restored = |event: &Event| matches!(event, Event::Restore { n: 3, .. });
        let events = &mut cell.world.events;
        let at = events.iter().rposition(restored).expect("the takeover's");
        events.remove(at);
    });
    assert_eq!(left_out, ungrounded(), "an old entry its load left out");
    let filled_again = laid(|cell| {
        let (n, label, tenure) = (1, first(2), None);
        let at = activated(cell);
        let row = Event::Captured {
            n,
            label,
            units: (48, 48),
            cut: CUT,
            version: 0,
        };
        let fill = Event::Publish { n, label, tenure };
        cell.world.events.splice(at..at, [fill, row]);
    });
    assert_eq!(filled_again, ungrounded(), "two entries of object 1");
}

/// [`at_an_open`] with a fill in the lost journal, the load's replay under `plant`, and `then` behind the run. The boot
/// tenure's fill of object 9 is durable ahead of the loss, and the crash joins it to no checkpoint. The load brings it
/// back. Object 4's removal is on its page alone, so the load leaves the object out and owes a checkpoint.
fn lost_fill(
    plant: Option<crate::storage::DeltaReplayPlant>,
    then: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>),
) -> Report {
    at_an_open(false, |fleet, live, slots| {
        for _ in 0..2 {
            let now = fleet.round * ROUND_US * 1_000;
            let boot = live[0].as_ref().expect("the boot tenure");
            crate::storage::owner_fixture::set_clock(boot.storage, &[Some(now)]);
            fleet.turn(live);
        }
        fleet.also_invalidated = vec![4];
        fleet.invalidate_each(live, 0);
        crate::storage::DELTA_REPLAY_PLANT.set(plant);
        let ran = fleet.run_hosts(live, slots);
        crate::storage::DELTA_REPLAY_PLANT.set(None);
        ran?;
        let held = 6 + usize::from(plant.is_none());
        assert_eq!(fleet.cells[0].captures()[1].1, held, "premise");
        then(fleet, live);
        Ok(())
    })
}

/// With the rows of the fill changed by hand, the load and the new checkpoint hold object 1 in its place, which the load
/// had to leave out. With its row in the new checkpoint taken out, that checkpoint loses what its load brought back.
#[test]
fn a_checkpoint_at_an_open_that_holds_a_fill_of_the_lost_journal_passes() {
    let changed =
        |edit: fn(&mut Cell)| word(&lost_fill(None, |fleet, _| edit(&mut fleet.cells[0])));
    assert_eq!(changed(|_| ()), Ok(2));
    assert_eq!(changed(|cell| stands_as_object_1(cell, 9)), ungrounded());
    assert_eq!(changed(|cell| lose(cell, 9, false)), ungrounded());
}

/// The load drops the lost journal's fill, under the plant of a replay that applies no INSERT. The history publishes the
/// fill and neither checkpoint holds it. A later fill is joined to the new checkpoint, so the numbers do not fit, and no
/// other rule asks for the fill.
#[test]
fn control_a_fill_of_the_lost_journal_that_the_load_drops_fails_beside_a_later_fill() {
    let drops = crate::storage::DeltaReplayPlant::DropInserts;
    let dropped = lost_fill(Some(drops), fill_later);
    assert_eq!(word(&dropped), ungrounded());
    assert_eq!(Err(dropped.credit()), ungrounded());
}

/// Where the rule at an open and the history oracle judge one entry. The load brings back the lost journal's fill, which
/// no checkpoint of the history holds: the rule passes it, and the oracle fails the run. The other rows are laid by hand
/// and fail by both: nothing publishes that fill, nothing invalidates the entry that its page leaves out, and an
/// INVALIDATE ended an entry that the load brought back.
#[test]
fn an_entry_at_an_open_without_its_row_fails_the_run_by_the_history_oracle() {
    use super::super::Event;
    let fails = |words| Verdict::Fail(words, "shard 1".to_owned());
    let unjoined = lost_fill(None, |_, _| ());
    assert_eq!(word(&unjoined), Ok(2));
    let words = "a recovery restored an entry its cut never captured";
    assert_eq!(unjoined.credit(), fails(words));
    let unpublished = lost_fill(None, |fleet, _| {
        let published = |event: &Event| matches!(event, Event::Publish { n: 9, .. });
        let events = &mut fleet.cells[0].world.events;
        events.retain(|event| !published(event));
    });
    assert_eq!(word(&unpublished), ungrounded());
    let words = "a recorded restore of a version never published";
    assert_eq!(unpublished.credit(), fails(words));

    assert_eq!(changed_by_hand(|_| ()).credit(), Verdict::Pass);
    let uninvalidated = changed_by_hand(|cell| {
        let invalidated = |event: &Event| matches!(event, Event::Invalidate { n: 1, .. });
        cell.world.events.retain(|event| !invalidated(event));
    });
    assert_eq!(word(&uninvalidated), ungrounded());
    let words = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(uninvalidated.credit(), fails(words));
    let revived = changed_by_hand(|cell| {
        let at = activated(cell);
        let invalidated = Event::Invalidate { n: 3, tenure: None };
        cell.world.events.insert(at, invalidated);
    });
    assert_eq!(word(&revived), ungrounded());
    let words = "a recorded restore of a covered version";
    assert_eq!(revived.credit(), fails(words));
}

/// The later fill makes up for no entry: in the second run object 3 is taken out of the load and the new checkpoint by
/// hand, and the numbers fit. The boot tenure's fill of object 9 never reached the media, so no load owes it. In the
/// third run a row tells of a lost volume, whose blocks are gone, so nothing shows that the fill did not land.
#[test]
fn a_fill_joined_to_the_new_checkpoint_behind_its_publication_is_no_entry_of_it() {
    let judged = |edit: fn(&mut Cell)| {
        let report = at_an_open(false, |fleet, live, slots| {
            fleet.run_hosts(live, slots)?;
            fill_later(fleet, live);
            let held = fleet.cells[0].captures()[1].1;
            assert_eq!(held, 8, "premise: the fill beside seven of the eight");
            edit(&mut fleet.cells[0]);
            Ok(())
        });
        word(&report)
    };
    assert_eq!(judged(|_| ()), Ok(1));
    assert_eq!(judged(|cell| lose(cell, 3, true)), ungrounded());
    let replaced = |cell: &mut Cell| cell.world.events.insert(0, super::super::Event::VolumeLost);
    assert_eq!(judged(replaced), ungrounded());
}

/// The omitted entries of the Publish at an open of a seeded cell's takeover that captures all eight entries it
/// restored, with an INVALIDATE that no client read an acknowledgment of between its activation and its capture where
/// `between` holds what that one left. `None` where the cell counts the capture as one behind a change.
fn omitted_behind(between: Option<Option<Left>>) -> Option<u32> {
    const NEXT: Tenure = Tenure { g: 3, a: 12 };
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    let mut cell = fleet.cells.into_iter().next().expect("a cell");
    let (seeded, source) = cell.world.cuts[0];
    cell.world.events.push(Event::Activate {
        tenure: NEXT,
        cut: Some(source),
    });
    cell.world
        .events
        .extend(between.map(|left| Event::Unanswered {
            n: 1,
            label: first(1),
            tenure: NEXT,
            left,
        }));
    let named = crate::failover::records::NamedCheckpoint {
        session: degraded::fence_of(NEXT),
        ..seeded
    };
    let cut = cell.world.cut_of(named);
    cell.world.record_cut(named, cut);
    let captured = (1..=8).map(|n| Event::Captured {
        n,
        label: first(n),
        units: (0, 0),
        cut,
        version: 0,
    });
    cell.world.events.extend(captured);
    let opened = cell.opened();
    assert!(opened.iter().all(|row| row.named == named), "{opened:?}");
    assert!(opened.len() <= 1, "{opened:?}");
    opened.first().map(|row| row.omitted)
}

/// An INVALIDATE that left neither an exclusion on a coverage page nor a removal record takes no entry out, so a
/// checkpoint that replaces the restored one behind it and omits nothing fails the checkpoint rule, as it does with no
/// INVALIDATE ahead of it. Behind one that left either, the capture follows a change, and the rule asks nothing of it.
#[test]
fn an_invalidate_that_left_nothing_excuses_no_publish_at_an_open() {
    let report = passing(&Config::host_loss(1));
    let judged = |between| {
        let mut altered = report.clone();
        altered.evidence.captures[0][1].1 = 8;
        match omitted_behind(between) {
            Some(omitted) => altered.evidence.opened[0].omitted = omitted,
            None => drop(altered.evidence.opened.remove(0)),
        }
        hosts::checkpoint_outcome(&altered)
    };
    let replaced = Some(Verdict::Fail(hosts::CHECKPOINT, "shard 1".to_owned()));
    assert_eq!(judged(None), replaced, "no INVALIDATE");
    assert_eq!(judged(Some(None)), replaced, "no evidence");
    assert_eq!(judged(Some(Some(Left::Neither))), replaced, "neither");
    assert_eq!(judged(Some(Some(Left::Covered))), None, "a page");
    let removed = Left::Removed { frozen: 1 };
    assert_eq!(judged(Some(Some(removed))), None, "a removal record");
}

/// The limiter's control: under plant `IgnoredShare` (code 95) storage's limiter admits every charge, so H3's
/// two overlapping takeover loads of the limited shape meet no share window whose limiter refused a charge, where
/// the unplanted run's both do, and the limiter check fails by its rule. The host-share check, which sums loads
/// against twice the share, still passes, and the hostile run earns no credit.
#[test]
fn a_limiter_that_admits_every_charge_meets_no_refused_window_on_the_limited_shape() {
    let unrefused = "a recovery load met no share window whose limiter refused a charge";
    let report =
        run(&Config::limited(1).hostile(Plant::IgnoredShare, 3)).expect("a run inside the limits");
    assert!(
        report.planted,
        "the bypass admitted a charge above its room"
    );
    assert!(report.hosts.overlapped >= 1, "{}", report.summary());
    let loads = h3_takeovers(&report);
    for (at, recovery) in loads.iter().enumerate() {
        assert_eq!(recovery.share.bytes, 73_728, "s{at}");
        assert_eq!(
            recovery.saturated, 0,
            "s{at} met a refused window under the bypass: {recovery:?}"
        );
    }
    let at_host = format!("host {H3} share 73728 over 3");
    assert_eq!(
        oracles::meets_limiter(&loads),
        Verdict::Fail(unrefused, at_host)
    );
    assert_eq!(report.verdicts.within_share, Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Unrun(super::HOSTILE));
}

/// Plant `IgnoredShare` changes a run from the first charge its bypass admits above its room. Under the 4 MiB share
/// the host loss's loads fit every window, so the armed bypass admits no such charge and the run reads unplanted,
/// where the limited shape's run reads planted. The report reads the bypass record of its own plant alone: a record
/// another armed bypass left set on the thread plants nothing in a later run under the plant, whose arming clears
/// it, and nothing in a run without the plant.
#[test]
fn a_limiter_bypass_that_admits_no_charge_above_its_room_leaves_the_run_unplanted() {
    let bypassed = || crate::storage::BYPASSED_SHARE.with(std::cell::Cell::get);
    crate::storage::BYPASSED_SHARE.with(|bypassed| bypassed.set(true));
    let fitted = run(&Config::host_loss(1).hostile(Plant::IgnoredShare, 3));
    let fitted = fitted.expect("a run inside the limits");
    assert!(!bypassed(), "every charge fitted its room");
    assert!(!fitted.planted, "{}", fitted.summary());
    assert_eq!(fitted.credit(), Verdict::Unrun(super::HOSTILE));
    crate::storage::BYPASSED_SHARE.with(|bypassed| bypassed.set(true));
    let unplanted = run(&Config::host_loss(1));
    crate::storage::BYPASSED_SHARE.with(|bypassed| bypassed.set(false));
    let unplanted = unplanted.expect("a run inside the limits");
    assert!(!unplanted.planted, "{}", unplanted.summary());
}

/// Each shard's owner, by member index, after the drawn `rounds` ran from the boot placement, as the draw's slot
/// ledger moves it. A loss, a pause, an isolation and a loss with an unknown takeover reply clear their host's
/// standby roles and hand each shard it owns to the shard's standby. A restart with an unknown bump reply hands each
/// shard its host owns to the shard's standby. A stall targets a shard and holds its owner's restart, so each shard
/// that owner holds at that round passes to its standby. A shard that changed owner names no standby, and no other
/// kind moves an owner.
fn owners_after(topology: &super::topology::Topology, rounds: &[super::cycles::Drawn]) -> Vec<u64> {
    use super::cycles::Kind;
    let placements = topology.placements.iter();
    let mut owner: Vec<u64> = placements.clone().map(|p| p.owner as u64).collect();
    let mut standby: Vec<Option<u64>> = placements.map(|p| Some(p.standby as u64)).collect();
    for &(kind, target) in rounds {
        let lost = matches!(
            kind,
            Kind::Loss | Kind::Pause | Kind::Isolation | Kind::LossUnknown
        );
        let member = match kind {
            Kind::Stall => owner[target as usize],
            Kind::RestartUnknown => target,
            _ if lost => target,
            _ => continue,
        };
        for at in 0..owner.len() {
            if lost && standby[at] == Some(member) {
                standby[at] = None;
            }
            if owner[at] == member {
                owner[at] = standby[at].take().expect("a known standby");
            }
        }
    }
    owner
}

/// A drawn loss, pause or isolation is a fault its standbys take over, so its target owns a shard when the round
/// is drawn. Before a script's first such round a shard changes owner only when an unknown restart reply or a stall
/// hands the owner's shards to their standbys, or when an unknown takeover reply's loss hands them over; the test replays
/// those hand-overs from the boot placement ([`owners_after`]), and on each of 64 roots the first such round targets
/// a host that owns a shard at that round. Some of the roots hand a shard over before that round.
#[test]
fn a_drawn_loss_pause_or_isolation_targets_a_host_that_owns_a_shard() {
    use super::cycles::Kind;
    use super::topology::Topology;
    let mut handed_over = 0;
    for root in 1..=64 {
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
        let drawn = super::cycles::Kinds::DRAWN;
        let (_, rounds) = super::cycles::draw(
            (
                &topology,
                &super::roster::Roster::shaped(&Config::large(root).shape),
            ),
            &mut draws,
            drawn,
        )
        .expect("a drawn script");
        let handed = |kind: Kind| matches!(kind, Kind::Loss | Kind::Pause | Kind::Isolation);
        let Some(first) = rounds.iter().position(|(kind, _)| handed(*kind)) else {
            continue;
        };
        let (kind, target) = rounds[first];
        let owner = owners_after(&topology, &rounds[..first]);
        let boot = topology.placements.iter().map(|p| p.owner as u64);
        handed_over += (owner.iter().zip(boot))
            .filter(|(now, boot)| *now != boot)
            .count();
        assert!(
            owner.contains(&target),
            "root {root}: {} of member {target}, which owns no shard at round {first}",
            kind.name()
        );
    }
    assert!(handed_over > 0, "no root hands a shard over first");
}

/// A drawn volume loss leaves its zone's hosts and volumes out of every later round, and lands on a shard whose boot
/// tenure serves. On 64 roots of each kind set the long-run rows draw (the drawn kinds, and those with link delays or
/// with device errors beside them), no round after the loss loses a second volume, restarts, loses, pauses, isolates,
/// cuts or delays a host of the loss's zone, loses the zone, or stalls, impairs or errors a volume in it, and no
/// earlier round restarted, lost, paused or isolated the lost shard's boot owner, stalled or errored the lost shard's
/// volume, or lost its zone. The sets reach a link delay after a loss and a window of device errors before and after
/// one.
#[test]
fn a_drawn_volume_loss_leaves_its_zone_hosts_and_volumes_out_of_every_later_round() {
    use super::cycles::{DELAY_KINDS, ERROR_KINDS, Kind, Kinds};
    use super::topology::Topology;
    let sets = [Kinds::DRAWN, DELAY_KINDS, ERROR_KINDS];
    let (mut delayed_after, mut errored_before, mut errored_after) = (0, 0, 0);
    for drawn in sets {
        let mut losses = 0;
        for root in 1..=64 {
            let mut draws = Draws::record(root);
            let topology =
                Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
            let (_, rounds) = super::cycles::draw(
                (
                    &topology,
                    &super::roster::Roster::shaped(&Config::large(root).shape),
                ),
                &mut draws,
                drawn,
            )
            .expect("a drawn script");
            let Some(at) = rounds
                .iter()
                .position(|(kind, _)| *kind == Kind::VolumeLoss)
            else {
                continue;
            };
            losses += 1;
            let lost = rounds[at].1 as usize;
            let zone = topology.placements[lost].zone;
            let owner = topology.placements[lost].owner as u64;
            for &(kind, target) in &rounds[..at] {
                errored_before += usize::from(kind == Kind::DeviceError);
                let moved = match kind {
                    Kind::Restart
                    | Kind::RestartOutage
                    | Kind::RestartUnknown
                    | Kind::LossUnknown
                    | Kind::Loss
                    | Kind::Pause
                    | Kind::Isolation => target == owner,
                    Kind::Stall | Kind::DeviceError => target as usize == lost,
                    Kind::ZoneLoss => target == u64::from(zone.0),
                    _ => false,
                };
                assert!(
                    !moved,
                    "root {root}: {} before the loss of cell {lost}",
                    kind.name()
                );
            }
            for &(kind, target) in &rounds[at + 1..] {
                delayed_after += usize::from(kind == Kind::LinkDelay);
                errored_after += usize::from(kind == Kind::DeviceError);
                let inside = match kind {
                    Kind::Restart
                    | Kind::RestartOutage
                    | Kind::RestartUnknown
                    | Kind::LossUnknown
                    | Kind::Loss
                    | Kind::Pause
                    | Kind::Isolation
                    | Kind::LinkDrop
                    | Kind::LinkDelay => topology.members[target as usize].zone == zone,
                    Kind::Stall | Kind::VolumeImpair | Kind::DeviceError => {
                        topology.placements[target as usize].zone == zone
                    }
                    Kind::ZoneLoss => target == u64::from(zone.0),
                    // The draw admits one volume loss a run, whatever the zone of a second.
                    Kind::VolumeLoss => true,
                    _ => false,
                };
                assert!(
                    !inside,
                    "root {root}: {}:{target} after the loss in zone {zone:?}",
                    kind.name()
                );
            }
        }
        assert!(
            losses > 8,
            "the draw placed {losses} volume losses on 64 roots of {drawn:?}"
        );
    }
    assert!(
        delayed_after > 0 && errored_before > 0 && errored_after > 0,
        "delays after {delayed_after}, errors before {errored_before} and after {errored_after}"
    );
}

/// The drawn kinds act on what they target: a link drop cuts its host from the next host of its zone by member index,
/// the first when its host is the last, which one root at least draws, and heals after `LINK_ROUNDS`; a link delay
/// delays its host's links to every other host; an impairment names its cell under an empty scope and heals after
/// `IMPAIRED_ROUNDS`; and a volume loss names its cell with the impairment of the first other cell of its zone and a
/// release of its own receipt, three episodes of an empty scope and a heal of `None`. A link drop, an impairment and
/// a loss's impairment and loss each fire at their round's first round; the loss's release fires when a predicate
/// over the fleet holds, which `a_drawn_loss_release_is_due_on_the_loss_clock_and_never_on_an_impairments` calls.
#[test]
fn the_link_and_volume_kinds_act_on_their_targets() {
    use super::cycles::{DELAY_KINDS, FIRST_ROUND, Kind, LINK_ROUNDS, SPAN_ROUNDS};
    use super::topology::Topology;
    let (mut seen, mut wrapped) = (std::collections::BTreeSet::new(), 0);
    for root in 1..=64 {
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
        let (episodes, rounds) = super::cycles::draw(
            (
                &topology,
                &super::roster::Roster::shaped(&Config::large(root).shape),
            ),
            &mut draws,
            DELAY_KINDS,
        )
        .expect("a drawn script");
        let mut at = 0;
        for (round, &(kind, target)) in rounds.iter().enumerate() {
            let of = &episodes[at..at + kind.episodes()];
            at += kind.episodes();
            let member = target as usize;
            let what = format!("{} of {target} on root {root}", kind.name());
            // Each kind judged here fires at its round's first round: a crash kind alone draws an offset.
            let first = FIRST_ROUND + round as u64 * SPAN_ROUNDS;
            let timed = |episode: &Episode| match episode.trigger {
                Trigger::AtTime(time) => Some(time),
                _ => None,
            };
            match kind {
                Kind::LinkDrop => {
                    let zone = topology.members[member].zone;
                    let mut others = (0..topology.members.len())
                        .filter(|&m| m != member && topology.members[m].zone == zone);
                    let first_of_zone = others.clone().next();
                    let next = others.find(|&m| m > member).or(first_of_zone);
                    let next = next.expect("another host of the zone");
                    wrapped += usize::from(next < member);
                    assert_eq!(of[0].scope, [member], "{what}");
                    assert_eq!(of[0].action, Action::Drop(vec![next]), "{what}");
                    assert_eq!(of[0].heal, Some(LINK_ROUNDS), "{what}");
                    assert_eq!(timed(&of[0]), Some(first), "{what}");
                }
                Kind::LinkDelay => {
                    assert_eq!(of[0].scope, [member]);
                    let others: Vec<usize> = (0..topology.members.len())
                        .filter(|&m| m != member)
                        .collect();
                    assert_eq!(of[0].action, Action::Delay(others, 1));
                }
                Kind::VolumeImpair => {
                    assert_eq!(of[0].action, Action::Impair(member), "{what}");
                    assert!(of[0].scope.is_empty(), "{what}");
                    assert_eq!(of[0].heal, Some(hosts::IMPAIRED_ROUNDS), "{what}");
                    assert_eq!(timed(&of[0]), Some(first), "{what}");
                }
                Kind::VolumeLoss => {
                    let beside = (0..topology.placements.len())
                        .find(|&o| {
                            o != member
                                && topology.placements[o].zone == topology.placements[member].zone
                        })
                        .expect("a shard beside");
                    let actions: Vec<&Action> = of.iter().map(|e| &e.action).collect();
                    assert_eq!(
                        actions,
                        [
                            &Action::Impair(beside),
                            &Action::LoseVolume(member),
                            &Action::Release(member)
                        ]
                    );
                    for (n, episode) in of.iter().enumerate() {
                        assert!(episode.scope.is_empty(), "{what}: episode {n}");
                        assert_eq!(episode.heal, None, "{what}: episode {n}");
                    }
                    assert_eq!(
                        timed(&of[0]),
                        Some(first),
                        "the impairment beside the {what}"
                    );
                    assert_eq!(timed(&of[1]), Some(first), "the {what}");
                    let release = matches!(of[2].trigger, Trigger::When(_));
                    assert!(release, "the release of the {what}");
                }
                _ => continue,
            }
            seen.insert(kind);
        }
        assert_eq!(at, episodes.len());
    }
    let kinds = [
        Kind::LinkDrop,
        Kind::LinkDelay,
        Kind::VolumeImpair,
        Kind::VolumeLoss,
    ];
    assert!(kinds.iter().all(|kind| seen.contains(kind)), "{seen:?}");
    assert!(wrapped > 0, "no root drops a link of its zone's last host");
}

/// The background workload's FILL and fresh INVALIDATE objects lie above the checkpoint objects and above the FILL
/// of every return of a shard, which counts up from `objects + 2`, and are distinct across the drawn spans.
#[test]
fn the_background_objects_lie_above_every_return_fill() {
    let objects = Config::large(1).shape.objects;
    let mut keys = std::collections::BTreeSet::new();
    for span in 0..super::cycles::ROUNDS {
        let (fill, invalidate) = super::cycles::background_objects(span);
        assert!(keys.insert(fill) && keys.insert(invalidate), "span {span}");
    }
    let returns = super::cycles::ROUNDS * super::cycles::SLOTS_PER_HOST;
    let lowest = *keys.first().expect("a key");
    assert!(
        usize::from(objects) + 1 + returns < usize::from(lowest),
        "a return's fill reaches the background objects from {lowest}"
    );
}

/// Each round of a composed kind draws its host's crash and its store fault at one time: the start of the round's
/// span plus one of the crash offsets ([`OFFSETS`](super::cycles::OFFSETS)). The crash heals after the kind's down
/// rounds. The fault is an outage window on the host's owner processes, or an unknown reply armed on the restarting
/// host or on the standby that takes the lost host's first shard. A loss with an unknown takeover reply targets a host
/// whose every shard names a standby, and a shard that changed owner names none, so the target owns its boot shards
/// alone and its taker is the first one's boot standby. On 64 roots of each kind every round of the kind is judged,
/// and one at least follows a round of more than one episode, so its episodes lie past its round's index. Over the
/// roots each kind with an unknown reply arms a write that commits and a write that does not.
#[test]
fn each_composed_kind_draws_a_crash_and_its_store_fault_at_one_time() {
    use super::cycles::{FIRST_ROUND, Kind, Kinds, LOSS_ROUNDS, OFFSETS, SPAN_ROUNDS};
    use super::restarting::{DOWN_ROUNDS, owner_actor};
    use super::topology::Topology;
    let time = |episode: &Episode| match episode.trigger {
        Trigger::AtTime(at) => Some(at),
        _ => None,
    };
    for composed in [Kind::RestartOutage, Kind::RestartUnknown, Kind::LossUnknown] {
        let (mut judged, mut shifted) = (0, 0);
        let mut commits = BTreeSet::new();
        for root in 1..=64 {
            let mut draws = Draws::record(root);
            let topology =
                Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
            let drawn = Kinds::DRAWN.with(composed);
            let (episodes, rounds) = super::cycles::draw(
                (
                    &topology,
                    &super::roster::Roster::shaped(&Config::large(root).shape),
                ),
                &mut draws,
                drawn,
            )
            .expect("a drawn script");
            let fired = |rounds: &[(Kind, u64)]| -> usize {
                rounds.iter().map(|(kind, _)| kind.episodes()).sum()
            };
            assert_eq!(episodes.len(), fired(&rounds), "root {root}");
            for (round, &(kind, target)) in rounds.iter().enumerate() {
                if kind != composed {
                    continue;
                }
                judged += 1;
                let target = target as usize;
                let first = fired(&rounds[..round]);
                shifted += usize::from(first > round);
                let (crash, fault) = (&episodes[first], &episodes[first + 1]);
                let name = composed.name();
                let what = format!("{name} of member {target} at round {round} on root {root}");
                assert!(
                    time(crash).is_some() && time(crash) == time(fault),
                    "{what}"
                );
                let base = FIRST_ROUND + round as u64 * SPAN_ROUNDS;
                assert!(
                    (OFFSETS.iter()).any(|offset| time(crash) == Some(base + offset)),
                    "{what}: {:?} outside the offsets from {base}",
                    time(crash)
                );
                assert_eq!(
                    (&crash.scope, &crash.action),
                    (&vec![target], &Action::Crash),
                    "{what}"
                );
                let (down, scope, heal) = match composed {
                    Kind::RestartOutage => {
                        let window = Some(super::degraded::FAULT_ROUNDS);
                        (DOWN_ROUNDS, owner_actor(target) as usize, window)
                    }
                    Kind::RestartUnknown => (DOWN_ROUNDS, target, None),
                    _ => {
                        let mut owned = topology.placements.iter().filter(|p| p.owner == target);
                        let taker = owned.next().expect("an owned shard").standby;
                        (LOSS_ROUNDS, taker, None)
                    }
                };
                assert_eq!(crash.heal, Some(down), "{what}");
                assert_eq!((&fault.scope, fault.heal), (&vec![scope], heal), "{what}");
                match (composed, &fault.action) {
                    (Kind::RestartOutage, action) => assert_eq!(*action, Action::Outage, "{what}"),
                    (_, Action::RestartArm(Arm::Timeout { commit })) => {
                        commits.insert(*commit);
                    }
                    (_, action) => panic!("{what}: {action:?}"),
                }
            }
        }
        assert!(judged > 0, "{} judged on no root of 64", composed.name());
        assert!(
            shifted > 0,
            "no round of {} follows a round of more than one episode",
            composed.name()
        );
        let outcomes = match composed {
            Kind::RestartOutage => BTreeSet::new(),
            _ => BTreeSet::from([false, true]),
        };
        assert_eq!(
            commits,
            outcomes,
            "the commits of {}'s unknown writes",
            composed.name()
        );
    }
}

/// The reconciler crash, a kind of [`Kinds::DRAWN`](super::cycles::Kinds::DRAWN), and every kind outside that set
/// other than the composed kinds draw one episode at its round's first round: a reconciler crash of its zone's
/// reconciler with no heal, a delay of one round on the links between its host and every other host, healed after
/// `LINK_ROUNDS`, and a window of device errors on its cell's volume, healed after `ERROR_ROUNDS`. A kind with no
/// expectation here fails the test, and each kind is judged on at least one root of 64. The list holds the
/// reconciler crash once whether or not `Kinds::DRAWN` holds it.
#[test]
fn the_reconciler_crash_and_each_held_out_standalone_kind_draw_one_episode() {
    use super::cycles::{FIRST_ROUND, Kind, Kinds, LINK_ROUNDS, SPAN_ROUNDS};
    use super::topology::Topology;
    let composed = [Kind::RestartOutage, Kind::RestartUnknown, Kind::LossUnknown];
    let standalone = (Kind::ALL.into_iter()).filter(|kind| {
        *kind == Kind::ReconcilerCrash || !Kinds::DRAWN.contains(*kind) && !composed.contains(kind)
    });
    let mut kinds = 0;
    for kind in standalone {
        kinds += 1;
        let mut judged = 0;
        for root in 1..=64 {
            let mut draws = Draws::record(root);
            let topology =
                Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
            let drawn = Kinds::DRAWN.with(kind);
            let (episodes, rounds) = super::cycles::draw(
                (
                    &topology,
                    &super::roster::Roster::shaped(&Config::large(root).shape),
                ),
                &mut draws,
                drawn,
            )
            .expect("a drawn script");
            let firsts: Vec<usize> = (rounds.iter())
                .scan(0, |next, (of, _)| {
                    let first = *next;
                    *next += of.episodes();
                    Some(first)
                })
                .collect();
            let total: usize = rounds.iter().map(|(of, _)| of.episodes()).sum();
            assert_eq!(episodes.len(), total, "root {root}");
            for (round, &(of, target)) in rounds.iter().enumerate() {
                if of != kind {
                    continue;
                }
                judged += 1;
                let target = target as usize;
                let what = format!("{} of {target} on root {root}", kind.name());
                assert_eq!(of.episodes(), 1, "{what}");
                let (scope, action, heal) = match kind {
                    Kind::ReconcilerCrash => {
                        let zones = topology.members.iter().map(|member| member.zone.0);
                        let zones = usize::from(zones.max().expect("a member"));
                        assert!((1..=zones).contains(&target), "{what}");
                        (Vec::new(), Action::ReconcilerCrash(target - 1), None)
                    }
                    Kind::LinkDelay => {
                        let others = (0..topology.members.len()).filter(|&m| m != target);
                        let delay = Action::Delay(others.collect(), 1);
                        (vec![target], delay, Some(LINK_ROUNDS))
                    }
                    Kind::DeviceError => {
                        let errors = Action::DeviceError(target);
                        (Vec::new(), errors, Some(super::cycles::ERROR_ROUNDS))
                    }
                    other => panic!("{} is judged with no expectation", other.name()),
                };
                let episode = &episodes[firsts[round]];
                let at = FIRST_ROUND + round as u64 * SPAN_ROUNDS;
                assert!(
                    matches!(episode.trigger, Trigger::AtTime(time) if time == at),
                    "{what}"
                );
                assert_eq!(
                    (&episode.scope, &episode.action, episode.heal),
                    (&scope, &action, heal),
                    "{what}"
                );
            }
        }
        assert!(judged > 0, "{} judged on no root of 64", kind.name());
    }
    assert_eq!(
        kinds, 3,
        "the reconciler crash and the held-out standalone kinds"
    );
}

/// A scripted crash of the tiny fleet's one reconciler, with no other fault: the running loop drops and the crash
/// counts once, a second crash episode that fires while the reconciler is down drops nothing, the loop starts again
/// once after `RESTART_ROUNDS`, and the run settles with credit pass. The same fleet with no script counts no crash
/// and no restart.
#[test]
fn a_scripted_reconciler_crash_drops_the_running_loop_once_and_the_loop_restarts() {
    let crash = |at| Episode {
        trigger: Trigger::AtTime(at),
        scope: Vec::new(),
        action: Action::ReconcilerCrash(0),
        heal: None,
    };
    let config = Config::tiny_settle(1);
    let quiet = scripted(&config, Vec::new());
    assert_eq!(
        (quiet.cycles.reconciler_crashes, quiet.recon.restarts),
        (0, 0),
        "{}",
        quiet.summary()
    );
    let report = scripted(&config, vec![crash(40), crash(41)]);
    assert!(
        report.hosts.fired.iter().all(Option::is_some),
        "{:?}",
        report.hosts.fired
    );
    assert_eq!(
        (report.cycles.reconciler_crashes, report.recon.restarts),
        (1, 1),
        "{}",
        report.summary()
    );
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// A drawn restart under a store outage or with an unknown bump reply restarts the tenures its target holds, so the
/// target owns a shard when the round is drawn: by the owners the draw's ledger names after the hand-overs of the
/// rounds before it ([`owners_after`]), which a boot owner that handed its shards over is not among. On 64 roots of
/// each kind every round of the kind is judged, and one at least follows a hand-over.
#[test]
fn a_composed_restart_targets_a_host_that_owns_a_shard() {
    use super::cycles::{Kind, Kinds};
    use super::topology::Topology;
    for composed in [Kind::RestartOutage, Kind::RestartUnknown] {
        let (mut judged, mut handed_over) = (0, 0);
        for root in 1..=64 {
            let mut draws = Draws::record(root);
            let topology =
                Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
            let drawn = Kinds::DRAWN.with(composed);
            let (_, rounds) = super::cycles::draw(
                (
                    &topology,
                    &super::roster::Roster::shaped(&Config::large(root).shape),
                ),
                &mut draws,
                drawn,
            )
            .expect("a drawn script");
            let boot = owners_after(&topology, &[]);
            for (round, &(kind, target)) in rounds.iter().enumerate() {
                if kind != composed {
                    continue;
                }
                judged += 1;
                let owners = owners_after(&topology, &rounds[..round]);
                handed_over += usize::from(owners != boot);
                assert!(
                    owners.contains(&target),
                    "root {root}: {} of member {target}, which owns no shard at round {round}",
                    composed.name()
                );
            }
        }
        assert!(judged > 0, "{} judged on no root of 64", composed.name());
        assert!(
            handed_over > 0,
            "no round of {} follows a hand-over",
            composed.name()
        );
    }
}

/// A drawn restart beside a store outage faults the owner processes of a host the draw's ledger knows to own a
/// shard, so it targets no host that a restart with an unknown bump reply left of uncertain owner: neither that
/// restart's host nor a standby of its shards, which the ledger names their owner while the restarted host may
/// still be. A restart with an unknown bump reply targets a host that owns its boot shards alone, each with its boot
/// standby, so the test replays the uncertain hosts from the boot placement. On 64 roots every round of the kind is
/// judged, and one at least follows a restart with an unknown bump reply.
#[test]
fn a_restart_beside_a_store_outage_targets_no_host_an_unknown_bump_reply_left_uncertain() {
    use super::cycles::{Kind, Kinds};
    use super::topology::Topology;
    let (mut judged, mut followed) = (0, 0);
    for root in 1..=64 {
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
        let drawn = Kinds::DRAWN.with(Kind::RestartOutage);
        let (_, rounds) = super::cycles::draw(
            (
                &topology,
                &super::roster::Roster::shaped(&Config::large(root).shape),
            ),
            &mut draws,
            drawn,
        )
        .expect("a drawn script");
        let mut uncertain = BTreeSet::new();
        for (round, &(kind, target)) in rounds.iter().enumerate() {
            let target = target as usize;
            match kind {
                Kind::RestartUnknown => {
                    let owned = topology.placements.iter().filter(|p| p.owner == target);
                    uncertain.extend(owned.map(|p| p.standby));
                    uncertain.insert(target);
                }
                Kind::RestartOutage => {
                    judged += 1;
                    followed += usize::from(!uncertain.is_empty());
                    assert!(
                        !uncertain.contains(&target),
                        "root {root}: {} of member {target}, of uncertain owner at round {round}",
                        kind.name()
                    );
                }
                _ => {}
            }
        }
    }
    assert!(judged > 0, "judged on no root of 64");
    assert!(
        followed > 0,
        "no judged round follows a restart with an unknown bump reply"
    );
}

/// The spans of a drawn timed impairment and of a drawn restart beside a store outage start zero held entries.
/// The slot ledger's charge (`cycles::Ledger`) rests on this count: it charges the takeovers a hold starts to a
/// stall and to a restart with an unknown bump reply alone, so a change that makes an impairment or a restart beside
/// a store outage end in a hold fails this case, and the ledger then owes that kind a hold's charge. The reports can
/// show a hold: in the same runs the span of each drawn restart with an unknown bump reply starts a held entry, and
/// the span of a drawn stall starts one.
#[test]
fn a_drawn_timed_impairment_and_a_restart_beside_a_store_outage_end_in_no_hold() {
    use super::cycles::{FIRST_ROUND, Kind, Kinds, SPAN_ROUNDS};
    let outage = Kinds::DRAWN.with(Kind::RestartOutage);
    let sets = [
        (Kinds::DRAWN, Kind::VolumeImpair, [3, 4, 6]),
        (outage, Kind::RestartOutage, [1, 3, 4]),
    ];
    let mut stalls_held = 0;
    for (drawn, kind, roots) in sets {
        for root in roots {
            let config = Config {
                drawn,
                ..Config::large(root)
            };
            let report = run_shared(&config).expect("a run inside the limits");
            let kinds = &report.cycles.kinds;
            let what = format!("root {root} of the runs of {}", kind.name());
            assert!(kinds.iter().any(|(of, _)| *of == kind), "{what}: {kinds:?}");
            let spans: BTreeSet<usize> = (report.hosts.held.iter())
                .map(|&(round, _, _)| {
                    let span = round.saturating_sub(FIRST_ROUND) / SPAN_ROUNDS;
                    (span as usize).min(kinds.len() - 1)
                })
                .collect();
            for (span, &(of, target)) in kinds.iter().enumerate() {
                let held = spans.contains(&span);
                let round = format!("{what}: round {span}, {}:{target}", of.name());
                match of {
                    Kind::VolumeImpair | Kind::RestartOutage => {
                        assert!(!held, "{round} holds")
                    }
                    Kind::RestartUnknown => assert!(held, "{round} holds nothing"),
                    Kind::Stall => stalls_held += usize::from(held),
                    _ => {}
                }
            }
        }
    }
    assert!(stalls_held > 0, "no drawn stall of the runs starts a hold");
}

/// Each return of a shard acknowledges an INVALIDATE of an object of its own. H3, the owner of s3 alone, crashes and
/// returns two rounds later, twice, before a suspicion both times. Each returning tenure serves and acknowledges one
/// FILL and one INVALIDATE, and no takeover starts.
#[test]
fn a_shard_that_returns_twice_acknowledges_an_invalidate_at_each_return() {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script[0].heal = Some(2);
    script.push(Episode {
        trigger: Trigger::AtTime(40),
        ..script[0].clone()
    });
    let report = scripted(&Config::host_loss(1), script);
    assert!(
        report.hosts.takeovers.is_empty(),
        "{:?}",
        report.hosts.takeovers
    );
    let returned: Vec<(u32, u64)> = (report.zones.restarts.iter())
        .map(|&(shard, host, ..)| (shard, host))
        .collect();
    assert_eq!(returned, [(4, H3), (4, H3)]);
    assert_eq!(report.zones.acknowledged, 2, "{}", report.summary());
}

/// `meets_limiter` requires each recovery load to encounter at least one refused charge.
#[test]
fn host_loss_under_the_4_mib_share_fails_the_limiter_check_with_no_refused_charge() {
    let unrefused = "a recovery load met no share window whose limiter refused a charge";
    for root in [1, 2] {
        let unlimited = passing(&Config::host_loss(root));
        let [refused, _] = h3_takeovers(&passing(&Config::limited(root)));
        assert_eq!(refused.share.bytes, 73_728, "root {root}");
        assert!(refused.saturated > 0, "root {root}: {refused:?}");
        let rule = Verdict::Fail(unrefused, format!("host {H3} share 4194304 over 3"));
        for (at, free) in h3_takeovers(&unlimited).iter().enumerate() {
            assert_eq!(free.share.bytes, 4_194_304, "root {root} s{at}");
            assert_eq!(free.saturated, 0, "root {root} s{at}: {free:?}");
            let failed = oracles::meets_limiter(std::slice::from_ref(free));
            assert_eq!(failed, rule, "root {root} s{at}");
            let last = oracles::meets_limiter(&[refused, *free]);
            assert_eq!(last, rule, "root {root} s{at} after a refused load");
            let first = oracles::meets_limiter(&[*free, refused]);
            assert_eq!(first, rule, "root {root} s{at} before a refused load");
        }
    }
    let unrun = Verdict::Unrun("no recovery load was judged against its limiter");
    assert_eq!(oracles::meets_limiter(&[]), unrun);
}

/// NAMED-STANDBY: a kept nomination is sent again each window until its target leaves the records.
/// Under plant `EmitOnce` (code 57) the agents send each nomination once, at its publication: after H5's takeover of
/// s2 times out at its compare-and-swap with a write that did not commit, H5 waits as s2's standby again and no agent
/// addresses it a second witness. With `EmitOnce`, H5's retry at the mark takes s2 after a single witness. Under
/// `NoRetry` as well the run stops at the host loop's horizon, and the stall names s2 and the resend rule: the record
/// still names the target of H5's sole witness, and H5's witness count stays at one throughout the wait.
#[test]
fn an_agent_that_sends_a_nomination_once_strands_a_retaken_shard_and_stalls_the_run() {
    let (retried, dropped) = emit_once_played(1, true);
    assert!(dropped, "the mutant dropped a kept nomination");
    let retried = retried.expect("the retry at the mark takes s2 with no second witness");
    assert_eq!(taken(&retried), [(1, H3), (2, H3), (3, H5)]);
    let (stalled, dropped) = {
        let _no_retry = crate::host::recover::NoRetry::set();
        emit_once_played(1, true)
    };
    assert!(dropped, "the mutant dropped a kept nomination");
    let Err(Stopped::Stalled(stall)) = stalled.map(|report| report.summary()) else {
        panic!("the run settles without a second witness and with no retry");
    };
    let rule = "a kept nomination was not sent again while its target stayed in the records";
    assert_eq!(rule, hosts::RESEND);
    assert_eq!((stall.waited, stall.shard), (rule, Some(3)));
}

/// The `EmitOnce` control's script on `root` under a horizon of 600 rounds: the host loss with H5's takeover of s2
/// timed out at its compare-and-swap with a write that did not commit, under plant `EmitOnce` when `planted`.
/// Returns how the run ended and whether the agent's plant dropped a kept nomination.
fn emit_once_played(root: u64, planted: bool) -> (Result<Report, Stopped>, bool) {
    let config = match planted {
        true => Config::host_loss(root).hostile(Plant::EmitOnce, 0),
        false => Config::host_loss(root),
    };
    let (fleet, draws) = emit_once_fleet(&config);
    let _guards = super::guards(&config);
    let ended = fleet.play_script(draws);
    (ended, super::AgentPlant::fired(&config))
}

/// The seeded fleet of the `EmitOnce` control's run of `config`, a host loss, and its recording draws: the fleet
/// holds the control's script and its horizon of 600 rounds, and no host has started.
fn emit_once_fleet(config: &Config) -> (Fleet<'_>, Draws) {
    let mut script = Scenario::HostLoss.episodes(false);
    script.push(Episode {
        scope: vec![5],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
        ..script[0].clone()
    });
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    // The planted and the unplanted run both stop at 600 rounds; the unplanted one takes s2 again within a few
    // windows of the timeout.
    fleet.horizon = 600;
    (fleet, draws)
}

/// The `EmitOnce` control's unplanted sibling: H5's first takeover of s2 is refused at its timed-out
/// compare-and-swap, the agents re-send the kept nomination, and H5 takes s2 again within the 600 rounds.
pub(super) fn an_agent_that_resends_a_kept_nomination_takes_the_retaken_shard_within_the_horizon_on(
    root: u64,
) {
    let (resent, _) = emit_once_played(root, false);
    let resent = resent.expect("the unplanted run settles within 600 rounds");
    assert_eq!(taken(&resent), [(1, H3), (2, H3), (3, H5)]);
    let s2: Vec<_> = (resent.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == 3)
        .map(|attempt| attempt.refused.as_deref())
        .collect();
    assert_eq!(
        s2,
        [Some("TakeOver"), None],
        "the timed-out takeover, then the takeover on the second witness"
    );
}

/// `AgentPlant::fired` reads true for a run only while a guard arms an agent plant on the thread, for a
/// configuration that plants an agent mutant, once the mutant changed an agent's decision. Under the guard of the
/// `EmitOnce` control's run the reading is false before an agent takes a turn and true once the run ended, where
/// the reading for the unplanted configuration is false. The agent's flag stays set on the thread once the guard
/// drops, and the reading for the planted configuration is then false.
#[test]
fn an_agent_plant_reads_its_mutant_fired_only_for_its_configuration_while_a_guard_arms_it() {
    use crate::host::agent::tests::{armed, fired};
    let unplanted = Config::host_loss(1);
    let planted = unplanted.hostile(Plant::EmitOnce, 0);
    let read = |config: &Config| super::AgentPlant::fired(config);
    {
        let (fleet, draws) = emit_once_fleet(&planted);
        let _agent = super::AgentPlant::set(&planted);
        let _inline = Inline::set();
        assert!(!read(&planted), "armed, and no agent took a turn");
        let ended = fleet.play_script(draws);
        assert!(ended.is_ok(), "{ended:?}");
        assert!(read(&planted), "the mutant dropped a kept nomination");
        assert!(!read(&unplanted), "a configuration that plants no mutant");
    }
    assert_eq!(
        (armed(), fired()),
        (false, true),
        "the agent's flag outlives the guard"
    );
    assert!(!read(&planted), "no guard arms the plant");
}

/// A hand-built run refuses a thread that already arms a host agent plant, before it takes a turn: with a
/// configuration that plants no agent mutant, and with one that plants the armed mutant, whose guard would disarm
/// the caller's plant when it dropped. The refusal leaves the caller's plant armed.
#[test]
fn a_hand_built_run_refuses_a_thread_that_already_arms_a_host_agent_plant() {
    let unplanted = Config::host_loss(1);
    let planted = unplanted.hostile(Plant::EmitOnce, 0);
    for (config, plant) in [(unplanted, "unbound"), (planted, "published-only")] {
        let (unwound, kept) = crate::host::agent::tests::planted(plant, || {
            let script = Scenario::HostLoss.episodes(false);
            let unwound = std::panic::catch_unwind(|| played(&config, script));
            (unwound, crate::host::agent::tests::armed())
        });
        assert!(kept, "{plant} stays armed for its caller");
        let Err(refused) = unwound else {
            panic!("{plant}: the run took its turns under the caller's plant");
        };
        assert_eq!(
            refused.downcast_ref::<String>().map(String::as_str),
            Some("a host agent plant is armed: true"),
            "{plant}"
        );
    }
}

/// A hand-built run refuses a thread that arms a control `refuse_armed_controls` names other than a host agent
/// plant, by the control's name and before it takes a turn, as a fleet run does: the write guard and the recovery
/// share's `IGNORE`.
#[test]
fn a_hand_built_run_refuses_a_thread_that_arms_a_control_a_fleet_run_refuses() {
    let config = Config::host_loss(1);
    let refused = || {
        let script = Scenario::HostLoss.episodes(false);
        std::panic::catch_unwind(|| played(&config, script))
            .map(|ended| ended.map(|report| report.summary()))
            .map_err(|refused| refused.downcast_ref::<String>().cloned())
    };
    let outer = crate::storage::write_guard::arm(true);
    let guarded = refused();
    crate::storage::write_guard::arm(outer);
    let named = |control: &str| Err(Some(format!("{control} is armed: true")));
    assert_eq!(guarded, named("the write guard"));
    crate::storage::IGNORE_SHARE.with(|ignore| ignore.set(true));
    let ignored = refused();
    crate::storage::IGNORE_SHARE.with(|ignore| ignore.set(false));
    assert_eq!(ignored, named("the recovery share's IGNORE"));
}

/// A hand-built run holds the guards a fleet run holds (`super::guards`), so it takes its turns under each plant
/// its configuration arms for the whole run. Each scenario's own script, played by hand under its plant, reads what
/// the fleet run under that plant reads: under `LostProbersCounted` the quorum loss fires no `quorum-unreachable`
/// row, under `AckOnUnknown` the page write that timed out and committed fails the acknowledgement rule, and under
/// `IgnoredShare` H3's two takeover loads of the limited shape meet no share window whose limiter refused a charge.
#[test]
fn a_hand_built_run_arms_each_whole_run_plant_its_configuration_names() {
    use super::hosts::{DutyWrite, Unknown};
    let played = |config: Config| scripted(&config, config.scenario.episodes(false));
    let lost = played(Config::quorum_loss(1).hostile(Plant::LostProbersCounted, 0));
    let shipped = crate::failover::report::alarm_tests::catalog();
    let expected = super::alarms::expected(&Config::quorum_loss(1));
    let judged = super::alarms::judged(&lost.alarm_log, &shipped, expected, true);
    let missing = "missing [\"quorum-unreachable\"] extra []".to_owned();
    assert_eq!(judged, Verdict::Fail(super::alarms::ALARM_SET, missing));
    let committed = Unknown {
        write: DutyWrite::Page,
        commit: true,
    };
    let acked = played(Config::store_unknown(1, committed).hostile(Plant::AckOnUnknown, 0));
    assert_eq!(
        hosts::expected(&acked).rule(),
        Some(hosts::ACK_BEFORE_COMMIT),
        "{}",
        acked.summary()
    );
    let bypassed = played(Config::limited(1).hostile(Plant::IgnoredShare, 3));
    let refused = h3_takeovers(&bypassed).map(|load| load.saturated);
    assert_eq!(refused, [0, 0], "{}", bypassed.summary());
}

/// The resend rule's reading of the witnesses the agents addressed: it names a cell whose standby has waited, with
/// the record naming a target it was addressed a witness for, for more than `RESEND_WINDOWS` rounds since the later
/// of the last such witness and the start of its wait. A standby that never got a witness, a witness for another
/// shard of the same host, a wait or a witness inside the window, and a record whose present target no witness
/// named each leave the cell unnamed, so a horizon stall keeps the settle's name. A later witness for a target
/// that left the record keeps the round of the present target's last witness. A crash and return of the standby's
/// host drops the witnesses its earlier agent addressed: the wait after the return is unnamed under the same target
/// until the new agent addresses a witness of its own, which the rule then reads as any other.
#[test]
fn the_resend_rule_names_a_waiting_standby_whose_last_witness_and_wait_are_older_than_the_window() {
    use crate::failover::records::{Record, ShardRecord};
    use crate::storage::store::{Key, Outcome, Store, Write};
    let window = hosts::RESEND_WINDOWS;
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.start_hosts();
    let at = 2;
    let member = fleet.cells[at].placement.standby;
    let shard = fleet.cells[at].placement.shard.get();
    let target = crate::failover::retire::Target::of(&fleet.record_now(at));
    let stale = crate::failover::retire::Target {
        attempts: target.attempts - 1,
        ..target
    };
    let read = |fleet: &mut Fleet<'_>, round: u64| {
        fleet.round = round;
        fleet.unsent()
    };
    // An agent's witness for `target` to the standby's process of `shard`, addressed in `round`.
    let witness = |fleet: &mut Fleet<'_>, shard: u32, target, round: u64| {
        fleet.round = round;
        fleet.witness(member, shard, target);
    };
    assert_eq!(read(&mut fleet, 500), None, "no standby waits again");
    fleet.round = 100;
    fleet.retake(at, member);
    assert_eq!(
        read(&mut fleet, 500),
        None,
        "no witness reached the standby"
    );
    witness(&mut fleet, shard + 1, target, 4);
    assert_eq!(read(&mut fleet, 500), None, "a witness for another shard");
    witness(&mut fleet, shard, stale, 4);
    assert_eq!(
        read(&mut fleet, 500),
        None,
        "a witness for a target the record does not name"
    );

    // A witness before the wait, which a takeover consumed or let lapse: the wait's start is the floor.
    witness(&mut fleet, shard, target, 4);
    assert_eq!(read(&mut fleet, 100 + window), None);
    assert_eq!(read(&mut fleet, 101 + window), Some(at));
    // A witness after the wait began that started no takeover, or whose takeover left the wait going on. A later
    // witness for the stale target keeps its round.
    witness(&mut fleet, shard, target, 106);
    witness(&mut fleet, shard, stale, 108);
    assert_eq!(read(&mut fleet, 106 + window), None);
    assert_eq!(read(&mut fleet, 107 + window), Some(at));
    // An agent that resends while every takeover fails: the last witness is one or two rounds old.
    witness(&mut fleet, shard, target, 298);
    assert_eq!(read(&mut fleet, 300), None);
    // A second wait after a second failed takeover is measured from its own start.
    fleet.round = 300;
    fleet.retake(at, member);
    assert_eq!(read(&mut fleet, 300 + window), None);
    assert_eq!(read(&mut fleet, 301 + window), Some(at));

    // The standby's host crashes and returns, and its process waits again under the same record.
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    fleet.round = 400;
    let lost = fleet.lose_host(&mut live, member, hosts::Up::Down);
    lost.expect("a crash with no GET in flight");
    fleet.boot_host(member);
    fleet.retake(at, member);
    assert_eq!(fleet.retakes.get(&at), Some(&member));
    let present = crate::failover::retire::Target::of(&fleet.record_now(at));
    assert_eq!(present, target, "the crash and the return moved no record");
    assert_eq!(
        read(&mut fleet, 900),
        None,
        "witnesses of the agent the crash ended"
    );
    witness(&mut fleet, shard, target, 410);
    assert_eq!(read(&mut fleet, 410 + window), None);
    assert_eq!(read(&mut fleet, 411 + window), Some(at));

    // The owner bumps its attempt: the record names the same owner and standby under a new target, which no
    // witness names.
    let key = Key::Shard(fleet.cells[at].placement.shard);
    let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
    let mut record = ShardRecord::decode(&item.value).expect("a shard record");
    record.attempts += 1;
    let write = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
    assert_eq!(fleet.retakes.get(&at), Some(&member));
    assert_eq!(
        read(&mut fleet, 900),
        None,
        "witnesses for targets that left the record"
    );
}

#[test]
fn a_health_rule_that_reads_any_hold_unhealthy_moves_no_shard_its_host_s_heartbeat_lists() {
    let moved = |report: &Report, at: usize| {
        let versions = &report.evidence.histories[at].1;
        versions
            .windows(2)
            .filter(|pair| pair[0].owner != pair[1].owner)
            .count()
    };
    let mutant = run(&Config::impaired(1).hostile(Plant::UnhealthyOnAnyHold, 0)).expect("a run");
    assert!(mutant.planted, "the any-hold mutant changed the run");
    let moves: Vec<usize> = (0..3).map(|at| moved(&mutant, at)).collect();
    assert_eq!(moves, [0, 0, 0], "{}", mutant.summary());
    assert_eq!(
        hosts::expected(&mutant),
        Verdict::Pass,
        "{}",
        mutant.summary()
    );
}

#[test]
fn a_volume_lost_alone_on_a_host_that_owns_other_shards_moves_the_lost_shard_alone() {
    const S0: u32 = hosts::SHARED as u32 + 1;
    let mut script = Scenario::LostAlone.episodes(false);
    script[0].action = Action::LoseVolume(hosts::SHARED);
    let report = scripted(&Config::lost_alone(1), script);
    assert_eq!(report.volumes.lost, [S0]);
    assert_eq!(report.volumes.flipped, 1);
    assert_eq!(report.hosts.exempt, BTreeSet::new());
    assert_eq!(report.hosts.takeovers.len(), 0);
    assert_eq!(report.hosts.nominations, 0);
    let owners = |at: usize| {
        let versions = &report.evidence.histories[at].1;
        let mut owners: Vec<u64> = versions.iter().map(|record| record.owner.get()).collect();
        owners.dedup();
        owners
    };
    let lost = owners(hosts::SHARED);
    assert_eq!(
        (lost.first(), lost.last()),
        (Some(&H0), Some(&H1)),
        "{lost:?}"
    );
    for at in hosts::SHARED + 1..report.evidence.histories.len() {
        assert_eq!(owners(at).len(), 1, "shard {}", at + 1);
    }
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

/// `FenceRows` summarizes the ONE-FENCE observations of s3's lone volume loss: the rounds of H3's `End` and
/// `ReleaseAttach` steps, the rounds of H0's attempts that acquired a tenure or held at their first Report, the
/// count of the `Replace` step's `Alarm(Fence)` rows, the record's owners in order, and the flip's rounds behind the
/// `Replace` step's first settling wait.
type FenceRows = (Vec<u64>, Vec<u64>, Vec<u64>, usize, Vec<u64>, u64);

fn lone_loss_fence_rows(report: &Report) -> FenceRows {
    use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
    use crate::failover::zone_loop::plan::Step;
    const S3: u32 = hosts::FAULTED as u32 + 1;
    assert_eq!(report.volumes.lost, [S3]);
    assert_eq!(report.volumes.flipped, 1);
    let rows = |of: &dyn Fn(&Step) -> bool| -> Vec<(u64, StepVerdict)> {
        let stepped = (report.recon.outcomes.iter()).filter(|row| row.step.shard().get() == S3);
        (stepped.filter(|row| of(&row.step)))
            .map(|row| (row.round, row.verdict))
            .collect()
    };
    let owned = |host: Host| host.get() == H3;
    let ends = rows(&|step| matches!(step, Step::End { host, .. } if owned(*host)));
    let releases = rows(&|step| matches!(step, Step::ReleaseAttach { host, .. } if owned(*host)));
    let replace = rows(&|step| matches!(step, Step::Replace { .. }));
    let settling = StepVerdict::Wait(Reason::Settling);
    let detached = (replace.iter()).find(|row| row.1 == settling);
    let detached = detached.expect("the tick of the fence's detaches").0;
    let flipped = replace.last().expect("the flip's tick");
    assert_eq!(flipped.1, StepVerdict::Advance, "{replace:?}");
    let alarmed = replace
        .iter()
        .filter(|row| row.1 == StepVerdict::Alarm(Reason::Fence));
    let tenured = |attempt: &&hosts::Attempt| {
        let refused = attempt.refused.as_deref();
        attempt.shard == S3 && attempt.host == H0 && matches!(refused, None | Some("FirstReport"))
    };
    let tenures = (report.hosts.takeovers.iter()).filter(tenured);
    let mut owners: Vec<u64> = (report.evidence.histories[hosts::FAULTED].1.iter())
        .map(|record| record.owner.get())
        .collect();
    owners.dedup();
    (
        ends.iter().map(|row| row.0).collect(),
        releases.iter().map(|row| row.0).collect(),
        tenures.map(|attempt| attempt.round).collect(),
        alarmed.count(),
        owners,
        flipped.0 - detached,
    )
}

fn flipped_under_the_loss_fence_alone(report: &Report) {
    let settle = super::reconcile::SETTLE_FLOOR_US / ROUND_US + 1;
    let tick = super::reconcile::TICK_ROUNDS;
    let none = Vec::new();
    let alone = (
        none.clone(),
        none.clone(),
        none,
        0,
        vec![H3, H1],
        2 * settle + 4 * tick,
    );
    assert_eq!(lone_loss_fence_rows(report), alone, "{}", report.summary());
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

#[test]
fn a_lone_loss_with_its_standby_s_host_up_flips_two_settle_times_behind_the_loss_fence_s_detaches()
{
    let report = scripted(&Config::lost_alone(1), Scenario::LostAlone.episodes(false));
    const S3: u32 = hosts::FAULTED as u32 + 1;
    let waits = (report.hosts.takeovers.iter()).filter(|attempt| attempt.shard == S3);
    assert_eq!(
        waits.count(),
        0,
        "H3 reads healthy behind its held restart, so no host nominates s3's standby: {:?}",
        report.hosts.takeovers
    );
    assert_eq!(report.hosts.nominations, 0);
    flipped_under_the_loss_fence_alone(&report);
}

#[test]
fn a_lone_loss_with_its_standby_s_host_down_flips_two_settle_times_behind_the_loss_fence_s_detaches()
 {
    let mut script = Scenario::LostAlone.episodes(false);
    let loss = script[0].clone();
    script.push(Episode {
        scope: vec![0],
        action: Action::Crash,
        heal: None,
        ..loss
    });
    let report = scripted(&Config::lost_alone(1), script);
    const S3: u32 = hosts::FAULTED as u32 + 1;
    let on_h0 = |attempt: &&hosts::Attempt| attempt.shard == S3 && attempt.host == H0;
    assert_eq!(report.hosts.takeovers.iter().filter(on_h0).count(), 0);
    flipped_under_the_loss_fence_alone(&report);
}

/// NoEpochReuse at the driver: a restart activates its session only from its own acknowledged bump.
/// Under plant `RoleReadActivation` (code 59) a restart of s3 on H3 whose role read returned logs an activation at
/// the tenure that read named, the one the record held ahead of the restart's bump and the boot activated, and the
/// one-owner check fails the run by its reactivation rule. H3 crashes and returns under an outage of its store
/// requests: each incarnation whose role read fails logs nothing, and the first one whose role read returns logs
/// the one planted activation, beside the boot's at that tenure. The plant appends that entry to the driver's
/// activation log once the incarnation returned and starts no session, so it shows the check that judges such an
/// activation, not a session the sequence would open. Sibling: the same crash, return and outage with no plant
/// passes the one-owner check (`a_restart_that_ends_in_a_rerun_exit_runs_again_and_serves_after_the_outage`). The
/// scheduled case runs H3's crash and return with no outage and no plant
/// (`a_restart_after_a_crash_and_return_activates_from_its_own_bump_on`).
#[test]
fn an_activation_from_the_role_read_fails_the_one_owner_rule() {
    let planted = scripted(
        &Config::host_loss(1).hostile(Plant::RoleReadActivation, 3),
        return_under_an_outage(),
    );
    assert!(planted.planted);
    let reruns = planted.hosts.refused_reruns;
    assert!(reruns >= 10, "one rerun a round over the outage: {reruns}");
    let by_h3: Vec<_> = (planted.evidence.activations.iter())
        .filter(|(shard, _, host, _)| shard.get() == 4 && host.get() == H3)
        .map(|(_, tenure, _, _)| *tenure)
        .collect();
    let boot = by_h3[0];
    let at_boot = by_h3.iter().filter(|tenure| **tenure == boot).count();
    assert_eq!(
        (at_boot, by_h3.len()),
        (2, 3),
        "the boot's activation, the one the returned role read logged, and the restart's own: {by_h3:?}"
    );
    let reactivated = "one tenure activated twice";
    assert_eq!(
        planted.verdicts.one_owner.rule(),
        Some(reactivated),
        "{}",
        planted.summary()
    );
}

/// H3 crashes once H0 acknowledged its workload and returns two rounds later, before a suspicion.
fn h3_crash_and_return() -> Vec<Episode> {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script[0].heal = Some(2);
    script
}

/// H3's crash and return with no outage and no plant, beside the role-read control: the restart of s3 activates from
/// H3's own bump and passes the one-owner rule.
pub(super) fn a_restart_after_a_crash_and_return_activates_from_its_own_bump_on(root: u64) {
    let unplanted = scripted(&Config::host_loss(root), h3_crash_and_return());
    assert_eq!(unplanted.verdicts.one_owner, Verdict::Pass);
    let recovered = &unplanted.shards[3].recoveries;
    assert_eq!(
        recovered.len(),
        2,
        "H3's boot and its restart: {recovered:?}"
    );
    assert!(recovered.iter().all(|recovery| recovery.host.get() == H3));
    assert!(
        recovered[1].tenure.a > recovered[0].tenure.a,
        "{recovered:?}"
    );
}

/// The `RoleReadActivation` plant logs only at a tenure a role read named for an owner. s3's shard record names H3
/// owner while s3's volume record reads retired, so H3's role read returns `Role::Retired`, which names no tenure:
/// the restart ends `Exit::Retired`, the plant logs no activation and the run does not read planted.
#[test]
fn a_role_read_that_names_no_owner_tenure_logs_no_planted_activation() {
    use crate::failover::records::{Record, VolumeRecord, VolumeState};
    use crate::storage::store::{Key, Outcome, Store, Write};
    let config = Config::host_loss(1).hostile(Plant::RoleReadActivation, 3);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.start_hosts();
    let _inline = Inline::set();
    let member = fleet.cells[3].placement.owner;
    assert_eq!(fleet.record_now(3).owner.get(), H3);
    let key = Key::Volume(fleet.cells[3].placement.volume);
    let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored volume record");
    let mut volume = VolumeRecord::decode(&item.value).expect("a volume record");
    volume.state = VolumeState::Retired;
    let write = Write::Exact {
        expect: item.version,
        value: volume.encode(),
    };
    let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");

    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (3, false, false), member);
    assert!(matches!(restarted, Ok(super::volumes::Restarted::Held)));
    assert_eq!(fleet.cells[3].blockers, ["Retired"]);
    assert_eq!(fleet.activations, []);
    assert!(!fleet.planted);
}

/// The `RoleReadActivation` plant logs only at a restart role, whose record holds the tenure a restart bumps. s3's
/// shard record names H3 owner at attempt 0, so H3's role read returns `Role::Fresh`: a fresh activation commits its
/// own first attempt and activates there, and the record holds no earlier tenure of the host. The plant logs no
/// activation and the run does not read planted. The activation refuses with a flip request and parks, and the
/// fleet fails a park that begins in the fresh role, after the point where the plant logs: the unwind's text names
/// the role the read returned.
#[test]
fn a_role_read_that_returns_the_fresh_role_logs_no_planted_activation() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let config = Config::host_loss(1).hostile(Plant::RoleReadActivation, 3);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.start_hosts();
    let _inline = Inline::set();
    let member = fleet.cells[3].placement.owner;
    let record = fleet.record_now(3);
    assert_eq!(record.owner.get(), H3);
    // The record of the next generation holds no attempt and no suffix of the earlier one.
    let next = crate::net::ownership::ShardGeneration::new(record.generation.get() + 1);
    let unattempted = ShardRecord {
        generation: next.expect("a next generation"),
        attempts: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..record
    };
    commit_shard(&fleet, &unattempted);
    unobserve(&fleet, member);

    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restart = || fleet.restart_by(&mut live, &mut slots, (3, false, false), member);
    let Err(unwound) = catch_unwind(AssertUnwindSafe(restart)) else {
        panic!("the restart returned from a park in the fresh role");
    };
    let text = unwound
        .downcast_ref::<String>()
        .expect("the assertion's text");
    assert!(text.contains("a park began in the fresh role"), "{text}");
    assert_eq!(fleet.activations, []);
    assert!(!fleet.planted);
}

/// A planted Report the device does not complete leaves its fencer's table with no command before the assertion
/// unwinds. s0's volume is stalled, so its reservation table delivers no completion: the Report times out and stays
/// with the table, `report_as` ends the table through the proven stop and then fails by name, and the arena holds
/// every reservation buffer again. Once the volume is up, a second Report over the same grounds completes.
#[test]
fn a_report_the_device_does_not_complete_ends_its_table_before_the_assertion_unwinds() {
    use crate::storage::PoolKind;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let member = fleet.cells[at].placement.owner;
    let local = fleet.cells[at].local_of(member);
    let (pair, _) = local.expect("the owner's local record");
    let grounds = Grounds::shared(fleet.share_on(member));
    let reserved = || grounds.buffers.report(PoolKind::Reservation);
    let idle = reserved();
    assert_eq!(idle.free, idle.count, "{idle:?}");
    fleet.cells[at].device = super::volumes::Device::Stalled;
    let report = || super::owners::report_as(&fleet.cells[at], pair, &grounds);
    let unwound = catch_unwind(AssertUnwindSafe(report)).expect_err("a Report with no completion");
    assert_eq!(
        unwound.downcast_ref::<&str>().copied(),
        Some("the device double completes a Report")
    );
    let stopped = reserved();
    assert_eq!(stopped.free, idle.count, "{stopped:?}");
    fleet.cells[at].device = super::volumes::Device::Up;
    let table = &fleet.cells[at].world.reservation;
    let from = table.borrow().log.len();
    super::owners::report_as(&fleet.cells[at], pair, &grounds);
    assert_eq!(super::owners::commands_since(table, from), ["report"]);
    assert_eq!(reserved().free, idle.count);
}

/// A park begins in the role its incarnation read, and the fleet's park waits in the restart role alone. s3's record
/// comes to name H3 owner at attempt counter 0 of a later generation, so H3's role read returns `Role::Fresh`; its
/// activation refuses with a flip request, `Exit::Retire`, which parks, and the restart fails at the park by the
/// fresh role.
#[test]
#[should_panic(expected = "a park began in the fresh role")]
fn a_restart_that_parks_after_a_fresh_role_read_fails_by_the_park_s_role() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let _inline = Inline::set();
    let member = fleet.cells[3].placement.owner;
    let read = fleet.record_now(3);
    assert_eq!(read.owner.get(), H3);
    let generation = crate::net::ownership::ShardGeneration::new(read.generation.get() + 1);
    let unbumped = ShardRecord {
        generation: generation.expect("a later generation"),
        attempts: 0,
        checkpoint: None,
        ..read
    };
    commit_shard(&fleet, &unbumped);
    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let _ = fleet.restart_by(&mut live, &mut slots, (3, false, false), member);
}

/// `Fleet::parked_on` lists the members parked on one cell and no park of another cell: H3's process parks for s3
/// and H2's for s4.
#[test]
fn the_parks_of_a_cell_are_those_of_its_own_processes() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (h3, h2) = (
        fleet.cells[3].placement.owner,
        fleet.cells[4].placement.owner,
    );
    assert_ne!(h3, h2);
    assert!(fleet.parked_on(3).is_empty() && fleet.parked_on(4).is_empty());
    let retire = |at: usize| {
        crate::host::Exit::Retire(crate::failover::retire::Target::of(&fleet.record_now(at)))
    };
    let (s3, s4) = (retire(3), retire(4));
    fleet.park_retired((3, h3), &s3, None);
    fleet.park_retired((4, h2), &s4, None);
    assert_eq!(fleet.parked_on(3), [h3]);
    assert_eq!(fleet.parked_on(4), [h2]);
    assert!(fleet.parked_on(0).is_empty());
}

/// A fresh activation ends no park and moves its cell's volume, on which a park's view periods wait. With H3's
/// process parked for s3, s3's fresh activation fails by the park before it installs a replacement.
#[test]
#[should_panic(expected = "found its cell's parks of members")]
fn a_fresh_activation_of_a_cell_that_holds_a_park_fails_by_the_park() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let member = fleet.cells[3].placement.owner;
    let retire = crate::failover::retire::Target::of(&fleet.record_now(3));
    fleet.park_retired((3, member), &crate::host::Exit::Retire(retire), None);
    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let _ = fleet.activate_fresh(&mut live, &mut slots, 3);
}

/// An exit the fleet does not model for a standby period's kind fails a host scenario's credit by name, and a
/// later takeover of the shard removes no listed exit. `Wait::models` keeps the modeled exits off the list:
/// `Stopped`, the role read's reruns, a takeover's `Rerun(Takeover)` and `Held`, and an idle period's `Fault`,
/// which the waiting-phase rule names; it lists the others for each kind. H0's loss lists none on any shard. That
/// empty list is all a run reads of the three steps that note a period's exit (the idle period, the unnamed
/// host's period and the period with a witness), so this test pins the list and the rule, and none of the three
/// notes. The host-loss run then plays again with `Idle Deposed` noted on s0, H0's shard, before the hosts' loop:
/// `Cell::note_wait_exit` lists that pair and none of the modeled ones, H3's takeover acquires s0 as in the
/// passing run, the run's own report still lists the exit on s0 alone, and its credit fails by the rule.
#[test]
fn a_standby_period_that_ends_at_an_unmodeled_exit_fails_the_credit_by_name() {
    use super::owners::Wait;
    use crate::host::{Exit, Rerun};
    assert_eq!(
        hosts::WAIT_UNMODELED,
        "a standby period ended at an exit the fleet does not model"
    );
    let held = Exit::Held {
        recovery: crate::failover::retire::Target {
            generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
            owner: crate::failover::records::Host::new(1).unwrap(),
            attempts: 1,
        },
    };
    let modeled = [
        (Wait::Idle, Exit::Stopped),
        (Wait::Idle, Exit::Rerun(Rerun::RoleChanged)),
        (Wait::Idle, Exit::Rerun(Rerun::Records)),
        (Wait::Idle, Exit::Fault("device".into())),
        (Wait::Nominated, Exit::Rerun(Rerun::Takeover)),
        (Wait::Nominated, held.clone()),
        (Wait::Nominated, Exit::Stopped),
        (Wait::Unnamed, Exit::Rerun(Rerun::Records)),
    ];
    for (wait, exit) in &modeled {
        assert!(wait.models(exit), "{wait:?} {exit:?}");
    }
    let unmodeled = [
        (Wait::Idle, Exit::Deposed),
        (Wait::Idle, Exit::Rerun(Rerun::Takeover)),
        (Wait::Idle, held),
        (Wait::Nominated, Exit::Fault("device".into())),
        (Wait::Nominated, Exit::Retired),
        (Wait::Nominated, Exit::Rerun(Rerun::Withdrawn)),
        (Wait::Unnamed, Exit::Fault("device".into())),
    ];
    for (wait, exit) in &unmodeled {
        assert!(!wait.models(exit), "{wait:?} {exit:?}");
    }
    let report = passing(&Config::host_loss(1));
    assert!(
        report
            .shards
            .iter()
            .all(|shard| shard.unmodeled_waits.is_empty())
    );
    let config = Config::host_loss(1);
    let (fleet, draws) = hosted_unstarted(&config);
    let _inline = Inline::set();
    let at = 0;
    assert_eq!(
        fleet.topology.members[fleet.cells[at].holder].host.get(),
        H0
    );
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for (wait, exit) in unmodeled.iter().take(1).chain(&modeled) {
            fleet.cells[at].note_wait_exit(*wait, exit);
        }
        assert_eq!(fleet.cells[at].unmodeled_waits, ["Idle Deposed"]);
        fleet.run_hosts(live, slots)
    });
    let noted = ran.expect("a run inside the limits");
    assert_eq!(taken(&noted), taken(&report), "{}", noted.summary());
    assert!(taken(&noted).contains(&(1, H3)), "H3 took s0 over");
    let listed: Vec<&[String]> = (noted.shards.iter())
        .map(|shard| &shard.unmodeled_waits[..])
        .filter(|waits| !waits.is_empty())
        .collect();
    assert_eq!(listed, [["Idle Deposed"]], "{}", noted.summary());
    assert_eq!(noted.shards[at].unmodeled_waits, ["Idle Deposed"]);
    assert_eq!(
        noted.credit(),
        Verdict::Fail(hosts::WAIT_UNMODELED, "shard 1 [\"Idle Deposed\"]".into())
    );
}

/// A standby's view period with no witness that ends at a rerun exit fails a host scenario's credit by name where no
/// handoff scripts the exit. H0's loss scripts none, and its passing run lists no exit of a wait. Two waits of s0's
/// standby, H3, on that layout end at the two rerun exits. The first reads the record's bumped version and then, under
/// a stale read, the version before it: the regression withdraws the wait's store client and the period ends
/// `Rerun(Records)`. The second reads a record that names H3 owner while H0 holds the shard and ends
/// at that read. Adding either wait's listing makes the passing report fail at the listed period. s0's
/// history in that report holds H3's takeover, a version naming H3 owner directly after one naming H0, which scripts
/// nothing with no handoff of s0 to H3.
#[test]
fn a_wait_that_ends_at_a_rerun_exit_no_handoff_scripts_fails_the_credit_by_name() {
    use super::owners::WaitExit;
    use crate::host::{Exit, Rerun};
    assert_eq!(
        hosts::WAIT_EXIT,
        "a standby's wait with no witness ended at a rerun exit its scenario does not script"
    );
    let config = Config::host_loss(1);
    let at = 0;
    let regressed = {
        let (mut fleet, _draws) = hosted(&config);
        let read = fleet.record_now(at);
        let standby = (read.standby)
            .and_then(|host| fleet.member_of(host))
            .expect("s0's standby");
        let bumped = ShardRecord {
            attempts: read.attempts + 1,
            ..read
        };
        commit_shard(&fleet, &bumped);
        fleet.standby_waits();
        assert!(fleet.cells[at].wait_exits.is_empty());
        // The period's volume read passes and its shard read returns the version before the bump.
        for arm in [Arm::Pass, Arm::StaleRead] {
            fleet.faults.store.borrow_mut().arm(standby as u32, arm);
        }
        fleet.standby_waits();
        fleet.cells[at].wait_exits.clone()
    };
    let renamed = {
        let (mut fleet, _draws) = hosted(&config);
        let read = fleet.record_now(at);
        fleet.standby_waits();
        let named = ShardRecord {
            owner: read.standby.expect("s0's standby"),
            standby: None,
            attempts: read.attempts + 1,
            ..read
        };
        commit_shard(&fleet, &named);
        fleet.standby_waits();
        fleet.cells[at].wait_exits.clone()
    };
    let report = passing(&config);
    let listed: Vec<&WaitExit> = (report.shards.iter())
        .flat_map(|shard| &shard.wait_exits)
        .collect();
    assert!(listed.is_empty(), "{listed:?}");
    assert!(report.hosts.handoffs.is_empty() && report.waves.transfers.is_empty());
    let (_, versions) = &report.evidence.histories[at];
    let taken =
        (versions.windows(2)).any(|pair| pair[0].owner.get() == H0 && pair[1].owner.get() == H3);
    assert!(taken, "H3's takeover of s0 from H0: {versions:?}");
    for (listed, rerun) in [(regressed, Rerun::Records), (renamed, Rerun::RoleUnsettled)] {
        let ended = WaitExit {
            round: 0,
            host: H3,
            exit: Exit::Rerun(rerun),
        };
        assert_eq!(listed, [ended]);
        let mut edited = report.clone();
        edited.shards[at].wait_exits = listed;
        let place = format!("shard 1 host {H3} round 0 exit Rerun({rerun:?})");
        assert_eq!(edited.credit(), Verdict::Fail(hosts::WAIT_EXIT, place));
    }
}

/// The entries of cell `at`'s supervision log that are of `member`'s host, in order.
fn supervised_on(fleet: &Fleet<'_>, at: usize, member: usize) -> Vec<supervised::Supervised> {
    let host = fleet.topology.members[member].host;
    let log = fleet.cells[at].supervised.borrow();
    let own = log.iter().filter(|entry| entry.host() == host);
    own.copied().collect()
}

/// An idle period of a standby's wait that ends with another exit than `Stopped` ends its process, and the
/// supervisor reads that end once, where the wait next runs; a period that ends `Stopped` keeps its child. On
/// the host-loss layout s0's standby, H3,
/// runs two idle periods that end `Stopped`: its supervisor for s0 started one child at the first, and the
/// second runs under the same child, with no end and no second start. The store then commits a bump of s0's
/// record, the wait reads it, and the next period's shard read returns the version before it: the regression
/// withdraws the wait's store client and the period ends `Rerun(Records)`. The wait's next period does not run
/// under the child that ended: the supervisor reads that child's end there, under the label `Rerun` and with
/// no final status, and the period takes a start of its own from the core, with a greater incarnation and
/// that label. The period behind it, which ends `Stopped`, runs under the same child.
#[test]
fn an_idle_standby_period_that_ends_at_another_exit_than_stopped_ends_its_child_once_and_the_next_wait_starts_a_newer_one()
 {
    use super::owners::WaitExit;
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    use crate::host::{Exit, Rerun};
    let config = Config::host_loss(1);
    let at = 0;
    let (mut fleet, _draws) = hosted(&config);
    let read = fleet.record_now(at);
    let standby = (read.standby)
        .and_then(|host| fleet.member_of(host))
        .expect("s0's standby");
    let host = fleet.topology.members[standby].host;
    assert_eq!(supervised_on(&fleet, at, standby), []);
    fleet.standby_waits();
    let [
        Supervised::Start {
            incarnation: first,
            ended: None,
            ..
        },
    ] = supervised_on(&fleet, at, standby)[..]
    else {
        panic!("one start: {:?}", supervised_on(&fleet, at, standby));
    };
    let started = supervised_on(&fleet, at, standby);
    fleet.standby_waits();
    assert!(fleet.cells[at].wait_exits.is_empty());
    assert_eq!(
        supervised_on(&fleet, at, standby),
        started,
        "a period that ended `Stopped` keeps its child"
    );
    let bumped = ShardRecord {
        attempts: read.attempts + 1,
        ..read
    };
    commit_shard(&fleet, &bumped);
    fleet.standby_waits();
    assert_eq!(supervised_on(&fleet, at, standby), started);
    // The period's volume read passes and its shard read returns the version before the bump.
    for arm in [Arm::Pass, Arm::StaleRead] {
        fleet.faults.store.borrow_mut().arm(standby as u32, arm);
    }
    fleet.standby_waits();
    let ended = WaitExit {
        round: 0,
        host: host.get(),
        exit: Exit::Rerun(Rerun::Records),
    };
    assert_eq!(fleet.cells[at].wait_exits, [ended]);
    let end = Supervised::End {
        host,
        incarnation: first,
        label: Some(Ended::Rerun),
        unpublished: false,
    };
    fleet.standby_waits();
    let restarted = supervised_on(&fleet, at, standby);
    let [
        _,
        read,
        Supervised::Start {
            incarnation: next,
            ended: Some(Ended::Rerun),
            ..
        },
    ] = restarted[..]
    else {
        panic!(
            "one end and one start behind the period that ended `Rerun(Records)`: {restarted:?}"
        );
    };
    assert_eq!(read, end, "the period's exit is its child's one end");
    assert!(next > first, "{next:?} follows {first:?}");
    fleet.standby_waits();
    assert_eq!(supervised_on(&fleet, at, standby), restarted);
}

/// A period of a standby's wait that carries a witness and ends at its role read with a rerun exit ends its
/// process, as an idle period does, and one start follows that end. On the host-loss layout with no fault
/// scripted, s5's standby, H1, waits
/// under one child. The store commits a bump of s5's record, the wait reads it, and the shard read of H1's
/// next period, which carries a witness, returns the version before it: the regression withdraws the period's
/// store client, and the period ends `Rerun(Records)` ahead of any takeover and queues the process's next
/// incarnation. The wait's view round ahead of that incarnation's turn runs no period for H1, under a record
/// that still names H1 standby: the process ended, and the queued incarnation is its next run. That
/// incarnation reads the child's end, under the label `Rerun` and with no final status, and takes the one
/// start behind it from the core, with a greater incarnation and that label; its role read finds the wait
/// again. The wait's next idle period runs under that child and takes no start of its own.
#[test]
fn a_nominated_period_that_ends_at_its_role_read_ends_its_child_and_its_queued_incarnation_takes_the_one_start_behind_it()
 {
    use super::supervised::Supervised;
    use crate::failover::detect::host::Revalidated;
    use crate::failover::report::Ended;
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut read = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
        let host = fleet.topology.members[member].host;
        let before = fleet.record_now(at);
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &bumped);
        fleet.standby_waits();
        let waiting = supervised_on(fleet, at, member);
        // The period's volume read passes and its shard read returns the version before the bump.
        for arm in [Arm::Pass, Arm::StaleRead] {
            fleet.faults.store.borrow_mut().arm(member as u32, arm);
        }
        let witness = Revalidated {
            shard: bumped.shard,
            target: crate::failover::retire::Target::of(&bumped),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (bumped.active, witness, 0))?;
        let refused = fleet.log.takeovers.last().and_then(|of| of.refused.clone());
        assert_eq!(refused.as_deref(), Some("Rerun(Records)"));
        assert!(
            fleet.refused.contains_key(&(at, member)),
            "the next incarnation is queued"
        );
        let ended = supervised_on(fleet, at, member);
        let periods = fleet.cells[at].waits.len();
        fleet.standby_waits();
        assert_eq!(
            fleet.cells[at].waits.len(),
            periods,
            "the ended process runs no period ahead of its queued incarnation"
        );
        let idle = supervised_on(fleet, at, member);
        let (_, after_loss) =
            (fleet.refused.remove(&(at, member))).expect("the queued incarnation");
        fleet.rerun_refused(live, slots, (at, member, after_loss))?;
        assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
        let rerun = supervised_on(fleet, at, member);
        fleet.standby_waits();
        assert_eq!(
            fleet.cells[at].waits.len(),
            periods + 1,
            "the wait runs on behind the incarnation's role read"
        );
        let waited = supervised_on(fleet, at, member);
        read = Some((host, waiting, [ended, idle], rerun, waited));
        Ok(())
    });
    ran.expect("a run inside the limits");
    let (host, waiting, [ended, idle], rerun, waited) = read.expect("the script ran");
    let Some(&Supervised::Start {
        incarnation: first, ..
    }) = waiting.last()
    else {
        panic!("the start of the wait's child: {waiting:?}");
    };
    assert_eq!(
        ended, waiting,
        "the process's next run reads the period's end"
    );
    assert_eq!(
        idle, waiting,
        "no start stands between the period's end and the queued incarnation"
    );
    let end = Supervised::End {
        host,
        incarnation: first,
        label: Some(Ended::Rerun),
        unpublished: false,
    };
    let [
        read,
        Supervised::Start {
            incarnation: next,
            ended: Some(Ended::Rerun),
            ..
        },
        Supervised::Starting {
            run: announced,
            ended: Some(Ended::Rerun),
            ..
        },
        Supervised::Recovered { .. },
    ] = rerun[waiting.len()..]
    else {
        panic!(
            "one end and one start behind the period that ended `Rerun(Records)`, the queued incarnation's: \
             {rerun:?}"
        );
    };
    assert_eq!(read, end, "the period's exit is its child's one end");
    assert!(next > first, "{next:?} follows {first:?}");
    assert_eq!(announced.1, next);
    assert_eq!(
        waited, rerun,
        "the wait behind the incarnation runs under its child"
    );
}

/// A witness that reaches a process whose next incarnation is queued runs no period ahead of that incarnation,
/// as no idle period runs there. On the host-loss layout with no fault scripted, the period of s5's standby,
/// H1, that carries a witness ends `Rerun(Records)` at its role read and queues the process's next incarnation,
/// as in the case above. A second witness then reaches H1 ahead of that incarnation's turn, a lapsed one,
/// whose period would start no takeover and end `Stopped`. The process ended at its exit, and the queued
/// incarnation is its next run: the witness runs no period, the supervisor reads no end and its core gives no
/// start. The queued incarnation then reads the one end of the child that exited, under the label `Rerun`,
/// and takes the one start behind it, under that label. A period there would have read that end and taken
/// that start, and the queued incarnation would have ended the period's child under no label, with no exit of
/// its own noted, and started under none.
#[test]
fn a_witness_runs_no_period_for_a_process_whose_next_incarnation_is_queued_and_that_incarnation_takes_the_one_labelled_start()
 {
    use super::supervised::Supervised;
    use crate::failover::detect::host::Revalidated;
    use crate::failover::report::Ended;
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut read = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
        let host = fleet.topology.members[member].host;
        let before = fleet.record_now(at);
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &bumped);
        fleet.standby_waits();
        // The period's volume read passes and its shard read returns the version before the bump.
        for arm in [Arm::Pass, Arm::StaleRead] {
            fleet.faults.store.borrow_mut().arm(member as u32, arm);
        }
        let witness = |until_us: u64| Revalidated {
            shard: bumped.shard,
            target: crate::failover::retire::Target::of(&bumped),
            until_us,
        };
        fleet.take_over(live, slots, member, (bumped.active, witness(u64::MAX), 0))?;
        let refused = fleet.log.takeovers.last().and_then(|of| of.refused.clone());
        assert_eq!(refused.as_deref(), Some("Rerun(Records)"));
        assert!(
            fleet.refused.contains_key(&(at, member)),
            "the next incarnation is queued"
        );
        let ended = supervised_on(fleet, at, member);
        fleet.take_over(live, slots, member, (bumped.active, witness(0), 0))?;
        assert!(
            fleet.refused.contains_key(&(at, member)),
            "the incarnation stays queued behind the second witness"
        );
        let withheld = supervised_on(fleet, at, member);
        let (_, after_loss) =
            (fleet.refused.remove(&(at, member))).expect("the queued incarnation");
        fleet.rerun_refused(live, slots, (at, member, after_loss))?;
        let rerun = supervised_on(fleet, at, member);
        read = Some((host, ended, withheld, rerun));
        Ok(())
    });
    ran.expect("a run inside the limits");
    let (host, ended, withheld, rerun) = read.expect("the script ran");
    let Some(&Supervised::Start {
        incarnation: first, ..
    }) = ended.last()
    else {
        panic!("the start of the wait's child: {ended:?}");
    };
    let end = Supervised::End {
        host,
        incarnation: first,
        label: Some(Ended::Rerun),
        unpublished: false,
    };
    let [
        read,
        Supervised::Start {
            incarnation: next,
            ended: Some(Ended::Rerun),
            ..
        },
        Supervised::Starting {
            run: announced,
            ended: Some(Ended::Rerun),
            ..
        },
        Supervised::Recovered { .. },
    ] = rerun[ended.len()..]
    else {
        panic!(
            "one end and one start behind the exit, each under its label, the queued incarnation's: {:?}",
            &rerun[ended.len()..]
        );
    };
    assert_eq!(read, end, "the exit is its child's one end");
    assert!(next > first, "{next:?} follows {first:?}");
    assert_eq!(announced.1, next);
    assert_eq!(
        withheld, ended,
        "the second witness ran no period: no end and no start stand ahead of the queued incarnation"
    );
}

/// The exit and phase table: a waiting phase holds no device. In the host-loss case every view period of
/// each standby's wait ends `Exit::Stopped` and its fencer never connects (the standby-wait test checks the
/// exits). Under plant `WaitDevice` (code 41) the wait of s4's standby starts its fencer's device before each period:
/// the production wait returns that device with `Exit::Fault` before its first period, the fleet lists the exit, and
/// the host scenario's check fails the run by its waiting-phase rule.
#[test]
fn a_wait_whose_fencer_holds_a_device_ends_fault_and_fails_the_waiting_phase_rule() {
    let report = run(&Config::host_loss(1).hostile(Plant::WaitDevice, hosts::DUTY_CELL as u32));
    let report = report.expect("a run inside the limits");
    assert!(report.planted);
    let exits = &report.shards[hosts::DUTY_CELL].wait_exits;
    assert!(
        !exits.is_empty()
            && (exits.iter()).all(|wait| matches!(wait.exit, crate::host::Exit::Fault(_))),
        "{exits:?}"
    );
    let rule = "a standby wait held a device";
    assert_eq!(rule, hosts::WAIT_DEVICE);
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(rule),
        "{}",
        report.summary()
    );
}

/// A restart whose bump's reply is unknown ends `Exit::Held`, and the process publishes the `Held` status with its
/// refusal's class in a host scenario with no reconciler too: H3 crashes and returns two rounds later, before a
/// suspicion, and its restart's bump of s3 times out with no commit. H3's host reads itself unhealthy (s3 exempt),
/// since s3's record names H0 standby elsewhere. `Held::status` builds the recovery of the published entry, and the
/// case reads it three ways: its check names the bump, H3's accepted report carries s3's entry in phase `Held`, and its
/// next step holds H3's recovery slot in H3's last sealed report. The scheduled case runs the whole test: it has no
/// planted control, and it left the fast tier.
pub(super) fn a_held_restart_publishes_its_held_status_in_a_host_scenario_on(root: u64) {
    let mut script = h3_crash_and_return();
    script.push(Episode {
        scope: vec![3],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
        ..script[0].clone()
    });
    let report = scripted(&Config::host_loss(root), script);
    let s3 = &report.shards[3];
    assert!(
        s3.blockers.iter().any(|check| check.contains("Bump")),
        "{:?}",
        s3.blockers
    );
    assert!(
        report.hosts.exempt.contains(&4),
        "{:?}",
        report.hosts.exempt
    );
    // H3's accepted report carries s3's entry in phase `Held`, and the hold's next step keeps H3's recovery slot.
    let held: Vec<(u64, u32)> = (report.hosts.held.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect();
    assert_eq!(held, [(H3, 4)]);
    let slot = report.hosts.sealed(H3).last().map(|gauges| gauges[2]);
    assert_eq!(slot, Some(Gauge::known(1, 1)), "host {H3}");
}

/// Whether a process holds s3 (`Exit::Held`).
fn s3_held(fleet: &Fleet<'_>) -> bool {
    !fleet.cells[3].held.is_empty()
}

/// A returned host's restart that ends `Exit::Held` keeps its return open, and the held process's rerun completes
/// it. H3 crashes and returns two rounds later, its restart's bump of s3 times out with no commit and holds, and a
/// scripted episode then runs the held process's next incarnation. That incarnation restarts s3 on H3 and completes
/// the return as a restart that served at once does: the zone log records the restart at its tenure, and the tenure
/// acknowledges its FILL and its INVALIDATE.
#[test]
fn a_returned_host_s_held_restart_completes_its_return_at_its_rerun() {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script[0].heal = Some(2);
    script.push(Episode {
        scope: vec![3],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
        ..script[0].clone()
    });
    script.push(Episode {
        trigger: Trigger::When(s3_held),
        scope: Vec::new(),
        action: Action::Rerun(3),
        heal: None,
    });
    let report = scripted(&Config::host_loss(1), script);
    let periods = &report.hosts.takeovers;
    let rounds: Vec<u64> = periods.iter().map(|period| period.round).collect();
    let stale = report.hosts.stale_refusals.iter();
    let stale: Vec<u64> = stale.map(|&(round, ..)| round).collect();
    assert_eq!(stale, rounds, "{periods:?}");
    let unwritten = |period: &hosts::Attempt| {
        period.refused.as_deref() == Some("Stopped") && period.commands.is_empty()
    };
    assert!(periods.iter().all(unwritten), "{periods:?}");
    assert_eq!(report.takeovers, 0);
    let s3 = &report.shards[3];
    let last = s3.recoveries.last().expect("a recovery");
    assert_eq!((s3.recoveries.len(), last.host.get()), (2, H3));
    let returned: Vec<_> = (report.zones.restarts.iter())
        .map(|&(shard, host, tenure, _)| (shard, host, tenure))
        .collect();
    assert_eq!(returned, [(4, H3, last.tenure)]);
    assert_eq!(report.zones.acknowledged, 1);
}

/// A held process's hold stands until its next incarnation starts. H3's restart of s3 holds at a bump that times
/// out, and the hold's rerun is queued. With H3's tenure slot taken when the rerun's turn comes, no incarnation
/// runs, H3 still holds s3, and the rerun stays queued; once a slot is free the host loop's next take of the queue
/// starts the incarnation, and the hold ends with it.
#[test]
fn a_held_process_whose_rerun_finds_no_slot_keeps_its_hold_until_an_incarnation_starts() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    let timeout = Arm::Timeout { commit: false };
    fleet
        .faults
        .store
        .borrow_mut()
        .arm_write(member as u32, timeout);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let _inline = Inline::set();
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, true, false), member);
    let restarted = restarted.expect("a restart that stops on no wait");
    assert!(matches!(restarted, super::volumes::Restarted::Held));
    let holds = |fleet: &Fleet<'_>| fleet.cells[at].held.iter().any(|(of, _)| *of == member);
    assert!(holds(&fleet));

    fleet.rerun_held(at);
    fleet.round += 1;
    let due = fleet.refused_due().expect("the held process's rerun");
    assert_eq!(due, (at, member, true));
    slots.used = vec![true];
    let rerun = fleet.rerun_refused(&mut live, &mut slots, due);
    rerun.expect("a rerun that stops on no wait");
    assert_eq!(fleet.log.unslotted, 1);
    assert!(
        holds(&fleet),
        "no incarnation ran, so the process still holds"
    );

    // The rerun stays queued, and the host loop takes it again from the next round.
    assert_eq!(fleet.refused_due(), None);
    fleet.round += 1;
    let due = fleet.refused_due().expect("the rerun that found no slot");
    assert_eq!(due, (at, member, true));
    slots.used = vec![false];
    let rerun = fleet.rerun_refused(&mut live, &mut slots, due);
    rerun.expect("a rerun that stops on no wait");
    assert_eq!(fleet.log.refused_reruns, 1);
    assert!(
        !holds(&fleet),
        "the hold ended with the incarnation that held"
    );
    assert_eq!(fleet.refused_due(), None);
}

/// The `DroppedRerun` plant marks a run where it drops a rerun the fleet would run, and nowhere else. On a started
/// fleet of the restart outage cell under the plant, a rerun of s3 by its owner that the fleet drops in every run
/// is counted and leaves the run unmarked: the rerun of a host that stopped, of a host whose return has the cell's
/// restart queued, and of a host that already serves the cell. The rerun of the running host that serves nothing
/// is the plant's to drop: it is counted and marks the run. No rerun starts an incarnation or counts as run.
#[test]
fn the_dropped_rerun_plant_marks_a_run_only_where_it_drops_a_rerun_the_fleet_would_run() {
    use super::restarting::Cell;
    let config = Config::restart(1, Cell::Outage).hostile(Plant::DroppedRerun, 0);
    let at = hosts::FAULTED;
    let _inline = Inline::set();
    let mut marked = Vec::new();
    for case in ["stopped", "returning", "serving", "idle"] {
        let (mut fleet, draws) = hosted(&config);
        fleet.draws = Some(draws);
        let member = fleet.cells[at].placement.owner;
        let grounds = [Grounds::shared(fleet.share_on(member))];
        let pools = [Pools::new(&grounds[0])];
        let mut slots = Slots {
            grounds: &grounds,
            pools: &pools,
            members: vec![member],
            used: vec![false],
        };
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        fleet.hosts[member].up = hosts::Up::Running;
        match case {
            "stopped" => fleet.hosts[member].up = hosts::Up::Down,
            "returning" => fleet.returns.push((at, member)),
            "serving" => {
                let restarted = fleet.restart_by(&mut live, &mut slots, (at, false, false), member);
                assert!(matches!(restarted, Ok(super::volumes::Restarted::Rising)));
                assert!(live[at].is_some() && fleet.cells[at].holder == member);
            }
            _ => assert!(live[at].is_none() && fleet.returns.is_empty()),
        }
        let logged = fleet.degraded.restarts.incarnations.len();
        let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, false));
        rerun.expect("a rerun that stops on no wait");
        assert_eq!(
            (fleet.log.rerun_dropped, fleet.log.refused_reruns),
            (1, 0),
            "{case}"
        );
        assert_eq!(fleet.degraded.restarts.incarnations.len(), logged, "{case}");
        marked.push((case, fleet.planted));
    }
    let only_idle = [
        ("stopped", false),
        ("returning", false),
        ("serving", false),
        ("idle", true),
    ];
    assert_eq!(marked, only_idle);
}

/// Whether H3 holds s3 and a report of H3's present boot reads its recovery slot held under that hold.
fn s3_held_in_h3_s_report(fleet: &Fleet<'_>) -> bool {
    held_in_its_report(fleet, 3, 3)
}

/// H3's crash and return with s3's volume keeping one command of H3's restart fencer, and the held process's rerun
/// once H3's report reads its recovery slot held.
fn h3_unrefused_hold() -> Vec<Episode> {
    let mut script = h3_crash_and_return();
    script.push(Episode {
        scope: Vec::new(),
        action: Action::KeepCommand(3),
        heal: None,
        ..script[0].clone()
    });
    script.push(Episode {
        trigger: Trigger::When(s3_held_in_h3_s_report),
        scope: Vec::new(),
        action: Action::Rerun(3),
        heal: None,
    });
    script
}

/// The judgment of [`h3_unrefused_hold`]'s run: s3's blocker is the `Exit::Held` itself, since no sequence refused;
/// the report's held-entry list is empty and H3's recovery slot reads held; and the held process's rerun completes
/// H3's return as a restart of s3 at its own tenure.
fn unrefused_hold_judged(report: &Report) -> Result<(), String> {
    let s3 = &report.shards[3];
    if !s3.blockers.iter().any(|check| check.starts_with("Held")) {
        return Err(format!("no unrefused held exit: {:?}", s3.blockers));
    }
    let held = &report.hosts.held;
    if !held.is_empty() {
        return Err(format!("held entries {held:?}"));
    }
    if held_slots(report, (H3, 4)) != [slot_held()] {
        return Err(format!("H3's hold {:?}", report.hosts.held_slots));
    }
    let last = s3.recoveries.last().ok_or("no recovery of s3")?;
    let returned: Vec<_> = (report.zones.restarts.iter())
        .map(|&(shard, host, tenure, _)| (shard, host, tenure))
        .collect();
    if (s3.recoveries.len(), last.host.get()) != (2, H3) || returned != [(4, H3, last.tenure)] {
        return Err(format!("H3's return: {:?} {returned:?}", s3.recoveries));
    }
    Ok(())
}

/// DEVICE-FAILURE-HOLD with no refusal: a restart whose sequence succeeds while its fencer still holds a command ends
/// `Exit::Held` with no refusal, and the fleet keeps it as a hold. H3 crashes and returns two rounds later, and s3's
/// volume keeps one command of H3's restart fencer, so `host::recover` returns the outstanding table, which the
/// proven stop drains. The hold's status keeps its attempt running, so it names no check and holds the recovery
/// slot; the report's held-entry list is empty; and `Fleet::rerun_held` runs the held process's next incarnation, which
/// completes H3's return. Control: under `UnrefusedHold` (code 98) H3's restart of s3 over the kept command still
/// ends held, and the fleet keeps no hold; the live planted run is the scheduled row's `held-unrefused-control`.
#[test]
fn a_restart_that_succeeds_with_a_kept_command_holds_with_no_check_and_its_rerun_completes_the_return()
 {
    let running = super::volumes::Held::of_restart(None).status();
    let recovery = running.recovery(0);
    assert_eq!(
        (recovery.outcome, recovery.check, recovery.next),
        (
            Some(crate::failover::report::RecoveryOutcome::Running),
            None,
            None
        )
    );
    assert!(running.holds_slot());
    let report = scripted(&Config::host_loss(1), h3_unrefused_hold());
    assert_eq!(unrefused_hold_judged(&report), Ok(()));
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    assert_eq!(kept_command_holds(&Config::host_loss(1)), (true, false));
    let planted = Config::host_loss(1).hostile(Plant::UnrefusedHold, 3);
    assert_eq!(kept_command_holds(&planted), (false, true));
}

/// Whether H0 holds s3 and a report of H0's present boot reads its recovery slot held under that hold.
fn s3_held_in_h0_s_report(fleet: &Fleet<'_>) -> bool {
    held_in_its_report(fleet, 3, 0)
}

/// DEVICE-FAILURE-HOLD with no refusal on a takeover: H3 crashes, and s3's volume keeps one command of the fencer of
/// H0's takeover, so the takeover's sequence succeeds and `host::stand_by` ends `Exit::Held` with no refusal. The
/// fleet keeps it as a hold of kind takeover. H0 reports its recovery slot as held, then the held process's
/// rerun restarts s3 on H0 at a later tenure: s3 recovers twice, at H3's boot and at that restart, which bumps the
/// record the takeover committed once and serves at the bumped record's tenure.
#[test]
fn a_takeover_that_succeeds_with_a_kept_command_holds_and_its_rerun_serves_the_shard() {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script.push(Episode {
        scope: Vec::new(),
        action: Action::KeepCommand(3),
        heal: None,
        ..script[0].clone()
    });
    script.push(Episode {
        trigger: Trigger::When(s3_held_in_h0_s_report),
        scope: Vec::new(),
        action: Action::Rerun(3),
        heal: None,
    });
    let report = scripted(&Config::host_loss(1), script);
    let refused: Vec<_> = (report.hosts.takeovers.iter())
        .map(|attempt| (attempt.shard, attempt.host, attempt.refused.clone()))
        .collect();
    assert!(
        matches!(&refused[..], [(4, H0, Some(held))] if held.starts_with("Held")),
        "{refused:?}"
    );
    assert!(report.hosts.held.is_empty(), "{:?}", report.hosts.held);
    let slots = &report.hosts.held_slots;
    assert_eq!(held_slots(&report, (H0, 4)), [slot_held()], "{slots:?}");
    let s3 = &report.shards[3];
    assert_eq!(
        s3.recoveries.len(),
        2,
        "H3's boot and the rerun's restart: {:?}",
        s3.recoveries
    );
    let last = s3.recoveries[1];
    assert_eq!((last.host.get(), last.after_crash), (H0, true));
    let (_, records) = &report.evidence.histories[3];
    let taken = (records.iter()).find(|record| record.owner.get() == H0);
    let taken = taken.expect("H0's committed takeover of s3");
    let bumped = records.last().expect("a record of s3");
    assert_eq!(
        (bumped.owner.get(), bumped.attempts),
        (H0, taken.attempts + 1),
        "the rerun's restart bumps the record the takeover committed, once"
    );
    assert_eq!(
        (last.tenure.g, last.tenure.a),
        (bumped.generation.get(), u64::from(bumped.attempts) * 2),
        "the rerun serves s3 at the record its restart bumped"
    );
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
}

/// Under the fleet's rerun arm a takeover's period that itself ends `Exit::Held` reruns with no event of the
/// script: the fifth of the places that record a hold ([`Fleet::held_as_marked`]), which the lost-alone case of
/// the arm does not reach. The script is that of the case above less its `Action::Rerun`: H3 crashes, and s3's
/// volume keeps one command of the fencer of H0's takeover, so the takeover's sequence succeeds and
/// `host::stand_by` ends `Exit::Held` with no refusal. The arm queues the held process's next incarnation, which
/// restarts s3 on H0 as the scripted rerun does: s3 recovers twice, at H3's boot and at that restart, which
/// bumps the record the takeover committed once and serves at the bumped record's tenure. The host log counts
/// that one rerun, and the shard's supervision log holds one start behind a `Held` end, on H0,
/// [`HELD_RERUN_ROUNDS`] rounds or more behind the start ahead of it, which is the start of the standby's child
/// that ran the held period. A takeover's hold that queued no next incarnation would leave s3 with its boot
/// recovery alone.
#[test]
fn under_the_rerun_arm_a_takeover_that_holds_reruns_with_no_script_event_and_serves_the_shard() {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script.push(Episode {
        scope: Vec::new(),
        action: Action::KeepCommand(3),
        heal: None,
        ..script[0].clone()
    });
    let ran = played_rerunning(&Config::host_loss(1), script, Some(HELD_RERUN_ROUNDS));
    let report = ran.expect("a run inside the limits");
    let refused: Vec<_> = (report.hosts.takeovers.iter())
        .map(|attempt| (attempt.shard, attempt.host, attempt.refused.clone()))
        .collect();
    assert!(
        matches!(&refused[..], [(4, H0, Some(held))] if held.starts_with("Held")),
        "{refused:?}"
    );
    let s3 = &report.shards[3];
    assert_eq!(
        s3.recoveries.len(),
        2,
        "H3's boot and the rerun's restart: {:?}",
        s3.recoveries
    );
    let last = s3.recoveries[1];
    assert_eq!((last.host.get(), last.after_crash), (H0, true));
    let (_, records) = &report.evidence.histories[3];
    let taken = (records.iter()).find(|record| record.owner.get() == H0);
    let taken = taken.expect("H0's committed takeover of s3");
    let bumped = records.last().expect("a record of s3");
    assert_eq!(
        (bumped.owner.get(), bumped.attempts),
        (H0, taken.attempts + 1),
        "the rerun's restart bumps the record the takeover committed, once"
    );
    assert_eq!(
        (last.tenure.g, last.tenure.a),
        (bumped.generation.get(), u64::from(bumped.attempts) * 2),
        "the rerun serves s3 at the record its restart bumped"
    );
    assert_eq!(report.hosts.refused_reruns, 1);
    let behind = starts_behind_a_hold(s3);
    let [(host, held, next)] = behind[..] else {
        panic!("one start behind a held end: {behind:?}");
    };
    assert_eq!(host, H0, "{behind:?}");
    assert!(next >= held + HELD_RERUN_ROUNDS, "{behind:?}");
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
}

#[test]
fn a_held_takeover_s_taker_that_crashes_and_returns_restarts_the_shard() {
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script.push(Episode {
        scope: Vec::new(),
        action: Action::KeepCommand(3),
        heal: None,
        ..script[0].clone()
    });
    script.push(Episode {
        trigger: Trigger::When(s3_held_in_h0_s_report),
        scope: vec![0],
        action: Action::Crash,
        heal: Some(2),
    });
    let report = scripted(&Config::host_loss(1), script);
    assert!(report.hosts.held.is_empty(), "{:?}", report.hosts.held);
    let slots = &report.hosts.held_slots;
    assert_eq!(held_slots(&report, (H0, 4)), [slot_held()], "{slots:?}");
    let (_, records) = &report.evidence.histories[3];
    let taken = (records.iter()).position(|record| record.owner.get() == H0);
    let taken = taken.expect("H0's committed takeover of s3");
    assert_eq!(records[taken].standby, None);
    let returned: Vec<_> = (report.zones.restarts.iter())
        .filter(|&&(shard, ..)| shard == 4)
        .map(|&(shard, host, tenure, _)| (shard, host, tenure))
        .collect();
    let s3 = &report.shards[3];
    let last = s3.recoveries.last().expect("a recovery of s3");
    assert_eq!(returned, [(4, H0, last.tenure)], "{:?}", s3.recoveries);
    assert_eq!((last.host.get(), last.after_crash), (H0, true));
    let bumped = records[taken + 1..]
        .iter()
        .any(|record| record.owner.get() == H0 && record.attempts > records[taken].attempts);
    assert!(bumped, "H0's restart bumps the record it took: {records:?}");
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
}

/// The owner each host's record view of s3 names, in host order.
fn s3_owner_views(fleet: &Fleet<'_>) -> Vec<u64> {
    let shard = fleet.cells[3].placement.shard;
    (fleet.hosts.iter())
        .filter_map(|host| host.records.iter().find(|record| record.shard == shard))
        .map(|record| record.owner.get())
        .collect()
}

/// H0's takeover of s3 from a witness for the stored record's target, run by hand on the host-loss fleet after its
/// boot and tail rounds with no fault episode. `arrange` readies the fleet first; every host's record view of s3
/// then names H3 owner, and `judge` reads the fleet once `Fleet::take_over` returned.
fn h0_takes_s3_over_by_hand(
    arrange: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
    judge: impl FnOnce(&Fleet<'_>),
) {
    let (at, member) = (3, 0);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        arrange(fleet, live, slots)?;
        let before = fleet.record_now(at);
        assert_eq!(s3_owner_views(fleet), [H3; 6]);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        judge(fleet);
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// A takeover that ends `Exit::Held` after its write committed is the shard's blocker, as a held restart is, and the
/// hosts read the record it wrote: s3's volume keeps one command of the fencer of H0's takeover, so the period's
/// sequence succeeds and the period itself ends `Exit::Held` with no refusal. H0 then holds the cell, the cell reads
/// blocked with that exit its one blocker, H3's tenure is deposed, and every running host's record view of s3 names
/// H0 owner.
#[test]
fn a_takeover_that_holds_after_its_write_blocks_the_shard_and_every_running_host_reads_the_taken_record()
 {
    h0_takes_s3_over_by_hand(
        |fleet, _, _| {
            fleet.cells[3].keeps.set(true);
            Ok(())
        },
        |fleet| {
            let attempt = fleet.log.takeovers.last().expect("the takeover's attempt");
            let held = attempt.refused.clone().expect("the period's exit");
            assert!(held.starts_with("Held"), "{held}");
            let cell = &fleet.cells[3];
            let kept = (cell.holder, cell.blocked, cell.blockers.clone());
            assert_eq!(
                (kept, s3_owner_views(fleet)),
                ((0, true, vec![held]), vec![H0; 6])
            );
            assert_eq!(fleet.deposed, [(3, 3)]);
        },
    );
}

/// The next incarnation of a refused takeover that ends `Exit::Held` with s3's volume up holds the shard its
/// takeover wrote: H0's compare-and-swap commits with an unknown reply, so the period ends `Rerun(Takeover)` before
/// its fencer builds a table, and s3's volume keeps one command of the next incarnation's restart fencer, which
/// ends `Exit::Held` with no refusal. H0 then holds the cell as a restart, the cell reads blocked with that exit its
/// blocker, H3's tenure is deposed, and every running host's record view of s3 names H0 owner.
#[test]
fn a_restart_that_holds_after_its_refused_takeover_committed_blocks_the_shard_and_the_hosts_read_its_record()
 {
    h0_takes_s3_over_by_hand(
        |fleet, _, _| {
            let timeout = Arm::Timeout { commit: true };
            fleet.faults.store.borrow_mut().arm_write(0, timeout);
            fleet.cells[3].keeps.set(true);
            Ok(())
        },
        |fleet| {
            let attempt = fleet.log.takeovers.last().expect("the takeover's attempt");
            assert_eq!(attempt.refused.as_deref(), Some("TakeOver"));
            let cell = &fleet.cells[3];
            let holds: Vec<_> = (cell.held.iter())
                .map(|(of, held)| (*of, held.kind))
                .collect();
            let restart = crate::failover::report::RecoveryKind::Restart;
            assert_eq!(holds, [(0, restart)]);
            let blocker = cell.blockers.last().expect("the held exit's blocker");
            assert!(blocker.starts_with("Held"), "{blocker}");
            let kept = (cell.holder, cell.blocked);
            assert_eq!((kept, s3_owner_views(fleet)), ((0, true), vec![H0; 6]));
            assert_eq!(fleet.deposed, [(3, 3)]);
        },
    );
}

/// Over a stalled volume the process whose takeover committed keeps the shard whichever exit ends its next
/// incarnation. s3's volume stalls, and H3's restart holds. H0's requests then take queued arms: the four reads and
/// the write of its takeover's period and both reads of its next incarnation's role read pass, and that
/// incarnation's own first record read inside `host::recover` is unavailable. The period's first Report gets no
/// completion and the period ends `Rerun(Takeover)` with its write committed; the next incarnation ends
/// `Rerun(Records)`, which holds nothing. H0 is the cell's holder all the same, its next incarnation is queued, and
/// every running host's record view of s3 names H0 owner.
#[test]
fn a_takeover_s_next_incarnation_that_ends_at_a_rerun_exit_over_a_stalled_volume_keeps_the_shard() {
    h0_takes_s3_over_by_hand(
        |fleet, live, slots| {
            fleet.fail_volume(live, slots, 3, super::volumes::Device::Stalled)?;
            assert_eq!(fleet.cells[3].holder, 3);
            let passes = 4 + 1 + 2;
            let mut faults = fleet.faults.store.borrow_mut();
            for _ in 0..passes {
                faults.arm(0, Arm::Pass);
            }
            faults.arm(0, Arm::Unavailable);
            Ok(())
        },
        |fleet| {
            let attempt = fleet.log.takeovers.last().expect("the takeover's attempt");
            assert_eq!(attempt.refused.as_deref(), Some("FirstReport"));
            let cell = &fleet.cells[3];
            assert_eq!(cell.blockers.last().map(String::as_str), Some("Records"));
            assert!(cell.held.iter().all(|(of, _)| *of != 0), "{:?}", cell.held);
            assert!(fleet.refused.contains_key(&(3, 0)), "{:?}", fleet.refused);
            assert_eq!((cell.holder, s3_owner_views(fleet)), (0, vec![H0; 6]));
        },
    );
}

/// H3's restart of s3 over a volume that keeps one command of its fencer, run alone on `config`'s fleet: whether
/// the fleet keeps H3's hold of s3, and whether the run planted. The restart ends `Exit::Held` with no refusal.
fn kept_command_holds(config: &Config) -> (bool, bool) {
    let (mut fleet, _draws) = hosted(config);
    let (at, member) = (3, 3);
    fleet.hosts[member].up = hosts::Up::Running;
    fleet.cells[at].keeps.set(true);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, true, false), member);
    let restarted = restarted.expect("a restart that stops on no wait");
    assert!(matches!(restarted, super::volumes::Restarted::Held));
    let blocker = fleet.cells[at]
        .blockers
        .last()
        .expect("the held exit's blocker");
    assert!(blocker.starts_with("Held"), "{blocker}");
    assert!(
        !fleet.cells[at].keeps.get(),
        "the restart took the kept command"
    );
    let holds = fleet.cells[at].held.iter().any(|(of, _)| *of == member);
    (holds, fleet.planted)
}

/// The rounds after the hosts' start past which [`an_unrefused_hold_the_fleet_drops_stalls_the_settle_on`] reads a
/// stall: above the round at which [`h3_unrefused_hold`]'s unplanted run settles on roots 1 and 2 (the control runs that sibling first), and well below the host loop's horizon.
const UNREFUSED_HORIZON: u64 = 600;

/// The live control of [`a_restart_that_succeeds_with_a_kept_command_holds_with_no_check_and_its_rerun_completes_the_return`]:
/// under `UnrefusedHold` (code 98) the fleet keeps no hold for H3's held restart of s3, so H3 publishes no `Held`
/// entry, no rerun runs, s3 is never served again, and the run stalls at the host scenario's settle under a horizon
/// of [`UNREFUSED_HORIZON`] rounds. The control reads the stalled fleet itself: the plant fired, s3's last blocker is
/// H3's held exit with no refusal, H3 keeps no hold of s3 and published no `Held` entry. The unplanted run of the
/// same script settles inside the same horizon.
pub(super) fn an_unrefused_hold_the_fleet_drops_stalls_the_settle_on(root: u64) {
    let unplanted = unrefused_hold_within(&Config::host_loss(root));
    let report = unplanted.expect("the unplanted script settles inside the control's horizon");
    assert_eq!(unrefused_hold_judged(&report), Ok(()));
    let config = Config::host_loss(root).hostile(Plant::UnrefusedHold, 3);
    let mut dropped = None;
    let ran = unrefused_hold_observed(&config, |fleet| {
        let cell = &fleet.cells[3];
        dropped = Some((
            fleet.planted,
            cell.blockers.last().cloned(),
            cell.held.iter().any(|(of, _)| *of == 3),
            fleet.hosts[3].slot.map(|(_, gauge)| gauge),
        ));
    });
    match ran {
        Err(Stopped::Stalled(stall)) => {
            assert_eq!(stall.waited, "the host scenario's settle", "{stall:?}")
        }
        other => panic!("{:?}", other.map(|report| unrefused_hold_judged(&report))),
    }
    let (planted, blocker, held, slot) = dropped.expect("the stalled fleet");
    assert!(planted, "the plant fired");
    assert!(
        blocker
            .as_deref()
            .is_some_and(|check| check.starts_with("Held")),
        "s3's last blocker is the unrefused held exit: {blocker:?}"
    );
    assert!(!held, "the fleet kept no hold of s3 for H3");
    assert_eq!(
        slot,
        Some(Gauge::known(0, 1)),
        "H3's last report reads its recovery slot free"
    );
}

/// [`h3_unrefused_hold`]'s run of `config` under a horizon of [`UNREFUSED_HORIZON`] rounds.
fn unrefused_hold_within(config: &Config) -> Result<Report, Stopped> {
    unrefused_hold_observed(config, |_| {})
}

/// [`unrefused_hold_within`], with `observe` reading the fleet once its host loop ended, a stall included.
fn unrefused_hold_observed(
    config: &Config,
    observe: impl FnOnce(&Fleet<'_>),
) -> Result<Report, Stopped> {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(h3_unrefused_hold(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(config);
    fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.horizon = UNREFUSED_HORIZON;
        let ran = fleet.run_hosts(live, slots);
        observe(fleet);
        ran
    })
}

/// A returned host's restart that holds queues no next incarnation, so the return reads as still to run
/// (`Fleet::returning`) only from the round the hold's rerun is queued. H3's restart of s3 after its return holds at
/// a bump that times out. The rerun's first turn finds H3's tenure slot taken: the turn counts as unslotted, and the
/// rerun stays queued as the return's. At its next turn the rerun's tenure rises, and the return is complete once its
/// session is active. The zone's settlement follows the same reading, with the fleet's down list empty: the zone
/// settles while the hold's rerun is still to be queued, waits from the round the rerun is queued, and settles in
/// the round the rerun ran.
#[test]
fn a_returned_host_s_held_restart_reads_as_returning_once_its_rerun_is_queued() {
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    let timeout = Arm::Timeout { commit: false };
    fleet
        .faults
        .store
        .borrow_mut()
        .arm_write(member as u32, timeout);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let returned = fleet.restart_returned(&mut live, &mut slots, (at, member));
    returned.expect("a restart that stops on no wait");
    assert!(fleet.cells[at].held.iter().any(|(of, _)| *of == member));
    assert!(fleet.returning.is_empty(), "{:?}", fleet.returning);
    // The down list is empty, so the queued returns alone decide the settlement, and a hold joins them with its rerun.
    assert!(fleet.zone_log.down.is_empty());
    fleet.returned_at = Some(fleet.round);
    fleet.zone_settled(&live);
    assert_eq!(fleet.zone_log.settled_in, Some(0));
    // The log keeps its first settlement; cleared, it shows what each later round reads.
    fleet.zone_log.settled_in = None;

    fleet.rerun_held(at);
    assert!(fleet.returning.contains(&(at, member)));
    fleet.zone_settled(&live);
    assert_eq!(fleet.zone_log.settled_in, None, "the rerun is queued");
    fleet.round += 1;
    let due = fleet.refused_due().expect("the held process's rerun");
    slots.used = vec![true];
    let unslotted = fleet.rerun_refused(&mut live, &mut slots, due);
    unslotted.expect("a rerun that stops on no wait");
    assert_eq!(fleet.log.unslotted, 1);
    assert!(
        fleet.returning.contains(&(at, member)),
        "the rerun that found no slot is still the return's: {:?}",
        fleet.returning
    );
    slots.used = vec![false];
    fleet.round += 1;
    let due = fleet.refused_due().expect("the rerun that found no slot");
    let rerun = fleet.rerun_refused(&mut live, &mut slots, due);
    rerun.expect("a rerun that stops on no wait");
    assert!(fleet.returning.is_empty(), "{:?}", fleet.returning);
    // The rerun ran two rounds after the return.
    fleet.zone_settled(&live);
    assert_eq!(fleet.zone_log.settled_in, Some(2));
    // The rerun's tenure rises with the return, and the zone log lists the restart once its session is active.
    assert_eq!((fleet.rises.len(), fleet.zone_log.restarts.len()), (1, 0));
    for _ in 0..64 {
        fleet.step_rises(&mut live).expect("a rise inside its wait");
        if fleet.rises.is_empty() {
            break;
        }
        fleet.turn(&mut live);
    }
    assert!(fleet.rises.is_empty(), "the rise ended");
    assert_eq!(fleet.zone_log.restarts.len(), 1);
}

/// A `Standby` status as the fleet publishes it for s0: the standby's member and the target its status carries.
type Published = Option<(usize, crate::failover::retire::Target)>;

/// Commits `value` as the next version of the record stored under `key`.
pub(super) fn commit(fleet: &Fleet<'_>, key: Key, value: Vec<u8>) {
    let stored = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored record");
    let write = Write::Exact {
        expect: stored.version,
        value,
    };
    let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

/// Commits `record` as the next version of its shard's stored record.
pub(super) fn commit_shard(fleet: &Fleet<'_>, record: &ShardRecord) {
    commit(fleet, Key::Shard(record.shard), record.encode());
}

/// `unobserve` preserves `member`'s watermark marks and sets each presence to unobserved.
pub(super) fn unobserve(fleet: &Fleet<'_>, member: usize) {
    use crate::storage::store::WatermarkLog;
    let mut log = fleet.hosts[member].log.clone();
    let bare = log.held().unobserved();
    log.record(&bare).expect("a record of the host's log");
}

/// Three view periods of the wait of s0's standby. The first reads s0's record. The store then commits a bump of
/// the record, and the second period runs with `arms` queued for its volume read and its shard read. The third
/// runs with no arm. Returns the statuses that carry the first record's target and the bumped record's, and the
/// statuses published after the second and the third period.
fn the_standby_s_status_across_a_bump_read_under(
    arms: [Arm; 2],
) -> (Published, Published, [Published; 2]) {
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let read = fleet.record_now(at);
    let standby = (read.standby)
        .and_then(|host| fleet.member_of(host))
        .expect("s0's standby");
    let published = |fleet: &Fleet<'_>| fleet.cells[at].waiting.map(|(of, target, _)| (of, target));
    fleet.standby_waits();
    assert_eq!(published(&fleet), Some((standby, Target::of(&read))));
    let bumped = ShardRecord {
        attempts: read.attempts + 1,
        ..read
    };
    commit_shard(&fleet, &bumped);
    for arm in arms {
        fleet.faults.store.borrow_mut().arm(standby as u32, arm);
    }
    fleet.standby_waits();
    assert_eq!(fleet.cells[at].waits.last(), Some(&(2, 0)));
    assert!(fleet.cells[at].wait_exits.is_empty());
    let armed = published(&fleet);
    fleet.standby_waits();
    let targets = [&read, &bumped].map(|record| Some((standby, Target::of(record))));
    (targets[0], targets[1], [armed, published(&fleet)])
}

/// A standby's `Standby` status carries the target of the last shard record its wait read. A view period whose
/// shard read returns no value reads no role, so the status keeps the earlier target while the store holds a later
/// version.
#[test]
fn a_view_period_whose_shard_read_returns_no_value_keeps_the_standby_s_published_target() {
    let (volume_read, shard_read) = (Arm::Pass, Arm::Unavailable);
    let (first, bumped, [armed, unarmed]) =
        the_standby_s_status_across_a_bump_read_under([volume_read, shard_read]);
    assert_eq!(armed, first);
    assert_eq!(unarmed, bumped);
}

/// A view period whose two reads each take a queued arm that passes them reads its role, so the standby's status
/// carries the target of the record that period read.
#[test]
fn a_view_period_whose_reads_pass_under_queued_arms_publishes_the_target_it_read() {
    let (_, bumped, [armed, unarmed]) =
        the_standby_s_status_across_a_bump_read_under([Arm::Pass, Arm::Pass]);
    assert_eq!(armed, bumped);
    assert_eq!(unarmed, bumped);
}

/// The waiting standby's status comes from the production wait: once a view period of the waits ran, s0's standby
/// turns over the status `host::stand_by` published to its period's status cell, phase `Standby` at the record's
/// target with the report entry `host::recover::standing` built, role `Standby` and named, since its enrolled pair
/// stands on the active volume. Before any period the process publishes only the target with no entry. A new
/// incarnation's role read at the same target, and an ended wait, each forget the status this host's earlier wait
/// published (`Fleet::forget_published`) and keep every other host's.
#[test]
fn a_waiting_standby_turns_over_the_status_and_entry_the_production_wait_published() {
    use crate::failover::report::{Phase as OwnerPhase, RecordedRole};
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let record = fleet.record_now(at);
    let host = record.standby.expect("s0's standby");
    let standby = fleet.member_of(host).expect("s0's standby member");
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let now = fleet.detector_now();
    let target = crate::failover::retire::Target::of(&record);
    fleet.publish_wait(at, standby, target);
    let shard = fleet.cells[at].placement.shard;
    let early = fleet.statuses(&live, standby, now);
    let early = (early.iter()).find(|status| status.shard == shard);
    let early = early.expect("the incarnation's Standby status");
    assert_eq!(
        (early.phase, early.target, early.entry),
        (OwnerPhase::Standby, Some(target), None)
    );
    fleet.standby_waits();
    let published = fleet.cells[at].published.borrow().clone();
    let [(of, published)] = published[..] else {
        panic!("one published status: {published:?}");
    };
    assert_eq!(of, host);
    let statuses = fleet.statuses(&live, standby, now);
    let sent = (statuses.iter()).find(|status| status.shard == shard);
    let sent = sent.expect("the standby's status");
    assert_eq!(sent.phase, OwnerPhase::Standby);
    assert_eq!(sent.target, Some(target));
    assert_eq!(sent.entry, published.entry);
    // The whole published status goes out under this process's run.
    let (pid, incarnation) = fleet.run_or_start(standby, at);
    let whole = crate::host::link::Status {
        pid,
        incarnation,
        ..published
    };
    assert_eq!(*sent, whole);
    assert_eq!(sent.volume, record.active);
    let entry = sent.entry.expect("the production wait's entry");
    assert_eq!(
        (entry.role, entry.named),
        (Some(RecordedRole::Standby), Some(true))
    );
    // Another host's publication at the waiting target, and this host's at another target, each leave this
    // process an entryless `Standby` at the waiting target.
    let other = (fleet.topology.members.iter().map(|member| member.host))
        .find(|&other| other != host)
        .expect("another host");
    let later = crate::failover::retire::Target {
        attempts: target.attempts + 1,
        ..target
    };
    for (writer, at_target) in [(other, target), (host, later)] {
        let foreign = crate::host::link::Status {
            target: Some(at_target),
            ..published
        };
        fleet.cells[at].published.replace(vec![(writer, foreign)]);
        let statuses = fleet.statuses(&live, standby, now);
        let bare = (statuses.iter()).find(|status| status.shard == shard);
        let bare = bare.expect("the standby's status");
        assert_eq!(
            (bare.pid, bare.phase, bare.volume, bare.target, bare.entry),
            (pid, OwnerPhase::Standby, record.active, Some(target), None),
            "{writer:?} at {at_target:?}"
        );
    }
    // A new incarnation's role read at the waiting target forgets the status this host's earlier wait published
    // there and keeps the other host's: the process is an entryless `Standby` again until its own first period.
    let both = vec![(other, published), (host, published)];
    let publishers = |fleet: &Fleet<'_>| -> Vec<Host> {
        let published = fleet.cells[at].published.borrow();
        published.iter().map(|(of, _)| *of).collect()
    };
    fleet.cells[at].published.replace(both.clone());
    fleet.publish_wait(at, standby, target);
    let statuses = fleet.statuses(&live, standby, now);
    let again = (statuses.iter()).find(|status| status.shard == shard);
    let again = again.expect("the new incarnation's status");
    assert_eq!(
        (again.phase, again.target, again.entry),
        (OwnerPhase::Standby, Some(target), None)
    );
    assert_eq!(publishers(&fleet), [other]);
    // An ended wait forgets it too and clears the cell's waiting process.
    fleet.cells[at].published.replace(both);
    fleet.end_wait(at, standby);
    assert_eq!(fleet.cells[at].waiting, None);
    assert_eq!(publishers(&fleet), [other]);
}

/// The replies a role read of cell `at` returns from the store's current records, the volume record's and the shard
/// record's by key, as `Fleet::publish_read` takes them.
fn role_read(fleet: &Fleet<'_>, at: usize) -> std::cell::RefCell<super::owners::Returned> {
    let store = fleet.store.0.borrow();
    let placement = fleet.cells[at].placement;
    let keys = [Key::Volume(placement.volume), Key::Shard(placement.shard)];
    let items = keys.map(|key| (key, store.current(&key).cloned().expect("a stored record")));
    std::cell::RefCell::new(items.into_iter().collect())
}

/// [`role_read`] of cell `at` whose reply for `key` carries `value` in place of the stored value, at the stored
/// version.
fn role_read_with(
    fleet: &Fleet<'_>,
    at: usize,
    key: Key,
    value: Vec<u8>,
) -> std::cell::RefCell<super::owners::Returned> {
    let returned = role_read(fleet, at);
    let mut replies = returned.borrow_mut();
    replies.get_mut(&key).expect("a key of the role read").value = value;
    drop(replies);
    returned
}

/// A role read whose returned shard reply does not decode as s0's record reads no role: `Fleet::publish_read` leaves
/// the standby's `Standby` status and its target as they were and counts no unpublished period. The call follows a
/// period that published nothing, so a `publish_read` that read the standby role in spite of the reply would count
/// that period. The next role read of a good reply renews the target: the store commits s0's record at one more
/// attempt, and the next view period publishes that record's target and counts no unpublished period.
#[test]
fn a_malformed_shard_reply_leaves_the_standby_status_as_it_was() {
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let record = fleet.record_now(at);
    let host = record.standby.expect("s0's standby");
    let standby = fleet.member_of(host).expect("s0's standby member");
    fleet.standby_waits();
    let waiting = fleet.cells[at].waiting;
    assert_eq!(waiting, Some((standby, Target::of(&record), record.active)));
    let shard = Key::Shard(fleet.cells[at].placement.shard);
    let returned = role_read_with(&fleet, at, shard, vec![0xFF; 3]);
    fleet.cells[at].period_published.set(false);
    fleet.publish_read(at, standby, &returned);
    assert_eq!(fleet.cells[at].waiting, waiting);
    assert_eq!(fleet.log.unpublished_waits, 0);
    let bumped = ShardRecord {
        attempts: record.attempts + 1,
        ..record
    };
    commit_shard(&fleet, &bumped);
    let renewed = Some((standby, Target::of(&bumped), bumped.active));
    assert_ne!(renewed, waiting);
    fleet.standby_waits();
    assert_eq!(fleet.cells[at].waiting, renewed);
    assert_eq!(fleet.log.unpublished_waits, 0);
}

/// A role read whose returned volume reply is a well-formed record of another volume reads no role, as the store
/// client refuses a record that does not name its key: `Fleet::publish_read` leaves the standby's `Standby` status
/// and its target as they were and counts no unpublished period.
#[test]
fn a_volume_reply_of_another_volume_leaves_the_standby_status_as_it_was() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let host = fleet.record_now(at).standby.expect("s0's standby");
    let standby = fleet.member_of(host).expect("s0's standby member");
    fleet.standby_waits();
    let waiting = fleet.cells[at].waiting;
    assert!(waiting.is_some_and(|(of, ..)| of == standby));
    let volume = fleet.cells[at].placement.volume;
    let (_, own) = fleet.volume_read(at);
    let other = VolumeRecord {
        volume: fleet.cells[at + 1].placement.volume,
        ..own
    };
    assert_ne!(other.volume, volume);
    let returned = role_read_with(&fleet, at, Key::Volume(volume), other.encode());
    fleet.publish_read(at, standby, &returned);
    assert_eq!(fleet.cells[at].waiting, waiting);
    assert_eq!(fleet.log.unpublished_waits, 0);
}

/// A role read whose returned volume reply does not decode as s0's volume record reads no role:
/// `Fleet::publish_read` leaves the standby's `Standby` status and its target as they were and counts no unpublished
/// period. The call follows a period that published nothing, so a `publish_read` that read the standby role in spite
/// of the reply would count that period.
#[test]
fn a_malformed_volume_reply_leaves_the_standby_status_as_it_was() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let host = fleet.record_now(at).standby.expect("s0's standby");
    let standby = fleet.member_of(host).expect("s0's standby member");
    fleet.standby_waits();
    let waiting = fleet.cells[at].waiting;
    assert!(waiting.is_some_and(|(of, ..)| of == standby));
    let malformed = vec![0xFF; 3];
    assert!(VolumeRecord::decode(&malformed).is_err());
    let volume = Key::Volume(fleet.cells[at].placement.volume);
    let returned = role_read_with(&fleet, at, volume, malformed);
    fleet.cells[at].period_published.set(false);
    fleet.publish_read(at, standby, &returned);
    assert_eq!(fleet.cells[at].waiting, waiting);
    assert_eq!(fleet.log.unpublished_waits, 0);
}

/// A role read whose returned shard reply is a well-formed record of another shard reads no role, as the store
/// client refuses a record that does not name its key: `Fleet::publish_read` leaves the standby's `Standby` status
/// and its target as they were and counts no unpublished period. The reply is s0's record under s1's shard at one
/// more attempt, so it names s0's volume active and the standby's host standby: a read that took it would move the
/// status to that attempt's target and count the period, which published nothing.
#[test]
fn a_shard_reply_of_another_shard_leaves_the_standby_status_as_it_was() {
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let own = fleet.record_now(at);
    let host = own.standby.expect("s0's standby");
    let standby = fleet.member_of(host).expect("s0's standby member");
    fleet.standby_waits();
    let waiting = fleet.cells[at].waiting;
    assert_eq!(waiting, Some((standby, Target::of(&own), own.active)));
    let other = ShardRecord {
        shard: fleet.cells[at + 1].placement.shard,
        attempts: own.attempts + 1,
        ..own
    };
    assert_ne!(other.shard, own.shard);
    let returned = role_read_with(&fleet, at, Key::Shard(own.shard), other.encode());
    fleet.cells[at].period_published.set(false);
    fleet.publish_read(at, standby, &returned);
    assert_eq!(fleet.cells[at].waiting, waiting);
    assert_eq!(fleet.log.unpublished_waits, 0);
}

/// STANDBY-PUBLISHES is judged per period: a view period of s0's standby wait whose role read names its host
/// standby publishes that read's status, and the fleet counts no unpublished period. The same role read handed to
/// `Fleet::publish_read` after a period that published nothing counts one, and the report that carries that count
/// fails the standby-publication rule by name.
#[test]
fn a_standby_period_that_publishes_no_status_for_its_read_fails_the_publication_rule() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let record = fleet.record_now(at);
    let host = record.standby.expect("s0's standby");
    let standby = fleet.member_of(host).expect("s0's standby member");
    fleet.standby_waits();
    assert!(fleet.cells[at].period_published.get());
    assert_eq!(fleet.log.unpublished_waits, 0);
    let returned = role_read(&fleet, at);
    fleet.publish_read(at, standby, &returned);
    assert_eq!(
        fleet.log.unpublished_waits, 0,
        "the period published its read"
    );
    fleet.cells[at].period_published.set(false);
    let returned = role_read(&fleet, at);
    fleet.publish_read(at, standby, &returned);
    assert_eq!(fleet.log.unpublished_waits, 1);
    let mut report = passing(&config);
    assert_eq!(report.hosts.unpublished_waits, 0);
    report.hosts.unpublished_waits = 1;
    assert_eq!(
        hosts::expected(&report),
        Verdict::Fail(hosts::WAIT_UNPUBLISHED, "1 periods".to_owned())
    );
}

/// Each waiting host's publication stands beside the others of its cell. s2's volume holds a third attach, of H1,
/// and with H1's pair gone from the volume record H1's unnamed wait runs a view period of s2 after the named
/// standby's. Both periods publish, and the named standby turns over the entry its own wait published.
#[test]
fn an_unnamed_host_s_period_keeps_the_named_standby_s_published_status() {
    use crate::failover::report::{Phase as OwnerPhase, RecordedRole};
    let config = Config::attach_survivor(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = hosts::ATTACH_CELL;
    let third = fleet.topology.members[1].host;
    assert_eq!(third.get(), H1);
    let mut volume = fleet.volume_now(at);
    volume.pairs.retain(|recorded| recorded.host != third);
    commit(&fleet, Key::Volume(volume.volume), volume.encode());
    let record = fleet.record_now(at);
    let host = record.standby.expect("s2's standby");
    let standby = fleet.member_of(host).expect("s2's standby member");
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let now = fleet.detector_now();
    let target = crate::failover::retire::Target::of(&record);
    fleet.publish_wait(at, standby, target);
    fleet.standby_waits();
    fleet.unnamed_waits();
    let published: Vec<_> = (fleet.cells[at].published.borrow().iter())
        .copied()
        .collect();
    let published =
        |of: Host| (published.iter()).find_map(|&(host, status)| (host == of).then_some(status));
    let unnamed = published(third).expect("the unnamed host's period published");
    let entry = unnamed.entry.expect("the unnamed wait's entry");
    assert_eq!(entry.role, Some(RecordedRole::Unrecorded));
    let shard = fleet.cells[at].placement.shard;
    let statuses = fleet.statuses(&live, standby, now);
    let sent = (statuses.iter()).find(|status| status.shard == shard);
    let sent = sent.expect("the standby's status");
    assert_eq!(
        (sent.phase, sent.target),
        (OwnerPhase::Standby, Some(target))
    );
    let entry = sent
        .entry
        .expect("the entry the named standby's own wait published");
    assert_eq!(
        (entry.role, entry.named),
        (Some(RecordedRole::Standby), Some(true))
    );
    assert_eq!(Some(sent.entry), published(host).map(|status| status.entry));
}

/// A wait classifies its role from the volume record and the shard record its view period read. A retired or deleted
/// volume record that the shard record still names active makes the role retired while the shard record names the
/// host standby, so that period ends the process's `Standby` status. A provisioning record of the named volume
/// reads as the shard's active volume, and the status stands.
#[test]
fn a_view_period_whose_volume_record_reads_retired_ends_the_standby_s_status() {
    use crate::failover::records::VolumeState;
    let cases = [
        (VolumeState::Retired, false),
        (VolumeState::Deleted, false),
        (VolumeState::Provisioning, true),
    ];
    for (state, stands) in cases {
        let config = Config::host_loss(1);
        let (mut fleet, _draws) = hosted(&config);
        let at = 0;
        let standby = (fleet.record_now(at).standby)
            .and_then(|host| fleet.member_of(host))
            .expect("s0's standby");
        fleet.standby_waits();
        let published = fleet.cells[at].waiting;
        assert!(published.is_some_and(|(of, ..)| of == standby));
        let volume = VolumeRecord {
            state,
            ..fleet.volume_now(at)
        };
        commit(&fleet, Key::Volume(volume.volume), volume.encode());
        fleet.standby_waits();
        assert_eq!(fleet.cells[at].waits.last(), Some(&(2, 0)), "{state:?}");
        assert!(fleet.cells[at].wait_exits.is_empty(), "{state:?}");
        assert_eq!(
            fleet.cells[at].waiting,
            published.filter(|_| stands),
            "{state:?}"
        );
    }
}

/// The `Standby` status of a next incarnation that waits carries the target and the active volume of one record
/// version, the one its role read returned. With a later version stored at the next generation on another volume,
/// the status still names the volume of the version whose target it carries.
#[test]
fn a_waiting_incarnation_s_status_names_the_volume_of_the_record_version_it_read() {
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let read = fleet.record_now(at);
    let standby = (read.standby)
        .and_then(|host| fleet.member_of(host))
        .expect("s0's standby");
    let generation = crate::net::ownership::ShardGeneration::new(read.generation.get() + 1);
    let flipped = ShardRecord {
        generation: generation.expect("a next generation"),
        active: fleet.cells[1].placement.volume,
        ..read
    };
    assert_ne!(flipped.active, read.active);
    commit_shard(&fleet, &flipped);
    fleet.publish_wait(at, standby, Target::of(&read));
    assert_eq!(
        fleet.cells[at].waiting,
        Some((standby, Target::of(&read), read.active))
    );
}

/// A view period's status comes from its role read, the first read of each record in the period. A standby that the
/// shard record names and the volume record does not enroll calls `enroll_standby` after its role read, which reads
/// both records again. Two bumps of the shard record follow the version whose target the status carries before the
/// period. With the role read's shard read returning the first bump and the later read the second, the status
/// carries the target of the first bump, which differs from the target it carried before and from the newest
/// version's.
#[test]
fn a_view_period_that_reads_its_records_again_to_enroll_publishes_its_role_read() {
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let read = fleet.record_now(at);
    let standby = (read.standby)
        .and_then(|host| fleet.member_of(host))
        .expect("s0's standby");
    let host = fleet.topology.members[standby].host;
    fleet.standby_waits();
    let published = Some((standby, Target::of(&read), read.active));
    assert_eq!(fleet.cells[at].waiting, published);
    let mut volume = fleet.volume_now(at);
    assert!(volume.live(host).is_some() && volume.enrolled(host).is_some());
    volume.pairs.retain(|recorded| recorded.host != host);
    commit(&fleet, Key::Volume(volume.volume), volume.encode());
    let bumped = ShardRecord {
        attempts: read.attempts + 1,
        ..read
    };
    commit_shard(&fleet, &bumped);
    let later = ShardRecord {
        attempts: read.attempts + 2,
        ..read
    };
    commit_shard(&fleet, &later);
    // The role read's volume read passes and its shard read returns the previous version, the first bump.
    for arm in [Arm::Pass, Arm::StaleCurrentRead] {
        fleet.faults.store.borrow_mut().arm(standby as u32, arm);
    }
    fleet.standby_waits();
    let (reads, writes) = *fleet.cells[at].waits.last().expect("a period");
    assert!(
        reads > 2 && writes == 0,
        "the period read its records again: {reads}, {writes}"
    );
    assert!(fleet.cells[at].wait_exits.is_empty());
    assert_eq!(
        fleet.cells[at].waiting,
        Some((standby, Target::of(&bumped), bumped.active))
    );
}

/// The hosts whose production wait's published status cell `at` keeps (`Cell::published`), in publication order.
fn published_by(fleet: &Fleet<'_>, at: usize) -> Vec<crate::failover::records::Host> {
    let published = fleet.cells[at].published.borrow();
    published.iter().map(|(of, _)| *of).collect()
}

/// The fleet runs a wait only for the standby the stored shard record names. Once a committed record names no
/// standby, the former standby runs no view period for the shard, so its `Standby` status ends in that view period
/// with no read of its own, and the status its wait published ends with it.
#[test]
fn a_standby_the_stored_record_stops_naming_runs_no_period_and_publishes_no_status() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let read = fleet.record_now(at);
    let standby = (read.standby)
        .and_then(|host| fleet.member_of(host))
        .expect("s0's standby");
    fleet.standby_waits();
    assert!(
        fleet.cells[at]
            .waiting
            .is_some_and(|(of, ..)| of == standby)
    );
    assert_eq!(published_by(&fleet, at), [read.standby.unwrap()]);
    let periods = fleet.cells[at].waits.len();
    let unnamed = ShardRecord {
        standby: None,
        ..read
    };
    commit_shard(&fleet, &unnamed);
    let requests = fleet.cells[at].requests(&fleet.store);
    fleet.standby_waits();
    assert_eq!(fleet.cells[at].waiting, None);
    assert_eq!(published_by(&fleet, at), []);
    assert_eq!(fleet.cells[at].waits.len(), periods);
    assert!(fleet.cells[at].wait_exits.is_empty());
    assert_eq!(fleet.cells[at].requests(&fleet.store), requests);
}

/// The fleet runs a standby's wait only on a running host: a stopped host's processes are gone, and a paused host's
/// run nothing. s0's standby waits one period. While its host is down, and then while it is paused,
/// `Fleet::standby_waits` runs no period for s0, lists no exit, sends s0's records no request and ends the
/// standby's status, and the standby of s4, on another host, waits in each of those periods. Once the host runs
/// again s0's standby waits again.
#[test]
fn a_standby_whose_host_is_down_or_paused_runs_no_period() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (at, other) = (0, hosts::DUTY_CELL);
    let read = fleet.record_now(at);
    let standby = (read.standby)
        .and_then(|host| fleet.member_of(host))
        .expect("s0's standby");
    fleet.standby_waits();
    let waits = |fleet: &Fleet<'_>| (fleet.cells[at].waits.len(), fleet.cells[other].waits.len());
    assert_eq!(waits(&fleet), (1, 1));
    let requests = fleet.cells[at].requests(&fleet.store);
    for (up, others) in [(hosts::Up::Down, 2), (hosts::Up::Paused, 3)] {
        fleet.hosts[standby].up = up;
        fleet.standby_waits();
        assert_eq!(waits(&fleet), (1, others), "{up:?}");
        assert_eq!(fleet.cells[at].waiting, None, "{up:?}");
        assert!(fleet.cells[at].wait_exits.is_empty(), "{up:?}");
        assert_eq!(fleet.cells[at].requests(&fleet.store), requests, "{up:?}");
    }
    fleet.hosts[standby].up = hosts::Up::Running;
    fleet.standby_waits();
    assert_eq!(waits(&fleet), (2, 4));
    assert!(
        fleet.cells[at]
            .waiting
            .is_some_and(|(of, ..)| of == standby)
    );
}

/// A host's stop and a host's pause each end the standby waits of its processes whole: s0's and s1's standby waits
/// one period, and each cell keeps the status that wait published. Once `Fleet::lose_host` stops the standby's host,
/// or pauses it, neither cell names the process waiting and neither keeps a published status of that host, so the
/// list holds one status for each host whose process waits and no other.
#[test]
fn a_stopped_or_paused_host_s_standby_waits_end_with_the_statuses_they_published() {
    for up in [hosts::Up::Down, hosts::Up::Paused] {
        let config = Config::host_loss(1);
        let (mut fleet, _draws) = hosted(&config);
        let host = fleet.record_now(0).standby.expect("s0's standby");
        let standby = fleet.member_of(host).expect("s0's standby member");
        assert_eq!(fleet.record_now(1).standby, Some(host));
        fleet.standby_waits();
        let waits = |fleet: &Fleet<'_>| {
            [0, 1].map(|at| {
                let waiting = fleet.cells[at].waiting.map(|(of, ..)| of);
                (waiting, published_by(fleet, at))
            })
        };
        assert_eq!(
            waits(&fleet),
            [(Some(standby), vec![host]), (Some(standby), vec![host])]
        );
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let lost = fleet.lose_host(&mut live, standby, up);
        lost.expect("a loss with no GET in flight");
        assert_eq!(waits(&fleet), [(None, vec![]), (None, vec![])], "{up:?}");
    }
}

/// A serving tenure's rerun that is itself refused keeps the round its tenure ended. The run has no loss: s3's boot
/// tenure on H3 names `Rerun(Withdrawn)`. In the first run the rerun restarts s3 on H3 at once. In the second, H3's
/// store requests fail for `OUTAGE` rounds from the step that queues the rerun: the rerun's role read fails in the
/// round the tenure ended, each next incarnation runs a round later, and the first one after the heal restarts s3
/// on H3. That recovery counts the first run's rounds and one more for each refused rerun the host loop ran.
#[test]
fn a_serving_tenures_rerun_refused_under_an_outage_counts_its_rounds_from_the_round_its_tenure_ended()
 {
    const OUTAGE: u64 = 8;
    let rerun = |script: Vec<Episode>| {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(script, fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let ran = fleet.play_script_with(draws, |fleet, live, slots| {
            for _ in 0..hosts::TAIL_ROUNDS {
                fleet.turn(live);
            }
            let serving = live[3].as_mut().expect("the boot tenure");
            serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
            fleet.run_hosts(live, slots)
        });
        let report = ran.expect("a run inside the limits");
        let s3 = &report.shards[3];
        let last = *s3.recoveries.last().expect("a recovery");
        assert_eq!((s3.recoveries.len(), last.host.get()), (2, H3));
        assert!(!last.after_crash);
        (last.rounds, u64::from(report.hosts.refused_reruns))
    };
    let outage = Episode {
        trigger: Trigger::When(|fleet| !fleet.reruns.is_empty()),
        scope: vec![3],
        action: Action::Outage,
        heal: Some(OUTAGE),
    };
    let (direct, none) = rerun(Vec::new());
    let (refused, reruns) = rerun(vec![outage]);
    assert_eq!(none, 0);
    assert!(
        reruns >= OUTAGE,
        "one rerun a round over the outage: {reruns}"
    );
    assert_eq!(refused, direct + reruns);
}

/// A process refused for the first time in a round the faults are settled in still gets its next incarnation's
/// turn, and a refusal that recurs holds no run open. H3's store requests fail from the first host round with no
/// heal, so the fault is settled once the tail rounds pass. s3's boot tenure on H3 then names `Rerun(Withdrawn)`: its
/// rerun's role read fails and queues the next incarnation. The host loop runs one more round for it, that
/// incarnation's role read fails again, and the run ends there with s3 unserved and its blocker named.
#[test]
fn a_restart_refused_after_the_tail_rounds_runs_its_next_incarnation_once_before_the_run_ends() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let outage = Episode {
        trigger: Trigger::AtTime(0),
        scope: vec![3],
        action: Action::Outage,
        heal: None,
    };
    fleet.faults = Faults::new(vec![outage], fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut ended = 0;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.episodes(live, slots)?;
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert!(fleet.faults.settled());
        let serving = live[3].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        ended = fleet.round;
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run that ends before the horizon");
    let s3 = &report.shards[3];
    assert_eq!(
        (s3.recoveries.len(), report.hosts.refused_reruns),
        (1, 1),
        "{}",
        report.summary()
    );
    assert_eq!(s3.blockers, ["Unavailable", "Unavailable"]);
    assert!(
        report.rounds <= ended + 4,
        "{} rounds after {ended}",
        report.rounds
    );
}

/// A refused rerun whose role read fails under a record that names another owner runs again, and the wait on a
/// retake is recorded from the role the next incarnation read. s3's record names another owner with H3 its standby,
/// and H3's store requests fail for the first rerun: its role read fails, the next incarnation is queued and no
/// retake is recorded. With the outage over, the next incarnation reads the standby role and waits on its retake.
#[test]
fn a_refused_rerun_whose_role_read_fails_under_another_owners_record_runs_again_before_it_waits() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    let members = &fleet.topology.members;
    let (host, successor) = (members[member].host, members[member + 1].host);
    let key = Key::Shard(fleet.cells[at].placement.shard);
    let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
    let before = fleet.record_now(at);
    let taken = ShardRecord {
        owner: successor,
        standby: Some(host),
        attempts: before.attempts + 1,
        ..before
    };
    let write = Write::Exact {
        expect: item.version,
        value: taken.encode(),
    };
    let committed = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)));
    fleet
        .faults
        .store
        .borrow_mut()
        .outage(Some(member as u32), 0, 1);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, true));
    rerun.expect("a rerun that stops on no wait");
    assert!(
        fleet.refused.contains_key(&(at, member)),
        "{:?}",
        fleet.refused
    );
    assert!(fleet.retakes.is_empty(), "{:?}", fleet.retakes);

    fleet.faults.store.borrow_mut().set_now(1);
    fleet.refused.remove(&(at, member));
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, true));
    rerun.expect("a rerun that stops on no wait");
    assert!(fleet.refused.is_empty(), "{:?}", fleet.refused);
    assert_eq!(fleet.retakes.get(&at), Some(&member));
    assert_eq!(fleet.log.refused_reruns, 2);
    assert_eq!(slots.used, [false]);
}

/// A wait's rerun exit queues its process's next incarnation once. s0's record comes to name its standby's host owner
/// while the boot owner holds the cell, so the standby's next period reads the restart role and ends
/// `Rerun(RoleUnsettled)`: the host log lists the role change, and the next incarnation is queued from that round with
/// no loss before it. When the process is already queued after a loss, the period queues nothing: the entry keeps
/// its round and its loss, and the host log lists no role change. The period runs one round after the round an
/// earlier entry names, so a kept entry reads the round before its period's. Either way the period that ended the
/// process ends the `Standby` status it published, and the cell keeps no status of that wait.
#[test]
fn a_wait_that_reads_its_host_owner_queues_one_next_incarnation_and_keeps_an_earlier_one() {
    let waited = |queued: bool| {
        let config = Config::host_loss(1);
        let (mut fleet, _draws) = hosted(&config);
        let at = 0;
        let read = fleet.record_now(at);
        let host = read.standby.expect("s0's standby");
        let member = fleet.member_of(host).expect("the standby's member");
        fleet.standby_waits();
        assert_eq!(fleet.cells[at].waiting.map(|(of, ..)| of), Some(member));
        assert_eq!(published_by(&fleet, at), [host]);
        let named = ShardRecord {
            owner: host,
            standby: None,
            attempts: read.attempts + 1,
            ..read
        };
        commit_shard(&fleet, &named);
        let earlier = (fleet.round, true);
        if queued {
            fleet.refused.insert((at, member), earlier);
        }
        fleet.round += 1;
        fleet.standby_waits();
        let changed = super::owners::WaitExit {
            round: fleet.round - fleet.host_start,
            host: host.get(),
            exit: crate::host::Exit::Rerun(crate::host::Rerun::RoleUnsettled),
        };
        assert_eq!(fleet.cells[at].wait_exits, [changed]);
        assert_eq!(fleet.cells[at].waiting, None, "queued {queued}");
        assert_eq!(published_by(&fleet, at), [], "queued {queued}");
        let key = (at, member);
        let entry = fleet.refused.get(&key).copied();
        let start = fleet.rerun_starts.get(&key).copied();
        (entry, start, fleet.log.role_changes.len(), fleet.round)
    };
    let (entry, start, listed, round) = waited(false);
    assert_eq!(
        (entry, start, listed),
        (Some((round, false)), Some(round), 1)
    );
    let (entry, start, listed, round) = waited(true);
    assert_eq!((entry, start, listed), (Some((round - 1, true)), None, 0));
}

/// A view period of a shard on which two processes wait steps both, each a process of its own host: the standby
/// that the record names and the process whose host the record names owner. s2's standby waits while the boot owner
/// holds the cell, and H1 holds a third attach of s2's volume. Under a record that names the waiting host owner, that
/// process's period reads its role change and queues its next incarnation, with H1 named standby as with no standby
/// named, and H1's wait then stands alone. While the waiting host's store answers nothing, both waits stand, also
/// where one of them ends its read of an earlier record last: the first period behind the
/// outage's end reads the role change. Each tick runs one period for each process that waits, and
/// `Plant::TargetUnwaited` withholds the named owner's alone.
#[test]
fn a_view_period_steps_the_record_s_standby_and_the_named_owner_that_waits_beside_it() {
    let at = 2;
    let unplanted = Config::attach_survivor(1);
    let planted = unplanted.hostile(Plant::TargetUnwaited, at as u32);
    let cases = [
        (&unplanted, false, false),
        (&unplanted, true, false),
        (&unplanted, true, true),
        (&planted, true, false),
    ];
    for (config, other, down) in cases {
        let (mut fleet, _draws) = hosted(config);
        let withheld = config == &planted;
        let read = fleet.record_now(at);
        let host = read.standby.expect("s2's standby");
        let member = fleet.member_of(host).expect("the standby's member");
        let third = (fleet.cells[at].third.as_ref()).map(|(third, ..)| *third);
        let third = third.expect("s2's third attached host");
        let waits = |fleet: &Fleet<'_>| {
            let cell = &fleet.cells[at];
            [cell.waiting, cell.target_waits].map(|wait| wait.map(|(of, ..)| of))
        };
        let read_role = |fleet: &Fleet<'_>| {
            let queued = fleet.refused.contains_key(&(at, member));
            (fleet.log.role_changes.len(), queued)
        };
        let period = |fleet: &mut Fleet<'_>| {
            let periods = fleet.cells[at].waits.len();
            fleet.standby_waits();
            fleet.cells[at].waits.len() - periods
        };
        assert_eq!(period(&mut fleet), 1);
        assert_eq!(waits(&fleet), [Some(member), None]);
        // The next period's role read of that process is answered here and ends behind the writes below.
        let counts = owners::WaitCounts::default();
        let mut client = fleet.standby_client(member, &counts);
        let volume = crate::storage::store::Key::Volume(fleet.cells[at].placement.volume);
        let shard = crate::storage::store::Key::Shard(read.shard);
        (client.read::<crate::failover::records::VolumeRecord>(volume)).expect("the volume's read");
        (client.read::<ShardRecord>(shard)).expect("the shard's read");
        drop(client);
        {
            let returned = counts.returned.borrow();
            assert!(returned.contains_key(&volume), "the volume record waits");
            let waits = ShardRecord::decode(&returned[&shard].value);
            assert_eq!(
                waits.expect("a shard record"),
                read,
                "ahead of the transfer"
            );
        }
        // The transfer's write names no standby, and a later write names H1.
        let mut named = ShardRecord {
            owner: host,
            standby: None,
            attempts: read.attempts + 1,
            ..read
        };
        commit_shard(&fleet, &named);
        if other {
            named.standby = Some(fleet.topology.members[third].host);
            commit_shard(&fleet, &named);
        }
        let (standing, of_h1) = (other.then_some(third), usize::from(other));
        if other {
            fleet.publish_wait(at, third, crate::failover::retire::Target::of(&named));
            assert_eq!(waits(&fleet), [Some(third), Some(member)]);
        }
        fleet.publish_read(at, member, &counts.returned);
        assert!(
            counts.returned.borrow().is_empty(),
            "both records were taken"
        );
        let both = if other {
            [Some(third), Some(member)]
        } else {
            [Some(member), None]
        };
        assert_eq!(waits(&fleet), both, "an earlier role read ends last");
        if down {
            let store = fleet.faults.store.clone();
            let (began, heals) = (fleet.round, fleet.round + 2);
            store.borrow_mut().set_now(began);
            (store.borrow_mut()).outage(Some(member as u32), began, heals);
            for round in began..heals {
                fleet.round = round;
                store.borrow_mut().set_now(round);
                assert_eq!(period(&mut fleet), 1 + of_h1, "round {round}");
                assert_eq!(waits(&fleet), [standing, Some(member)]);
                assert_eq!(read_role(&fleet), (0, false));
            }
            fleet.round = heals;
            store.borrow_mut().set_now(heals);
        }
        let of_target = usize::from(!withheld);
        assert_eq!(period(&mut fleet), of_target + of_h1, "planted {withheld}");
        assert_eq!(fleet.planted, withheld);
        assert_eq!(waits(&fleet), [standing, None], "a standby named {other}");
        let changed = (of_target, !withheld);
        assert_eq!(read_role(&fleet), changed, "a standby named {other}");
        let round = fleet.round - fleet.host_start;
        let logged = fleet.log.role_changes.iter().map(|&(read, ..)| read);
        assert_eq!(logged.collect::<Vec<_>>(), vec![round; of_target]);
        assert_eq!(period(&mut fleet), of_h1);
        assert_eq!(waits(&fleet), [standing, None]);
        assert_eq!(read_role(&fleet), changed, "one role change, read once");
        if other {
            // Under a record that names another owner, a wait read from the record ahead of the transfer stands last.
            let earlier = crate::failover::retire::Target::of(&read);
            let elsewhere = ShardRecord {
                owner: read.owner,
                attempts: named.attempts + 1,
                ..named
            };
            commit_shard(&fleet, &elsewhere);
            fleet.stand_waiting(at, (member, earlier, read.active));
            assert_eq!(
                waits(&fleet),
                [standing, None],
                "the standby that the record names"
            );
        }
    }
}

/// A restart's incarnation whose role read returns the standby role waits as that standby, and its wait publishes
/// `Standby` with the target that read returned, before any view period of the waits runs. s3's record names another
/// owner with H3 its standby, and H3's next incarnation for s3 reads it.
#[test]
fn a_restart_whose_role_read_names_its_host_standby_publishes_the_standby_status() {
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    let members = &fleet.topology.members;
    let (host, successor) = (members[member].host, members[member + 1].host);
    let before = fleet.record_now(at);
    let taken = ShardRecord {
        owner: successor,
        standby: Some(host),
        attempts: before.attempts + 1,
        ..before
    };
    commit_shard(&fleet, &taken);
    assert_eq!(fleet.cells[at].waiting, None);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, true));
    rerun.expect("a rerun that stops on no wait");
    assert_eq!(fleet.retakes.get(&at), Some(&member));
    assert_eq!(
        fleet.cells[at].waiting,
        Some((member, Target::of(&taken), taken.active))
    );
}

/// A process that published `Standby` holds the record version it read in its host's watermark, so a later role read
/// that returns an older version regresses: the incarnation reads no role, ends with its next one queued, and ends
/// the status. s3's record names another owner with H3 its standby; H3's incarnation reads it and publishes, and its
/// next incarnation's shard read returns the version before, which named H3 owner.
#[test]
fn a_stale_role_read_after_a_published_status_regresses_and_ends_the_status() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    let members = &fleet.topology.members;
    let (host, successor) = (members[member].host, members[member + 1].host);
    let before = fleet.record_now(at);
    assert_eq!(before.owner, host);
    let taken = ShardRecord {
        owner: successor,
        standby: Some(host),
        attempts: before.attempts + 1,
        ..before
    };
    commit_shard(&fleet, &taken);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, true));
    rerun.expect("a rerun that stops on no wait");
    assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));

    // The next role read's volume read passes and its shard read returns the version that named H3 owner.
    for arm in [Arm::Pass, Arm::StaleCurrentRead] {
        fleet.faults.store.borrow_mut().arm(member as u32, arm);
    }
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, true, false), member);
    let check = match restarted.expect("a restart that stops on no wait") {
        super::volumes::Restarted::Deposed { check, .. } => check,
        _ => panic!("the record names another owner"),
    };
    assert!(
        check
            .as_deref()
            .is_some_and(|check| check.contains("Regression")),
        "{check:?}"
    );
    assert!(fleet.refused.contains_key(&(at, member)));
    assert_eq!(fleet.cells[at].waiting, None);
    assert_eq!(slots.used, [false]);
}

/// The fleet's role read names a record below the checkpoint its host adopted by the regression its alarm was
/// raised for: `Incarnation::Unread` carries `Regression::Checkpoint` of the shard, which the restart lists as
/// its check. H3's restart of s3 bumps the record, which names the seeded checkpoint: the bump is H3's own
/// write, so H3's watermark adopts that checkpoint at the record's generation. The tenure the restart acquired
/// is torn down. The store then commits the record under another owner, with H3 its standby and the same
/// checkpoint under another unit count, which is no clear of it. The role read of H3's next incarnation fails
/// on that record with its client's `Checkpoint` alarm raised: `begin` ends `Rerun(Records)` with no value of
/// the error, and the fleet rebuilds it from the alarm (`owners::unread`). The failed role read ended the
/// process and queued its next incarnation: under another holder of the cell, the wait's view round ahead of
/// that incarnation's turn runs no period for H3, the record's standby, and the queued incarnation reads the
/// child's end under the label `Rerun` and takes the one start behind it.
#[test]
fn a_role_read_below_the_checkpoint_its_host_adopted_reads_unread_with_the_checkpoint_regression() {
    use super::supervised::Supervised;
    use super::volumes::Restarted;
    use crate::failover::records::NamedCheckpoint;
    use crate::failover::report::Ended;
    use crate::storage::store::{Regression, StoreError};
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let _inline = Inline::set();
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    let members = &fleet.topology.members;
    let (host, successor) = (members[member].host, members[member + 1].host);
    let seeded = fleet.record_now(at);
    assert_eq!(seeded.owner, host);
    let adopted = seeded.checkpoint.expect("the seeded checkpoint");
    // Two slots of H3: the restart's tenure takes one and keeps it past its teardown.
    let grounds = [0, 1].map(|_| Grounds::shared(fleet.share(at)));
    let pools = [Pools::new(&grounds[0]), Pools::new(&grounds[1])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member, member],
        used: vec![false, false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, true, false), member);
    restarted.expect("a restart that stops on no wait");
    let bumped = fleet.record_now(at);
    assert_eq!(
        (bumped.owner, bumped.attempts, bumped.checkpoint),
        (host, seeded.attempts + 1, Some(adopted)),
        "the restart's bump names the seeded checkpoint"
    );
    let serving = live[at].take().expect("the restart's tenure");
    assert!(fleet.tear_down(at, serving), "the owner shut down");

    let renamed = NamedCheckpoint {
        units: adopted.units + 1,
        ..adopted
    };
    let taken = ShardRecord {
        owner: successor,
        standby: Some(host),
        attempts: bumped.attempts + 1,
        checkpoint: Some(renamed),
        ..bumped
    };
    commit_shard(&fleet, &taken);
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, true, false), member);
    let check = match restarted.expect("a restart that stops on no wait") {
        Restarted::Deposed { check, .. } => check,
        _ => panic!("the record names another owner"),
    };
    let unread = StoreError::Regression(Regression::Checkpoint(seeded.shard));
    assert_eq!(check, Some(format!("{unread:?}")));
    assert!(fleet.refused.contains_key(&(at, member)));
    assert_eq!(fleet.cells[at].waiting, None);

    // The owner such a record names holds the cell, and H3 is its standby.
    fleet.cells[at].holder = member + 1;
    let ended = supervised_on(&fleet, at, member);
    let periods = fleet.cells[at].waits.len();
    fleet.standby_waits();
    assert_eq!(
        fleet.cells[at].waits.len(),
        periods,
        "the ended process runs no period ahead of its queued incarnation"
    );
    assert_eq!(supervised_on(&fleet, at, member), ended);
    let (_, after_loss) = (fleet.refused.remove(&(at, member))).expect("the queued incarnation");
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, after_loss));
    rerun.expect("a rerun that stops on no wait");
    let log = supervised_on(&fleet, at, member);
    let [
        Supervised::End {
            label: Some(Ended::Rerun),
            unpublished: false,
            ..
        },
        Supervised::Start {
            ended: Some(Ended::Rerun),
            ..
        },
        rest @ ..,
    ] = &log[ended.len()..]
    else {
        panic!("the failed role read's end and the queued incarnation's start: {log:?}");
    };
    let started = |entry: &&Supervised| matches!(entry, Supervised::Start { .. });
    assert_eq!(rest.iter().filter(started).count(), 0, "{log:?}");
}

/// An incarnation whose role read returns a role other than standby ends the `Standby` status its process published
/// before. H3 waits as s0's standby and publishes; s0's record then names no standby, and H3's next incarnation for
/// s0 reads the unnamed role.
#[test]
fn an_incarnation_whose_role_read_names_its_host_no_standby_ends_the_standby_status() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 0;
    let read = fleet.record_now(at);
    let member = (read.standby)
        .and_then(|host| fleet.member_of(host))
        .expect("s0's standby");
    fleet.standby_waits();
    assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
    let unnamed = ShardRecord {
        standby: None,
        ..read
    };
    commit_shard(&fleet, &unnamed);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, true));
    rerun.expect("a rerun that stops on no wait");
    assert!(fleet.retakes.is_empty(), "{:?}", fleet.retakes);
    assert_eq!(fleet.cells[at].waiting, None);
}

/// A returned host whose role read fails under a record that names another owner keeps its return open for the
/// next incarnation. s3's record names another owner and H3's store requests fail for its first restart: the zone
/// log lists the return with the read's error, which is no deposed host's end, and the next incarnation is queued as
/// a returning one. With the outage over it reads its role, and the zone log lists the role H3 waits in.
#[test]
fn a_returned_hosts_failed_role_read_under_another_owners_record_completes_its_return_on_the_rerun()
{
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    let (at, member) = (3, 3);
    fleet.hosts[member].up = hosts::Up::Running;
    let members = &fleet.topology.members;
    let successor = members[member + 1].host;
    let key = Key::Shard(fleet.cells[at].placement.shard);
    let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
    let before = fleet.record_now(at);
    let taken = ShardRecord {
        owner: successor,
        attempts: before.attempts + 1,
        ..before
    };
    let write = Write::Exact {
        expect: item.version,
        value: taken.encode(),
    };
    let committed = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)));
    fleet
        .faults
        .store
        .borrow_mut()
        .outage(Some(member as u32), 0, 1);
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let returned = fleet.restart_returned(&mut live, &mut slots, (at, member));
    returned.expect("a return that stops on no wait");
    let accepted = |fleet: &Fleet<'_>| -> Vec<bool> {
        (fleet.zone_log.deposed.iter())
            .map(|(.., check, _)| super::zones::deposed(check))
            .collect()
    };
    assert_eq!(accepted(&fleet), [false]);
    assert!(
        fleet.refused.contains_key(&(at, member)),
        "{:?}",
        fleet.refused
    );
    // The fleet's down list is empty, so the settlement checks no cell and its queue gate alone decides: it waits
    // for the queued incarnation of the return.
    assert!(
        fleet.zone_log.down.is_empty(),
        "the down list is empty, so the queue gate alone decides the settlement"
    );
    fleet.returned_at = Some(fleet.round);
    fleet.zone_settled(&live);
    assert_eq!(fleet.zone_log.settled_in, None);

    fleet.faults.store.borrow_mut().set_now(1);
    fleet.refused.remove(&(at, member));
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, true));
    rerun.expect("a rerun that stops on no wait");
    assert_eq!(
        accepted(&fleet),
        [false, true],
        "{:?}",
        fleet.zone_log.deposed
    );
    fleet.zone_settled(&live);
    assert_eq!(fleet.zone_log.settled_in, Some(0));
    assert!(fleet.refused.is_empty() && fleet.returning.is_empty());
    assert_eq!(slots.used, [false]);
}

/// An incarnation that ends with a rerun exit under a record that names another owner still queues its next one.
/// s3's record names another owner with H3 its standby, and H3's process has published `Standby` at that record's
/// target. H3's role read returns the record's previous version, which names H3 owner, so the incarnation starts a
/// restart, and that restart's next record read fails: the incarnation ends `Rerun(Records)`, which ends the status
/// its process published. The attempt reads deposed, since the record names another owner, and the next incarnation
/// is queued; with no fault left it reads the standby role and waits on its retake.
#[test]
fn a_rerun_exit_under_another_owners_record_queues_the_next_incarnation() {
    use crate::failover::retire::Target;
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    let (at, member) = (3, 3);
    fleet.hosts[member].up = hosts::Up::Running;
    let members = &fleet.topology.members;
    let (host, successor) = (members[member].host, members[member + 1].host);
    let key = Key::Shard(fleet.cells[at].placement.shard);
    let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
    let before = fleet.record_now(at);
    let taken = ShardRecord {
        owner: successor,
        standby: Some(host),
        attempts: before.attempts + 1,
        ..before
    };
    let write = Write::Exact {
        expect: item.version,
        value: taken.encode(),
    };
    let committed = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)));
    // The role read's volume record passes, its shard record reads stale, and the restart's next read fails.
    for arm in [Arm::Pass, Arm::StaleCurrentRead, Arm::Unavailable] {
        fleet.faults.store.borrow_mut().arm(member as u32, arm);
    }
    let grounds = [Grounds::shared(fleet.share(at))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    fleet.publish_wait(at, member, Target::of(&taken));
    let published = Some((member, Target::of(&taken), taken.active));
    assert_eq!(fleet.cells[at].waiting, published);
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, true, false), member);
    let check = match restarted.expect("a restart that stops on no wait") {
        super::volumes::Restarted::Deposed { check, .. } => check,
        _ => panic!("the record names another owner"),
    };
    assert_eq!(check.as_deref(), Some("Records"));
    assert_eq!(fleet.cells[at].waiting, None);
    assert_eq!(fleet.faults.store.borrow().queued(member as u32), 0);
    assert!(
        fleet.refused.contains_key(&(at, member)),
        "{:?}",
        fleet.refused
    );
    let cell = &fleet.cells[at];
    assert_eq!((cell.blocked, cell.blockers.len()), (false, 0));

    fleet.refused.remove(&(at, member));
    let rerun = fleet.rerun_refused(&mut live, &mut slots, (at, member, true));
    rerun.expect("a rerun that stops on no wait");
    assert!(fleet.refused.is_empty(), "{:?}", fleet.refused);
    assert_eq!(fleet.retakes.get(&at), Some(&member));
    assert_eq!(slots.used, [false]);
}

/// A standby's view period that ends with a rerun exit at its role read ends the process, and the host loop runs
/// its next incarnation. s5's record is rewritten to name H1, its standby, owner at the next attempt, as a takeover
/// whose reply H1 never read leaves it, and a witness for s5 then reaches H1's wait. The period's role read finds
/// the restart role and ends `Rerun(RoleUnsettled)` with the attempt logged refused. The next round's incarnation
/// reads the same role and runs H1's restart of s5, which serves; in the second run H1's bump times out and the
/// restart holds. In both runs H4's boot tenure, which still held the cell, moves to the deposed slots when H1's
/// incarnation takes the cell: it ends `Deposed` at its next record view and counts as a withdrawal.
#[test]
fn a_standby_period_that_ends_at_a_changed_role_runs_its_next_incarnation() {
    let (at, member) = (5, 1);
    let run = |script: Vec<Episode>| {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(script, fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let ran = fleet.play_script_with(draws, |fleet, live, slots| {
            for _ in 0..hosts::TAIL_ROUNDS {
                fleet.turn(live);
            }
            assert_eq!(fleet.cells[at].placement.standby, member);
            let host = fleet.topology.members[member].host;
            let key = Key::Shard(fleet.cells[at].placement.shard);
            let item =
                (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
            let before = fleet.record_now(at);
            let taken = ShardRecord {
                owner: host,
                standby: None,
                attempts: before.attempts + 1,
                ..before
            };
            let write = Write::Exact {
                expect: item.version,
                value: taken.encode(),
            };
            let committed = Store::write(&mut fleet.store.clone(), &key, &write);
            assert!(matches!(committed, Outcome::Committed(_)));
            let witness = crate::failover::detect::host::Revalidated {
                shard: before.shard,
                target: crate::failover::retire::Target::of(&before),
                until_us: u64::MAX,
            };
            (fleet.nominated).push_back((member, before.active, witness, 0));
            fleet.run_hosts(live, slots)
        });
        let report = ran.expect("a run inside the limits");
        let attempts: Vec<_> = (report.hosts.takeovers.iter())
            .map(|attempt| (attempt.shard, attempt.host, attempt.refused.as_deref()))
            .collect();
        assert_eq!(attempts, [(6, H1, Some("Rerun(RoleUnsettled)"))]);
        assert_eq!(report.hosts.refused_reruns, 1, "{}", report.summary());
        // H4's boot tenure left through its own `Deposed` exit.
        let exits: Vec<_> = (report.duties.exits.iter())
            .map(|(shard, _, exit, _)| (*shard, exit.clone()))
            .collect();
        assert_eq!(exits, [(6, crate::host::Exit::Deposed)]);
        let withdrawn: Vec<u32> = (report.hosts.withdrawals.iter())
            .map(|&(shard, _)| shard)
            .collect();
        assert_eq!((withdrawn, report.hosts.unwithdrawn), (vec![6], 0));
        let served: Vec<u64> = (report.shards[at].recoveries.iter())
            .map(|recovered| recovered.host.get())
            .collect();
        (served, report.shards[at].blockers.clone())
    };
    let (served, blockers) = run(Vec::new());
    assert_eq!(served, [1005, H1], "H4's boot tenure, then H1's restart");
    assert_eq!(blockers, [] as [&str; 0]);

    let timeout = Episode {
        trigger: Trigger::AtTime(0),
        scope: vec![member],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
    };
    let (served, blockers) = run(vec![timeout]);
    assert_eq!(served, [1005], "H1's restart holds at its bump");
    assert_eq!(blockers, ["Bump"]);
}

/// A standby process that ends publishes no `Standby` status after its exit. s5's standby H1 waits and publishes.
#[test]
fn a_standby_period_with_a_witness_that_ends_the_process_ends_the_standby_status() {
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
        let before = fleet.record_now(at);
        let taken = ShardRecord {
            owner: fleet.topology.members[member].host,
            standby: None,
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &taken);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        let refused = (fleet.log.takeovers.last()).and_then(|attempt| attempt.refused.clone());
        assert_eq!(refused.as_deref(), Some("Rerun(RoleUnsettled)"));
        assert!(fleet.refused.contains_key(&(at, member)));
        assert_eq!(fleet.cells[at].waiting, None);
        fleet.run_hosts(live, slots)
    });
    ran.expect("a run inside the limits");
}

/// A takeover's period with its witness makes a role read, and the standby's status follows it. s5's standby H1
/// waits and publishes. s5's record is then bumped by its owner, and a witness that names the earlier target reaches
/// H1's queue: the period reads the bumped record, its takeover refuses the stale witness with no write, and the
/// period ends `Stopped`. The status carries the bumped record's target before the next view period of the waits.
#[test]
fn a_standby_period_with_a_stale_witness_publishes_the_target_its_role_read_returned() {
    use crate::failover::retire::Target;
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let before = fleet.record_now(at);
        let published = Some((member, Target::of(&before), before.active));
        assert_eq!(fleet.cells[at].waiting, published);
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &bumped);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        let refused = (fleet.log.takeovers.last()).and_then(|attempt| attempt.refused.clone());
        assert_eq!(refused.as_deref(), Some("Stopped"));
        assert_eq!(fleet.record_now(at), bumped);
        let read = Some((member, Target::of(&bumped), bumped.active));
        assert_eq!(fleet.cells[at].waiting, read);
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// A period whose witness lapsed reads its role as any period does, and the standby's status follows that read. s5's
/// standby H1 waits and publishes; s5's owner bumps the record and keeps H1 standby, and a witness for the earlier
/// target reaches H1's queue after its deadline. The period ends `Stopped` with no attempt logged, the lapse counted
/// and no shard-record write, and the next status H1 sends carries the bumped target with the entry the production
/// wait published for it.
#[test]
fn a_lapsed_period_after_a_bump_that_keeps_the_standby_sends_the_bumped_target() {
    use crate::failover::report::Phase as OwnerPhase;
    use crate::failover::retire::Target;
    use crate::storage::store::Key;
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let before = fleet.record_now(at);
        let earlier = Some((member, Target::of(&before), before.active));
        assert_eq!(fleet.cells[at].waiting, earlier);
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &bumped);
        let key = Key::Shard(before.shard);
        let commits = fleet.store.0.borrow().commit_count(&key);
        let lapsed = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: Target::of(&before),
            until_us: 0,
        };
        fleet.take_over(live, slots, member, (before.active, lapsed, 0))?;
        assert_eq!((fleet.log.lapsed, fleet.log.lapsed_acted), (1, 0));
        assert!(fleet.log.takeovers.is_empty(), "{:?}", fleet.log.takeovers);
        assert_eq!(fleet.store.0.borrow().commit_count(&key), commits);
        let target = Target::of(&bumped);
        assert_eq!(
            fleet.cells[at].waiting,
            Some((member, target, bumped.active))
        );
        let host = fleet.topology.members[member].host;
        let published = (fleet.cells[at].published.borrow().iter())
            .find(|(of, _)| *of == host)
            .map(|(_, status)| *status);
        let published = published.expect("the period's publication");
        assert_eq!(published.target, Some(target));
        let now = fleet.detector_now();
        let statuses = fleet.statuses(live, member, now);
        let sent = (statuses.iter()).find(|status| status.shard == before.shard);
        let sent = sent.expect("H1's status for s5");
        assert_eq!(
            (sent.phase, sent.target),
            (OwnerPhase::Standby, Some(target))
        );
        assert_eq!(sent.entry, published.entry);
        assert!(sent.entry.is_some(), "the production wait's entry");
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// A standby whose takeover acquires a tenure waits no more: its `Standby` status ends as the takeover returns,
/// before the next view period of the waits. s5's standby H1 waits and publishes, and a witness for s5's record
/// reaches its queue; H1's compare-and-swap commits and H1 serves s5. The run ends with the takeover's bring-up in
/// progress: that tenure has not served, so the run's close counts no withdrawal of it and the settle verdict names
/// no stopped tenure.
#[test]
fn a_standby_whose_takeover_acquires_a_tenure_ends_its_standby_status() {
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        assert!(fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member));
        let before = fleet.record_now(at);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        let taken = fleet.record_now(at);
        assert_eq!(taken.owner, fleet.topology.members[member].host);
        assert_eq!(fleet.cells[at].holder, member);
        assert_eq!(fleet.cells[at].waiting, None);
        assert!(
            fleet.rising_at(at),
            "the takeover's bring-up is in progress"
        );
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(
        report.verdicts.settles,
        Verdict::Unrun(oracles::NO_RECONCILER)
    );
}

/// A fresh activation refused for the first time in a round the run is settled in still gets its retry's turn, and
/// a retry that is refused again holds no run open. s3's volume is lost alone and H0 takes the shard over; H0 is
/// paused from the step after the flip with no heal, so the replacement stays unactivated and the host loop ends
/// past the settle bound. H0 then resumes with its next write armed to time out, and the host loop runs again: the
/// activation's enrollment write times out and ends `Rerun(Unactivated)` in a round every other end condition
/// holds in. With one armed write the retry runs a round later and serves the shard cold. With two, the retry is
/// refused again and the loop ends in that round.
#[test]
fn a_fresh_activation_refused_in_a_settled_round_runs_its_retry_once_before_the_run_ends() {
    let resumed = |timeouts: usize| {
        let mut script = Scenario::LostAlone.episodes(false);
        script.push(Episode {
            trigger: Trigger::When(|fleet| !fleet.store.0.borrow().flips.is_empty()),
            scope: vec![1],
            action: Action::Pause,
            heal: None,
        });
        let config = Config::lost_alone(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(script, fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let mut rounds = 0;
        let ran = fleet.play_script_with(draws, |fleet, live, slots| {
            fleet.run_hosts(live, slots)?;
            assert!(fleet.recon.settled && fleet.faults.settled());
            assert_eq!(fleet.fresh_due(), None, "H1 is paused");
            fleet.hosts[1].up = hosts::Up::Running;
            for _ in 0..timeouts {
                (fleet.faults.store.borrow_mut()).arm_write(1, Arm::Timeout { commit: false });
            }
            assert_eq!(fleet.fresh_due(), Some(hosts::FAULTED));
            let from = fleet.round;
            let ran = fleet.run_hosts(live, slots);
            rounds = fleet.round - from;
            ran
        });
        let report = ran.expect("a run inside the limits");
        let blockers = report.shards[hosts::FAULTED].blockers.clone();
        (report.volumes.cold.clone(), blockers, rounds)
    };
    let shard = hosts::FAULTED as u32 + 1;
    let (cold, blockers, _) = resumed(1);
    assert_eq!(cold, [shard], "the retry served the replacement");
    assert_eq!(blockers.last().map(String::as_str), Some("EnrollWrite"));

    let (cold, blockers, rounds) = resumed(2);
    assert_eq!(cold, [] as [u32; 0]);
    assert_eq!(
        blockers[blockers.len() - 2..],
        ["EnrollWrite", "EnrollWrite"]
    );
    assert_eq!(
        rounds, 1,
        "the first refusal's retry ran a round later, and the run ended there"
    );
}

/// A refused rerun of a serving tenure waits, as the rerun did, until each open loss has sent its drawn GETs. s3's
/// boot tenure on H3 names `Rerun(Withdrawn)` and H3's store requests fail from the step that queues its rerun, so
/// the rerun is refused. H4 then crashes, which opens a loss with drawn GETs. Two episodes mark rounds: one fires
/// at the first refused rerun the host loop ran, the other once the open loss has sent every drawn GET. The first
/// refused rerun runs no earlier than that round. A refused rerun is due one round after the loss at the earliest,
/// so the two marks show the wait where the loss draws a GET due after its own round, as root 1 does.
#[test]
fn a_refused_rerun_of_a_serving_tenure_waits_for_an_open_losss_drawn_gets() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let mark = |trigger: Trigger| Episode {
        trigger,
        scope: vec![2],
        action: Action::Store(Arm::Pass),
        heal: None,
    };
    let script = vec![
        Episode {
            trigger: Trigger::When(|fleet| !fleet.reruns.is_empty()),
            scope: vec![3],
            action: Action::Outage,
            heal: Some(12),
        },
        Episode {
            trigger: Trigger::When(|fleet| !fleet.rerun_starts.is_empty()),
            scope: vec![4],
            action: Action::Crash,
            heal: None,
        },
        mark(Trigger::When(|fleet| fleet.log.refused_reruns > 0)),
        mark(Trigger::When(|fleet| {
            let due = |loss: &hosts::Loss| !loss.episode.due.is_empty();
            !fleet.losses.is_empty() && !fleet.losses.iter().any(due)
        })),
    ];
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let serving = live[3].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    let [_, Some(lost), Some(rerun), Some(sent)] = report.hosts.fired[..] else {
        panic!("every episode fires: {:?}", report.hosts.fired);
    };
    assert!(
        lost + 1 < sent,
        "a drawn GET is due after the loss's round: {lost} and {sent}"
    );
    assert!(
        rerun >= sent,
        "the first refused rerun ran in round {rerun}, the GETs were sent by {sent}"
    );
}

/// A crash that returns in the step it fires in supersedes the rerun queued for the same process. H3 crashes and
/// returns under a store outage of its own requests, so its restart of s3 is refused and rerun each round. In the
/// first step after the outage H3 crashes again and returns at once: the return queues the restart of s3, and the
/// rerun queued for the crashed process is dropped. s3 is restarted once, by the return.
#[test]
fn a_crash_that_returns_at_once_supersedes_the_rerun_queued_for_its_process() {
    const OUTAGE: u64 = 20;
    let mut script = Scenario::HostLoss.episodes(false);
    script[0].scope = vec![3];
    script[0].heal = Some(2);
    script.push(Episode {
        scope: vec![3],
        action: Action::Outage,
        heal: Some(OUTAGE),
        ..script[0].clone()
    });
    script.push(Episode {
        trigger: Trigger::AtTime(OUTAGE),
        scope: vec![3],
        action: Action::Crash,
        heal: Some(0),
    });
    let report = scripted(&Config::host_loss(1), script);
    let s3 = &report.shards[3];
    let hosts: Vec<u64> = (s3.recoveries.iter())
        .map(|recovered| recovered.host.get())
        .collect();
    assert_eq!(
        hosts,
        [H3, H3],
        "the boot tenure and one restart: {}",
        report.summary()
    );
    assert_eq!(report.hosts.rerun_dropped, 1);
    let returned: Vec<_> = (report.zones.restarts.iter())
        .map(|&(shard, host, tenure, _)| (shard, host, tenure))
        .collect();
    assert_eq!(returned, [(4, H3, s3.recoveries[1].tenure)]);
}

/// A refusal of the restart's check `check`, as a held restart of cell `at` carries it.
pub(super) fn restart_refusal(
    fleet: &Fleet<'_>,
    at: usize,
    check: crate::failover::restart::Check,
) -> crate::failover::report::RecoveryRefusal {
    let target = crate::failover::retire::Target::of(&fleet.record_now(at));
    crate::failover::report::RecoveryRefusal::from(&crate::failover::restart::Refused {
        check,
        flip: None,
        recovery: Some(target),
    })
}

/// A member's device hold follows its latest hold. On a fleet whose reconcilers run, H3 holds s3 at a device step
/// while the volume is stalled, so it joins the cell's device holds. A later hold of H3 with the device up, and one
/// that refuses `RecordedHolder` over the stalled device, is no device hold and ends the earlier one; a hold at a
/// device step over the stalled device joins again. On a fleet with no reconciler no hold joins the set.
#[test]
fn a_hold_that_is_no_device_hold_ends_the_members_earlier_device_hold() {
    use super::volumes::{Device, Held};
    use crate::failover::restart::Check;
    use crate::storage::store::StoreError;
    let config = Config::stall(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = hosts::FAULTED;
    let member = fleet.cells[at].holder;
    let bump = restart_refusal(&fleet, at, Check::Bump(StoreError::Unknown));
    let recorded = restart_refusal(&fleet, at, Check::RecordedHolder);
    let device_holds = |fleet: &Fleet<'_>| -> Vec<usize> {
        fleet.cells[at].device_holds.iter().copied().collect()
    };
    let none: [usize; 0] = [];

    fleet.cells[at].device = Device::Stalled;
    fleet.held(at, member, Held::of_restart(Some(bump)));
    assert_eq!(
        device_holds(&fleet),
        [member],
        "a hold over the stalled device"
    );
    fleet.cells[at].device = Device::Up;
    fleet.held(at, member, Held::of_restart(Some(bump)));
    assert_eq!(
        device_holds(&fleet),
        none,
        "the next hold, with the device up"
    );

    fleet.cells[at].device = Device::Stalled;
    fleet.held(at, member, Held::of_restart(Some(bump)));
    assert_eq!(device_holds(&fleet), [member]);
    fleet.held(at, member, Held::of_restart(Some(recorded)));
    assert_eq!(
        device_holds(&fleet),
        none,
        "the next hold refuses `RecordedHolder`"
    );

    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let member = fleet.cells[at].holder;
    fleet.cells[at].device = Device::Stalled;
    fleet.held(at, member, Held::of_restart(Some(bump)));
    assert_eq!(device_holds(&fleet), none, "a fleet with no reconciler");
}

/// A hold with no refusal is a device hold on any device state: its sequence succeeded while its fencer kept a
/// command, and the zone loop reads its `Held` entry, which names no check, as a device hold. On a fleet whose
/// reconcilers run, H3's restart of s3 over an up device that keeps one command of its fencer ends `Exit::Held`
/// with no refusal, so H3 holds s3 and its device, and H3's next incarnation ends both as it starts. A hold with no
/// refusal of each recovery kind joins the cell's device holds over the up device and over the stalled one, and a
/// later hold that carries a refusal, with the device up, ends it. On a fleet with no reconciler a hold with no
/// refusal joins no set.
#[test]
fn a_hold_with_no_refusal_is_a_device_hold_on_any_device_state() {
    use super::volumes::{Device, Held, Restarted};
    use crate::failover::restart::Check;
    use crate::storage::store::StoreError;
    let config = Config::stall(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = hosts::FAULTED;
    let member = fleet.cells[at].holder;
    let holds = |fleet: &Fleet<'_>| {
        let cell = &fleet.cells[at];
        let held = cell.held.iter().any(|(of, _)| *of == member);
        (held, cell.device_holds.contains(&member))
    };
    fleet.hosts[member].up = hosts::Up::Running;
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        assert_eq!(fleet.cells[at].device, Device::Up);
        fleet.cells[at].keeps.set(true);
        let _inline = Inline::set();
        let restarted = fleet.restart_by(live, slots, (at, true, false), member);
        assert!(matches!(restarted, Ok(Restarted::Held)));
        let (_, kept) = *fleet.cells[at].held.last().expect("the restart's hold");
        assert_eq!(kept.refusal, None, "the kept command refuses nothing");
        assert_eq!(
            holds(fleet),
            (true, true),
            "a kept command over an up device"
        );
        let restarted = fleet.restart_by(live, slots, (at, true, false), member);
        assert!(matches!(restarted, Ok(Restarted::Rising)));
        assert_eq!(holds(fleet), (false, false), "the next incarnation");
    });

    let (mut fleet, _draws) = hosted(&config);
    let bump = restart_refusal(&fleet, at, Check::Bump(StoreError::Unknown));
    let kinds: [fn(Option<crate::failover::report::RecoveryRefusal>) -> Held; 3] = [
        Held::of_restart,
        |refusal| Held::of_activation(crate::host::Role::Fresh, refusal),
        Held::of_takeover,
    ];
    for unrefused in kinds {
        for device in [Device::Up, Device::Stalled] {
            fleet.cells[at].device = Device::Up;
            fleet.held(at, member, Held::of_restart(Some(bump)));
            assert_eq!(holds(&fleet), (true, false), "a refused hold, device up");
            fleet.cells[at].device = device;
            fleet.held(at, member, unrefused(None));
            assert_eq!(holds(&fleet), (true, true), "{device:?}");
        }
    }
    fleet.cells[at].device = Device::Up;
    fleet.held(at, member, Held::of_restart(Some(bump)));
    assert_eq!(holds(&fleet), (true, false), "the next hold is refused");

    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let member = fleet.cells[at].holder;
    fleet.held(at, member, Held::of_restart(None));
    let cell = &fleet.cells[at];
    let held = cell.held.iter().any(|(of, _)| *of == member);
    assert_eq!(
        (held, cell.device_holds.contains(&member)),
        (true, false),
        "a fleet with no reconciler"
    );
}

/// Runs `then` on `fleet` with no live tenure and one free tenure slot of `member`, over `member`'s host share.
fn on_one_slot<'c, R>(
    fleet: &mut Fleet<'c>,
    member: usize,
    then: impl for<'w> FnOnce(&mut Fleet<'c>, &mut Live<'w>, &mut Slots<'w>) -> R,
) -> R {
    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    then(fleet, &mut live, &mut slots)
}

/// A hold ends as its process's next incarnation starts, whichever caller starts it. On a fleet whose reconcilers
/// run, H3's restart of s3 holds at a device step over the stalled volume, so H3 holds s3 and its device. While
/// H3 is paused a restart starts no incarnation and the hold stands. The stall then clears, and the restart the
/// host loop runs for the record's owner reads no role, since H3's store request fails: that incarnation held
/// nothing, so H3 holds neither s3 nor its device, publishes no hold of s3, and has its next incarnation queued.
#[test]
fn a_restart_after_a_stall_that_reads_no_role_ends_the_hold_of_the_incarnation_before_it() {
    use super::volumes::{Device, Restarted};
    let config = Config::stall(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = hosts::FAULTED;
    let member = fleet.cells[at].holder;
    fleet.hosts[member].up = hosts::Up::Running;
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        fleet.cells[at].device = Device::Stalled;
        let restarted = fleet.restart_by(live, slots, (at, true, false), member);
        let restarted = restarted.expect("a restart that stops on no wait");
        assert!(matches!(restarted, Restarted::Held));
        let holds = |fleet: &Fleet<'_>| {
            let cell = &fleet.cells[at];
            let held = cell.held.iter().any(|(of, _)| *of == member);
            (held, cell.device_holds.contains(&member))
        };
        assert_eq!(holds(fleet), (true, true));

        fleet.hosts[member].up = hosts::Up::Paused;
        let restarted = fleet.restart_by(live, slots, (at, true, false), member);
        assert!(matches!(restarted, Ok(Restarted::Held)));
        assert_eq!(holds(fleet), (true, true), "a paused host starts none");
        fleet.hosts[member].up = hosts::Up::Running;

        fleet.unstall(at);
        assert_eq!(fleet.restarts.pop_front(), Some(at));
        let unavailable = Arm::Unavailable;
        fleet
            .faults
            .store
            .borrow_mut()
            .arm(member as u32, unavailable);
        let restarted = fleet.restart_named(live, slots, at);
        restarted.expect("a restart that stops on no wait");
        assert!(
            fleet.refused.contains_key(&(at, member)),
            "the failed role read queues the next incarnation: {:?}",
            fleet.cells[at].blockers
        );
        assert_eq!(
            holds(fleet),
            (false, false),
            "the hold ended with the incarnation that held"
        );
        assert_eq!(fleet.holds(live, member).count(), 0);
    });
}

/// A stall's end on a started host-loss fleet, at the restart the host loop takes for s3: the device completes
/// commands again and the cell's restart is queued. When `returned`, H3's return ran first, as a restart of s3 that
/// held at a device step over the stalled volume.
fn at_the_restart_after_a_stall<'c, R>(
    config: &'c Config,
    returned: bool,
    then: impl for<'w> FnOnce(&mut Fleet<'c>, &mut Live<'w>, &mut Slots<'w>) -> R,
) -> R {
    use super::volumes::Device;
    let (mut fleet, draws) = hosted(config);
    fleet.draws = Some(draws);
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        fleet.cells[at].device = Device::Stalled;
        if returned {
            let restarted = fleet.restart_returned(live, slots, (at, member));
            restarted.expect("a return that stops on no wait");
            let held: Vec<_> = fleet.held_returns.iter().copied().collect();
            assert_eq!(held, [(at, member)], "{:?}", fleet.cells[at].blockers);
        }
        fleet.unstall(at);
        assert_eq!(fleet.restarts.pop_front(), Some(at));
        then(fleet, live, slots)
    })
}

/// Runs the restart the host loop takes for cell 3 and steps its tenure's bring-up until it serves. Returns that
/// tenure and the zone log's restarts.
fn restarted_after_the_stall<'w>(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'w>,
    slots: &mut Slots<'w>,
) -> (Tenure, Vec<(u32, u64, Tenure)>) {
    let at = 3;
    let restarted = fleet.restart_named(live, slots, at);
    restarted.expect("a restart that stops on no wait");
    assert_eq!(fleet.rises.len(), 1, "{:?}", fleet.cells[at].blockers);
    let tenure = fleet.rises[0].tenure;
    while !fleet.rises.is_empty() {
        let stepped = fleet.step_rises(live);
        stepped.expect("a bring-up that stops on no wait");
        fleet.turn(live);
    }
    let restarts = fleet.zone_log.restarts.iter();
    let restarts = restarts.map(|&(shard, host, tenure, _)| (shard, host, tenure));
    (tenure, restarts.collect())
}

/// A returned host's held restart completes its return at the restart a stall's end queues, as at the hold's rerun.
/// H3 returns and its restart of s3 holds over the stalled volume, so the return stays open as a hold. The stall
/// clears, and the restart the host loop runs for the record's owner is that return's: once its tenure serves, the
/// zone log records the restart at its tenure, and no held return is left. When that restart holds again, at a bump
/// that times out, the return stays open as the new hold, and the hold's rerun is queued as a returning one. A
/// restart after a stall that follows no return is no return's: the zone log records none.
#[test]
fn a_returned_host_s_held_restart_completes_its_return_at_the_restart_after_the_stall() {
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let (at, member) = (3, 3);
    at_the_restart_after_a_stall(&config, true, |fleet, live, slots| {
        let (tenure, restarts) = restarted_after_the_stall(fleet, live, slots);
        assert!(fleet.held_returns.is_empty(), "{:?}", fleet.held_returns);
        assert_eq!(restarts, [(4, H3, tenure)]);
    });

    at_the_restart_after_a_stall(&config, true, |fleet, live, slots| {
        let timeout = Arm::Timeout { commit: false };
        let mut store = fleet.faults.store.borrow_mut();
        store.arm_write(member as u32, timeout);
        drop(store);
        let restarted = fleet.restart_named(live, slots, at);
        restarted.expect("a restart that stops on no wait");
        assert!(fleet.rises.is_empty());
        let blocker = fleet.cells[at].blockers.last();
        assert_eq!(blocker.map(String::as_str), Some("Bump"));
        let held: Vec<_> = fleet.held_returns.iter().copied().collect();
        assert_eq!(
            held,
            [(at, member)],
            "the return stays open as the new hold"
        );
        fleet.rerun_held(at);
        let returning: Vec<_> = fleet.returning.iter().copied().collect();
        assert_eq!(returning, [(at, member)]);
    });

    at_the_restart_after_a_stall(&config, false, |fleet, live, slots| {
        let (_, restarts) = restarted_after_the_stall(fleet, live, slots);
        assert_eq!(restarts, []);
    });
}

/// A returned host's restart that is queued again completes its return at the restart after a stall. The queue
/// holds the next incarnation of H3's process for s3 with its return marker, as a return's restart that ended at
/// a rerun exit leaves it, when a stall's end queues the cell's restart. That restart is the return's, which the
/// queued incarnation would have run: its incarnation replaces the queued one, and the tenure it acquires is
/// logged as H3's return of s3.
#[test]
fn a_returned_host_s_queued_restart_completes_its_return_at_the_restart_after_the_stall() {
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let (at, member) = (3, 3);
    at_the_restart_after_a_stall(&config, false, |fleet, live, slots| {
        let key = (at, member);
        fleet.refused.insert(key, (fleet.round, true));
        fleet.returning.insert(key);
        let dropped = fleet.log.rerun_dropped;
        let (tenure, restarts) = restarted_after_the_stall(fleet, live, slots);
        assert!(fleet.refused.is_empty(), "{:?}", fleet.refused);
        assert!(fleet.returning.is_empty(), "{:?}", fleet.returning);
        assert_eq!(fleet.log.rerun_dropped, dropped + 1);
        assert_eq!(restarts, [(4, H3, tenure)], "the restart is H3's return");
    });
}

/// A crash ends its host's device holds and its held returns with its holds. On a fleet whose reconcilers run, H3
/// and s3's standby both hold s3 at a device step over the stalled volume, each as a returned host's restart. A
/// pause of H3 keeps every hold, since a paused process holds what it held. H3's crash ends H3's own: the cell's
/// device holds and the held returns keep the standby's alone.
#[test]
fn a_crash_ends_the_crashed_hosts_device_holds_and_held_returns() {
    use super::volumes::{Device, Held};
    use crate::failover::restart::Check;
    use crate::storage::store::StoreError;
    let config = Config::stall(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = hosts::FAULTED;
    let (member, other) = (fleet.cells[at].holder, fleet.cells[at].placement.standby);
    assert_ne!(member, other);
    let bump = restart_refusal(&fleet, at, Check::Bump(StoreError::Unknown));
    fleet.cells[at].device = Device::Stalled;
    for of in [member, other] {
        fleet.held(at, of, Held::of_restart(Some(bump)));
        fleet.held_returns.insert((at, of));
    }
    let holds = |fleet: &Fleet<'_>| -> (Vec<usize>, Vec<(usize, usize)>) {
        let device = fleet.cells[at].device_holds.iter().copied().collect();
        (device, fleet.held_returns.iter().copied().collect())
    };
    let mut both = vec![member, other];
    both.sort_unstable();
    let returns: Vec<_> = both.iter().map(|&of| (at, of)).collect();
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    fleet.hosts[member].up = hosts::Up::Running;
    let paused = fleet.lose_host(&mut live, member, hosts::Up::Paused);
    assert!(paused.is_ok(), "the pause");
    assert_eq!(holds(&fleet), (both, returns), "a pause ends no hold");
    fleet.hosts[member].up = hosts::Up::Running;
    let crashed = fleet.lose_host(&mut live, member, hosts::Up::Down);
    assert!(crashed.is_ok(), "the crash");
    assert_eq!(holds(&fleet), (vec![other], vec![(at, other)]));
}

/// The rerun of a held process is a first refusal with no start round of an earlier entry. H3 holds s3, and the
/// queue still marks an earlier refusal of H3's process for s3 as one that recurred, with the round a tenure
/// ended. When the device completes commands again the held process's rerun is queued from the round before, with
/// neither mark: the host loop waits for its turn, and no open loss or older round delays or dates it. The marks
/// of another process that holds nothing stay.
#[test]
fn a_held_process_s_rerun_is_queued_as_a_first_refusal_with_no_earlier_start() {
    use super::volumes::Held;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (at, member) = (3, 3);
    let other = (at, fleet.cells[at].placement.standby);
    assert_ne!(other.1, member);
    fleet.round = 5;
    for key in [(at, member), other] {
        fleet.recurred.insert(key);
        fleet.rerun_starts.insert(key, 0);
    }
    fleet.held(at, member, Held::of_restart(None));
    fleet.rerun_held(at);
    let queued: Vec<_> = fleet
        .refused
        .iter()
        .map(|(&key, &entry)| (key, entry))
        .collect();
    assert_eq!(queued, [((at, member), (4, true))]);
    let recurred: Vec<_> = fleet.recurred.iter().copied().collect();
    assert_eq!(
        recurred,
        [other],
        "the held process's rerun is a first refusal"
    );
    let starts: Vec<_> = fleet.rerun_starts.keys().copied().collect();
    assert_eq!(
        starts,
        [other],
        "the rerun keeps no start round of an earlier entry"
    );
}

/// A crash ends every process of its host, so the next incarnation queued for one runs nowhere. The queue holds a
/// next incarnation of H3's processes for s3 and s0 and one of another host's process for s3, each with its return
/// marker, its start round and its mark of a refusal that recurred. A pause of H3 keeps them all, since a paused
/// host's rerun stays queued. H3's crash drops H3's two entries with their marks and counts them, and keeps the
/// other host's.
#[test]
fn a_crash_drops_the_next_incarnations_queued_for_its_host_s_processes() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let member = 3;
    let other = (3, fleet.cells[3].placement.standby);
    assert_ne!(other.1, member);
    let keys = [(0, member), (3, member), other];
    for key in keys {
        fleet.refused.insert(key, (fleet.round, true));
        fleet.returning.insert(key);
        fleet.rerun_starts.insert(key, 0);
        fleet.recurred.insert(key);
    }
    let queued = |fleet: &Fleet<'_>| -> [Vec<(usize, usize)>; 4] {
        [
            fleet.refused.keys().copied().collect(),
            fleet.returning.iter().copied().collect(),
            fleet.rerun_starts.keys().copied().collect(),
            fleet.recurred.iter().copied().collect(),
        ]
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    fleet.hosts[member].up = hosts::Up::Running;
    let paused = fleet.lose_host(&mut live, member, hosts::Up::Paused);
    assert!(paused.is_ok(), "the pause");
    let mut all = keys.to_vec();
    all.sort_unstable();
    assert_eq!(queued(&fleet), [(); 4].map(|()| all.clone()));
    assert_eq!(
        fleet.log.rerun_dropped, 0,
        "a paused host's rerun stays queued"
    );
    fleet.hosts[member].up = hosts::Up::Running;
    let crashed = fleet.lose_host(&mut live, member, hosts::Up::Down);
    assert!(crashed.is_ok(), "the crash");
    assert_eq!(queued(&fleet), [(); 4].map(|()| vec![other]));
    assert_eq!(fleet.log.rerun_dropped, 2);
}

/// A new incarnation replaces the one queued for its process. The queue still holds a next incarnation of H3's
/// process for s3, marked as a returning one that recurred with a start round, when H3 returns and its restart of
/// s3 runs. While H3 is paused the restart starts no incarnation and the entry stays. Once H3 runs, the restart's
/// incarnation drops the entry with its marks and counts it; its bump times out and it holds, so the return stays
/// open as a hold, with no rerun queued until the hold ends. The entries of H3's process for s0 and of another
/// host's process for s3 stay queued.
#[test]
fn a_new_incarnation_replaces_the_one_queued_for_its_process() {
    use super::volumes::Restarted;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (at, member) = (3, 3);
    assert_eq!(fleet.cells[at].placement.owner, member);
    let key = (at, member);
    let kept = [(0, member), (at, fleet.cells[at].placement.standby)];
    assert_ne!(kept[1].1, member);
    for key in [key, kept[0], kept[1]] {
        fleet.refused.insert(key, (fleet.round, true));
    }
    fleet.returning.insert(key);
    fleet.rerun_starts.insert(key, 0);
    fleet.recurred.insert(key);
    let timeout = Arm::Timeout { commit: false };
    fleet
        .faults
        .store
        .borrow_mut()
        .arm_write(member as u32, timeout);
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        fleet.hosts[member].up = hosts::Up::Paused;
        let restarted = fleet.restart_by(live, slots, (at, true, true), member);
        assert!(matches!(restarted, Ok(Restarted::Held)));
        assert!(
            fleet.refused.contains_key(&key),
            "a paused host starts none"
        );
        fleet.hosts[member].up = hosts::Up::Running;

        let returned = fleet.restart_returned(live, slots, key);
        returned.expect("a return that stops on no wait");
        assert_eq!(fleet.cells[at].blockers, ["Bump"]);
        assert_eq!(fleet.log.rerun_dropped, 1);
        let queued: Vec<_> = fleet.refused.keys().copied().collect();
        assert_eq!(queued, kept, "the process's own entry alone is dropped");
        assert!(fleet.returning.is_empty(), "a hold queues no rerun");
        let held: Vec<_> = fleet.held_returns.iter().copied().collect();
        assert_eq!(held, [key], "the return stays open as a hold");
        assert!(fleet.rerun_starts.is_empty(), "{:?}", fleet.rerun_starts);
        assert!(fleet.recurred.is_empty(), "{:?}", fleet.recurred);
    });
}

/// An incarnation whose role read fails under a record that names its host owner deposes the earlier holder, as
/// one that ends at an exit does. s5's record is rewritten to name H1, its standby, owner at the next attempt, as a
/// takeover whose reply H1 never read leaves it, and H1's next incarnation for s5 is queued. H1's store requests
/// fail for three view periods of a tenure's duties, so each incarnation reads no role and queues the next. H4's
/// boot tenure, which still held the cell, moves to the deposed slots at the first of them and H1 becomes the
/// holder: the tenure ends `Deposed` at its next record view, inside the outage, and counts as a withdrawal. After
/// the outage H1 restarts s5.
#[test]
fn a_failed_role_read_under_a_record_that_names_its_host_owner_deposes_the_earlier_holder() {
    const OUTAGE: u64 = 3 * oracles::VIEW_ROUNDS;
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    // The outage starts in the round the incarnation is queued, ahead of the host loop's take of the queue.
    let outage = Episode {
        trigger: Trigger::When(|fleet| !fleet.refused.is_empty()),
        scope: vec![member],
        action: Action::Outage,
        heal: Some(OUTAGE),
    };
    fleet.faults = Faults::new(vec![outage], fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let before = fleet.record_now(at);
        let taken = ShardRecord {
            owner: fleet.topology.members[member].host,
            standby: None,
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &taken);
        fleet.refused.insert((at, member), (fleet.round - 1, true));
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    // H4's boot tenure left through its own `Deposed` exit, from a deposed slot.
    let exits: Vec<_> = (report.duties.exits.iter())
        .map(|(shard, _, exit, _)| (*shard, exit.clone()))
        .collect();
    assert_eq!(exits, [(6, crate::host::Exit::Deposed)]);
    let withdrawn: Vec<u32> = (report.hosts.withdrawals.iter())
        .map(|&(shard, _)| shard)
        .collect();
    assert_eq!(
        (withdrawn, report.hosts.unwithdrawn),
        (vec![6], 0),
        "{}",
        report.summary()
    );
    let served: Vec<u64> = (report.shards[at].recoveries.iter())
        .map(|recovered| recovered.host.get())
        .collect();
    assert_eq!(served, [1005, H1], "H4's boot tenure, then H1's restart");
    let unread = (report.shards[at].blockers.iter()).filter(|check| *check == "Unavailable");
    assert!(
        unread.count() > 1,
        "the role read failed more than once: {:?}",
        report.shards[at].blockers
    );
}

/// A failed role read under a record that names another owner leaves the cell's holder. s5's record names H4
/// owner and H1 its standby, and H1's restart of s5 reads no role, since its store request fails: the restart
/// reads deposed with its next incarnation queued, and H4 stays the holder of a cell that does not read blocked.
#[test]
fn a_failed_role_read_under_another_owner_s_record_leaves_the_holder() {
    use super::volumes::Restarted;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let (at, member) = (5, 1);
    assert_eq!(fleet.cells[at].placement.standby, member);
    let owner = fleet.cells[at].holder;
    assert_ne!(owner, member);
    fleet.hosts[member].up = hosts::Up::Running;
    let unavailable = Arm::Unavailable;
    let mut store = fleet.faults.store.borrow_mut();
    store.arm(member as u32, unavailable);
    drop(store);
    on_one_slot(&mut fleet, member, |fleet, live, slots| {
        let restarted = fleet.restart_by(live, slots, (at, true, false), member);
        let restarted = restarted.expect("a restart that stops on no wait");
        assert!(matches!(restarted, Restarted::Deposed { .. }));
        assert!(fleet.refused.contains_key(&(at, member)));
        let cell = &fleet.cells[at];
        assert_eq!((cell.holder, cell.blocked), (owner, false));
    });
}

/// s5's cell as a takeover's call left it.
struct TakenOver {
    holder: usize,
    /// The deposed tenures, each by its cell and the member that held it.
    deposed: Vec<(usize, usize)>,
    blocked: bool,
    blockers: Vec<String>,
    /// Whether a tenure stands in the cell's own slot.
    slot: bool,
}

/// H1's takeover of s5 from H4, whose boot tenure serves, on the host-loss fleet with no fault scripted, and then
/// the host loop to its end. `arms` reach H1's store requests in order from the period's first: the period sends
/// four reads ahead of its compare-and-swap. `writes` reach, in order, each write of H1 that finds no such arm.
/// Returns the cell as the takeover's call left it, and how the run ended.
fn taken_over_from_a_serving_owner(
    arms: &[Arm],
    writes: &[Arm],
) -> (TakenOver, Result<Report, Stopped>) {
    taken_over_and_then(arms, writes, |fleet, live, slots| {
        fleet.run_hosts(live, slots)
    })
}

/// [`taken_over_from_a_serving_owner`], with `then` run in place of the host loop once the takeover's call
/// returned.
fn taken_over_and_then(
    arms: &[Arm],
    writes: &[Arm],
    then: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
) -> (TakenOver, Result<Report, Stopped>) {
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut left = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let before = fleet.record_now(at);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        for &arm in arms {
            fleet.faults.store.borrow_mut().arm(member as u32, arm);
        }
        for &arm in writes {
            let mut store = fleet.faults.store.borrow_mut();
            store.arm_write(member as u32, arm);
        }
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        assert_eq!(fleet.faults.store.borrow().queued(member as u32), 0);
        let cell = &fleet.cells[at];
        left = Some(TakenOver {
            holder: cell.holder,
            deposed: fleet.deposed.clone(),
            blocked: cell.blocked,
            blockers: cell.blockers.clone(),
            slot: live[at].is_some(),
        });
        then(fleet, live, slots)
    });
    (left.expect("the takeover's call returned"), ran)
}

/// The shards whose deposed tenure withdrew, and the deposed tenures that never did.
fn withdrawn(report: &Report) -> (Vec<u32>, u32) {
    let withdrawals = report.hosts.withdrawals.iter();
    let shards = withdrawals.map(|&(shard, _)| shard).collect();
    (shards, report.hosts.unwithdrawn)
}

/// The next incarnation of a refused takeover makes its host the shard's holder when the record names that host
/// owner, however the incarnation ended. H1's compare-and-swap for s5 commits with no reply, so its takeover ends
/// `Rerun(Takeover)` under a record that names H1 owner. In the first run the next incarnation reads no role, and in
/// the second it reads its role and ends `Rerun(Records)` at its next read. Either way H4's boot tenure moves to the
/// deposed slots and H1 is the holder, so the tenure's `Deposed` exit counts as a withdrawal, and the incarnation
/// queued for H1 restarts s5. When the compare-and-swap did not commit, the record still names H4 owner: the
/// incarnation that reads no role leaves H4 the holder and its tenure in the cell's slot.
#[test]
fn a_refused_takeover_s_next_incarnation_makes_its_host_the_holder_under_its_own_record() {
    let (at, member, owner) = (5, 1, 4);
    let commit = Arm::Timeout { commit: true };
    let period = |swap: Arm| [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, swap];
    let unread = [&period(commit)[..], &[Arm::Unavailable]].concat();
    let records = [
        &period(commit)[..],
        &[Arm::Pass, Arm::Pass, Arm::Unavailable],
    ]
    .concat();
    for (arms, check) in [(unread, "Unavailable"), (records, "Records")] {
        let (left, ran) = taken_over_from_a_serving_owner(&arms, &[]);
        assert_eq!(left.blockers, [check]);
        let cell = (left.holder, left.deposed, left.slot);
        assert_eq!(cell, (member, vec![(at, owner)], false), "{check}");
        let report = ran.expect("a run inside the limits");
        assert_eq!(withdrawn(&report), (vec![6], 0), "{check}");
        let served: Vec<u64> = (report.shards[at].recoveries.iter())
            .map(|recovered| recovered.host.get())
            .collect();
        assert_eq!(
            served,
            [1005, H1],
            "H4's boot tenure, then H1's restart: {check}"
        );
    }

    let lost = Arm::Timeout { commit: false };
    let unread = [&period(lost)[..], &[Arm::Unavailable]].concat();
    let (left, ran) = taken_over_from_a_serving_owner(&unread, &[]);
    assert_eq!(left.blockers, ["Unavailable"]);
    let cell = (left.holder, left.deposed, left.slot);
    assert_eq!(cell, (owner, Vec::new(), true));
    assert!(ran.is_ok(), "{:?}", ran.map(|report| report.summary()));
}

/// A crash of a host whose refused takeover committed counts the shard among the ones the host held, and the host's
/// return restarts it. H1's compare-and-swap for s5 commits with no reply, so its takeover ends `Rerun(Takeover)`
/// under a record that names H1 owner, with s5's device up. The next incarnation reads no role in the first run and
/// ends `Rerun(Records)` at a later read in the second: H1 is the holder and its next incarnation is queued. H1
/// crashes before the host loop runs that incarnation. The crash drops the queued entry and counts s5, so H1's
/// return queues s5's restart, and the run ends with H1 serving s5.
#[test]
fn a_crash_behind_a_refused_takeover_that_committed_counts_the_shard_and_the_return_restarts_it() {
    let (at, member) = (5, 1);
    let commit = Arm::Timeout { commit: true };
    let period = [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, commit];
    let unread = [&period[..], &[Arm::Unavailable]].concat();
    let records = [&period[..], &[Arm::Pass, Arm::Pass, Arm::Unavailable]].concat();
    for (arms, check) in [(unread, "Unavailable"), (records, "Records")] {
        let (left, ran) = taken_over_and_then(&arms, &[], |fleet, live, slots| {
            let queued: Vec<_> = fleet.refused.keys().copied().collect();
            assert_eq!(queued, [(at, member)], "{check}");
            let lost = fleet.lose_host(live, member, hosts::Up::Down)?;
            assert!(
                lost.contains(&at),
                "the crash counts s5 after {check}: {lost:?}"
            );
            assert!(fleet.refused.is_empty(), "{:?}", fleet.refused);
            fleet.boot_host(member);
            fleet.queue_returns(member);
            let returns = &fleet.returns;
            assert!(returns.contains(&(at, member)), "{check}: {returns:?}");
            fleet.run_hosts(live, slots)
        });
        assert_eq!(left.blockers, [check]);
        let report = ran.expect("a run inside the limits");
        let served: Vec<u64> = (report.shards[at].recoveries.iter())
            .map(|recovered| recovered.host.get())
            .collect();
        assert_eq!(
            served,
            [1005, H1],
            "H4's boot tenure, then H1's restart: {check}"
        );
    }
}

/// A takeover period that reads its host owner makes that host the shard's holder. s5's record comes to name H1,
/// its standby, owner while H4's boot tenure serves and every host's record view still names H1 standby. H1's
/// period for a witness reads the restart role and ends there ahead of any takeover, and its next
/// incarnation is queued: H4's tenure moves to the deposed slots and H1 is the holder. H1 then crashes before the
/// host loop runs that incarnation. The crash drops the queued entry and counts s5 among the shards H1 held, so
/// H1's return queues s5's restart, and the run ends with H1 serving s5.
#[test]
fn a_takeover_period_that_reads_its_host_owner_makes_its_host_the_holder_and_its_return_restarts_the_shard()
 {
    let (at, member, owner) = (5, 1, 4);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let before = fleet.record_now(at);
        let host = fleet.topology.members[member].host;
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        let named = ShardRecord {
            owner: host,
            standby: None,
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &named);
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        let attempt = fleet.log.takeovers.last().expect("the period's attempt");
        let ended = attempt.refused.as_deref();
        assert_eq!(ended, Some("Rerun(RoleUnsettled)"), "the period's exit");
        let queued: Vec<_> = fleet.refused.keys().copied().collect();
        assert_eq!(queued, [(at, member)]);
        let cell = &fleet.cells[at];
        assert_eq!(
            (cell.holder, fleet.deposed.clone(), live[at].is_some()),
            (member, vec![(at, owner)], false),
            "the period's host holds the shard its record names it owner of"
        );
        let lost = fleet.lose_host(live, member, hosts::Up::Down)?;
        assert!(lost.contains(&at), "the crash counts s5: {lost:?}");
        assert!(fleet.refused.is_empty(), "{:?}", fleet.refused);
        fleet.boot_host(member);
        fleet.queue_returns(member);
        assert!(fleet.returns.contains(&(at, member)), "{:?}", fleet.returns);
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    let served: Vec<u64> = (report.shards[at].recoveries.iter())
        .map(|recovered| recovered.host.get())
        .collect();
    assert_eq!(served, [1005, H1], "H4's boot tenure, then H1's restart");
}

/// A refused takeover's next incarnation that ends under a record that names its host owner holds the shard, so
/// the cell reads blocked on a healthy volume as on a stalled one. H1's compare-and-swap for s5 commits with no
/// reply. Its next incarnation reads no role, or ends `Rerun(Records)` at a read that fails: the cell reads blocked
/// until the incarnation queued for H1 serves. In the third run the next incarnation's bump times out and it ends
/// `Exit::Held`: H1 holds s5 to the end of the run, and the shard's settle row carries the blocker. When the
/// compare-and-swap did not commit, the record names H4 owner: the failed role read is a blocker of a cell that H4
/// serves, and the cell does not read blocked.
#[test]
fn a_refused_takeover_s_next_incarnation_that_holds_its_shard_reads_blocked_on_a_healthy_volume() {
    let at = 5;
    let commit = Arm::Timeout { commit: true };
    let period = |swap: Arm| [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, swap];
    let unread = [&period(commit)[..], &[Arm::Unavailable]].concat();
    let (left, ran) = taken_over_from_a_serving_owner(&unread, &[]);
    assert_eq!(left.blockers, ["Unavailable"]);
    assert!(left.blocked, "the incarnation that read no role");
    let report = ran.expect("a run inside the limits");
    let settle = &report.evidence.settle[at];
    assert_eq!((settle.serving, settle.blockers), (true, 0));

    let records = [
        &period(commit)[..],
        &[Arm::Pass, Arm::Pass, Arm::Unavailable],
    ]
    .concat();
    let (left, ran) = taken_over_from_a_serving_owner(&records, &[]);
    assert_eq!(left.blockers, ["Records"]);
    assert!(left.blocked, "the incarnation that ended `Rerun(Records)`");
    let report = ran.expect("a run inside the limits");
    let settle = &report.evidence.settle[at];
    assert_eq!((settle.serving, settle.blockers), (true, 0));

    let lost = Arm::Timeout { commit: false };
    let (left, ran) = taken_over_from_a_serving_owner(&[], &[commit, lost]);
    assert_eq!(left.blockers, ["Bump"]);
    assert!(left.blocked, "the incarnation that ended `Exit::Held`");
    let report = ran.expect("a run inside the limits");
    let settle = &report.evidence.settle[at];
    assert_eq!((settle.serving, settle.blockers), (false, 1));

    let unread = [&period(lost)[..], &[Arm::Unavailable]].concat();
    let (left, ran) = taken_over_from_a_serving_owner(&unread, &[]);
    assert_eq!(left.blockers, ["Unavailable"]);
    assert!(!left.blocked, "the record names another owner");
    assert!(ran.is_ok(), "{:?}", ran.map(|report| report.summary()));
}

/// A standby's wait on a takeover stays recorded while its host is paused, and holds no run open meanwhile. s2's
/// record names its standby beside another owner, the cell holds no tenure, and the standby waits to take s2
/// again. While its host runs the host loop waits on that takeover. While the host is paused the wait holds no run
/// open and stays recorded, so the loop waits on it again once the host resumes. A stopped host's wait ended with
/// its process, and so did a wait whose record names no standby or names the member owner.
#[test]
fn a_paused_standby_s_wait_on_a_takeover_stays_recorded_and_holds_no_run_open() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 2;
    let member = fleet.cells[at].placement.standby;
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let waits = |fleet: &mut Fleet<'_>, up: hosts::Up| {
        fleet.hosts[member].up = up;
        (fleet.retaking(&live), fleet.retakes.get(&at).copied())
    };
    fleet.retake(at, member);
    assert_eq!(waits(&mut fleet, hosts::Up::Running), (true, Some(member)));
    assert_eq!(
        waits(&mut fleet, hosts::Up::Paused),
        (false, Some(member)),
        "a paused standby holds no run open, and its wait stays recorded"
    );
    assert_eq!(waits(&mut fleet, hosts::Up::Running), (true, Some(member)));
    assert_eq!(
        waits(&mut fleet, hosts::Up::Down),
        (false, None),
        "a stopped standby's wait ended with its process"
    );

    let read = fleet.record_now(at);
    let host = fleet.topology.members[member].host;
    let unnamed = ShardRecord {
        standby: None,
        attempts: read.attempts + 1,
        ..read
    };
    let owner = ShardRecord {
        owner: host,
        attempts: read.attempts + 2,
        ..unnamed
    };
    for (record, named) in [(unnamed, "no standby"), (owner, "the member owner")] {
        fleet.retakes.insert(at, member);
        commit_shard(&fleet, &record);
        assert_eq!(
            waits(&mut fleet, hosts::Up::Paused),
            (false, None),
            "the record names {named}"
        );
    }
}

/// A paused standby's wait publishes again at the first view period after its host resumes. s2's standby waits on a
/// takeover with no witness queued when its host pauses: the pause ends the status its wait published, and the wait
/// stays recorded. The resume starts no period by itself. The wait's next view period reads the standby role and
/// publishes the `Standby` status at the record's target again, the status an agent answers with a witness, so the
/// wait that holds the host loop open once more is one a witness can reach.
#[test]
fn a_paused_standby_s_wait_publishes_its_status_again_at_the_view_period_after_the_resume() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 2;
    let member = fleet.cells[at].placement.standby;
    let host = fleet.topology.members[member].host;
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    fleet.standby_waits();
    fleet.retake(at, member);
    let target = crate::failover::retire::Target::of(&fleet.record_now(at));
    let waits = |fleet: &Fleet<'_>| fleet.cells[at].waiting.map(|(of, target, _)| (of, target));
    assert_eq!(waits(&fleet), Some((member, target)));
    assert_eq!(published_by(&fleet, at), [host]);
    assert!(fleet.nominated.is_empty(), "no witness is queued");

    let paused = fleet.lose_host(&mut live, member, hosts::Up::Paused);
    assert!(paused.is_ok(), "the pause");
    assert_eq!(waits(&fleet), None, "the pause ends the published status");
    assert_eq!(published_by(&fleet, at), []);
    assert!(!fleet.retaking(&live), "a paused wait holds no run open");
    assert_eq!(fleet.retakes.get(&at), Some(&member));

    // The resume, as `Effect::Resume` makes it.
    fleet.hosts[member].up = hosts::Up::Running;
    fleet.resumed.push((member, fleet.round));
    fleet.read_records(member);
    fleet.sync(member);
    assert_eq!(waits(&fleet), None, "the resume runs no period");
    assert!(fleet.retaking(&live), "the resumed wait is pending");

    fleet.round += 1;
    fleet.standby_waits();
    assert_eq!(waits(&fleet), Some((member, target)));
    assert_eq!(published_by(&fleet, at), [host]);
    assert!(fleet.retaking(&live), "the wait a witness can reach");
}

/// The resend rule reads a wait only while its standby's host is not paused, and counts its window from the round
/// the host last resumed. s2's standby waits to take s2 again and was addressed one witness for the record's
/// target, so past the window the rule names s2. While the standby's host is paused no agent addresses it a
/// witness, and the rule names no cell however long the pause. Once the host resumed, the rule names s2 only past
/// one more window from the resume.
#[test]
fn the_resend_rule_counts_a_paused_standby_s_window_from_its_host_s_resume() {
    let window = hosts::RESEND_WINDOWS;
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 2;
    let member = fleet.cells[at].placement.standby;
    let shard = fleet.cells[at].placement.shard.get();
    let target = crate::failover::retire::Target::of(&fleet.record_now(at));
    fleet.hosts[member].up = hosts::Up::Running;
    fleet.round = 100;
    fleet.retake(at, member);
    fleet.witness(member, shard, target);
    let read = |fleet: &mut Fleet<'_>, round: u64| {
        fleet.round = round;
        fleet.unsent()
    };
    assert_eq!(read(&mut fleet, 101 + window), Some(at));
    fleet.hosts[member].up = hosts::Up::Paused;
    assert_eq!(
        read(&mut fleet, 500),
        None,
        "a paused standby is addressed no witness"
    );
    fleet.hosts[member].up = hosts::Up::Running;
    fleet.resumed.push((member, 500));
    assert_eq!(
        read(&mut fleet, 500 + window),
        None,
        "the window counts from the resume"
    );
    assert_eq!(read(&mut fleet, 501 + window), Some(at));
}

/// The standby outage provides the baseline because every boot tenure belongs to another host. Each record view
/// missed during the holder outage accounts for two fewer duty reads.
#[test]
fn a_hosts_store_outage_stops_the_record_views_of_its_boot_tenure() {
    const VIEWS: u64 = 3;
    const OUTAGE: u64 = VIEWS * oracles::VIEW_ROUNDS;
    let outage = |member: usize| {
        let episode = Episode {
            trigger: Trigger::AtTime(0),
            scope: vec![member],
            action: Action::Outage,
            heal: Some(OUTAGE),
        };
        scripted(&Config::host_loss(1), vec![episode])
    };
    let placing = super::topology::Placing::SMALL;
    let (holder, standby) = placing[hosts::DUTY_CELL];
    assert!(placing.iter().all(|&(owner, _)| owner != standby));
    let (held, idle) = (outage(holder), outage(standby));
    for report in [&held, &idle] {
        assert_eq!(report.takeovers, 0, "{}", report.summary());
        assert_eq!(report.duties.exits, [], "{}", report.summary());
    }
    assert_eq!(held.rounds, idle.rounds);
    assert_eq!(held.duties.writes, idle.duties.writes);
    assert_eq!(
        held.duties.reads + 2 * VIEWS,
        idle.duties.reads,
        "duty reads under the holder's outage and under the standby's over {} rounds",
        held.rounds
    );
}

/// Replay over scheduled actors: each round of a host scenario from the hosts' start on records its runnable
/// actors, every running host, every tenure that steps and every running reconciler, as one forced decision at
/// `draws::ACTORS`. The host-loss recording replays to an equal report. Control: the same tape replayed under a
/// script that also crashes H1, which holds no tenure, so its crash opens no loss and draws nothing, is refused with
/// `Candidates` in round 5, whose turn the crash fires ahead of, before any actor of that round steps: the host
/// loop ends in the round the crash fired in. The scheduled case runs the equal replay and the sibling
/// (`actor_replay_siblings_on`): with the actor decision off in the recording and in the replay, the same extra
/// crash replays with no refusal, so the refusal comes from the actor decision and from no other draw. The
/// candidates are those three kinds: a standby's, an unnamed host's or a park's wait and the owner processes the
/// host loop runs between rounds (a queued takeover, restart or rerun, a fresh activation) are not among them, so
/// this test shows no refusal for a change in those alone.
#[test]
fn a_tape_recorded_with_another_set_of_runnable_actors_is_refused_before_its_round_steps() {
    let (recorded, played) = actor_tape(1);
    let (refused, ended) = played(Draws::replay(recorded.tape.clone()), actor_script(), true);
    let Err(Stopped::Choice(refusal)) = refused.map(|report| report.summary()) else {
        panic!("another set of runnable actors replays");
    };
    assert_eq!(refusal.error, crate::sim::choice::ChoiceError::Candidates);
    // H1's crash fires ahead of round 5's turn, and the refused turn leaves the host loop in that round.
    assert_eq!(ended, (5, Some(5)), "{refusal:?}");
}

/// The host-loss script with a crash of H1, which holds no tenure, at round 5.
fn actor_script() -> Vec<Episode> {
    let mut script = Scenario::HostLoss.episodes(false);
    script.push(Episode {
        trigger: Trigger::AtTime(5),
        scope: vec![1],
        action: Action::Crash,
        heal: None,
    });
    script
}

/// How a host-loss run ended, with the round its host loop returned in and the round its script's last episode
/// fired in, both counted from the hosts' start.
type ActorEnd = (Result<Report, Stopped>, (u64, Option<u64>));

/// A host-loss run on `root` that plays `script` from `draws`, recording each round's runnable actors when `actors`.
type ActorPlay = Box<dyn Fn(Draws, Vec<Episode>, bool) -> ActorEnd>;

/// The host-loss run on `root` with its actor decisions recorded, and the player the replays use.
fn actor_tape(root: u64) -> (Report, ActorPlay) {
    let config = Config::host_loss(root);
    let played: ActorPlay = Box::new(
        move |mut draws: Draws, script: Vec<Episode>, actors: bool| {
            let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
            let mut fleet = seeded.expect("a recorded topology");
            fleet.faults = Faults::new(script, fleet.topology.members.len());
            fleet.alarms.scripted = true;
            fleet.record_actors = actors;
            let _inline = Inline::set();
            let mut ended = (0, None);
            let ran = fleet.play_script_with(draws, |fleet, live, slots| {
                let ran = fleet.run_hosts(live, slots);
                let last = fleet.faults.fired.last().copied().flatten();
                ended = (fleet.round - fleet.host_start, last.map(|(at, _)| at));
                ran
            });
            (ran, ended)
        },
    );
    let (recorded, _) = played(
        Draws::record(config.root),
        Scenario::HostLoss.episodes(false),
        true,
    );
    let recorded = recorded.expect("a run inside the limits");
    assert!(recorded.actor_turns > 0);
    // The counts line, the third of the report's lines, prints the count.
    let counts = &recorded.lines()[2];
    let printed = format!(" actor-turns {} ", recorded.actor_turns);
    assert!(counts.contains(&printed), "{counts}");
    (recorded, played)
}

/// The actor-replay control's unplanted siblings: the recording replays to an equal digest, and with the actor
/// decision off in the recording and in the replay the extra crash replays with no refusal. The recording with the
/// decision off holds every decision of the first but its runnable-actor decisions, and its replay under the
/// extra crash counts one crash and one host loss more, at round 5.
pub(super) fn actor_replay_siblings_on(root: u64) {
    let (recorded, played) = actor_tape(root);
    let (replayed, _) = played(
        Draws::replay(recorded.tape.clone()),
        Scenario::HostLoss.episodes(false),
        true,
    );
    assert_eq!(
        replayed.map(|report| report.digest()),
        Ok(recorded.digest())
    );
    let config = Config::host_loss(root);
    let (unrecorded, _) = played(
        Draws::record(config.root),
        Scenario::HostLoss.episodes(false),
        false,
    );
    let unrecorded = unrecorded.expect("a run inside the limits");
    assert_eq!(unrecorded.actor_turns, 0);
    assert_eq!(
        unrecorded.decisions + recorded.actor_turns,
        recorded.decisions
    );
    let (unrefused, _) = played(
        Draws::replay(unrecorded.tape.clone()),
        actor_script(),
        false,
    );
    let unrefused = match unrefused {
        Ok(report) => report,
        Err(stopped) => {
            panic!("the extra crash is refused with the actor decision off: {stopped:?}")
        }
    };
    assert_eq!(unrefused.crashes, unrecorded.crashes + 1);
    assert_eq!(
        unrefused.hosts.host_losses,
        unrecorded.hosts.host_losses + 1
    );
    assert_eq!(unrefused.hosts.fired.last(), Some(&Some(5)));
}

/// The declared-hold cases' judgment: the silent host is nominated while two declarations stand, so declarations
/// stay out of the self-suspicion count (DECLARED-FRESH), and no detector nominates while three declarations stand
/// (DECLARED-BRAKE). The scheduled case passes these texts to the cases' controls.
pub(super) const DECLARED_COUNTED: &str =
    "two standing declarations and a silent host put the observers in self-suspicion";
pub(super) const DECLARED_UNBRAKED: &str = "a detector nominated while three declarations stood";

/// The rounds since the hosts started at which the declared-hold script's volumes stalled and healed and at which a
/// detector first published a nomination (`ReconLog::first_nomination`), and the rounds the script's markers read:
/// under `Holds::TwoAndSilent` the first at whose start a witness for s5 waited in its standby's queue and the first
/// at whose start such a witness waited while the agents of s3's and s4's owners both read their hosts unhealthy on
/// a hold, and under `Holds::Three` the first at whose start the three stalled shards' owners had all declared
/// (`three_declared`). A marked round is `None` when its marker fired on its fallback: no such round came within
/// twice the stall's length of the stall.
pub(super) struct Declared {
    pub(super) report: Report,
    pub(super) stalled: u64,
    pub(super) healed: u64,
    pub(super) nominated: Option<u64>,
    pub(super) s5_witnessed: Option<u64>,
    pub(super) s5_under_two: Option<u64>,
    pub(super) three_declared: Option<u64>,
}

impl std::fmt::Debug for Declared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            stalled,
            healed,
            nominated,
            s5_witnessed,
            s5_under_two,
            three_declared,
            ..
        } = self;
        write!(
            f,
            "stalled {stalled} healed {healed} nominated {nominated:?} s5 witnessed {s5_witnessed:?} under two declarations {s5_under_two:?} three declared {three_declared:?}: {}",
            self.report.summary()
        )
    }
}

/// The two scripts of the declared-hold cases. Their markers read the cells of s3, s4 and s5, so these are the
/// only scripts [`declared`] runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    /// s3's and s4's volumes stall, and H4, s5's owner, crashes.
    TwoAndSilent,
    /// s3's, s4's and s5's volumes stall together, and no host crashes.
    Three,
}

pub(super) fn declared(root: u64, holds: Holds, defect: Option<&'static str>) -> Declared {
    fn up(fleet: &Fleet<'_>) -> bool {
        fleet.booted_all() && fleet.cells.iter().all(|cell| cell.acknowledged)
    }
    fn s5_witnessed(fleet: &Fleet<'_>) -> bool {
        let shard = fleet.cells[5].placement.shard;
        (fleet.nominated.iter()).any(|(_, _, witness, _)| witness.shard == shard)
    }
    // The agents of the owners of the shards at `cells` all read their hosts unhealthy on a hold. The reading is
    // taken at time zero, where the health rule's silent and unreported clauses are off.
    fn declared_by(fleet: &Fleet<'_>, cells: &[usize]) -> bool {
        cells.iter().all(|&at| {
            let agent = fleet.hosts[fleet.cells[at].placement.owner].agent.as_ref();
            agent.is_some_and(|agent| !agent.healthy(0))
        })
    }
    // More than twice the stall's length has passed since the last stall (`VolumeLog::faulted_at`). As an alternative
    // of a marker's trigger it lets the episode fire in every run whose stall fired, so the fault script settles.
    fn late(fleet: &Fleet<'_>) -> bool {
        let stalled = fleet.volumes.faulted_at;
        stalled.is_some_and(|at| fleet.round > at + 2 * hosts::STALL_ROUNDS)
    }
    fn s5_witnessed_or_late(fleet: &Fleet<'_>) -> bool {
        s5_witnessed(fleet) || late(fleet)
    }
    fn s5_witnessed_under_two(fleet: &Fleet<'_>) -> bool {
        (s5_witnessed(fleet) && declared_by(fleet, &[3, 4])) || late(fleet)
    }
    fn three_declared(fleet: &Fleet<'_>) -> bool {
        declared_by(fleet, &[3, 4, 5]) || late(fleet)
    }
    fn two_declared(fleet: &Fleet<'_>) -> bool {
        declared_by(fleet, &[3, 4]) || late(fleet)
    }
    let (stalled, crashed): (&[usize], &[usize]) = match holds {
        Holds::TwoAndSilent => (&[3, 4], &[4]),
        Holds::Three => (&[3, 4, 5], &[]),
    };
    let mut script: Vec<Episode> = (stalled.iter())
        .map(|&at| Episode {
            trigger: Trigger::When(up),
            scope: Vec::new(),
            action: Action::Stall(at),
            heal: Some(hosts::STALL_ROUNDS),
        })
        .collect();
    if !crashed.is_empty() {
        script.push(Episode {
            trigger: Trigger::When(two_declared),
            scope: crashed.to_vec(),
            action: Action::Crash,
            heal: None,
        });
    }
    let markers: &[fn(&Fleet<'_>) -> bool] = match holds {
        Holds::Three => &[three_declared],
        Holds::TwoAndSilent => &[s5_witnessed_or_late, s5_witnessed_under_two],
    };
    for &marker in markers {
        script.push(Episode {
            trigger: Trigger::When(marker),
            scope: Vec::new(),
            action: Action::Delay(Vec::new(), 0),
            heal: Some(0),
        });
    }
    let config = Config::stall(root);
    let arm = Some(HELD_RERUN_ROUNDS);
    let run = || played_rerunning(&config, script, arm).expect("a run inside the limits");
    let report = match defect {
        Some(defect) => crate::failover::detect::tests::planted(defect, run),
        None => run(),
    };
    let fired = &report.hosts.fired;
    let stalled = fired[0].expect("the stalls fired");
    // A fallback fires more than twice the stall's length after the stall, so a marker fired later marks no round.
    let marked = |at: usize| fired[at].filter(|round| *round <= stalled + 2 * hosts::STALL_ROUNDS);
    let last = fired.len() - 1;
    let (s5_witnessed, s5_under_two, three_declared) = match holds {
        Holds::Three => (None, None, marked(last)),
        Holds::TwoAndSilent => (marked(last - 1), marked(last), None),
    };
    Declared {
        healed: stalled + hosts::STALL_ROUNDS,
        stalled,
        nominated: report.recon.first_nomination,
        s5_witnessed,
        s5_under_two,
        three_declared,
        report,
    }
}

/// The owner changes each shard's record history commits, in shard order.
pub(super) fn shard_owner_changes(report: &Report) -> Vec<u32> {
    (report.evidence.histories.iter())
        .map(|(_, versions)| owner_changes(versions))
        .collect()
}

/// Whether the declared-hold judgment holds for two declarations and a silent host: a witness for the silent owner's
/// shard s5 reaches its standby while both declarations stand, and no observer reports a repair demand. The first
/// round a witness for s5 waits lies between the stall and its heal, and in that round both declared owners' agents
/// read their hosts unhealthy on a hold.
pub(super) fn two_declared_judged(run: &Declared) -> Result<(), &'static str> {
    let early = (run.s5_witnessed).is_some_and(|round| run.stalled < round && round < run.healed);
    let standing = early && run.s5_under_two == run.s5_witnessed;
    match standing && run.report.hosts.repair_demands == 0 {
        true => Ok(()),
        false => Err(DECLARED_COUNTED),
    }
}

/// Whether the brake's judgment holds for three declarations: no nomination is published while all three stand. A
/// first nomination breaks it when it comes at or after the round in which all three owners had declared and before
/// the stall's heal. A run with no such round gives the brake nothing to hold, so the judgment passes it; the
/// three-declarations case asserts that round itself.
pub(super) fn three_declared_judged(run: &Declared) -> Result<(), &'static str> {
    let standing = run.three_declared.zip(run.nominated);
    match standing
        .is_some_and(|(declared, nominated)| declared <= nominated && nominated < run.healed)
    {
        true => Err(DECLARED_UNBRAKED),
        false => Ok(()),
    }
}

pub(super) fn two_held_hosts_and_a_silent_one_at_a_threshold_of_three_nominate_the_silent_one_on(
    root: u64,
) {
    let run = declared(root, Holds::TwoAndSilent, None);
    let report = &run.report;
    assert_eq!(two_declared_judged(&run), Ok(()), "{run:?}");
    assert_eq!(report.hosts.exempt, BTreeSet::from([4, 5]));
    assert_eq!(report.hosts.repair_demands, 0);
    assert_eq!(taken(report), [(6, H1)], "H1 takes s5 over and serves it");
    assert_eq!(shard_owner_changes(report), [0, 0, 0, 1, 0, 1]);
    let s3 = (report.hosts.takeovers.iter()).find(|attempt| attempt.shard == 4);
    let s3 = s3.expect("H0's takeover of s3");
    assert_eq!(s3.host, H0);
    assert!(s3.refused.is_some(), "H0's takeover holds: {s3:?}");
    let s3_last = report.evidence.histories[3].1.last().unwrap();
    assert_eq!(s3_last.owner.get(), H0, "H0's compare-and-swap committed");
    held_once_by(report, 4, (H3, H0));
    let s5 = report.shards[5].recoveries.last().expect("H1's recovery");
    assert_eq!(s5.host.get(), H1);
    assert!(s5.sweep.is_some_and(|(of, served)| of > 0 && of == served));
    passes_its_fleet_checks(report, Verdict::Pass);
    assert_eq!(
        report.credit(),
        Verdict::Unrun(hosts::NO_TAKEOVER),
        "{}",
        report.summary()
    );
}

/// Each start of `shard`'s entry in phase `Held` as its report round and its host, in the order the fleet received
/// the sealed reports. A host whose entry starts twice is listed twice.
fn held_starts(report: &Report, shard: u32) -> Vec<(u64, u64)> {
    let held = (report.hosts.held.iter()).filter(|(.., of)| *of == shard);
    held.map(|(round, host, _)| (*round, *host)).collect()
}

fn held_once_by(report: &Report, shard: u32, (owner, successor): (u64, u64)) {
    let starts = held_starts(report, shard);
    let ordered = matches!(starts[..], [(first, by), (then, after)]
        if (by, after) == (owner, successor) && first < then);
    assert!(
        ordered,
        "the starts of shard {shard}'s Held entry: once in the owner's reports, then once in the successor's in a \
         later round, behind the takeover fence's End, Detach and mark of the owner: {starts:?}"
    );
}

/// A declared-hold script must preserve one owner per tenure and pass the volume, retained-set, and host-share
/// checks. Untouched shards must read `untouched`.
fn passes_its_fleet_checks(report: &Report, untouched: Verdict) {
    let verdicts = &report.verdicts;
    let judged = [
        &verdicts.one_owner,
        &verdicts.keeps_volume,
        &verdicts.retained,
        &verdicts.within_share,
    ];
    assert!(
        judged.iter().all(|verdict| **verdict == Verdict::Pass),
        "{}",
        report.summary()
    );
    assert_eq!(verdicts.untouched, untouched, "{}", report.summary());
}

/// The control of the two-held case: with fresh declarations counted toward self-suspicion (`declared-counts`), the
/// two declarations and the silent host reach the threshold, the observers suspect themselves and report repair
/// demands, and no nomination comes while the declarations stand: s3 never moves, the first nomination and the
/// first witness for s5 come at or after the heal, and s5 is taken over only after the stalls heal and the held
/// owners recover.
pub(super) fn the_two_held_case_fails_when_declarations_count_on(root: u64, rule: &'static str) {
    assert_eq!(rule, DECLARED_COUNTED);
    let run = declared(root, Holds::TwoAndSilent, Some("declared-counts"));
    assert_eq!(two_declared_judged(&run), Err(rule), "{run:?}");
    assert!(run.report.hosts.repair_demands > 0);
    assert!(
        run.nominated.is_some_and(|round| round >= run.healed),
        "{run:?}"
    );
    assert!(
        run.s5_witnessed.is_some_and(|round| round >= run.healed),
        "{run:?}"
    );
    assert_eq!(shard_owner_changes(&run.report)[3], 0, "s3 never moves");
    assert_eq!(taken(&run.report), [(6, H5)], "H5 takes s5 after the heal");
}

/// Three hosts that declare at once: on `small`, s3's, s4's and s5's volumes stall together, so H3, H2 and H4 each
/// hold and declare, and the three declarations brake nominations on declared evidence (DECLARED-BRAKE): no detector
/// publishes a nomination while all three stand, so no takeover starts and no shard changes hands during the stall.
/// After the stall heals, the three held processes rerun and their loads run in the same rounds, so the three
/// declarations end together, no detector nominates any of the three owners after the heal either, and each owner
/// serves its own shard again. The control, run by the scheduled case, plants `unbraked`.
pub(super) fn three_declaring_hosts_nominate_none_on_declared_evidence_on(root: u64) {
    let run = declared(root, Holds::Three, None);
    let report = &run.report;
    assert_eq!(three_declared_judged(&run), Ok(()), "{run:?}");
    // The three declarations stood together inside the stall, so the judgment above had its premise.
    assert!(
        (run.three_declared).is_some_and(|round| run.stalled < round && round < run.healed),
        "{run:?}"
    );
    assert_eq!(report.hosts.exempt, BTreeSet::from([4, 5, 6]));
    assert_eq!(report.hosts.repair_demands, 0);
    assert_eq!(run.nominated, None, "{run:?}");
    assert_eq!(shard_owner_changes(report), [0, 0, 0, 0, 0, 0]);
    assert!(taken(report).is_empty(), "{:?}", taken(report));
    // Each held owner's rerun after the heal serves its own shard again, warm and whole.
    for at in 3..6 {
        let recoveries = &report.shards[at].recoveries;
        let (boot, rerun) = (recoveries.first().unwrap(), recoveries.last().unwrap());
        assert!(recoveries.len() >= 2, "s{at}: {recoveries:?}");
        assert_eq!(rerun.host, boot.host, "s{at}: {recoveries:?}");
        assert!(
            rerun
                .sweep
                .is_some_and(|(of, served)| of > 0 && of == served),
            "s{at}: {rerun:?}"
        );
    }
    passes_its_fleet_checks(report, Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    // `NO_TAKEOVER` credit requires the same owner to hold the shard throughout each stall window.
    let windows = report.volumes.stall_versions.clone();
    assert_eq!(windows.len(), 3, "{windows:?}");
    for (taken, &(shard, from, until)) in windows.iter().enumerate() {
        let mut moved = report.clone();
        for tenure in hosts::publishers(report, shard) {
            hosts::carried(&mut moved, shard, tenure, None);
        }
        assert_eq!(
            hosts::expected(&moved),
            Verdict::Pass,
            "the Publishes of shard {shard} taken out alone change no verdict"
        );
        let versions = &mut moved.evidence.histories[shard as usize - 1].1;
        let at = from.max(1);
        let before = versions[at - 1];
        let successor = ShardRecord {
            owner: before.standby.expect("a named standby"),
            standby: None,
            ..before
        };
        versions.splice(at..at, [successor]);
        for record in &mut versions[at + 1..] {
            (record.owner, record.standby) = (successor.owner, None);
        }
        moved.volumes.stall_versions[taken].2 = until.map(|until| until + 1);
        let moves: Vec<Option<usize>> = (moved.volumes.stall_versions.iter())
            .map(|&stall| hosts::moved_in_stall(&moved, stall))
            .collect();
        let mut one = [Some(0); 3];
        one[taken] = Some(1);
        assert_eq!(moves, one, "a takeover of shard {shard} alone");
        assert_eq!(
            hosts::expected(&moved),
            Verdict::Unrun(hosts::NO_TAKEOVER),
            "a takeover of shard {shard} alone"
        );
    }
}

/// The three-declarations control runs with `unbraked`.
pub(super) fn the_three_declarations_case_fails_without_the_brake_on(
    root: u64,
    rule: &'static str,
) {
    assert_eq!(rule, DECLARED_UNBRAKED);
    let run = declared(root, Holds::Three, Some("unbraked"));
    assert_eq!(three_declared_judged(&run), Err(rule), "{run:?}");
    assert!(run.nominated.is_some_and(|round| round < run.healed));
    let changes = shard_owner_changes(&run.report);
    assert!(changes[3..].iter().all(|&moves| moves >= 1), "{changes:?}");
    for (shard, (owner, successor)) in [(4, (H3, H0)), (5, (1003, H5)), (6, (1005, H1))] {
        let starts = held_starts(&run.report, shard);
        let ordered = matches!(starts[..], [(first, by), (then, after), ..]
            if (by, after) == (owner, successor) && first < then);
        assert!(ordered, "shard {shard}: {starts:?}");
    }
}

/// A refused runnable-actor decision steps no actor of its round and is not counted as recorded. One recorded round
/// of the host-loss fleet names every host. The same tape replayed with H1 stopped keeps a `Candidates` refusal, and
/// the round count, the hosts' report count, the standby waits' period count and the count of recorded
/// runnable-actor decisions stay as they were before the turn. The tape replayed with every host stopped, a round
/// with no runnable actor, is refused the same way. Sibling: the tape replayed with every host running steps the
/// round, so the round count, the report count and the period count all rise, the decision count rises by one, and
/// the four counts can tell a stepped round from a refused one; the replay ends on the recorded tape, so the
/// stepped round read every recorded decision.
///
/// A round with no runnable actor records a candidate of its own. The round recorded with every host stopped
/// replays, with every host stopped, to its own tape with no refusal and one decision counted, and the same tape
/// replayed with H0 alone running is refused with `Candidates`: the idle round's value is no host's.
#[test]
fn a_refused_runnable_actor_decision_steps_no_actor_of_its_round() {
    let config = Config::host_loss(1);
    let stepped = |fleet: &Fleet<'_>| {
        let periods: usize = fleet.cells.iter().map(|cell| cell.waits.len()).sum();
        (fleet.round, fleet.log.reports, periods, fleet.actor_turns)
    };
    let _inline = Inline::set();
    // One recorded round of the fleet with the hosts of `stopped` down: the counts before its turn and its tape.
    let recorded = |stopped: &[usize]| {
        let (mut fleet, draws) = hosted(&config);
        for &member in stopped {
            fleet.hosts[member].up = hosts::Up::Down;
        }
        fleet.draws = Some(draws);
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let before = stepped(&fleet);
        fleet.turn(&mut live);
        assert_eq!(fleet.draw_refusal, None);
        assert_eq!(fleet.actor_turns, 1);
        let draws = fleet.draws.take().expect("the round's decisions");
        (before, draws.finish().expect("a recorded tape"))
    };
    // One round replayed from `tape` with the hosts of `stopped` down: its refusal, the counts after its turn and
    // the tape the replay ends on, or the error of a tape with decisions left.
    let replayed = |tape: &[u8], stopped: &[usize]| {
        let mut draws = Draws::replay(tape.to_vec());
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("the recorded topology");
        fleet.start_hosts();
        for &member in stopped {
            fleet.hosts[member].up = hosts::Up::Down;
        }
        fleet.draws = Some(draws);
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let before = stepped(&fleet);
        fleet.turn(&mut live);
        let draws = fleet.draws.take().expect("the round's decisions");
        (
            fleet.draw_refusal.map(|refusal| refusal.error),
            (before, stepped(&fleet)),
            draws.finish().map_err(|refusal| refusal.error),
        )
    };
    let candidates = Some(crate::sim::choice::ChoiceError::Candidates);
    let every: Vec<usize> = (0..config.shape.hosts as usize).collect();
    let (before, tape) = recorded(&[]);
    for stopped in [&[1][..], &every[..]] {
        let (refusal, counts, _) = replayed(&tape, stopped);
        assert_eq!(refusal, candidates, "hosts {stopped:?} stopped");
        assert_eq!(counts, (before, before), "hosts {stopped:?} stopped");
    }

    let (refusal, (start, after), finished) = replayed(&tape, &[]);
    assert_eq!((refusal, start), (None, before));
    assert_eq!(after.0, before.0 + 1);
    assert!(after.1 > before.1 && after.2 > before.2, "{after:?}");
    assert_eq!(after.3, before.3 + 1);
    assert_eq!(finished, Ok(tape));

    let (idle_before, idle) = recorded(&every);
    assert_eq!(idle_before, before);
    let (refusal, (start, after), finished) = replayed(&idle, &every);
    assert_eq!(
        (refusal, start),
        (None, before),
        "an idle round replayed idle"
    );
    assert_eq!((after.0, after.3), (before.0 + 1, before.3 + 1));
    assert_eq!(finished.as_ref(), Ok(&idle));
    let (refusal, counts, _) = replayed(&idle, &every[1..]);
    assert_eq!(
        refusal, candidates,
        "an idle round replayed with H0 running"
    );
    assert_eq!(counts, (before, before), "H0 stepped a refused round");
}

/// Each kind of runnable actor is a candidate of the round's decision. A booted reconciler fleet records one round,
/// a tick round, whose decision names its hosts, its boot tenures and its reconciler. With every host running, the
/// tape replayed with s3's boot tenure out of its slot is refused with `Candidates`, and so is the tape replayed
/// with the reconciler down for good and with the reconciler down and its restart due one round on; each refused
/// round leaves the round count, the reconcilers' call count, the hosts' report count and the count of recorded
/// runnable-actor decisions as they were, and the refusal ends the replay. Siblings: the unaltered replay is refused
/// nowhere, steps the round and ends on the recorded tape, and so does the replay whose reconciler is down with
/// its restart due in this round, which restarts it before it steps.
#[test]
fn a_replay_whose_round_lacks_one_tenure_or_one_reconciler_is_refused_with_every_host_running() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Lacks {
        Nothing,
        Tenure,
        /// The reconciler is down, with its restart due this many rounds on or never.
        Reconciler(Option<u64>),
    }
    /// The round count, the hosts' report count and the count of recorded runnable-actor decisions; the
    /// reconcilers' call count; and their restart count.
    type Counts = ((u64, u32, u64), u32, u32);
    let config = Config::settle(1);
    let round = |draws: Draws, lacks: Lacks| {
        let mut draws = draws;
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let mut seen = None;
        let ran = fleet.play_script_with(draws, |fleet, live, _| {
            let running = (fleet.hosts.iter()).all(|host| host.up == hosts::Up::Running);
            assert!(running && live[3].is_some() && !fleet.reconcilers.is_empty());
            assert!(fleet.round.is_multiple_of(reconcile::TICK_ROUNDS));
            // The tenure taken out of its slot stays alive until the round ends.
            let _held = match lacks {
                Lacks::Tenure => live[3].take(),
                Lacks::Reconciler(due) => {
                    let until = due.map_or(u64::MAX, |rounds| fleet.round + rounds);
                    fleet.reconcilers[0].status = reconcile::Status::Down { until };
                    None
                }
                Lacks::Nothing => None,
            };
            let counts = |fleet: &Fleet<'_>| -> Counts {
                let recon = &fleet.recon;
                let stepped = (fleet.round, fleet.log.reports, fleet.actor_turns);
                (stepped, recon.calls, recon.restarts)
            };
            let before = counts(fleet);
            fleet.turn(live);
            seen = Some((before, counts(fleet)));
            let refusal = fleet.draw_refusal.take();
            refusal.map_or(Ok(()), |refusal| Err(Stopped::Choice(refusal)))
        });
        (seen.expect("the round ran"), ran.map(|report| report.tape))
    };
    // A stepped round raises the round count and the count of recorded decisions by one, and the hosts' report
    // count and the reconcilers' call count rise.
    let stepped = |((before, calls, _), (after, called, _)): &(Counts, Counts)| {
        (after.0, after.2) == (before.0 + 1, before.2 + 1) && after.1 > before.1 && called > calls
    };
    let (counts, tape) = round(Draws::record(config.root), Lacks::Nothing);
    assert!(stepped(&counts), "{counts:?}");
    let tape = tape.expect("a recorded round");

    let lacking = [
        Lacks::Tenure,
        Lacks::Reconciler(None),
        Lacks::Reconciler(Some(1)),
    ];
    for lacks in lacking {
        let ((before, after), refused) = round(Draws::replay(tape.clone()), lacks);
        let Err(Stopped::Choice(refusal)) = refused else {
            panic!("{lacks:?}: a round without the actor replays");
        };
        let candidates = crate::sim::choice::ChoiceError::Candidates;
        assert_eq!(refusal.error, candidates, "{lacks:?}");
        assert_eq!(after, before, "{lacks:?}: a refused round stepped an actor");
    }
    for (lacks, restarts) in [(Lacks::Nothing, 0), (Lacks::Reconciler(Some(0)), 1)] {
        let (counts, replayed) = round(Draws::replay(tape.clone()), lacks);
        assert!(stepped(&counts), "{lacks:?}: {counts:?}");
        assert_eq!(counts.1.2, counts.0.2 + restarts, "{lacks:?}");
        assert_eq!(replayed.as_ref(), Ok(&tape), "{lacks:?}");
    }
}

/// A running reconciler is a candidate of every round, the rounds between its ticks included, and a reconciler that is
/// down is no candidate of such a round even when its restart is due, since it restarts on a tick round alone. A
/// booted reconciler fleet records its rounds up to the first that is no tick round; the reconciler runs in that
/// round and makes no call. The tape replayed with the reconciler down for good from that round on is refused there
/// with `Candidates`, and so is the tape replayed with the reconciler down and its restart due in that round; each
/// refused round leaves the round count and the reconcilers' call count as they were. Sibling: the unaltered replay
/// is refused nowhere, steps the round with no reconciler call and ends on the recorded tape.
#[test]
fn a_running_reconciler_is_a_candidate_of_a_round_between_its_ticks() {
    use reconcile::{Status, TICK_ROUNDS};
    /// The round a downed reconciler's restart is due in, from the round it goes down in.
    type Until = fn(u64) -> u64;
    let config = Config::settle(1);
    let rounds = |draws: Draws, down: Option<Until>| {
        let mut draws = draws;
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let mut seen = None;
        let ran = fleet.play_script_with(draws, |fleet, live, _| {
            while fleet.round.is_multiple_of(TICK_ROUNDS) {
                fleet.turn(live);
                assert_eq!(fleet.draw_refusal, None, "a tick round with every actor");
            }
            assert_eq!(fleet.reconcilers[0].status, Status::Running);
            if let Some(until) = down {
                let until = until(fleet.round);
                fleet.reconcilers[0].status = Status::Down { until };
            }
            let before = (fleet.round, fleet.recon.calls);
            fleet.turn(live);
            seen = Some((before, (fleet.round, fleet.recon.calls)));
            let refusal = fleet.draw_refusal.take();
            refusal.map_or(Ok(()), |refusal| Err(Stopped::Choice(refusal)))
        });
        (seen.expect("the rounds ran"), ran.map(|report| report.tape))
    };
    let ((before, after), tape) = rounds(Draws::record(config.root), None);
    assert_eq!(after, (before.0 + 1, before.1), "no call between ticks");
    let tape = tape.expect("the recorded rounds");

    let cases: [(&str, Until); 2] = [
        ("down for good", |_| u64::MAX),
        ("down with its restart due", |round| round),
    ];
    for (case, until) in cases {
        let ((before, after), refused) = rounds(Draws::replay(tape.clone()), Some(until));
        let Err(Stopped::Choice(refusal)) = refused else {
            panic!("{case}: a round without the running reconciler replays");
        };
        let candidates = crate::sim::choice::ChoiceError::Candidates;
        assert_eq!(refusal.error, candidates, "{case}");
        assert_eq!(after, before, "{case}: a refused round stepped an actor");
    }
    let ((before, after), replayed) = rounds(Draws::replay(tape.clone()), None);
    assert_eq!(after, (before.0 + 1, before.1));
    assert_eq!(replayed.ok(), Some(tape));
}

/// A held entry the fleet publishes carries the hold's real age and attempt count. On the host-loss layout, H3's
/// restart of s3 holds at round 10 and its next incarnation holds again at round 25 on an unknown bump. The hold the
/// agent's status and headroom read then counts two attempts, and at round 40 its age is the 15 rounds since the
/// second incarnation started, in the held entry H3's status publishes as in the hold its headroom counts. A hold of
/// another member starts its own count of one.
#[test]
fn a_hold_of_several_incarnations_publishes_its_age_and_its_attempt_count() {
    use crate::failover::report::RecoveryRefusal;
    use crate::failover::restart::{Check, Refused};
    use crate::storage::store::StoreError;
    const S3: usize = 3;
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let target = crate::failover::retire::Target::of(&fleet.record_now(S3));
    let refusal = RecoveryRefusal::from(&Refused {
        check: Check::Bump(StoreError::Unknown),
        flip: None,
        recovery: Some(target),
    });
    let h3 = (fleet.member_of(Host::new(H3).unwrap())).expect("H3's member");
    let h0 = (fleet.member_of(Host::new(H0).unwrap())).expect("H0's member");
    for round in [10, 25] {
        fleet.round = round;
        fleet.held(S3, h3, super::volumes::Held::of_restart(Some(refusal)));
    }
    fleet.round = 40;
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let now = fleet.detector_now();
    let (at, held) = fleet.holds(&live, h3).next().expect("H3's hold");
    let recovery = held.status().recovery(now);
    assert_eq!(at, S3);
    assert_eq!(recovery.attempts, Some(2), "two incarnations held");
    assert_eq!(
        recovery.age_us,
        Some(15 * ROUND_US),
        "aged from the second start"
    );
    assert_eq!(fleet.headroom(&live, h3).recovery, Gauge::known(1, 1));
    let statuses = fleet.statuses(&live, h3, now);
    let held_entry = (statuses.iter()).find(|status| status.shard.get() == 4);
    let published = (held_entry.and_then(|status| status.entry.as_ref()))
        .expect("H3 publishes s3's held entry")
        .recovery;
    assert_eq!(
        (published.attempts, published.age_us),
        (Some(2), Some(0)),
        "the final status keeps the age of the hold's round"
    );
    fleet.held(S3, h0, super::volumes::Held::of_restart(Some(refusal)));
    let (_, other) = fleet.holds(&live, h0).next().expect("H0's hold");
    assert_eq!(other.status().recovery(now).attempts, Some(1));
}

#[test]
fn each_kind_of_hold_publishes_the_status_the_product_builds_for_it_and_none_where_it_builds_none()
{
    use super::volumes::Held;
    use crate::failover::report::{HeldShape, RecoveryKind, RecoveryRefusal, RecoveryStatus};
    use crate::failover::restart::{Check, Disposition, Failed, Lineage, disposition};
    use crate::failover::retire::Target;
    use crate::host::{Exit, Role};
    use crate::storage::store::{Refusal, StoreError};
    const S3: usize = 3;
    const HELD_ROUND: u64 = 10;
    const TURN_ROUND: u64 = 25;
    type Hold = fn(Option<RecoveryRefusal>) -> Held;
    type Row = (
        &'static str,
        (Hold, RecoveryKind, Option<Check>),
        fn(Target) -> Target,
        Option<HeldShape>,
    );
    let restart = |check: Check| -> (Hold, RecoveryKind, Option<Check>) {
        (Held::of_restart, RecoveryKind::Restart, Some(check))
    };
    let retry: Hold = |refusal| Held::of_activation(Role::Restart, refusal);
    let fresh: Hold = |refusal| Held::of_activation(Role::Fresh, refusal);
    let read: fn(Target) -> Target = |target| target;
    let unknown = || Check::Bump(StoreError::Unknown);
    let rows: [Row; 12] = [
        (
            "a restart held at a bump whose reply is unknown",
            restart(unknown()),
            read,
            Some(HeldShape::BumpUnknown),
        ),
        (
            "the same restart whose bump committed, one attempt below the record",
            restart(unknown()),
            |target| Target {
                attempts: target.attempts - 1,
                ..target
            },
            Some(HeldShape::BumpUnknown),
        ),
        (
            "a restart held at a record of E = 0",
            restart(unknown()),
            |target| Target {
                attempts: 0,
                ..target
            },
            None,
        ),
        (
            "a restart held at a bump that was not sent",
            restart(Check::Bump(StoreError::Refused(Refusal::Unsent))),
            read,
            Some(HeldShape::BumpUnsent),
        ),
        (
            "a restart held at a bump the store denied",
            restart(Check::Bump(StoreError::Refused(Refusal::Denied))),
            read,
            None,
        ),
        (
            "a restart held at the lineage arm's preempt",
            restart(Check::Lineage(Lineage::Preempt(Failed(None)))),
            read,
            Some(HeldShape::Lineage),
        ),
        (
            "a restart held at its first Report",
            restart(Check::FirstReport(Failed(None))),
            read,
            Some(HeldShape::Refusal),
        ),
        (
            "a restart held for a recorded holder",
            restart(Check::RecordedHolder),
            read,
            Some(HeldShape::Refusal),
        ),
        (
            "a restart whose fencer kept a command",
            (Held::of_restart, RecoveryKind::Restart, None),
            read,
            None,
        ),
        (
            "an activation's retry held at a bump whose reply is unknown",
            (retry, RecoveryKind::Restart, Some(unknown())),
            read,
            Some(HeldShape::BumpUnknown),
        ),
        (
            "a fresh activation whose fencer kept a command",
            (fresh, RecoveryKind::Fresh, None),
            read,
            None,
        ),
        (
            "a takeover whose fencer kept a command",
            (Held::of_takeover, RecoveryKind::Takeover, None),
            read,
            None,
        ),
    ];
    let config = Config::host_loss(1);
    for (name, (hold, kind, check), exit, shape) in rows {
        let (mut fleet, _) = hosted(&config);
        let h3 = (fleet.member_of(Host::new(H3).unwrap())).expect("H3's member");
        let placement = fleet.cells[S3].placement;
        let target = exit(Target::of(&fleet.record_now(S3)));
        let refusal = check.map(|check| {
            assert_eq!(disposition(&check), Disposition::Hold, "{name}");
            restart_refusal(&fleet, S3, check)
        });
        let held = Held {
            target: Some(target),
            ..hold(refusal)
        };
        assert_eq!(held.kind, kind, "{name}");
        fleet.round = HELD_ROUND;
        let started = fleet.detector_now();
        fleet.held(S3, h3, held);
        fleet.round = TURN_ROUND;
        let now = fleet.detector_now();
        let mut marked = RecoveryStatus::NO_ATTEMPT;
        marked.start(kind, started);
        if let Some(refusal) = refusal {
            marked.refuse(refusal);
        }
        let of = fleet.topology.members[h3];
        let holder =
            crate::failover::takeover::tests::holder_on(placement.volume, of.host, of.instance);
        let key = (&holder, placement.shard, fleet.run_or_start(h3, S3));
        let built =
            crate::host::held_status(key, &Exit::Held { recovery: target }, &marked, started);
        let entry = built.and_then(|status| status.entry);
        assert_eq!(entry.and_then(|entry| entry.held_shape()), shape, "{name}");
        assert_eq!(built.is_some(), shape.is_some(), "{name}");
        let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let statuses = fleet.statuses(&live, h3, now);
        let published: Vec<_> = (statuses.into_iter())
            .filter(|status| status.volume == placement.volume)
            .collect();
        let expected: Vec<_> = built.into_iter().collect();
        assert_eq!(published, expected, "{name}");
    }
}
#[test]
fn a_hold_s_final_status_reaches_its_host_s_agent_once_and_no_withdrawn_status_follows_it() {
    use super::volumes::Held;
    use crate::failover::report::Phase;
    use crate::failover::restart::{Check, Failed};
    use crate::failover::retire::Target;
    use crate::storage::store::StoreError;
    const S3: usize = 3;
    let config = Config::host_loss(1);
    let checks = [
        (
            "a bump whose reply is unknown",
            Check::Bump(StoreError::Unknown),
        ),
        ("the first Report", Check::FirstReport(Failed(None))),
    ];
    for (name, check) in checks {
        let (mut fleet, _) = hosted(&config);
        let h3 = (fleet.member_of(Host::new(H3).unwrap())).expect("H3's member");
        let volume = fleet.cells[S3].placement.volume;
        let target = Target::of(&fleet.record_now(S3));
        let held = Held {
            target: Some(target),
            ..Held::of_restart(Some(restart_refusal(&fleet, S3, check)))
        };
        for (hold, turns) in [(10, 11..16), (16, 17..22)] {
            fleet.round = hold;
            fleet.held(S3, h3, held);
            let mut phases = Vec::new();
            for round in turns {
                fleet.round = round;
                let now = fleet.detector_now();
                let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
                let taken = fleet.statuses(&live, h3, now);
                let own = taken.iter().filter(|status| status.volume == volume);
                phases.extend(own.map(|status| status.phase));
            }
            assert_eq!(
                phases,
                [Phase::Held],
                "a hold at {name}, recorded at round {hold}: five turns of its host"
            );
        }
    }
}

/// A recovery status lasts for one boot of its host, as the status of a report writer's boot does. On the host-loss
/// layout the fleet holds a status of one started attempt for H3's and for H0's owner process on s3. H3's crash ends
/// H3's and leaves H0's.
#[test]
fn a_host_s_crash_ends_the_recovery_statuses_of_its_owner_processes_and_no_other_host_s() {
    use crate::failover::report::{RecoveryKind, RecoveryStatus};
    const S3: usize = 3;
    let config = Config::host_loss(1);
    let (mut fleet, _) = hosted(&config);
    let h3 = (fleet.member_of(Host::new(H3).unwrap())).expect("H3's member");
    let mut started = RecoveryStatus::NO_ATTEMPT;
    started.start(RecoveryKind::Restart, 7);
    let [crashed, running] = [H3, H0].map(|host| Host::new(host).unwrap());
    for host in [crashed, running] {
        fleet.cells[S3].mark(host, started);
    }
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let lost = fleet.lose_host(&mut live, h3, hosts::Up::Down);
    lost.expect("a crash with no GET in flight");
    assert_eq!(fleet.cells[S3].marked(crashed), RecoveryStatus::NO_ATTEMPT);
    assert_eq!(fleet.cells[S3].marked(running), started);
}

/// A hold the store caused, with the device up, turns the owner's host unhealthy and its named standby takes the
/// shard over, as the host health rule has it. On the host-loss layout H3 crashes and returns two rounds later, and
/// its restart of s3 meets a bump whose reply is unknown with no commit, so the restart ends `Exit::Held` with the
/// `Bump` check. The fleet records the hold and H3's status publishes s3's entry in phase `Held`; s3's record names
/// H0 standby in another partition, so H3's agent reads its host unhealthy with s3 exempt, a detector nominates H3
/// for s3, and H0 takes s3 over and sweeps its retained set whole, with one owner per tenure.
#[test]
fn a_store_caused_hold_turns_the_owners_host_unhealthy_and_its_named_standby_takes_over() {
    let mut script = h3_crash_and_return();
    script.push(Episode {
        scope: vec![3],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
        ..script[0].clone()
    });
    let report = scripted(&Config::host_loss(1), script);
    let s3 = &report.shards[3];
    assert_eq!(s3.blockers, ["Bump"], "the restart held on its bump");
    assert_eq!(
        held_starts(&report, 4),
        [(2, H3)],
        "{:?}",
        report.hosts.held
    );
    assert_eq!(report.hosts.exempt, BTreeSet::from([4]));
    assert!(report.hosts.nominations >= 1);
    assert_eq!(taken(&report), [(4, H0)], "H0 takes s3 over");
    let last = s3.recoveries.last().expect("H0's recovery");
    assert_eq!(last.host.get(), H0);
    assert!(
        last.sweep
            .is_some_and(|(of, served)| of > 0 && of == served)
    );
    assert_eq!(
        report.verdicts.one_owner,
        Verdict::Pass,
        "{}",
        report.summary()
    );
}

/// The settle fleet with its hosts started and s0's standby, host 3, removed from the volume record's pairs, so
/// that host's unnamed wait is due.
fn unenrolled(config: &Config) -> Fleet<'_> {
    let (fleet, _draws) = hosted(config);
    let standby = (fleet.record_now(0).standby).and_then(|host| fleet.member_of(host));
    assert_eq!(standby, Some(3));
    let mut volume = fleet.volume_now(0);
    let host = fleet.topology.members[3].host;
    volume.pairs.retain(|recorded| recorded.host != host);
    commit(&fleet, Key::Volume(volume.volume), volume.encode());
    fleet
}

/// An unnamed host's enrollment client reads under the host's watermark log. A view period whose shard read returns
/// the version before the one the host's log holds withdraws that client, and the period fails the run by name.
#[test]
#[should_panic(expected = "host 3's enrollment client of s0 was withdrawn")]
fn an_unnamed_period_whose_shard_read_regresses_fails_the_run_by_name() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let read = fleet.record_now(0);
    let bumped = ShardRecord {
        attempts: read.attempts + 1,
        ..read
    };
    commit_shard(&fleet, &bumped);
    fleet.read_record(3, 0);
    let (volume_read, shard_read) = (Arm::Pass, Arm::StaleCurrentRead);
    for arm in [volume_read, shard_read] {
        fleet.faults.store.borrow_mut().arm(3, arm);
    }
    fleet.unnamed_waits();
}

/// A delayed enrollment write returns an unknown reply and stays in the store until a later request applies it. The
/// period ends with the host unenrolled, so the cell does not keep the local record the period persisted, and the
/// write can then enroll the host with no later period to keep that record. The period fails the run by name.
#[test]
#[should_panic(expected = "host 3's enrollment write of s0 is deferred past its period")]
fn an_unnamed_period_whose_enrollment_write_is_delayed_fails_the_run_by_name() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    fleet.faults.store.borrow_mut().arm_write(3, Arm::Delay);
    fleet.unnamed_waits();
}

/// The store's held and parked writes are every actor's. A parked write of the volume record that enrolls no pair
/// for the host is not the host's enrollment write: a period whose own write times out uncommitted ends beside it
/// with the host unenrolled, for a later period to enroll.
#[test]
fn an_unnamed_period_whose_enrollment_write_is_lost_ends_beside_another_actor_s_parked_write() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let volume = fleet.volume_now(0);
    let key = Key::Volume(volume.volume);
    let stored = (fleet.store.0.borrow().current(&key).cloned()).expect("the volume record");
    let rewrite = Write::Exact {
        expect: stored.version,
        value: volume.encode(),
    };
    fleet.store.schedule(Arm::Hold);
    let parked = Store::write(&mut fleet.store.clone(), &key, &rewrite);
    assert_eq!(parked, Outcome::Unknown);
    let lost = Arm::Timeout { commit: false };
    fleet.faults.store.borrow_mut().arm_write(3, lost);
    fleet.unnamed_waits();
    let queued = fleet.faults.store.borrow().queued(3);
    assert_eq!(queued, 0, "the period's enrollment write took the arm");
    let host = fleet.topology.members[3].host;
    assert_eq!(fleet.volume_now(0).enrolled(host), None);
    let store = fleet.store.0.borrow();
    assert_eq!(store.deferred(&key).collect::<Vec<_>>(), [&rewrite]);
}

/// A view period of an unnamed host's wait that ends with another exit than `Stopped` ends its process, and
/// the supervisor reads that end once, where the wait next runs; a period that ends `Stopped` keeps its child.
/// On the settle fleet host 3 is unenrolled
/// from s0's volume record. Two of its view periods lose their enrollment write and end `Stopped` with the host
/// unenrolled: its supervisor for s0 started one child at the first, and the second runs under the same child.
/// The store then commits a version of s0's record that names host 3 owner: the next period's role read reads
/// the restart role and the period ends `Rerun(RoleUnsettled)`. The host's next period does not run under the
/// child that ended: the supervisor reads that child's end there, under the label `Rerun` and with no final
/// status, and the period takes a start of its own from the core, with a greater incarnation and that label.
/// That period ends the same way, and the one behind it reads its child's end and starts a third.
#[test]
fn an_unnamed_host_s_period_that_ends_at_another_exit_than_stopped_ends_its_child_once_and_the_next_wait_starts_a_newer_one()
 {
    use super::supervised::Supervised;
    use crate::failover::report::Ended;
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let (at, member) = (0, 3);
    let host = fleet.topology.members[member].host;
    let lost = Arm::Timeout { commit: false };
    assert_eq!(supervised_on(&fleet, at, member), []);
    fleet.faults.store.borrow_mut().arm_write(3, lost);
    fleet.unnamed_waits();
    let [
        Supervised::Start {
            incarnation: first,
            ended: None,
            ..
        },
    ] = supervised_on(&fleet, at, member)[..]
    else {
        panic!("one start: {:?}", supervised_on(&fleet, at, member));
    };
    let started = supervised_on(&fleet, at, member);
    fleet.faults.store.borrow_mut().arm_write(3, lost);
    fleet.unnamed_waits();
    assert_eq!(fleet.volume_now(at).enrolled(host), None);
    assert_eq!(
        supervised_on(&fleet, at, member),
        started,
        "a period that ended `Stopped` keeps its child"
    );
    let read = fleet.record_now(at);
    let named = ShardRecord {
        owner: host,
        standby: None,
        attempts: read.attempts + 1,
        ..read
    };
    commit_shard(&fleet, &named);
    fleet.unnamed_waits();
    let end = |incarnation| Supervised::End {
        host,
        incarnation,
        label: Some(Ended::Rerun),
        unpublished: false,
    };
    fleet.unnamed_waits();
    let log = supervised_on(&fleet, at, member);
    let [
        _,
        read,
        Supervised::Start {
            incarnation: next,
            ended: Some(Ended::Rerun),
            ..
        },
    ] = log[..]
    else {
        panic!(
            "one end and one start behind the period that ended `Rerun(RoleUnsettled)`: {log:?}"
        );
    };
    assert_eq!(read, end(first), "the period's exit is its child's one end");
    assert!(next > first, "{next:?} follows {first:?}");
    fleet.unnamed_waits();
    let log = supervised_on(&fleet, at, member);
    let [
        read,
        Supervised::Start {
            incarnation: third,
            ended: Some(Ended::Rerun),
            ..
        },
    ] = log[3..]
    else {
        panic!("one end and one start behind the second such period: {log:?}");
    };
    assert_eq!(read, end(next));
    assert!(third > next, "{third:?} follows {next:?}");
}

/// A reconciler's parked designation is the one write of the shard's record its tick sends, and the loop takes the
/// write's effect from the records its next survey reads. On the standby-loss fleet the designation of s2's
/// replacement standby takes `Arm::Hold` on the reconciler's actor: the store parks the exact-version write on the
/// record's stored version, its reply is unknown, the step waits and the record still names the lost standby.
/// Released before the next tick, the parked write commits, and that tick plans the end of the lost standby's
/// attach with no write of the record. Left parked over the next tick, that tick designates again from its own
/// survey with one more write, which commits; the released write is then refused on its version condition, and the
/// tick after plans the same end. In both orders the record commits one designation and the run's credit passes.
#[test]
fn a_parked_designation_is_its_tick_s_one_write_of_the_shard_record_and_commits_once_released() {
    use super::reconcile::{REPAIR_SETTLE_ROUNDS, TICK_ROUNDS};
    use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
    use crate::failover::zone_loop::plan::Step;
    use crate::storage::store::Refusal;
    const AT: usize = 2;
    // A tick's rows of the shard, then the reconciler's writes of its record since the arm and the writes of the
    // record the store has yet to apply, both read after the tick.
    type Tick = (Vec<(Step, StepVerdict)>, u64, usize);
    let parked = |retried: bool| -> (Vec<Tick>, Vec<Outcome>, usize, [Step; 2]) {
        let config = Config::standby_loss(1);
        let (fleet, draws) = hosted_unstarted(&config);
        let _inline = Inline::set();
        let mut seen = None;
        let ran = fleet.play_script_with(draws, |fleet, live, slots| {
            let shard = fleet.cells[AT].placement.shard;
            let key = Key::Shard(shard);
            let actor = fleet.reconcilers[0].actor_id(fleet.topology.members.len());
            let boot = fleet.record_now(AT);
            let lost = boot.standby.expect("the boot standby");
            // The designation falls due once the volume record enrolls the host the census reserved for the shard.
            let reserved = |fleet: &Fleet<'_>| {
                let census = fleet.census_now(fleet.zone_of(AT)).expect("the census");
                let host = census.slot(shard).map(|entry| entry.host);
                host.filter(|&host| host != lost && fleet.volume_now(AT).enrolled(host).is_some())
            };
            for _ in 0..REPAIR_SETTLE_ROUNDS {
                if reserved(fleet).is_some() {
                    break;
                }
                fleet.episodes(live, slots)?;
                fleet.turn(live);
            }
            let host = reserved(fleet).expect("an enrolled replacement standby");
            let target = crate::failover::retire::Target::of(&boot);
            let steps = [
                Step::Designate {
                    shard,
                    host,
                    target,
                },
                Step::End {
                    shard,
                    host: lost,
                    fenced: false,
                },
            ];
            let stored = |fleet: &Fleet<'_>| {
                let store = fleet.store.0.borrow();
                let version = store.current(&key).map(|item| item.version);
                (version, store.commit_count(&key))
            };
            let (version, commits) = stored(fleet);
            let before = fleet.faults.store.borrow().sent(actor, &key);
            fleet.faults.store.borrow_mut().arm_write(actor, Arm::Hold);
            // A reconciler ticks once in `TICK_ROUNDS` rounds.
            let mut tick = |fleet: &mut Fleet<'_>| {
                let rows = fleet.recon.outcomes.len();
                for _ in 0..TICK_ROUNDS {
                    fleet.episodes(live, slots)?;
                    fleet.turn(live);
                }
                let rows = fleet.recon.outcomes[rows..].iter();
                let rows = rows.filter(|row| row.step.shard() == shard);
                let sent = fleet.faults.store.borrow().sent(actor, &key);
                let waiting = fleet.store.0.borrow().deferred(&key).count();
                let rows = rows.map(|row| (row.step, row.verdict)).collect();
                Ok::<Tick, Stopped>((rows, sent.since(before).writes, waiting))
            };
            let mut first = tick(fleet)?;
            if first.1 == 0 {
                first = tick(fleet)?;
            }
            let mut ticks = vec![first];
            assert_eq!(ticks[0].1, 1, "one write of the record while it is parked");
            let held: Vec<(Key, Write)> = fleet.store.0.borrow().parked().iter().cloned().collect();
            let [(of, Write::Exact { expect, value })] = &held[..] else {
                panic!("the parked write: {held:?}");
            };
            let named = ShardRecord::decode(value).expect("a shard record").standby;
            assert_eq!((*of, Some(*expect), named), (key, version, Some(host)));
            assert_eq!(fleet.record_now(AT).standby, Some(lost), "no commit");
            if retried {
                ticks.push(tick(fleet)?);
            }
            let released = fleet.store.release();
            ticks.push(tick(fleet)?);
            assert_eq!(fleet.record_now(AT).standby, Some(host));
            seen = Some((ticks, released, stored(fleet).1 - commits, steps));
            fleet.run_hosts(live, slots)
        });
        let report = ran.expect("a run inside the limits");
        assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
        seen.expect("the ticks")
    };
    let (ticks, released, committed, [designate, end]) = parked(false);
    let waits = (vec![(designate, StepVerdict::Wait(Reason::Unknown))], 1, 1);
    let ends = |writes: u64| (vec![(end, StepVerdict::Advance)], writes, 0);
    assert_eq!(ticks, [waits.clone(), ends(2)]);
    assert!(
        matches!(released[..], [Outcome::Committed(_)]),
        "{released:?}"
    );
    assert_eq!(committed, 2, "the designation and the end's write-back");
    let (ticks, released, committed, _) = parked(true);
    let retries = (vec![(designate, StepVerdict::Advance)], 2, 1);
    assert_eq!(ticks, [waits, retries, ends(3)]);
    assert_eq!(released, [Outcome::NotCommitted(Refusal::Condition)]);
    assert_eq!(committed, 2, "the designation and the end's write-back");
}

#[test]
fn a_bump_released_behind_a_mark_with_no_write_back_is_taken_over_at_the_mark_s_next_role_read() {
    use crate::failover::records::{EventKind, Record};
    use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
    use crate::failover::zone_loop::evidence::InstanceState;
    use crate::failover::zone_loop::plan::Step;
    const AT: usize = 3;
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let returns = Episode {
        trigger: Trigger::When(hosts::booted),
        scope: vec![3],
        action: Action::Crash,
        heal: Some(2),
    };
    let bump = Episode {
        action: Action::RestartArm(Arm::Hold),
        heal: None,
        ..returns.clone()
    };
    let lost = Episode {
        trigger: Trigger::When(|fleet| !fleet.store.0.borrow().parked().is_empty()),
        heal: None,
        ..returns.clone()
    };
    fleet.faults = Faults::new(vec![returns, bump, lost], fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let mut seen = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        while fleet.store.0.borrow().parked().is_empty() {
            fleet.episodes(live, slots)?;
            match fleet.next_return()? {
                Some(due) => fleet.restart_returned(live, slots, due)?,
                None => fleet.turn(live),
            }
        }
        fleet.episodes(live, slots)?;
        let placed = fleet.cells[AT].placement;
        let before = fleet.record_now(AT);
        let parked = match fleet.store.0.borrow().parked().front() {
            Some((Key::Shard(of), Write::Exact { value, .. })) if *of == placed.shard => {
                ShardRecord::decode(value).expect("a shard record")
            }
            parked => panic!("the parked bump: {parked:?}"),
        };
        assert_eq!(parked.attempts, before.attempts + 1);
        let instance = fleet.topology.members[3].instance;
        fleet.list_instance(3, InstanceState::Terminated);
        let zone = fleet.zone_of(AT);
        for row in &mut fleet.double(zone).expect("the zone double").volumes {
            row.attachments.retain(|id| id != instance.as_str());
        }
        let (store, effects) = (fleet.store.clone(), fleet.reconcilers[0].effects.clone());
        let volume = Key::Volume(placed.volume);
        let marks: Box<dyn FnOnce()> = Box::new({
            let store = store.clone();
            move || {
                store.0.borrow_mut().delay_parked();
                store.schedule(Arm::Reorder);
            }
        });
        let settles: Box<dyn FnOnce()> = Box::new({
            let effects = effects.clone();
            move || effects.borrow_mut().before = Some((volume, marks))
        });
        let ends: Box<dyn FnOnce()> = Box::new({
            let effects = effects.clone();
            move || {
                store.schedule(Arm::Pass);
                store.schedule(Arm::Timeout { commit: false });
                effects.borrow_mut().before = Some((volume, settles));
            }
        });
        effects.borrow_mut().before = Some((volume, ends));
        let ended = fleet.run_hosts(live, slots);
        let own = |step: &Step| match *step {
            Step::End { shard, host, .. }
            | Step::Detach { shard, host }
            | Step::ReleaseAttach { shard, host } => (shard, host) == (placed.shard, before.owner),
            _ => false,
        };
        let steps = fleet.recon.outcomes.iter().filter(|row| own(&row.step));
        let steps: Vec<(Step, StepVerdict)> = steps.map(|row| (row.step, row.verdict)).collect();
        let held = fleet.volume_now(AT);
        let marks = held.events.iter().filter(|event| {
            (event.host, event.kind, event.instance) == (before.owner, EventKind::Detach, None)
        });
        seen = Some((before, steps, marks.count()));
        ended
    });
    let report = ran.expect("a run inside the limits");
    let (before, steps, marks) = seen.expect("the run's steps");
    let (shard, host) = (before.shard, before.owner);
    let unknown = StepVerdict::Wait(Reason::Unknown);
    let release = Step::ReleaseAttach { shard, host };
    assert_eq!(
        steps[0],
        (
            Step::End {
                shard,
                host,
                fenced: true
            },
            unknown
        )
    );
    assert!(
        steps[1..].iter().all(|(step, _)| *step == release),
        "{steps:?}"
    );
    assert!(steps.contains(&(release, unknown)), "{steps:?}");
    assert_eq!(marks, 1);
    let (_, versions) = &report.evidence.histories[AT];
    let mut tenures: Vec<(u64, u32)> = (versions.iter())
        .map(|version| (version.owner.get(), version.attempts))
        .filter(|&(_, attempts)| attempts >= before.attempts)
        .collect();
    tenures.dedup();
    let next = |more: u32| before.attempts + more;
    assert_eq!(tenures, [(H3, next(0)), (H3, next(1)), (H0, next(2))]);
    assert_eq!(report.hosts.stale_refusals, []);
    assert_eq!(taken(&report), [(shard.get(), H0)]);
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(*verdict, Verdict::Pass, "{name}: {}", report.summary());
    }
}

/// An unnamed host's period that ends its process ends the wait the process published, so the agent's turn
/// behind it takes no start. On the settle fleet host 3 published its wait as s0's standby and is then
/// unenrolled from s0's volume record. Its first view period loses its enrollment write and ends `Stopped`:
/// the wait stands, and the agent's turn publishes its `Standby` status under the period's child. The store
/// then commits a version of s0's record that names host 3 owner, and the next period reads the restart role
/// and ends `Rerun(RoleChanged)`. That exit ends the wait with the process: the agent's turn behind it builds
/// no `Standby` status of the volume, and the supervision log gains no entry. The supervisor reads the child's
/// end where the host next runs the process, and not at a start taken to publish a wait that ended.
#[test]
fn an_unnamed_host_s_period_that_ends_its_process_ends_its_wait_and_the_agent_s_turn_takes_no_start()
 {
    use crate::failover::report::Phase;
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let (at, member) = (0, 3);
    let host = fleet.topology.members[member].host;
    let read = fleet.record_now(at);
    let volume = fleet.cells[at].placement.volume;
    fleet.publish_wait(at, member, crate::failover::retire::Target::of(&read));
    let waits = |fleet: &Fleet<'_>| fleet.cells[at].waiting.is_some_and(|(of, ..)| of == member);
    assert!(waits(&fleet), "host 3 published its wait");
    let published = |fleet: &mut Fleet<'_>| {
        let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let now = fleet.detector_now();
        let statuses = fleet.statuses(&live, member, now);
        let standby = (statuses.iter())
            .filter(|status| status.volume == volume && status.phase == Phase::Standby);
        standby.count()
    };
    let lost = Arm::Timeout { commit: false };
    fleet.faults.store.borrow_mut().arm_write(3, lost);
    fleet.unnamed_waits();
    assert_eq!(fleet.volume_now(at).enrolled(host), None);
    assert!(
        waits(&fleet),
        "a period that ended `Stopped` keeps the wait"
    );
    let started = supervised_on(&fleet, at, member);
    assert_eq!(published(&mut fleet), 1);
    assert_eq!(supervised_on(&fleet, at, member), started);
    let named = ShardRecord {
        owner: host,
        standby: None,
        attempts: read.attempts + 1,
        ..read
    };
    commit_shard(&fleet, &named);
    fleet.unnamed_waits();
    assert_eq!(
        fleet.cells[at].waiting, None,
        "the period's exit ended the wait"
    );
    assert_eq!(published(&mut fleet), 0);
    assert_eq!(
        supervised_on(&fleet, at, member),
        started,
        "the agent's turn takes no start for a wait that ended"
    );
}

/// A duplicated enrollment write commits and is acknowledged, and its second delivery is held in the store. The
/// enrollment reads the shard record after its acknowledged write, and that request applies the held delivery, which
/// expects the version the first one replaced and commits nothing. The period ends with no write of the volume
/// record left in the store and the host enrolled under the pair the period persisted. The cell holds no readable
/// local record of the host when the period starts, so the record it holds afterwards is the one the period kept.
#[test]
fn an_unnamed_period_whose_enrollment_write_is_duplicated_keeps_the_record_it_persisted() {
    use crate::failover::restart::{Local, tests::Stored};
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    fleet.cells[0].standby_local = Stored(Err(Local::Absent));
    let key = Key::Volume(fleet.volume_now(0).volume);
    let (commits, applied) = {
        let store = fleet.store.0.borrow();
        (store.commit_count(&key), store.drained.len())
    };
    fleet.faults.store.borrow_mut().arm_write(3, Arm::Duplicate);
    fleet.unnamed_waits();
    let queued = fleet.faults.store.borrow().queued(3);
    assert_eq!(queued, 0, "the period's enrollment write took the arm");
    let host = fleet.topology.members[3].host;
    let enrolled = fleet.volume_now(0).enrolled(host);
    let (pair, local) = fleet.cells[0].local_of(3).expect("the kept record");
    assert_eq!(enrolled, Some(pair));
    assert_eq!(local.0.map(|record| record.pair()), Ok(pair));
    let store = fleet.store.0.borrow();
    let refused = Outcome::NotCommitted(crate::storage::store::Refusal::Condition);
    assert_eq!(store.drained[applied..], [refused], "the second delivery");
    assert_eq!(store.deferred(&key).count(), 0);
    assert_eq!(store.commit_count(&key), commits + 1);
}

/// A seeded fleet of `config` with every episode healed, no loop to age and every zone booted.
fn settle_ready(config: &Config) -> Fleet<'_> {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults.episodes.clear();
    fleet.faults.fired.clear();
    fleet.recon.booted = (1..=config.shape.zones).collect();
    assert!(fleet.reconcilers.is_empty() && fleet.booted_all());
    fleet
}

/// The settle phase of the drawn cycles starts only once their returns are over: on a fleet with every episode
/// healed, no loop to age and every zone booted, a queued return, a refused return waiting for its rerun, a running
/// return and a return whose bring-up rises each keep the phase's start guard (`Fleet::settle_starts`, which
/// `settle_phase` reads) closed, a rise of a restart that is no return leaves it open, and the same fleet opens it
/// once all four are clear. In a repair scenario other than the cycles the returns do not gate the phase.
#[test]
fn the_settle_gate_waits_for_every_queued_refused_and_running_return() {
    let ready = settle_ready;
    let starts = |fleet: &mut Fleet| fleet.settle_starts();
    let config = Config::large(1);
    assert_eq!(config.scenario, Scenario::Cycles);
    let mut fleet = ready(&config);
    assert!(starts(&mut fleet), "no return");
    let member = fleet.cells[0].holder;
    fleet.returns.push((0, member));
    assert!(!starts(&mut fleet), "a queued return");
    fleet.returns.clear();
    fleet.returning.insert((0, member));
    assert!(
        !starts(&mut fleet),
        "a refused return waiting for its rerun"
    );
    fleet.returning.clear();
    fleet.restarting_return = true;
    assert!(!starts(&mut fleet), "a running return");
    fleet.restarting_return = false;
    let rise = |returned| owners::Rise {
        at: 0,
        tenure: Tenure { g: 1, a: 4 },
        member,
        since: 0,
        opened: false,
        booted_at: None,
        active_at: None,
        then: owners::Then::Restart {
            member,
            lost_at: 0,
            after_loss: true,
            lineage: false,
            from: 1,
            returned,
        },
    };
    fleet.rises.push(rise(true));
    assert!(!starts(&mut fleet), "a return whose bring-up rises");
    fleet.rises[0] = rise(false);
    assert!(starts(&mut fleet), "a rise of no return");
    fleet.rises.clear();
    assert!(starts(&mut fleet), "every return over");
    let config = Config::zone_loss(1);
    assert!(config.scenario.repairs());
    let mut zone = ready(&config);
    zone.returns.push((0, zone.cells[0].holder));
    zone.restarting_return = true;
    assert!(
        starts(&mut zone),
        "a repair scenario's returns gate no phase"
    );
}

/// A drawn-cycles boundary samples the fleet at rest (`Fleet::rested`), and a takeover witness the host loop has yet
/// to hand a standby's period keeps it from rest: on a fleet with every episode healed, a witness delivered to cell
/// 0's standby and the same witness held for the stalled period each hold the boundary, and the fleet rests again
/// once the witness leaves the inbox.
#[test]
fn a_takeover_witness_the_host_loop_still_holds_keeps_the_cycle_boundary_unsampled() {
    let config = Config::large(1);
    let mut fleet = settle_ready(&config);
    assert!(fleet.rested(), "a healed fleet");
    let before = fleet.record_now(0);
    let witness = crate::failover::detect::host::Revalidated {
        shard: before.shard,
        target: crate::failover::retire::Target::of(&before),
        until_us: u64::MAX,
    };
    let member = fleet.cells[0].placement.standby;
    fleet.deliver(member, before.active, witness, 0);
    assert!(!fleet.rested(), "a queued witness");
    let entry = fleet.nominated.pop_front().expect("the queued witness");
    fleet.held_witness = Some((entry, 0));
    assert!(!fleet.rested(), "a held witness");
    fleet.held_witness = None;
    assert!(fleet.rested(), "an empty inbox");
}

/// A fresh activation the host loop has yet to run keeps the fleet from rest, since it reads and writes its shard's
/// records when it runs: on a started fleet with every episode healed, cell 0's activation marked refused for the
/// first time, whose retry the loop still owes, holds the boundary, and so does a first activation that is due once
/// a flip made another volume the record's active one. The fleet rests with the marker cleared and no flip made.
#[test]
fn a_fresh_activation_the_host_loop_has_yet_to_run_keeps_the_cycle_boundary_unsampled() {
    let config = Config::large(1);
    let mut fleet = settle_ready(&config);
    fleet.start_hosts();
    assert!(fleet.rested(), "a healed fleet");
    let record = fleet.record_now(0);
    let owner = fleet.cells[0].holder;
    fleet.cells[0].fresh_unread = Some((fleet.round, record.active, owner));
    assert!(fleet.fresh_first() && fleet.fresh_due().is_none());
    assert!(
        !fleet.rested(),
        "a refused activation that waits for its retry"
    );
    fleet.cells[0].fresh_unread = None;
    assert!(fleet.rested(), "no activation marked");
    let spare = Some((fleet.cells[1].placement.volume, record.owner));
    let flipped = crate::failover::flip::flipped(&ShardRecord { spare, ..record });
    let flipped = flipped.expect("a flip to the spare");
    let key = Key::Shard(record.shard);
    let expect = (fleet.store.0.borrow().current(&key)).map(|item| item.version);
    let write = Write::Exact {
        expect: expect.expect("the seeded record"),
        value: flipped.encode(),
    };
    let written = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    assert_eq!(fleet.fresh_due(), Some(0), "the flip makes cell 0 due");
    assert!(!fleet.fresh_first());
    assert!(!fleet.rested(), "a first activation that is due");
}

/// A lost volume keeps the fleet from rest from its operator's release to its flip, since the flip writes that
/// shard's record when it runs. The correlated loss loses s3's volume beside an impaired one, and its release is
/// held back here until the host loop has run the loss to a quiet fleet under the latched hold. There the fleet
/// reads rested: the hold stands until the operator's release, and a drawn-cycles boundary waits for that episode
/// itself (`Fleet::boundary`). Once the release fired the fleet reads not rested in every round up to the one in
/// which the zone loop flips s3. Behind the flip the rest is the replacement's activation to hold: with the
/// replacement's owner paused, so that no activation is due, the fleet reads rested, and it reads rested again once
/// the owner's activation serves the replacement and the run has settled.
#[test]
fn a_lost_volume_keeps_the_fleet_from_rest_from_its_release_to_its_flip() {
    use super::volumes::Device;
    let config = Config::correlated(1);
    let (fleet, draws) = hosted_unstarted(&config);
    let _guards = super::guards(&config);
    let at = hosts::FAULTED;
    let mut reads = Vec::new();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        let mut script = fleet.faults.episodes.iter();
        let release = script.position(|episode| episode.action == Action::Release(at));
        let release = release.expect("the script's release of s3's hold");
        let lost = fleet.cells[at].placement.volume;
        // The cell's device, whether its release fired and whether its record still names the lost volume active.
        let state = |fleet: &Fleet<'_>| {
            let fired = fleet.faults.fired[release].is_some();
            let unflipped = fleet.record_now(at).active == lost;
            (fleet.cells[at].device, fired, unflipped)
        };
        assert!(fleet.rested(), "a booted fleet");
        // Marked fired, the release stays unfired while the host loop runs the loss to its settle.
        fleet.faults.fired[release] = Some((0, true));
        fleet.run_hosts(live, slots)?;
        fleet.faults.fired[release] = None;
        assert!(fleet.volumes.held_since.is_some(), "the hold latched");
        assert_eq!(state(fleet), (Device::Lost, false, true));
        reads.push(fleet.rested());
        assert_eq!(
            reads,
            [true],
            "a lost volume whose release is still to fire"
        );
        fleet.episodes(live, slots)?;
        assert_eq!(
            fleet.volumes.cleared,
            [fleet.cells[at].placement.shard.get()]
        );
        assert_eq!(state(fleet), (Device::Lost, true, true));
        reads.push(fleet.rested());
        assert_eq!(reads, [true, false], "a lost volume behind its release");
        // The zone loop replaces the volume on its own turns and flips s3.
        for _ in 0..hosts::HORIZON_ROUNDS {
            fleet.turn(live);
            if fleet.record_now(at).active != lost {
                break;
            }
            assert!(!fleet.rested(), "a lost volume ahead of its flip");
        }
        assert_eq!(state(fleet), (Device::Lost, true, false));
        assert_eq!(fleet.fresh_due(), Some(at), "the flip makes s3 due");
        let owner = fleet.member_of(fleet.record_now(at).owner);
        let owner = owner.expect("the replacement's owner");
        // A paused host's processes run nothing, so its activation is not due and no other condition holds the fleet.
        fleet.hosts[owner].up = hosts::Up::Paused;
        assert_eq!(fleet.fresh_due(), None, "a paused owner's activation");
        reads.push(fleet.rested());
        assert_eq!(reads, [true, false, true], "a flipped record");
        fleet.hosts[owner].up = hosts::Up::Running;
        fleet.run_hosts(live, slots)?;
        assert!(live[at].is_some(), "the replacement's tenure serves");
        assert_eq!(fleet.cells[at].device, Device::Up);
        assert_eq!(
            fleet.record_now(at).active,
            fleet.cells[at].placement.volume
        );
        reads.push(fleet.rested());
        assert_eq!(reads, [true, false, true, true], "a served replacement");
        // The run ends here: its report would judge a release the test held back.
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert_eq!(reads.len(), 4, "{:?}", ran.err());
}

/// A drawn-cycles boundary samples no tenure that named its exit and waits for its teardown (`Fleet::ending`). On the
/// `large` fleet at its first boundary round, cell 0's tenure names `Rerun(Withdrawn)` with one GET to its shard in
/// flight, so the turn that would tear it down waits for the GET: the host loop's queues are empty, and the boundary
/// stays unsampled. The turns that settle the GET tear the tenure down and queue its process's next incarnation,
/// which holds the boundary as a queued rerun does. Once that incarnation has served, the boundary is sampled.
#[test]
fn a_tenure_that_waits_for_its_teardown_keeps_the_cycle_boundary_unsampled() {
    use super::cycles::FIRST_ROUND;
    let config = Config::large(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let mut sampled = Vec::new();
    let _ = fleet.play_script_with(draws, |fleet, live, slots| {
        while fleet.round - fleet.host_start + 1 < FIRST_ROUND {
            fleet.turn(live);
        }
        let serving = live[0].as_mut().expect("cell 0's boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        fleet.send(live, 0, 2, Purpose::Neighbour);
        assert_eq!(fleet.flights.len(), 1, "the GET is in flight");
        assert!(fleet.rested(), "the host loop's queues are empty");
        assert!(fleet.ending(live), "the tenure waits for its teardown");
        fleet.boundary(live)?;
        sampled.push(fleet.cycles.sampled);
        assert_eq!(sampled, [0], "a tenure that waits for its teardown");
        // The GET settles, and the turn after it tears the tenure down and queues the rerun.
        for _ in 0..hosts::TAIL_ROUNDS {
            if live[0].is_none() {
                break;
            }
            fleet.turn(live);
        }
        assert!(live[0].is_none(), "the turn tore the tenure down");
        assert!(fleet.flights.is_empty() && !fleet.ending(live));
        assert!(!fleet.rested(), "the queued rerun");
        fleet.boundary(live)?;
        sampled.push(fleet.cycles.sampled);
        assert_eq!(sampled, [0, 0], "a queued rerun");
        // The rerun takes its turn and its bring-up rises, as the host loop runs them.
        let (member, tenure, ended) = fleet.reruns.remove(&0).expect("the queued rerun");
        fleet.rerun(live, slots, (0, member, tenure, ended))?;
        for _ in 0..WAIT_ROUNDS {
            fleet.step_rises(live)?;
            if fleet.rises.is_empty() {
                break;
            }
            fleet.turn(live);
        }
        assert!(live[0].is_some(), "the next incarnation serves");
        assert!(fleet.rested() && !fleet.ending(live));
        fleet.boundary(live)?;
        sampled.push(fleet.cycles.sampled);
        // The run ends here: its report would judge boundaries the test sampled out of turn.
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert_eq!(sampled, [0, 0, 1]);
}

/// A drawn-cycles boundary samples the fleet at rest (`Fleet::rested`), and a crashed reconciler that is due its
/// restart keeps it from rest: the next round's episode waits for the boundary, and a drawn crash drops a loop only
/// on a running reconciler. On the `large` fleet with its hosts started, a crash of reconciler 0 holds the boundary
/// until the reconciler round that starts its next incarnation, on the first tick `RESTART_ROUNDS` or more after the
/// crash.
#[test]
fn a_crashed_reconciler_due_its_restart_keeps_the_cycle_boundary_unsampled() {
    use super::reconcile::{RESTART_ROUNDS, TICK_ROUNDS};
    let config = Config::large(1);
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    assert!(fleet.rested(), "every reconciler running");
    fleet.crash_reconciler(0);
    assert_eq!(fleet.cycles.reconciler_crashes, 1);
    assert!(!fleet.rested(), "a reconciler due its restart");
    // A reconciler round runs on a tick round: the first from the restart's round starts the next incarnation.
    fleet.round = (fleet.round + RESTART_ROUNDS).next_multiple_of(TICK_ROUNDS);
    fleet.reconcile_round();
    assert_eq!(fleet.recon.restarts, 1);
    assert!(fleet.rested(), "the next incarnation");
}

/// A drawn span's background workload waits for the boundary before the span's round, as the round's episode does:
/// with the hosts started and span 0's work round reached, the workload runs nothing while boundary 0 is unsampled,
/// and runs span 0 once the boundary is sampled.
#[test]
fn a_spans_background_work_waits_for_the_boundary_before_its_round() {
    use super::cycles::{FIRST_ROUND, WORK_ROUND};
    let config = Config::large(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let mut spans = Vec::new();
    let _ = fleet.play_script_with(draws, |fleet, live, _| {
        assert_eq!(fleet.cycles.sampled, 0);
        fleet.round = fleet.host_start + FIRST_ROUND + WORK_ROUND;
        fleet.background(live);
        spans.push(fleet.cycles.work.spans);
        fleet.cycles.sampled = 1;
        fleet.background(live);
        spans.push(fleet.cycles.work.spans);
        // The run ends here: its report would judge a workload the test ran out of turn.
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert_eq!(spans, [0, 1], "span 0's work before and after boundary 0");
}

/// A crash set after its span's work round keeps its distance from the workload when the boundary before the span is
/// sampled late: with boundary 0 sampled 200 rounds after span 0's round, an episode set for `OFFSETS[1]` waits for
/// span 0's workload and fires `OFFSETS[1] - WORK_ROUND` rounds after it, and an episode set for the span's first
/// round fires at the sample.
#[test]
fn a_crash_set_after_the_work_round_waits_for_a_late_spans_workload() {
    use super::cycles::{FIRST_ROUND, OFFSETS, WORK_ROUND};
    let config = Config::large(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let mut fires = Vec::new();
    let _ = fleet.play_script_with(draws, |fleet, live, _| {
        let crash = FIRST_ROUND + OFFSETS[1];
        fleet.round = fleet.host_start + FIRST_ROUND + 200;
        fires.push(fleet.bounded(FIRST_ROUND) || fleet.bounded(crash));
        fleet.cycles.sampled = 1;
        fires.push(fleet.bounded(FIRST_ROUND));
        fires.push(fleet.bounded(crash));
        fleet.background(live);
        assert_eq!(fleet.cycles.work.spans, 1, "span 0's workload");
        fleet.round += OFFSETS[1] - WORK_ROUND - 1;
        fires.push(fleet.bounded(crash));
        fleet.round += 1;
        fires.push(fleet.bounded(crash));
        // The run ends here: its report would judge a workload the test ran out of turn.
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert_eq!(fires, [false, true, false, false, true]);
}

/// A boundary waits for every episode of the drawn rounds before it, a volume loss's release on its own clock
/// included: on the first of roots 1 to 8 that draws a volume loss, with the loss's round fired but for the release
/// and the next boundary's round reached, the boundary is not sampled, and it is sampled once the release fired.
#[test]
fn a_boundary_waits_for_the_release_of_the_volume_loss_before_it() {
    use super::cycles::{FIRST_ROUND, Kind, SPAN_ROUNDS};
    let episodes_before = |root: u64| {
        let config = Config::large(root);
        let mut draws = Draws::record(config.root);
        let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
        let kinds = &fleet.cycles.kinds;
        let span = kinds
            .iter()
            .position(|(kind, _)| *kind == Kind::VolumeLoss)?;
        let before: usize = kinds[..span].iter().map(|(kind, _)| kind.episodes()).sum();
        Some((root, span, before))
    };
    let drawn = (1..=8).find_map(episodes_before);
    let (root, span, before) = drawn.expect("a root that draws a volume loss");
    let config = Config::large(root);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let mut sampled = Vec::new();
    let _ = fleet.play_script_with(draws, |fleet, live, _| {
        // The impairment and the loss are the round's first two episodes and the release its third.
        let release = before + 2;
        for fired in &mut fleet.faults.fired[..release] {
            *fired = Some((0, true));
        }
        fleet.cycles.sampled = span as u32 + 1;
        fleet.round = fleet.host_start + FIRST_ROUND + (span as u64 + 1) * SPAN_ROUNDS;
        assert!(fleet.rested(), "a fleet at rest");
        fleet.boundary(live)?;
        sampled.push(fleet.cycles.sampled);
        fleet.faults.fired[release] = Some((0, true));
        fleet.boundary(live)?;
        sampled.push(fleet.cycles.sampled);
        // The run ends here: its report would judge boundaries the test sampled out of turn.
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert_eq!(sampled, [span as u32 + 1, span as u32 + 2]);
}

/// A boundary waits for the heal of every fired episode that has one, and its record states what the fault script
/// held at the sample: the episodes fired and whether each of them that has a heal had healed. On root 1 of the
/// `large` layout with boundary 0's round reached, an episode fired with its heal pending keeps the boundary
/// unsampled. Once it healed the boundary is sampled, beside a fired episode that has no heal, whose flag stays
/// unset, and records two episodes fired and healed. `Fleet::last_boundary` samples with no wait, so a sample taken
/// with the heal pending again records the script as not healed.
#[test]
fn a_boundary_waits_for_a_fired_episodes_heal_and_records_whether_the_script_had_healed() {
    use super::cycles::FIRST_ROUND;
    let config = Config::large(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let (mut sampled, mut records) = (Vec::new(), Vec::new());
    let _ = fleet.play_script_with(draws, |fleet, live, _| {
        let with_heal = |heals: bool| {
            let mut episodes = fleet.faults.episodes.iter();
            episodes.position(|episode| episode.heal.is_some() == heals)
        };
        let healing = with_heal(true).expect("a drawn episode with a heal");
        let lasting = with_heal(false).expect("a drawn episode with no heal");
        fleet.round = fleet.host_start + FIRST_ROUND;
        assert!(fleet.rested(), "a fleet at rest");
        fleet.faults.fired[healing] = Some((0, false));
        fleet.boundary(live)?;
        sampled.push(fleet.cycles.sampled);
        fleet.faults.fired[healing] = Some((0, true));
        fleet.faults.fired[lasting] = Some((0, false));
        assert!(fleet.rested(), "a fired episode with no heal");
        fleet.boundary(live)?;
        sampled.push(fleet.cycles.sampled);
        fleet.faults.fired[healing] = Some((0, false));
        fleet.last_boundary(live);
        records.clone_from(&fleet.cycles.fired_at);
        // The run ends here: its report would judge boundaries the test sampled out of turn.
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert_eq!(sampled, [0, 1], "boundary 0 before and after the heal");
    assert_eq!(records, [(2, true), (2, false)]);
}

/// The background-workload witness needs, in every drawn span, an INVALIDATE held on each tenure the span admits: a
/// workload that ran each span at its round, admitted one tenure a span and held one INVALIDATE over the whole run,
/// in span 0, reads unworked. The spans' holds sum to the run's held count: a hold in every span beside a run count
/// of one reads unworked, and the same spans with the run count of their sum read worked. A span's workload runs at
/// the later of its work round and its boundary's round: a workload 200 rounds after its work round reads unworked
/// beside a boundary sampled before the span's round and worked beside a boundary sampled in the workload's round.
/// Every drawn span has its own row of holds: fifteen rows that each held on their tenure and sum to the run's count
/// read unworked. A span's workload runs inside its span: beside a boundary sampled in its round, a workload at its
/// span's last round reads worked and one at the next span's first round reads unworked.
#[test]
fn a_workload_whose_spans_did_no_work_fails_the_background_witness() {
    use super::cycles::{FIRST_ROUND, ROUNDS, SPAN_ROUNDS, WORK_ROUND, Work, worked};
    let start = 10;
    let first = |span: u64| start + FIRST_ROUND + span * SPAN_ROUNDS;
    let mut work = Work {
        spans: ROUNDS as u32,
        gets: 1,
        fills: 1,
        held: 1,
        ran: (0..ROUNDS as u64)
            .map(|span| (first(span) + WORK_ROUND, start))
            .collect(),
        bounded: (0..ROUNDS as u64).map(|span| first(span) - 1).collect(),
        by_span: vec![[1, 0]; ROUNDS],
        ..Work::default()
    };
    work.by_span[0] = [1, 1];
    assert!(!worked(&work), "{work:?}");
    work.by_span = vec![[1, 1]; ROUNDS];
    assert!(!worked(&work), "{work:?}");
    work.held = ROUNDS as u32;
    assert!(worked(&work), "{work:?}");
    work.ran[1].0 += 200;
    assert!(!worked(&work), "{work:?}");
    work.bounded[1] = work.ran[1].0;
    assert!(worked(&work), "{work:?}");
    let last = work.by_span.pop().expect("the last span's row");
    work.held -= last[1];
    assert!(!worked(&work), "{work:?}");
    work.by_span.push(last);
    work.held += last[1];
    let end = first(1) + SPAN_ROUNDS;
    (work.ran[1].0, work.bounded[1]) = (end - 1, end - 1);
    assert!(worked(&work), "{work:?}");
    (work.ran[1].0, work.bounded[1]) = (end, end);
    assert!(!worked(&work), "{work:?}");
}

#[test]
fn an_interrupted_background_get_records_its_first_surfaced_bytes_as_a_cut_read() {
    use super::super::{Answer, Event, Surfaced};
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let (at, n) = (0, 1);
    let tenure = Tenure { g: 3, a: 10 };
    let flight = |bytes: Vec<u8>| Flight {
        at,
        purpose: Purpose::Background,
        taken: false,
        excused: false,
        pages: Vec::new(),
        loss: None,
        get: super::super::record_of(n, tenure, bytes),
    };
    let quiet = flight(Vec::new());
    let events = fleet.cells[at].world.events.len();
    let served = fleet.cycles.work.served;
    fleet.interrupt(quiet);
    assert_eq!(fleet.cycles.work.interrupted, 1);
    assert_eq!(fleet.cells[at].world.events.len(), events);
    let mut cut = flight(vec![7, 8]);
    let earlier = Tenure { g: 3, a: 8 };
    (cut.get).take(&mut fleet.cells[at].world.events, Some(earlier));
    let kept = Surfaced {
        high_water: Some(earlier),
        place: events,
    };
    assert_eq!(cut.get.surfaced, Some(kept));
    (cut.get).take(&mut fleet.cells[at].world.events, Some(tenure));
    assert_eq!(
        cut.get.surfaced,
        Some(kept),
        "the first admission's reading"
    );
    let mut second = flight(vec![7]);
    (second.get).take(&mut fleet.cells[at].world.events, Some(tenure));
    let reserved = Surfaced {
        high_water: Some(tenure),
        place: events + 1,
    };
    assert_eq!(second.get.surfaced, Some(reserved));
    let rows = &fleet.cells[at].world.events[events..];
    assert!(
        matches!(rows, [Event::Surfaced, Event::Surfaced]),
        "each flight reserved one row at its first admitted frame"
    );
    fleet.interrupt(second);
    fleet.interrupt(cut);
    assert_eq!(fleet.cycles.work.interrupted, 3);
    assert_eq!(
        fleet.cycles.work.served, served,
        "an interrupted GET earns no hit"
    );
    let [
        Event::Read {
            n: read,
            tenure: of,
            high_water,
            answer: Answer::Cut(label, bytes),
        },
        Event::Read {
            high_water: later,
            answer: Answer::Cut(_, rest),
            ..
        },
    ] = &fleet.cells[at].world.events[events..]
    else {
        panic!("each interrupted GET's read cut short stands in the row its flight reserved");
    };
    assert_eq!((*read, *of, *high_water), (n, tenure, Some(earlier)));
    assert!(*label == super::super::first(n), "the object's first label");
    assert_eq!(bytes, &[7, 8]);
    assert_eq!(*later, Some(tenure));
    assert_eq!(rest, &[7]);
}

#[test]
fn an_interrupted_get_behind_its_whole_object_stamps_its_tenure_s_admission() {
    use super::super::{content, first};
    use super::oracles::{Admission, Admitted};
    let config = Config::zone_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let (at, n) = (0, 1);
    let tenure = Tenure { g: 3, a: 10 };
    let shard = fleet.cells[at].placement.shard;
    let whole = content(n, first(n));
    let flight = |bytes: Vec<u8>| Flight {
        at,
        purpose: Purpose::Background,
        taken: false,
        excused: false,
        pages: vec![1],
        loss: None,
        get: super::super::record_of(n, tenure, bytes),
    };
    let other = content(n, crate::oracle::Label(101));
    assert!(other.len() == whole.len() && other != whole);
    let arms = [
        (whole[..whole.len() - 1].to_vec(), 0),
        (other, 0),
        (whole.clone(), 1),
    ];
    for (bytes, stamps) in arms {
        let mut cut = flight(bytes);
        (cut.get).take(&mut fleet.cells[at].world.events, Some(tenure));
        fleet.interrupt(cut);
        assert_eq!(fleet.admissions.len(), stamps);
    }
    let hit = Admission {
        shard,
        tenure,
        admitted: Admitted::Hit,
        pages: vec![1],
    };
    assert_eq!(fleet.admissions, [hit]);
    let fence = degraded::fence_of(tenure);
    let judged = |versions: Vec<u64>| {
        oracles::fenced_before_admission(&[(shard, vec![versions])], &fleet.admissions)
    };
    assert_eq!(judged(vec![fence]), Verdict::Pass);
    let named = format!("shard {} tenure {tenure:?} Hit", shard.get());
    let late = Verdict::Fail(oracles::FENCE_ORDER, named);
    assert_eq!(judged(vec![0, fence]), late);
}

fn settled_fleet(
    config: &Config,
    case: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
) -> Result<Report, Stopped> {
    let (mut fleet, draws) = hosted_unstarted(config);
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        fleet.drain(live)?;
        case(fleet, live, slots)
    })
}

fn withdrawn_behind_its_data(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'_>,
    (at, n): (usize, u8),
) -> Result<(Tenure, Vec<usize>), Stopped> {
    use crate::failover::serving::{Cause, Event as Authority};
    let pages = fleet.page_counts(at);
    fleet.send(live, at, n, Purpose::Neighbour);
    let surfaced = |fleet: &Fleet<'_>| -> Vec<Vec<u8>> {
        let gets = fleet.flights.iter().filter(|flight| flight.at == at);
        gets.map(|flight| flight.get.bytes.clone()).collect()
    };
    fleet.turn(live);
    fleet.turn(live);
    let sent = "premise: two turns behind the send the GET is in flight with no byte";
    assert_eq!(surfaced(fleet), [Vec::<u8>::new()], "{sent}");
    let serving = live[at].as_mut().expect("the boot tenure");
    let (tenure, now) = (serving.tenure, serving.turn * ROUND_US);
    (serving.owner).authority_event(Authority::Withdraw(Cause::RecordedHolder), now);
    fleet.turn(live);
    let ended = "premise: the turn behind the withdrawal brings the DATA, and the GET ends in it";
    assert!(surfaced(fleet).is_empty(), "{ended}");
    fleet.drain(live)?;
    Ok((tenure, pages))
}

fn flight_to(
    fleet: &Fleet<'_>,
    serving: &Serving<'_>,
    (at, n): (usize, u8),
    purpose: Purpose,
) -> Flight {
    let id = crate::net::requests::RequestId::from_wire(1);
    Flight {
        at,
        purpose,
        taken: false,
        excused: false,
        pages: fleet.page_counts(at),
        loss: None,
        get: GetRecord::new(id, (n, &[super::super::first(n)]), serving),
    }
}

fn land_by_hand(
    fleet: &mut Fleet<'_>,
    mut flight: Flight,
    (outcome, decided_by): (Fetched, crate::net::fetch::Decider),
) {
    let world = &mut fleet.cells[flight.at].world;
    let high_water = world.high_water();
    let ended = GetEnd {
        outcome,
        decided_by,
        sent: true,
    };
    flight.get.end(&mut world.events, high_water, ended);
    fleet.land(flight, ended);
}

/// A GET whose owner withdraws behind its one DATA fragment ends `Complete`.
/// The client completes the GET when it receives the fragment.
#[test]
fn a_get_whose_owner_withdraws_behind_its_data_completes_and_joins_the_history_as_a_hit() {
    use super::super::{Answer, Event, content, first};
    let (at, n) = (1, 6);
    let config = Config::lost_alone(10);
    let whole = content(n, first(n));
    let ran = settled_fleet(&config, |fleet, live, _| {
        let events = fleet.cells[at].world.events.len();
        let settled = fleet.neighbours.len();
        let (tenure, _) = withdrawn_behind_its_data(fleet, live, (at, n))?;
        let [
            Event::Surfaced,
            Event::Read {
                n: read,
                tenure: of,
                high_water,
                answer: Answer::Hit(label, bytes),
            },
        ] = &fleet.cells[at].world.events[events..]
        else {
            panic!("the GET added no single complete read behind the row of its admitted frame");
        };
        assert_eq!((*read, *of, *high_water), (n, tenure, Some(tenure)));
        assert!(*label == first(n), "the object's first label");
        assert_eq!(bytes, &whole, "the one fragment the client took");
        let gets = fleet.neighbours[settled..].iter();
        let gets: Vec<_> = gets.map(|get| (get.at, get.served)).collect();
        assert_eq!(gets, [(at, true)], "the GET settles served");
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let retained = &report.shards[at];
    assert_eq!(
        retained.judged,
        Judged::Passed,
        "the shard's history with the hit"
    );
}

#[test]
fn a_get_no_owner_answers_ends_at_its_client_s_wait_one_ladder_behind_its_admission() {
    use super::super::{Answer, Event};
    use crate::failover::serving::{Cause, Event as Authority};
    use crate::host::{Exit, Rerun};
    use crate::net::fetch::Decider;
    const LADDER_ROUNDS: u64 = 6_930;
    let (at, n) = (1, 6);
    let fetch = crate::net::owner_tests::client_config(0).fetch;
    assert_eq!(
        (fetch.retry_us, fetch.attempts, ROUND_US),
        (3_000, 30, 100),
        "`LADDER_ROUNDS`: 3,000 us x (1 + 2 + 4 + 28 x 8) = 693,000 us, which is 6,930 rounds of 100 us"
    );
    let waited = |fleet: &Fleet<'_>| {
        let events = fleet.cells.iter().flat_map(|cell| cell.world.events.iter());
        let waited = events.filter(|event| {
            matches!(
                event,
                Event::Read {
                    answer: Answer::Unanswered(Decider::Wait),
                    ..
                }
            )
        });
        waited.count()
    };
    let config = Config::lost_alone(10);
    let ran = settled_fleet(&config, |fleet, live, _| {
        assert_eq!(
            waited(fleet),
            0,
            "premise: an owner answered every GET of the boot"
        );
        let shard = fleet.cells[at].placement.shard.get();
        let serving = live[at].as_mut().expect("the boot tenure");
        let (tenure, now) = (serving.tenure, serving.turn * ROUND_US);
        (serving.owner).authority_event(Authority::Withdraw(Cause::Planned), now);
        assert_eq!(
            super::withdrawn(serving.owner.authority_report()),
            Some(Cause::Planned),
            "premise: the owner withdrew for a planned exit, which ends each of its sessions with no reply"
        );
        let before = serving.client.fetch_report();
        let events = fleet.cells[at].world.events.len();
        let work = |fleet: &Fleet<'_>| (fleet.cycles.work.served, fleet.cycles.work.interrupted);
        let (settled, counted) = (fleet.neighbours.len(), work(fleet));
        let sent = fleet.round;
        fleet.send(live, at, n, Purpose::Background);
        assert_eq!(
            fleet.flights.len(),
            1,
            "premise: the client admitted the GET under the session it holds"
        );
        fleet.drain(live)?;
        assert_eq!(
            fleet.round - sent,
            LADDER_ROUNDS + 1,
            "the client's wait ends the GET in its poll one ladder behind the admission, and the fleet collects the outcome in that poll's round"
        );
        let [
            Event::Read {
                n: read,
                tenure: of,
                answer: Answer::Unanswered(Decider::Wait),
                ..
            },
        ] = &fleet.cells[at].world.events[events..]
        else {
            panic!("the GET added no single read that its client's wait decided with no reply");
        };
        assert_eq!((*read, *of), (n, tenure));
        assert_eq!(
            waited(fleet),
            1,
            "the client's wait decided the one GET no owner answered, and no other GET of the run"
        );
        let serving = live[at].as_ref().expect("the tenure of the GET");
        let after = serving.client.fetch_report();
        assert_eq!(
            (
                after.get_retries - before.get_retries,
                after.outcomes.timed_out - before.outcomes.timed_out,
                after.outcomes.total() - before.outcomes.total(),
            ),
            (u64::from(fetch.attempts), 1, 1),
            "the client sent the GET again once for each attempt of its ladder, and its wait decided that GET alone"
        );
        assert_eq!(
            (fleet.neighbours.len(), work(fleet)),
            (settled, counted),
            "the GET settles unserved, as no watch GET and with no interruption by the fleet"
        );
        assert_eq!(
            serving.duty_exit,
            Some(Exit::Rerun(Rerun::Planned)),
            "premise: the tenure's turn named its planned exit"
        );
        let torn = |fleet: &Fleet<'_>| -> Vec<(u32, Tenure, bool)> {
            let of_shard = fleet.torn.iter().filter(|(of, ..)| *of == shard);
            of_shard.copied().collect()
        };
        assert!(
            torn(fleet).is_empty(),
            "the tenure stands until its GET's outcome"
        );
        fleet.turn(live);
        assert_eq!(
            torn(fleet),
            [(shard, tenure, true)],
            "the turn behind the GET's outcome tears the tenure down with its owner shut down"
        );
        Ok(())
    });
    ran.expect("a run inside the limits: no wait of the fleet stalls on the GET's outcome");
}

#[test]
fn a_get_whose_owner_withdraws_behind_its_data_stamps_its_tenure_s_hit_with_the_page_counts_of_its_send()
 {
    use super::oracles::{Admission, Admitted};
    let (at, n) = (1, 6);
    let config = Config::zone_loss(1);
    assert!(config.zoned(), "premise: a zoned fleet stamps admissions");
    let ran = settled_fleet(&config, |fleet, live, _| {
        fleet.admissions.clear();
        let settled = fleet.neighbours.len();
        let (tenure, pages) = withdrawn_behind_its_data(fleet, live, (at, n))?;
        let gets = fleet.neighbours[settled..].iter();
        let gets: Vec<_> = gets.map(|get| (get.at, get.served)).collect();
        assert_eq!(gets, [(at, true)], "the GET settles served");
        let hit = Admission {
            shard: fleet.cells[at].placement.shard,
            tenure,
            admitted: Admitted::Hit,
            pages,
        };
        assert!(!hit.pages.is_empty(), "premise: the send read its pages");
        assert_eq!(fleet.admissions, [hit]);
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_whole_read_that_ends_failed_stamps_its_tenure_s_admission_and_settles_unserved() {
    use super::super::{Answer, Event, content, first};
    use super::oracles::{Admission, Admitted};
    use crate::net::fetch::Decider;
    use crate::net::frame::Status;
    let (at, n) = (1, 6);
    let config = Config::zone_loss(1);
    let whole = content(n, first(n));
    let boundary = "a failed read exposed bytes past a verified chunk boundary";
    let ran = settled_fleet(&config, |fleet, live, _| {
        fleet.admissions.clear();
        let serving = live[at].as_ref().expect("the boot tenure");
        let mut flight = flight_to(fleet, serving, (at, n), Purpose::Neighbour);
        let (tenure, pages) = (flight.get.tenure, flight.pages.clone());
        flight.get.bytes = whole.clone();
        let world = &mut fleet.cells[at].world;
        let events = world.events.len();
        let high_water = world.high_water();
        flight.get.take(&mut world.events, high_water);
        let settled = fleet.neighbours.len();
        let failed = Fetched::Incomplete(Status::IntegrityError);
        land_by_hand(fleet, flight, (failed, Decider::Owner));
        let [
            Event::Read {
                answer: Answer::Failed(label, bytes),
                ..
            },
            Event::Read {
                answer: Answer::Receipt,
                ..
            },
        ] = &fleet.cells[at].world.events[events..]
        else {
            panic!("the GET added no failed read in its reserved row with the owner's ERROR");
        };
        assert!(*label == first(n), "the object's first label");
        assert_eq!(bytes, &whole);
        let gets = fleet.neighbours[settled..].iter();
        let gets: Vec<_> = gets.map(|get| (get.at, get.served)).collect();
        assert_eq!(gets, [(at, false)], "the GET settles unserved");
        let hit = Admission {
            shard: fleet.cells[at].placement.shard,
            tenure,
            admitted: Admitted::Hit,
            pages,
        };
        assert_eq!(fleet.admissions, [hit]);
        let fenced = oracles::fenced_before_admission(&fleet.page_fences(), &fleet.admissions);
        assert_eq!(fenced, Verdict::Pass, "the stamp stands behind the fence");
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(
        report.shards[at].judged,
        Judged::Violated(boundary),
        "the shard's history with the failed read"
    );
}

#[test]
fn a_sweep_get_that_surfaced_an_invalidated_object_s_whole_bytes_counts_a_stale_hit() {
    use super::super::{content, first};
    use crate::net::fetch::Decider;
    use crate::net::frame::Status;
    let at = 1;
    let config = Config::lost_alone(10);
    let ran = settled_fleet(&config, |fleet, live, _| {
        let invalidated = |fleet: &Fleet<'_>, n: u8| fleet.cells[at].invalidated.contains(&n);
        assert!(
            invalidated(fleet, 1) && !invalidated(fleet, 6),
            "premise: an acknowledged INVALIDATE covers object 1 alone"
        );
        let cut_short = (Fetched::Incomplete(Status::OwnerUnavailable), Decider::Wait);
        let complete = (Fetched::Complete, Decider::Owner);
        let missed = fleet.swept_missing;
        let arms = [
            (1, 0, 0, cut_short, 1),
            (1, 0, 1, cut_short, 1),
            (1, 4, 0, cut_short, 0),
            (6, 0, 0, cut_short, 0),
            (1, 0, 0, complete, 1),
            (1, 0, 1, complete, 1),
        ];
        for (n, short, refused, ended, stale) in arms {
            let whole = content(n, first(n));
            let serving = live[at].as_mut().expect("the boot tenure");
            let mut flight = flight_to(fleet, serving, (at, n), Purpose::Sweep);
            flight.get.bytes = whole[..whole.len() - short].to_vec();
            let world = &mut fleet.cells[at].world;
            let high_water = world.high_water();
            flight.get.take(&mut world.events, high_water);
            let row = flight.get.surfaced.expect("the row of the admitted frames");
            serving.unrouted += refused;
            assert_eq!(
                (flight.whole(), row.high_water),
                (short == 0, Some(serving.tenure)),
                "object {n}: the record holds the bytes the client surfaced under its tenure's route"
            );
            let (swept, exposed, hits) = (fleet.swept, fleet.swept_whole, fleet.log.stale_hits);
            land_by_hand(fleet, flight, ended);
            let served = u32::from(ended == complete);
            assert_eq!(fleet.swept, swept + served, "object {n}: {ended:?}");
            let whole_bytes = u32::from(short == 0);
            assert_eq!(fleet.swept_whole, exposed + whole_bytes, "object {n}");
            let tenure = live[at].as_ref().expect("the boot tenure").tenure;
            fleet.stale_hit(at, n, exposed, tenure);
            let arm = format!("object {n} short {short} refused {refused} {ended:?}");
            assert_eq!(fleet.log.stale_hits, hits + stale, "{arm}");
            assert_eq!(fleet.swept_missing, missed, "{arm}: no miss");
        }
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_later_fragment_accepted_under_a_route_above_its_tenure_is_judged_where_it_surfaced() {
    use super::super::{Answer, Event, content, first};
    use crate::net::fetch::Decider;
    use crate::net::frame::Status;
    use crate::oracle::{Obligation, check_clients};
    let (at, n) = (1, 6);
    let config = Config::lost_alone(10);
    let whole = content(n, first(n));
    let below = "a client accepted a response tagged below its high-water";
    let ran = settled_fleet(&config, |fleet, live, _| {
        let serving = live[at].as_ref().expect("the boot tenure");
        let tenure = serving.tenure;
        let later = Tenure {
            g: tenure.g,
            a: tenure.a + 2,
        };
        let cut_short = (Fetched::Incomplete(Status::OwnerUnavailable), Decider::Wait);
        for deposed in [false, true] {
            let mut flight = flight_to(fleet, serving, (at, n), Purpose::Neighbour);
            let world = &mut fleet.cells[at].world;
            let place = world.events.len();
            flight.get.bytes = whole[..whole.len() / 2].to_vec();
            flight.get.take(&mut world.events, Some(tenure));
            let reserved = flight.get.surfaced.expect("the first fragment's reading");
            assert_eq!((reserved.high_water, reserved.place), (Some(tenure), place));
            let route = match deposed {
                true => {
                    world.events.push(Event::Activate {
                        tenure: later,
                        cut: None,
                    });
                    Some(later)
                }
                false => Some(tenure),
            };
            flight.get.bytes = whole.clone();
            flight.get.take(&mut world.events, route);
            let row = match deposed {
                true => place + 2,
                false => place,
            };
            let kept = flight.get.surfaced.expect("the flight's reading");
            assert_eq!(
                (kept.high_water, kept.place),
                (route, row),
                "deposed {deposed}"
            );
            land_by_hand(fleet, flight, cut_short);
            let world = &fleet.cells[at].world;
            let cut = matches!(
                &world.events[row],
                Event::Read {
                    high_water,
                    answer: Answer::Cut(..),
                    ..
                } if *high_water == route
            );
            assert!(cut, "deposed {deposed}: the read stands in row {row}");
            let placeholder = matches!(world.events[place], Event::Surfaced);
            assert_eq!(placeholder, deposed, "the first fragment's row");
            let judged = check_clients(&world.history(None));
            match deposed {
                false => judged.unwrap_or_else(|verdict| panic!("{verdict:?}")),
                true => assert_eq!(
                    judged.unwrap_err().violated(),
                    Some((Obligation::History, below))
                ),
            }
        }
        let at = 2;
        let serving = live[at].as_ref().expect("the boot tenure");
        let tenure = serving.tenure;
        let later = Tenure {
            g: tenure.g,
            a: tenure.a + 2,
        };
        let activation = Event::Activate {
            tenure: later,
            cut: None,
        };
        fleet.cells[at].world.events.push(activation);
        for route in [tenure, later] {
            let mut flight = flight_to(fleet, serving, (at, n), Purpose::Neighbour);
            let world = &mut fleet.cells[at].world;
            let place = world.events.len();
            let row = place + usize::from(route == tenure);
            let steps = [
                (whole.len() / 2, route, place),
                (whole.len() - 4, later, row),
                (whole.len(), later, row),
            ];
            for (len, route, row) in steps {
                flight.get.bytes = whole[..len].to_vec();
                flight.get.take(&mut world.events, Some(route));
                let kept = flight.get.surfaced.expect("the flight's reading");
                assert_eq!(
                    (kept.high_water, kept.place),
                    (Some(route), row),
                    "{len} bytes under {route:?}"
                );
                assert_eq!(world.events.len(), row + 1, "{len} bytes under {route:?}");
            }
            land_by_hand(fleet, flight, cut_short);
        }
        let judged = check_clients(&fleet.cells[at].world.history(None));
        assert_eq!(
            judged.unwrap_err().violated(),
            Some((Obligation::History, below)),
            "bytes that surfaced under the later route"
        );
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// One client sends two GETs to a tenure below the shard's route. The route check refuses the reply to the first.
/// [`NO_ROUTE_CHECK`](crate::net::client::NO_ROUTE_CHECK) admits the reply to the second.
fn deposed_reply_behind_a_refused_frame() -> Judged {
    use super::super::{Answer, Event, content, first};
    use super::oracles::{Admission, Admitted};
    use crate::net::client::NO_ROUTE_CHECK;
    let (at, other, n) = (1, 5, 6);
    let config = Config::zone_loss(1);
    let whole = content(n, first(n));
    let check_routes = |checked: bool| NO_ROUTE_CHECK.with(|plant| plant.set(!checked));
    let ran = settled_fleet(&config, |fleet, live, _| {
        fleet.admissions.clear();
        let later = fleet.cells[at].world.outrank();
        fleet.turn(live);
        let serving = live[at].as_ref().expect("the boot tenure");
        let (tenure, refused) = (serving.tenure, serving.unrouted);
        assert!(later > tenure, "premise: the route left the tenure");
        let pages = fleet.page_counts(at);
        check_routes(false);
        for asked in [other, n] {
            fleet.send(live, at, asked, Purpose::Neighbour);
            fleet.turn(live);
        }
        let serving = live[at].as_ref().expect("the boot tenure");
        let (queued, _) = super::super::hold_replies(serving, |_, _| false);
        let wire_of = |get: usize| serving.client.get_wire(fleet.flights[get].get.id);
        let first_get = wire_of(0).expect("the first GET's wire id");
        assert!(
            !queued.is_empty() && queued.iter().all(|&(_, request)| request == first_get),
            "premise: each reply frame the next poll receives names the first GET: {queued:?}"
        );
        check_routes(true);
        fleet.turn(live);
        check_routes(false);
        let in_flight = |fleet: &Fleet<'_>| -> Vec<(u8, u32, usize)> {
            let gets = fleet.flights.iter().map(|flight| &flight.get);
            gets.map(|get| (get.n, get.admitted, get.bytes.len()))
                .collect()
        };
        let serving = live[at].as_mut().expect("the boot tenure");
        assert_eq!(
            (serving.unrouted - refused) as usize,
            queued.len(),
            "premise: the route refused each frame of the first GET's reply"
        );
        assert_eq!(
            in_flight(fleet),
            [(other, 0, 0), (n, 0, 0)],
            "premise: the client ended neither GET and admitted no frame of either reply"
        );
        serving.client.cancel(fleet.flights[0].get.id);
        fleet.drain(live)?;
        check_routes(true);
        let Some(Event::Read {
            n: read,
            tenure: of,
            high_water,
            answer: Answer::Hit(_, bytes),
        }) = fleet.cells[at].world.events.last()
        else {
            panic!("the second GET added no read of the reply its client took");
        };
        assert_eq!(bytes, &whole);
        assert_eq!(
            (*read, *of, *high_water),
            (n, tenure, Some(later)),
            "the client took the frames of the reply it admitted"
        );
        let gets = fleet.neighbours.iter().rev().take(2);
        let served: Vec<_> = gets.map(|get| (get.at, get.served)).collect();
        assert_eq!(
            served,
            [(at, true), (at, false)],
            "the last GET, then the refused one"
        );
        let hit = Admission {
            shard: fleet.cells[at].placement.shard,
            tenure,
            admitted: Admitted::Hit,
            pages,
        };
        assert_eq!(fleet.admissions, [hit]);
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    report.shards[at].judged
}

#[test]
fn a_complete_read_of_a_deposed_tenure_reads_accepted_behind_a_refused_frame_of_another_get() {
    let below = "a client accepted a response tagged below its high-water";
    let judged = deposed_reply_behind_a_refused_frame();
    assert_eq!(judged, Judged::Violated(below));
}

#[test]
fn a_background_get_whose_client_holds_its_outcome_at_the_drop_settles_by_that_outcome() {
    use super::super::{Answer, Event, content, first};
    use super::oracles::{Admission, Admitted};
    let (at, n) = (1, 6);
    let config = Config::large(1);
    assert_eq!(config.scenario, Scenario::Cycles);
    let whole = content(n, first(n));
    let ran = settled_fleet(&config, |fleet, live, _| {
        for read_ahead in [false, true] {
            fleet.admissions.clear();
            let pages = fleet.page_counts(at);
            fleet.send(live, at, n, Purpose::Background);
            let [flight] = fleet.flights.as_mut_slice() else {
                panic!("premise: the one GET in flight");
            };
            let serving = live[at].as_mut().expect("the boot tenure");
            let tenure = serving.tenure;
            let events = fleet.cells[at].world.events.len();
            for _ in 0..64 {
                serving.step();
                let held = serving.client.outcome(flight.get.id).is_some();
                if held && !read_ahead {
                    break;
                }
                serving.observe(&mut fleet.cells[at].world, &mut flight.get);
                if held {
                    break;
                }
            }
            let outcome = serving.client.outcome(flight.get.id);
            let recorded = flight.get.ended.map(|ended| ended.outcome);
            let complete = Some(Fetched::Complete);
            match read_ahead {
                true => assert_eq!((outcome, recorded), (None, complete)),
                false => assert_eq!((outcome, recorded), (complete, None)),
            }
            let (served, interrupted) = (fleet.cycles.work.served, fleet.cycles.work.interrupted);
            let member = fleet.cells[at].holder;
            if read_ahead {
                let later = fleet.cells[at].world.outrank();
                assert!(
                    later > tenure,
                    "premise: the route moved behind the GET's end"
                );
            }
            fleet.drop_window(live, member);
            assert!(fleet.flights.is_empty(), "the drop settled the GET");
            let [
                Event::Surfaced,
                Event::Read {
                    high_water,
                    answer: Answer::Hit(label, bytes),
                    ..
                },
                rest @ ..,
            ] = &fleet.cells[at].world.events[events..]
            else {
                panic!("the GET added no complete read behind the row of its first admitted frame");
            };
            let moved = matches!(rest, [Event::Activate { .. }]);
            assert_eq!(moved, read_ahead, "the rows behind the read");
            assert_eq!(
                *high_water,
                Some(tenure),
                "the read holds the route of the turn its client ended the GET"
            );
            let judged = crate::oracle::check_clients(&fleet.cells[at].world.history(None));
            judged.unwrap_or_else(|verdict| panic!("{verdict:?}"));
            assert!(*label == first(n), "the object's first label");
            assert_eq!(bytes, &whole);
            let work = &fleet.cycles.work;
            assert_eq!(
                (work.served, work.interrupted),
                (served + 1, interrupted),
                "a settled GET counts served"
            );
            let hit = Admission {
                shard: fleet.cells[at].placement.shard,
                tenure,
                admitted: Admitted::Hit,
                pages,
            };
            assert_eq!(fleet.admissions, [hit]);
        }
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_background_get_whose_record_holds_its_end_settles_by_it_once_its_tenure_left_the_slot() {
    use super::super::{Answer, Event, GetEnd, content, first};
    use crate::net::fetch::Decider;
    use crate::net::frame::Status;
    let (at, n) = (1, 6);
    let config = Config::large(1);
    let whole = content(n, first(n));
    let ran = settled_fleet(&config, |fleet, live, _| {
        let ends = [
            (Fetched::Complete, Decider::Owner),
            (Fetched::Incomplete(Status::OwnerUnavailable), Decider::Wait),
        ];
        let arms = ends.into_iter().flat_map(|end| [(end, false), (end, true)]);
        for ((outcome, decided_by), by_turn) in arms {
            let arm = format!("{outcome:?}, settled by the fleet's turn: {by_turn}");
            let serving = live[at].as_ref().expect("the boot tenure");
            let gone = Tenure {
                g: serving.tenure.g,
                a: serving.tenure.a - 2,
            };
            let mut flight = flight_to(fleet, serving, (at, n), Purpose::Background);
            flight.get.tenure = gone;
            flight.get.bytes = whole.clone();
            let world = &mut fleet.cells[at].world;
            let high_water = world.high_water();
            flight.get.take(&mut world.events, high_water);
            let ended = GetEnd {
                outcome,
                decided_by,
                sent: true,
            };
            flight.get.end(&mut world.events, high_water, ended);
            let row = flight.get.surfaced.expect("the row of the reply's frames");
            let reads = |fleet: &Fleet<'_>| {
                let own =
                    |event: &&Event| matches!(event, Event::Read { tenure, .. } if *tenure == gone);
                fleet.cells[at].world.events.iter().filter(own).count()
            };
            let recorded = reads(fleet);
            let (served, interrupted) = (fleet.cycles.work.served, fleet.cycles.work.interrupted);
            fleet.flights.push(flight);
            match by_turn {
                true => fleet.turn(live),
                false => fleet.drop_window(live, fleet.cells[at].holder),
            }
            let left = fleet.flights.iter().any(|flight| flight.get.tenure == gone);
            assert!(!left, "{arm}: the GET settled");
            let complete = outcome == Fetched::Complete;
            let work = &fleet.cycles.work;
            assert_eq!(
                (work.served, work.interrupted),
                (served + u32::from(complete), interrupted),
                "{arm}: the GET settles by its record and counts as no interrupted GET"
            );
            assert_eq!(reads(fleet), recorded, "{arm}: the settle adds no read");
            let kept = match &fleet.cells[at].world.events[row.place] {
                Event::Surfaced => complete,
                Event::Read {
                    answer: Answer::Cut(..),
                    ..
                } => !complete,
                _ => false,
            };
            assert!(
                kept,
                "{arm}: the row of the reply's frames stands as the end left it"
            );
        }
        let serving = live[at].as_ref().expect("the boot tenure");
        let mut flight = flight_to(fleet, serving, (at, n), Purpose::Neighbour);
        flight.get.bytes = whole.clone();
        let world = &mut fleet.cells[at].world;
        let high_water = world.high_water();
        flight.get.take(&mut world.events, high_water);
        let ended = GetEnd {
            outcome: Fetched::Complete,
            decided_by: Decider::Owner,
            sent: true,
        };
        flight.get.end(&mut world.events, high_water, ended);
        let settled = fleet.neighbours.len();
        fleet.flights.push(flight);
        let emptied = live[at].take();
        fleet.turn(live);
        live[at] = emptied;
        let gets = fleet.neighbours[settled..].iter();
        let served: Vec<_> = gets.map(|get| (get.at, get.served)).collect();
        assert_eq!(
            served,
            [(at, true)],
            "a foreground GET with a recorded end settles by it over an empty slot"
        );
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_get_whose_tenure_left_its_slot_is_dropped_and_read_through_no_other_client() {
    use super::super::{Answer, Event, first};
    let (at, asked, stray) = (1, 5, 6);
    let config = Config::zone_loss(1);
    let ran = settled_fleet(&config, |fleet, live, _| {
        fleet.send(live, at, asked, Purpose::Neighbour);
        let serving = live[at].as_ref().expect("the boot tenure");
        let tenure = serving.tenure;
        let gone = Tenure {
            g: tenure.g,
            a: tenure.a - 2,
        };
        let mut left = flight_to(fleet, serving, (at, stray), Purpose::Neighbour);
        left.get.id = fleet.flights[0].get.id;
        left.get.tenure = gone;
        fleet.flights.insert(0, left);
        let (events, settled) = (fleet.cells[at].world.events.len(), fleet.neighbours.len());
        fleet.drain(live)?;
        let gets = fleet.neighbours[settled..].iter();
        let served: Vec<_> = gets.map(|get| (get.at, get.served)).collect();
        assert_eq!(
            served,
            [(at, false), (at, true)],
            "the GET of the tenure that left settles unserved, and the slot's own GET is served"
        );
        let joined = &fleet.cells[at].world.events[events..];
        let reads: Vec<_> = (joined.iter())
            .filter_map(|event| match event {
                Event::Read {
                    n,
                    tenure,
                    answer: Answer::Hit(label, _),
                    ..
                } => Some((*n, *tenure, *label == first(asked))),
                Event::Read { n, tenure, .. } => Some((*n, *tenure, false)),
                _ => None,
            })
            .collect();
        assert_eq!(
            reads,
            [(asked, tenure, true)],
            "the slot's client answers its own GET alone"
        );
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_get_in_flight_is_read_through_each_round_of_a_driver_that_steps_its_cell() {
    use super::super::{Answer, Event, first};
    let (at, n) = (1, 6);
    let config = Config::zone_loss(1);
    let ran = settled_fleet(&config, |fleet, live, _| {
        let (events, settled) = (fleet.cells[at].world.events.len(), fleet.neighbours.len());
        fleet.send(live, at, n, Purpose::Neighbour);
        let polls = live[at].as_ref().expect("the boot tenure").polls;
        let fill = fleet.config.shape.objects + 2;
        let acknowledged = fleet.acknowledge(live, at, (fill, 2));
        assert!(
            acknowledged,
            "premise: the driver published its FILL and acknowledged its INVALIDATE"
        );
        let serving = live[at].as_ref().expect("the boot tenure");
        assert!(
            serving.polls > polls + 1,
            "premise: the driver stepped the cell's tenure more than one round"
        );
        let get = &fleet.flights[0].get;
        assert!(
            get.ended.is_some() || get.polls == serving.polls,
            "the driver read the GET behind each poll of its rounds"
        );
        fleet.drain(live)?;
        let gets = fleet.neighbours[settled..].iter();
        let served: Vec<_> = gets.map(|get| (get.at, get.served)).collect();
        assert_eq!(served, [(at, true)], "the GET settles served");
        let hit = |event: &Event| {
            matches!(
                event,
                Event::Read {
                    n: read,
                    answer: Answer::Hit(label, _),
                    ..
                } if *read == n && *label == first(n)
            )
        };
        let joined = &fleet.cells[at].world.events[events..];
        assert_eq!(joined.iter().filter(|event| hit(event)).count(), 1);
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_sweep_get_its_owner_answers_missing_counts_a_miss_behind_another_gets_refused_reply() {
    use super::super::{Answer, Event, hold_replies};
    use crate::net::client::NO_ROUTE_CHECK;
    const AT: usize = 1;
    let config = Config::lost_alone(10);
    let (other, n) = (6, 1);
    let ran = settled_fleet(&config, |fleet, live, _| {
        assert!(
            fleet.cells[AT].invalidated.contains(&n),
            "premise: an acknowledged INVALIDATE covers the object"
        );
        let tenure = live[AT].as_ref().expect("the boot tenure").tenure;
        let later = fleet.cells[AT].world.outrank();
        fleet.turn(live);
        let events = fleet.cells[AT].world.events.len();
        let check_routes = |checked: bool| NO_ROUTE_CHECK.with(|plant| plant.set(!checked));
        check_routes(false);
        for asked in [other, n] {
            fleet.send(live, AT, asked, Purpose::Sweep);
        }
        let serving = live[AT].as_mut().expect("the boot tenure");
        serving.step();
        let world = &mut fleet.cells[AT].world;
        for flight in &mut fleet.flights {
            assert_eq!(serving.observe(world, &mut flight.get), None);
        }
        for _ in 0..8 {
            serving.step_without_client();
        }
        let wire = |get: usize| serving.client.get_wire(fleet.flights[get].get.id);
        let (refused_get, missed_get) = (wire(0), wire(1));
        let (queued, miss) = hold_replies(serving, |_, request| Some(request) == missed_get);
        let of_first = queued.iter().filter(|&&(_, of)| Some(of) == refused_get);
        let refusable = of_first.count();
        assert!(
            miss.len() == 1 && refusable > 0 && queued.len() == refusable + 1,
            "premise: each GET's reply and no other frame waits on the link: {queued:?}"
        );
        let refused = serving.unrouted;
        check_routes(true);
        serving.poll_client();
        check_routes(false);
        assert_eq!(
            (serving.unrouted - refused) as usize,
            refusable,
            "premise: the route refused each frame of the first GET's reply"
        );
        for flight in &mut fleet.flights {
            let ended = serving.observe(world, &mut flight.get);
            assert_eq!(ended, None, "premise: the refusal ended neither GET");
        }
        serving.client.cancel(fleet.flights[0].get.id);
        serving.net.borrow_mut().inject(0, &miss[0]);
        let (missed, swept) = (fleet.swept_missing, fleet.swept);
        fleet.turn(live);
        check_routes(true);
        assert!(fleet.flights.is_empty(), "the turn settled both GETs");
        assert_eq!((fleet.swept_missing, fleet.swept), (missed + 1, swept));
        let joined = fleet.cells[AT].world.events[events..].iter();
        let reads: Vec<_> = joined
            .filter_map(|event| match event {
                Event::Read {
                    n: of,
                    tenure,
                    high_water,
                    answer,
                } if *of == n => Some((*tenure, *high_water, matches!(answer, Answer::Missing))),
                _ => None,
            })
            .collect();
        assert_eq!(
            reads,
            [(tenure, Some(later), true)],
            "the owner's miss is the GET's one read, under the route its client took it"
        );
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let below = "a client accepted a response tagged below its high-water";
    assert_eq!(report.shards[AT].judged, Judged::Violated(below));
}

#[test]
fn a_get_whose_owner_withdraws_behind_its_data_settles_at_the_drop_with_the_page_counts_of_its_send()
 {
    use super::super::{Answer, Event, content, first};
    use super::oracles::{Admission, Admitted};
    use crate::failover::serving::{Cause, Event as Authority};
    const AT: usize = 1;
    let config = Config::large(1);
    let n = 6;
    let whole = content(n, first(n));
    let ran = settled_fleet(&config, |fleet, live, _| {
        fleet.admissions.clear();
        let pages = fleet.page_counts(AT);
        fleet.send(live, AT, n, Purpose::Background);
        let page = fleet.cells[AT].page_key(n);
        let stored = fleet.store.0.borrow().current(&page).cloned();
        commit(fleet, page, stored.expect("a stored coverage page").value);
        assert_ne!(
            fleet.page_counts(AT),
            pages,
            "premise: a page commit lies between the send and the first admitted frame"
        );
        let [flight] = fleet.flights.as_mut_slice() else {
            panic!("premise: the one GET in flight");
        };
        let world = &mut fleet.cells[AT].world;
        let events = world.events.len();
        let serving = live[AT].as_mut().expect("the boot tenure");
        let tenure = serving.tenure;
        for _ in 0..2 {
            serving.step();
            assert_eq!(serving.observe(world, &mut flight.get), None);
        }
        let now = serving.turn * ROUND_US;
        (serving.owner).authority_event(Authority::Withdraw(Cause::RecordedHolder), now);
        let mut outcome = None;
        for _ in 0..WAIT_ROUNDS {
            serving.step();
            outcome = serving.client.outcome(flight.get.id);
            if outcome.is_some() {
                break;
            }
            assert_eq!(serving.observe(world, &mut flight.get), None);
        }
        assert_eq!(
            (outcome, flight.get.ended),
            (Some(Fetched::Complete), None),
            "premise: the client holds the outcome of the one fragment, which no turn read"
        );
        let work = &fleet.cycles.work;
        let counted = (work.served, work.interrupted);
        let member = fleet.cells[AT].holder;
        fleet.drop_window(live, member);
        assert!(fleet.flights.is_empty(), "the drop settled the GET");
        let work = &fleet.cycles.work;
        assert_eq!(
            (work.served, work.interrupted),
            (counted.0 + 1, counted.1),
            "a settled GET counts served"
        );
        let hit = matches!(
            &fleet.cells[AT].world.events[events..],
            [Event::Surfaced, Event::Read { tenure: of, high_water, answer: Answer::Hit(label, bytes), .. }, ..]
                if *of == tenure
                    && *high_water == Some(tenure)
                    && *label == first(n)
                    && *bytes == whole
        );
        assert!(
            hit,
            "the complete read stands behind the row of its admission"
        );
        let hit = Admission {
            shard: fleet.cells[AT].placement.shard,
            tenure,
            admitted: Admitted::Hit,
            pages,
        };
        assert_eq!(fleet.admissions, [hit]);
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_sweep_before_a_volume_loss_sends_a_get_of_an_unread_object_again_and_stalls_past_its_bound() {
    use super::super::{Answer, Event};
    use crate::net::fetch::Decider;
    const AT: usize = 1;
    const LOST: &str = "unanswered";
    const HIT: &str = "hit";
    const SENT_US: u64 = ROUND_US;
    const DATA_US: u64 = 3 * ROUND_US;
    let config = Config::lost_alone(10);
    let (filled_at_boot, beside, seeded) = (9, 10, 6);
    type Arm = (
        &'static [(u8, u64)],
        Option<u8>,
        [&'static [&'static str]; 3],
        bool,
    );
    let arms: [Arm; 8] = [
        (&[], None, [&[HIT], &[HIT], &[HIT]], false),
        (&[], Some(9), [&[], &[HIT], &[HIT]], true),
        (&[(6, 0)], None, [&[HIT], &[HIT], &[LOST]], false),
        (&[(9, SENT_US)], None, [&[LOST, HIT], &[HIT], &[HIT]], false),
        (&[(9, DATA_US)], None, [&[HIT], &[HIT], &[HIT]], false),
        (
            &[(9, 0); 3],
            None,
            [&[LOST, LOST, LOST, HIT], &[HIT], &[HIT]],
            false,
        ),
        (&[(9, 0); 4], None, [&[LOST; 4], &[HIT], &[HIT]], true),
        (
            &[(9, 0), (10, 0), (9, 0), (10, 0)],
            None,
            [&[LOST, LOST, HIT], &[LOST, LOST], &[HIT]],
            true,
        ),
    ];
    for (waits, refused, rows, stalls) in arms {
        let arm = format!("{waits:?}, refused {refused:?}");
        let ran = settled_fleet(&config, |fleet, live, slots| {
            let serving = live[AT].as_mut().expect("the boot tenure");
            let tenure = serving.tenure;
            let world = &mut fleet.cells[AT].world;
            let published = filled(world, serving, beside, &mut actors::duties_alone);
            let listed = |n: u8| world.objects.iter().any(|of| of.n == n);
            assert!(published && listed(filled_at_boot) && listed(beside));
            let read = |n: u8| {
                world
                    .events
                    .iter()
                    .any(|of| of.answered() == Some((tenure, n)))
            };
            assert!(
                read(seeded) && !read(filled_at_boot) && !read(beside),
                "premise: the tenure read a seeded object and neither published one"
            );
            let frames = serving.owner.report().get_frames;
            fleet.sweep_waits = vec![(filled_at_boot, SENT_US)];
            fleet.send(live, AT, filled_at_boot, Purpose::Sweep);
            fleet.drain(live)?;
            let serving = live[AT].as_ref().expect("the boot tenure");
            let ended = matches!(
                fleet.cells[AT].world.events.last(),
                Some(Event::Read {
                    answer: Answer::Unanswered(Decider::Wait),
                    ..
                })
            );
            assert_eq!(
                (serving.owner.report().get_frames, ended),
                (frames + 1, true),
                "premise: the owner took a GET of that wait, whose client admitted no reply"
            );
            let events = fleet.cells[AT].world.events.len();
            fleet.sweep_waits = waits.to_vec();
            fleet.refuse_sweep = refused;
            let ended = lose_volume_at(fleet, live, slots, AT);
            fleet.refuse_sweep = None;
            let world = &fleet.cells[AT].world;
            let joined = &world.events[events..];
            let of = |n: u8| -> Vec<&str> {
                let answers = joined.iter().filter_map(|event| match event {
                    Event::Read { n: of, answer, .. } if *of == n => Some(answer),
                    _ => None,
                });
                let kinds = answers.map(|answer| match answer {
                    Answer::Hit(..) => HIT,
                    Answer::Unanswered(Decider::Wait) => LOST,
                    _ => "another answer",
                });
                kinds.collect()
            };
            assert_eq!([filled_at_boot, beside, seeded].map(of), rows, "{arm}");
            let stalled = Err("an answered GET ahead of the volume's loss");
            assert_eq!(ended, if stalls { stalled } else { Ok(()) }, "{arm}");
            Ok(())
        });
        ran.unwrap_or_else(|stopped| panic!("{arm}: {stopped:?}"));
    }
}

fn lose_volume_at<'w>(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'w>,
    slots: &mut Slots<'w>,
    at: usize,
) -> Result<(), &'static str> {
    use super::super::Event;
    let failed = fleet.fail_volume(live, slots, at, super::volumes::Device::Lost);
    let world = &fleet.cells[at].world;
    let lost = |event: &Event| matches!(event, Event::VolumeLost);
    let recorded = world.events.iter().any(lost);
    match failed {
        Ok(()) => {
            assert!(recorded, "a volume lost with no row of its loss");
            world.damage_outside_reads();
            Ok(())
        }
        Err(Stopped::Stalled(stall)) => {
            assert!(!recorded, "a stalled loss in the history");
            assert_eq!(stall.shard, Some(fleet.cells[at].placement.shard.get()));
            Err(stall.waited)
        }
        Err(stopped) => panic!("{stopped:?}"),
    }
}

fn read_by(fleet: &Fleet<'_>, at: usize, tenure: Tenure) -> BTreeSet<u8> {
    let answered = fleet.cells[at].world.events.iter();
    let answered = answered.filter_map(super::super::Event::answered);
    let own = answered.filter(|&(by, _)| by == tenure);
    own.map(|(_, n)| n).collect()
}

fn listed(fleet: &Fleet<'_>, at: usize) -> BTreeSet<u8> {
    let objects = fleet.cells[at].world.objects.iter();
    objects.map(|object| object.n).collect()
}

#[test]
fn a_tenure_that_leaves_during_the_sweep_loses_its_volume_only_where_it_read_every_object() {
    use super::handoff_faults::HandoffFault;
    const AT: usize = 1;
    let config = Config::lost_alone(10);
    let fill = config.shape.objects + 1;
    for (read, lost) in [(true, Ok(())), (false, Err(super::volumes::UNREAD_AT_LOSS))] {
        let ran = settled_fleet(&config, |fleet, live, slots| {
            let tenure = live[AT].as_ref().expect("the boot tenure").tenure;
            if read {
                fleet.send(live, AT, fill, Purpose::Sweep);
                fleet.drain(live)?;
            }
            let (all, before) = (listed(fleet, AT), read_by(fleet, AT, tenure));
            let unread: Vec<u8> = all.difference(&before).copied().collect();
            let left: &[u8] = if read { &[] } else { &[fill] };
            assert_eq!(unread, left, "premise: what the tenure has not read");
            let host = fleet.topology.members[fleet.cells[AT].holder].host;
            let shard = fleet.cells[AT].placement.shard;
            let mut hook = fleet.waves.fault.borrow_mut();
            hook.armed = Some((HandoffFault::TargetDies, AT, shard, host, host));
            hook.crashed = true;
            drop(hook);
            let ended = lose_volume_at(fleet, live, slots, AT);
            assert!(
                fleet.waves.fault.borrow().dropped,
                "premise: a turn of the sweep dropped the tenure"
            );
            fleet.waves.fault.borrow_mut().armed = None;
            assert_eq!(read_by(fleet, AT, tenure), before, "premise: no later read");
            assert_eq!(ended, lost, "read ahead: {read}");
            Ok(())
        });
        ran.unwrap_or_else(|stopped| panic!("read ahead: {read}: {stopped:?}"));
    }
}

#[test]
fn a_volume_loss_behind_a_restart_goes_on_only_where_the_tenure_ahead_read_every_object() {
    const AT: usize = 1;
    let config = Config::lost_alone(10);
    let fill = config.shape.objects + 1;
    for (read, lost) in [(true, Ok(())), (false, Err(super::volumes::UNREAD_AT_LOSS))] {
        let ran = settled_fleet(&config, |fleet, live, slots| {
            let ahead = live[AT].as_ref().expect("the boot tenure").tenure;
            if read {
                fleet.send(live, AT, fill, Purpose::Sweep);
                fleet.drain(live)?;
            }
            fleet.kill(live, AT)?;
            fleet.run_hosts(live, slots)?;
            let tenure = live[AT].as_ref().expect("the restart's tenure").tenure;
            assert!(tenure > ahead, "premise: a later tenure serves");
            let all = listed(fleet, AT);
            assert_eq!(read_by(fleet, AT, ahead).contains(&fill), read);
            let ended = lose_volume_at(fleet, live, slots, AT);
            assert_eq!(
                read_by(fleet, AT, tenure),
                all,
                "the sweep of the last tenure"
            );
            assert_eq!(ended, lost, "read ahead: {read}");
            Ok(())
        });
        ran.unwrap_or_else(|stopped| panic!("read ahead: {read}: {stopped:?}"));
    }
}

#[test]
fn a_tenure_with_no_answered_read_is_asked_each_object_once_and_loses_its_volume() {
    use super::super::{Answer, Event};
    const AT: usize = 1;
    let config = Config::lost_alone(10);
    let fill = config.shape.objects + 1;
    let ran = settled_fleet(&config, |fleet, live, slots| {
        fleet.send(live, AT, fill, Purpose::Sweep);
        fleet.drain(live)?;
        let all = listed(fleet, AT);
        let unanswered: Vec<(u8, u64)> = all.iter().map(|&n| (n, 0)).collect();
        fleet.sweep_waits = unanswered.clone();
        fleet.kill(live, AT)?;
        fleet.run_hosts(live, slots)?;
        assert_eq!(fleet.sweep_waits, [], "the restart's sweep took each wait");
        let tenure = live[AT].as_ref().expect("the restart's tenure").tenure;
        let none = BTreeSet::new();
        assert_eq!(
            read_by(fleet, AT, tenure),
            none,
            "premise: no answered read"
        );
        let events = fleet.cells[AT].world.events.len();
        fleet.sweep_waits = unanswered;
        assert_eq!(lose_volume_at(fleet, live, slots, AT), Ok(()));
        let asked = fleet.cells[AT].world.events[events..].iter();
        let mut asked: Vec<u8> = asked
            .filter_map(|event| match event {
                Event::Read {
                    n,
                    tenure: of,
                    answer: Answer::Unanswered(_),
                    ..
                } if *of == tenure => Some(*n),
                _ => None,
            })
            .collect();
        asked.sort_unstable();
        assert_eq!(asked, Vec::from_iter(all), "each listed object once");
        assert_eq!(read_by(fleet, AT, tenure), none);
        Ok(())
    });
    ran.expect("a run inside the limits");
}

#[test]
fn a_sweep_takes_a_turn_ahead_of_asking_again_for_an_object_whose_get_the_client_refused() {
    use super::super::{Answer, Event};
    use crate::failover::route::{FrameKind, HighWater, HolderFrame};
    const AT: usize = 1;
    let config = Config::lost_alone(10);
    let fill = config.shape.objects + 1;
    let ran = settled_fleet(&config, |fleet, live, slots| {
        let tenure = live[AT].as_ref().expect("the boot tenure").tenure;
        assert!(!read_by(fleet, AT, tenure).contains(&fill));
        let world = &fleet.cells[AT].world;
        let Some(HighWater::Bound(bound)) = world.routes.route(world.shard) else {
            panic!("premise: the route binds the tenure");
        };
        let unbound = HolderFrame {
            tenure: bound,
            kind: FrameKind::Invalid,
        };
        let route = world.routes.observe(world.shard, unbound);
        assert_eq!(route, Some(HighWater::Candidate(bound)));
        let events = world.events.len();
        fleet.unsessioned = Some((AT, fleet.round - fleet.host_start));
        assert_eq!(lose_volume_at(fleet, live, slots, AT), Ok(()));
        let reads = fleet.cells[AT].world.events[events..].iter();
        let reads: Vec<(u8, bool)> = reads
            .filter_map(|event| match event {
                Event::Read { n, answer, .. } => Some((*n, matches!(answer, Answer::Hit(..)))),
                _ => None,
            })
            .collect();
        assert_eq!(reads, [(fill, true)], "the client refused every other GET");
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// A drawn link delay counts only when it held its own rounds and the run sent a message under a delay: one count of
/// delayed rounds for each delay drawn, each at least `LINK_ROUNDS` and together the run's delayed rounds, and one
/// message at least; a run that drew none delayed neither a round nor a message. Equal totals do not pass for a
/// delay that held fewer rounds than its own, whatever another delay held.
#[test]
fn a_drawn_delay_counts_only_when_each_delay_held_its_rounds() {
    use super::cycles::{Delay, LINK_ROUNDS, delayed};
    let full = LINK_ROUNDS as u32;
    let held = |by: &[u32], messages| Delay {
        rounds: by.iter().sum(),
        messages,
        held: by.to_vec(),
    };
    assert!(delayed(0, &held(&[], 0)));
    assert!(
        !delayed(0, &held(&[1], 0)),
        "a delayed round with none drawn"
    );
    assert!(
        !delayed(0, &held(&[], 1)),
        "a delayed message with none drawn"
    );
    assert!(delayed(1, &held(&[full], 1)));
    assert!(!delayed(1, &held(&[full - 1], 1)), "one round short");
    assert!(!delayed(1, &held(&[full], 0)), "no message sent under it");
    assert!(delayed(2, &held(&[full, full + 3], 3)));
    assert!(
        !delayed(2, &held(&[2 * full, 0], 3)),
        "equal totals, one delay with no round"
    );
    assert!(!delayed(2, &held(&[2 * full], 3)), "one delay counted");
    assert!(!delayed(1, &held(&[full, full], 3)), "a delay not drawn");
    let uncounted = Delay {
        rounds: 3 * full,
        ..held(&[full, full], 3)
    };
    assert!(!delayed(2, &uncounted), "rounds no delay holds");
}

/// A drawn volume loss counts only when the shard it drew lost its volume and the operator's release cleared that
/// shard's held receipt, and nothing else was lost or cleared: a run that drew none lost and cleared nothing. The
/// totals alone do not pass: a loss or a cleared receipt of another shard fails, and so does a release that cleared
/// nothing, which a receipt already released before the operator's call records.
#[test]
fn a_drawn_volume_loss_counts_only_with_its_own_shard_lost_and_cleared() {
    use super::cycles::lost_and_released;
    let log = |lost: Vec<u32>, cleared: Vec<u32>| super::volumes::VolumeLog {
        lost,
        released: cleared.len() as u32,
        cleared,
        ..Default::default()
    };
    assert!(lost_and_released(&[], &log(Vec::new(), Vec::new())));
    assert!(!lost_and_released(&[], &log(vec![3], Vec::new())));
    assert!(!lost_and_released(&[], &log(Vec::new(), vec![3])));
    assert!(lost_and_released(&[3], &log(vec![3], vec![3])));
    let failing = [
        ("a loss never cleared", log(vec![3], Vec::new())),
        ("a clear with no loss", log(Vec::new(), vec![3])),
        ("a second volume lost", log(vec![3, 4], vec![3])),
        ("another shard lost", log(vec![4], vec![3])),
        ("another shard cleared", log(vec![3], vec![4])),
        ("another shard lost and cleared", log(vec![4], vec![4])),
    ];
    for (what, volumes) in failing {
        assert!(!lost_and_released(&[3], &volumes), "{what}");
    }
    let already = super::volumes::VolumeLog {
        released: 1,
        ..log(vec![3], Vec::new())
    };
    assert!(
        !lost_and_released(&[3], &already),
        "a release that found the receipt released"
    );
}

/// The release of a drawn volume loss runs on the loss's clock: the test calls the predicate that the release of a
/// drawn loss carries as its trigger. An impairment (`Fleet::impair`) sets the injector's last volume fault and no
/// loss, and the release is never due on it, where [`hosts::release_due`] is. After a loss at round `r` the release
/// is due from `r + UNHELD_ROUNDS` while no hold latched and from `held_since + RELEASE_ROUNDS` once one did, and not
/// a round earlier, whether the injector's last volume fault is the loss's own round or a later one; the impairment
/// before the loss moves neither.
#[test]
fn a_drawn_loss_release_is_due_on_the_loss_clock_and_never_on_an_impairments() {
    use super::cycles::Kinds;
    use super::topology::Topology;
    use super::volumes::{RELEASE_ROUNDS, UNHELD_ROUNDS};
    let drawn = (1..=64).find_map(|root| {
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&Config::large(root).shape, &mut draws).expect("a placement");
        let (episodes, _) = super::cycles::draw(
            (
                &topology,
                &super::roster::Roster::shaped(&Config::large(root).shape),
            ),
            &mut draws,
            Kinds::DRAWN,
        )
        .expect("a drawn script");
        (episodes.iter()).find_map(|episode| match (&episode.action, episode.trigger) {
            (Action::Release(_), Trigger::When(due)) => Some(due),
            _ => None,
        })
    });
    let due = drawn.expect("a root of 64 draws a volume loss with a release on a predicate");
    let config = Config::large(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let (impaired, lost, held) = (100, 500, 510);
    fleet.round = impaired;
    fleet.impair(0, true);
    assert_eq!(
        (fleet.volumes.faulted_at, fleet.volumes.lost_at),
        (Some(impaired), None),
        "an impairment is a volume fault and no loss"
    );
    fleet.round = lost - 1;
    assert!(impaired + UNHELD_ROUNDS < fleet.round && hosts::release_due(&fleet));
    assert!(!due(&fleet), "an impairment and no loss");
    fleet.volumes.lost_at = Some(lost);
    // The loss's own round, as the loss step leaves the last fault, and a volume fault after the loss.
    for faulted in [lost, lost + 7] {
        fleet.volumes.faulted_at = Some(faulted);
        fleet.volumes.held_since = None;
        for (round, expected) in [
            (lost + UNHELD_ROUNDS - 1, false),
            (lost + UNHELD_ROUNDS, true),
        ] {
            fleet.round = round;
            let what = format!("unheld, round {round}, last fault {faulted}");
            assert_eq!(due(&fleet), expected, "{what}");
        }
        fleet.volumes.held_since = Some(held);
        for (round, expected) in [
            (held + RELEASE_ROUNDS - 1, false),
            (held + RELEASE_ROUNDS, true),
        ] {
            fleet.round = round;
            let what = format!("held, round {round}, last fault {faulted}");
            assert_eq!(due(&fleet), expected, "{what}");
        }
    }
}

/// The two-reconciler witness on a topology of 12 hosts, whose reconcilers are actors 12 to 15, two a zone: every
/// reconciler ticked, and the drawn reconciler fault of script position 0 on reconciler 3 (actor 14) reached it
/// alone. Each failing form keeps all four reconcilers ticking and is refused by one condition, so `reached` reads 0:
/// a window of another position, of another action, naming another reconciler or two of them, a second window of the
/// position, a window that never healed, an outage that stopped no request of the named one, one that stopped a
/// request of its peer, a latency with no charge of the named one in its rounds, with a row there that charged it no
/// round or with a charge of its peer, and windows inside which no other reconciler
/// of the named one's zone ticked, whether only the named one, only the other zone, a reconciler of the other zone
/// under the named one's zone, or the peer one round before the firing or at the heal ticked, and a named one whose
/// first tick names the other zone, whose reconcilers then tick inside the window. A latency draw reaches its
/// window as an outage does, a peer's row that charged it no round leaves the peer spared, and a reconciler that
/// never ticked fails `complete`, also beside a tick under an actor of no reconciler of the shape, or one of its
/// own under the other zone's name.
///
/// A drawn round's position is the count of the episodes of the rounds before it: for the same fault drawn after a
/// volume loss, whose round fires three episodes, the window of position 3 reads `reached` 1 and that of position 1, 0.
#[test]
fn a_reconciler_fault_reaches_its_named_reconciler_alone() {
    use super::cycles::{Kind as Drawn, Reconciled};
    use super::degraded::{DegradedLog, LATENCY_ROUNDS, Tick};
    use super::faults::{Close, Reach, Window};
    use crate::storage::store::Key;
    use crate::storage::store::sim::{Counts, Sent};
    const MEMBERS: u32 = 12;
    let shape = Shape {
        reconcilers: 2,
        ..Config::large(1).shape
    };
    assert_eq!(shape.members(), MEMBERS);
    let shape = super::roster::Roster::shaped(&shape);
    let tick = |actor: u32, zone: u16, round: u64| Tick {
        round,
        actor,
        zone,
        shards: Vec::new(),
        volumes: Vec::new(),
        actuated: false,
        steps: Vec::new(),
        refused: Vec::new(),
        overdue: Vec::new(),
        fenced: Vec::new(),
        sent: Vec::new(),
    };
    let key = Key::Standbys(crate::failover::standbys::Zone(2));
    // Each actor's requests in the window: (actor, reads, stopped).
    let sent = |requests: &[(u32, u64, u64)]| -> Counts {
        let mut counts = Counts::new();
        for &(actor, reads, stopped) in requests {
            let sent = Sent {
                reads,
                writes: 0,
                stopped,
            };
            counts.insert((actor, key), sent);
        }
        counts
    };
    let named = [(14, 2, 2), (15, 3, 0)];
    let window = |listed: Vec<u32>, close: Close| Window {
        episode: 0,
        action: Action::Outage,
        reach: Reach::Listed(listed),
        fired: 100,
        at_fire: sent(&[]),
        close,
    };
    let healed = |requests: &[(u32, u64, u64)]| Close::Healed {
        round: 140,
        counts: sent(requests),
        after: None,
    };
    let log = |ticks: Vec<Tick>, windows: Vec<Window>| DegradedLog {
        ticks,
        windows,
        ..Default::default()
    };
    let ticks_at = |peer: u64| {
        vec![
            tick(12, 1, 90),
            tick(13, 1, 92),
            tick(14, 2, 94),
            tick(15, 2, peer),
        ]
    };
    let ticks = || ticks_at(120);
    let outage = || window(vec![14], healed(&named));
    let kinds = [(Drawn::ReconcilerOutage, 3)];
    let reached = Reconciled::of(&log(ticks(), vec![outage()]), &kinds, &shape);
    assert_eq!(
        reached,
        Reconciled {
            ticking: 4,
            faults: 1,
            reached: 1
        }
    );
    assert!(reached.complete(&shape));
    let latency = Action::Latency(LATENCY_ROUNDS);
    let delayed = |requests: &[(u32, u64, u64)]| Window {
        action: latency.clone(),
        ..window(vec![14], healed(requests))
    };
    let slow = [(Drawn::ReconcilerLatency, 3)];
    let charged = |charges: Vec<(u32, u64, u64)>| DegradedLog {
        charges,
        ..log(ticks(), vec![delayed(&[(14, 2, 0)])])
    };
    let read = Reconciled::of(&charged(vec![(14, 120, 3)]), &slow, &shape);
    assert_eq!(read.reached, 1, "a latency: {read:?}");
    let at_heal = Reconciled::of(&charged(vec![(14, 140, 3)]), &slow, &shape);
    assert_eq!(at_heal.reached, 1, "a charge taken at the heal's round");
    // A row of no rounds charged the peer nothing, so the peer stays spared.
    let spared = Reconciled::of(&charged(vec![(14, 120, 3), (15, 121, 0)]), &slow, &shape);
    assert_eq!(spared.reached, 1, "a peer's row of no rounds: {spared:?}");
    let failing = [
        (
            "another position",
            &kinds,
            log(
                ticks(),
                vec![Window {
                    episode: 1,
                    ..outage()
                }],
            ),
        ),
        (
            "another action",
            &kinds,
            log(ticks(), vec![delayed(&named)]),
        ),
        (
            "another reconciler drawn",
            &[(Drawn::ReconcilerOutage, 4)],
            log(ticks(), vec![outage()]),
        ),
        (
            "two reconcilers named",
            &kinds,
            log(ticks(), vec![window(vec![14, 15], healed(&named))]),
        ),
        (
            "a second window",
            &kinds,
            log(ticks(), vec![outage(), outage()]),
        ),
        (
            "never healed",
            &kinds,
            log(
                ticks(),
                vec![window(
                    vec![14],
                    Close::Ended {
                        round: 140,
                        counts: sent(&named),
                    },
                )],
            ),
        ),
        (
            "nothing stopped",
            &kinds,
            log(
                ticks(),
                vec![window(vec![14], healed(&[(14, 2, 0), (15, 3, 0)]))],
            ),
        ),
        (
            "the peer stopped",
            &kinds,
            log(
                ticks(),
                vec![window(vec![14], healed(&[(14, 2, 2), (15, 3, 1)]))],
            ),
        ),
        ("a latency with no charge", &slow, charged(Vec::new())),
        (
            "a latency with a charge of no rounds",
            &slow,
            charged(vec![(14, 120, 0)]),
        ),
        (
            "a latency charged after the heal",
            &slow,
            charged(vec![(14, 141, 3)]),
        ),
        (
            "a latency charged before the firing",
            &slow,
            charged(vec![(14, 99, 3)]),
        ),
        (
            "a latency that charged the peer",
            &slow,
            charged(vec![(14, 120, 3), (15, 121, 3)]),
        ),
        (
            "only the named one inside",
            &kinds,
            log(
                vec![
                    tick(12, 1, 90),
                    tick(13, 1, 92),
                    tick(14, 2, 120),
                    tick(15, 2, 150),
                ],
                vec![outage()],
            ),
        ),
        (
            "only the other zone inside",
            &kinds,
            log(
                vec![
                    tick(12, 1, 120),
                    tick(13, 1, 92),
                    tick(14, 2, 94),
                    tick(15, 2, 150),
                ],
                vec![outage()],
            ),
        ),
        (
            "only the other zone's reconciler names the zone inside",
            &kinds,
            log(
                vec![
                    tick(12, 1, 90),
                    tick(13, 1, 92),
                    tick(13, 2, 120),
                    tick(14, 2, 94),
                    tick(15, 2, 150),
                ],
                vec![outage()],
            ),
        ),
        (
            "the named one's first tick names the other zone",
            &kinds,
            log(
                vec![
                    tick(12, 1, 120),
                    tick(13, 1, 92),
                    tick(14, 1, 94),
                    tick(14, 2, 96),
                    tick(15, 2, 150),
                ],
                vec![outage()],
            ),
        ),
        (
            "the peer before the firing",
            &kinds,
            log(ticks_at(99), vec![outage()]),
        ),
        (
            "the peer at the heal",
            &kinds,
            log(ticks_at(140), vec![outage()]),
        ),
    ];
    for (what, drawn, degraded) in failing {
        let read = Reconciled::of(&degraded, drawn, &shape);
        assert_eq!(
            (read.ticking, read.faults, read.reached),
            (4, 1, 0),
            "{what}: {read:?}"
        );
        assert!(!read.complete(&shape), "{what}");
    }
    let peer_at_fire = Reconciled::of(&log(ticks_at(100), vec![outage()]), &kinds, &shape);
    assert_eq!(peer_at_fire.reached, 1, "the peer at the firing round");
    let silent = log(
        vec![tick(12, 1, 90), tick(14, 2, 94), tick(15, 2, 120)],
        vec![outage()],
    );
    let read = Reconciled::of(&silent, &kinds, &shape);
    assert_eq!((read.ticking, read.reached), (3, 1));
    assert!(!read.complete(&shape), "a reconciler that never ticked");
    // A tick under an actor past the shape's four reconcilers, under a host's actor, or of the silent reconciler
    // under the other zone's name is no tick of a reconciler of the shape, and stands in for none.
    for stranger in [tick(16, 1, 92), tick(0, 1, 92), tick(13, 2, 92)] {
        let mut padded = silent.clone();
        padded.ticks.push(stranger.clone());
        let read = Reconciled::of(&padded, &kinds, &shape);
        assert_eq!((read.ticking, read.reached), (3, 1), "{stranger:?}");
        assert!(!read.complete(&shape), "{stranger:?}");
    }
    let later = [(Drawn::VolumeLoss, 0), (Drawn::ReconcilerOutage, 3)];
    let positioned = |episode: usize| {
        let window = Window {
            episode,
            ..outage()
        };
        let read = Reconciled::of(&log(ticks(), vec![window]), &later, &shape);
        (read.ticking, read.faults, read.reached)
    };
    assert_eq!(
        [positioned(3), positioned(1)],
        [(4, 1, 1), (4, 1, 0)],
        "a fault drawn after a volume loss's three episodes, by a window of position 3 and of position 1"
    );
}

/// The rounds and the store windows on cell 3's serving duties that the watch from host round `from` to `now` shares,
/// on a fleet whose host rounds start at round 7 (`Fleet::duty_faulted`).
fn duty_window_overlaps(
    fleet: &mut Fleet,
    windows: Vec<super::faults::Window>,
    from: u64,
    now: u64,
) -> (u64, u64) {
    const START: u64 = 7;
    fleet.host_start = START;
    fleet.faults.windows = windows;
    fleet.round = START + now;
    fleet.duty_faulted(3, START + from)
}

/// A store outage or latency on a cell's serving duties reaches the watches whose half-open rounds share one with the
/// window's from its firing to the end of its first recovery window, or to now while it is open; a watch that ends at
/// the firing round or starts at the recovery's end, another cell's duties, a reconciler's window and an unknown-reply
/// window reach none; the shared rounds count once each, however many windows hold them, beside the count of the
/// windows: two windows apart give the rounds of both, two that overlap the rounds they cover together, and a window
/// inside another adds none. The watch of a reached cell is kept: its views' floor drops by the shared rounds' view
/// periods and one view a window, so 84 views over 300 rounds pass the view rule and its tenure rule still judges the
/// watch, 83 fail the view rule, and a planted read of its records fails it by the store-request rule. The same watch
/// with no window needs 100 views.
///
/// A store outage of the cell's holder host reaches the watch over that window's own recovery rounds, so 85 views are
/// due and 84 fail the view rule; a latency window on the holder and an outage of another host reach none. The
/// drawn cycles' layout and the standby-loss scenario's judge each case alike.
#[test]
fn a_duty_store_fault_excuses_only_the_view_floor_of_the_watches_it_reaches() {
    for config in [Config::large(1), Config::standby_loss(1)] {
        a_duty_store_fault_excuses_the_view_floor_on(&config);
    }
}

fn a_duty_store_fault_excuses_the_view_floor_on(config: &Config) {
    use super::faults::{Close, OWNER_RECOVERY_ROUNDS, RECOVERY_ROUNDS, Reach, Window};
    use crate::storage::store::sim::Counts;
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let holder = fleet.cells[3].holder as u32;
    let window = |actors: Vec<u32>, action: Action, healed: Option<u64>| Window {
        episode: 0,
        action,
        reach: Reach::Listed(actors),
        fired: 100,
        at_fire: Counts::new(),
        close: match healed {
            Some(round) => Close::Healed {
                round,
                counts: Counts::new(),
                after: None,
            },
            None => Close::Open,
        },
    };
    let outage = || window(vec![duty_actor(3)], Action::Outage, Some(140));
    let end = 140 + OWNER_RECOVERY_ROUNDS;
    let mut shared = |windows: Vec<Window>, from: u64, now: u64| {
        duty_window_overlaps(&mut fleet, windows, from, now)
    };
    assert_eq!(
        shared(vec![outage()], 50, 350),
        (end - 100, 1),
        "the window and its recovery"
    );
    assert_eq!(shared(vec![outage()], 120, 130), (10, 1));
    assert_eq!(
        shared(vec![outage(), outage()], 120, 130),
        (10, 2),
        "two windows over the same rounds"
    );
    // A window on the cell's duties that fired at `fired` and healed at `healed`: its rounds run to the end of its
    // first recovery window, three rounds past the heal.
    let fired_at = |fired: u64, healed: u64| Window {
        fired,
        ..window(vec![duty_actor(3)], Action::Outage, Some(healed))
    };
    let recovery = OWNER_RECOVERY_ROUNDS;
    assert_eq!(
        shared(vec![fired_at(100, 140), fired_at(200, 240)], 50, 350),
        (2 * (40 + recovery), 2),
        "two windows apart: the rounds of both"
    );
    assert_eq!(
        shared(vec![fired_at(100, 140), fired_at(130, 170)], 50, 350),
        (70 + recovery, 2),
        "two windows that share rounds: each round once"
    );
    // The second window lies inside the first, and the third starts inside the first, past the second's end.
    let nested = vec![fired_at(100, 140), fired_at(110, 120), fired_at(130, 150)];
    assert_eq!(
        shared(nested, 50, 350),
        (50 + recovery, 3),
        "a window inside another: the rounds the longer one reaches stay counted"
    );
    let mut reaches = |windows: Vec<Window>, from: u64, now: u64| shared(windows, from, now).1 > 0;
    assert!(reaches(vec![outage()], 50, 101), "shares the firing round");
    assert!(
        !reaches(vec![outage()], 50, 100),
        "ends at the firing round"
    );
    assert!(
        reaches(vec![outage()], end - 1, end + 50),
        "the last recovery round"
    );
    assert!(
        !reaches(vec![outage()], end, end + 50),
        "starts once recovery ended"
    );
    let latency = Action::Latency(super::degraded::LATENCY_ROUNDS);
    let delayed = window(vec![duty_actor(3)], latency.clone(), Some(140));
    assert!(reaches(vec![delayed], 120, 130), "a latency window");
    let open = || window(vec![duty_actor(3)], Action::Outage, None);
    assert!(reaches(vec![open()], 300, 301), "an open window");
    assert!(!reaches(vec![open()], 50, 100), "before an open window");
    let every = Window {
        reach: Reach::Every,
        ..outage()
    };
    assert!(reaches(vec![every], 120, 130), "a window over every actor");
    let members = config.shape.hosts * u32::from(config.shape.zones);
    let held = || window(vec![holder], Action::Outage, Some(140));
    let held_end = 140 + RECOVERY_ROUNDS;
    let mut shared = |windows: Vec<Window>, from: u64, now: u64| {
        duty_window_overlaps(&mut fleet, windows, from, now)
    };
    assert_eq!(
        shared(vec![held()], 50, 350),
        (held_end - 100, 1),
        "the holder's outage and its recovery"
    );
    assert_eq!(shared(vec![held()], held_end, held_end + 50), (0, 0));
    let mut reaches = |windows: Vec<Window>, from: u64, now: u64| shared(windows, from, now).1 > 0;
    let unreached = [
        window(vec![duty_actor(4)], Action::Outage, Some(140)),
        window(vec![members], Action::Outage, Some(140)),
        window(vec![holder], latency.clone(), Some(140)),
        window(vec![(holder + 1) % members], Action::Outage, Some(140)),
        Window {
            action: Action::Unknown { commit: false },
            ..outage()
        },
    ];
    for window in unreached {
        assert!(!reaches(vec![window.clone()], 120, 130), "{window:?}");
    }

    let at = 3;
    let shard = fleet.cells[at].placement.shard;
    fleet.round = fleet.host_start + 50;
    let live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
    let episode = super::Episode {
        dropped: false,
        before: vec![fleet.sample(&live, at)],
        due: Vec::new(),
    };
    fleet.round = fleet.host_start + 350;
    let served = [(shard, true)];
    let judged = |fleet: &mut Fleet, windows: Vec<Window>| {
        fleet.faults.windows = windows;
        fleet.watched.clear();
        fleet.watch(&live, &episode);
        let [(watch, _)] = fleet.watched[..] else {
            panic!("one watch: {:?}", fleet.watched);
        };
        (watch, oracles::untouched(&[watch], &served, 1))
    };
    // The watch's 300 rounds hold 100 view periods; the window and its recovery take 43 rounds, leaving 85 whole
    // periods less one for the split: 84 views are due under the window and 100 without it.
    // The duties' views are store reads the duty counts attribute to them; each call reads up to `count` of each.
    let mut read = 0;
    let mut views = |fleet: &mut Fleet, count: u64| {
        let keys: Vec<Key> = fleet.cells[at].keys().collect();
        let viewed = keys
            .into_iter()
            .filter(|key| matches!(key, Key::Volume(_) | Key::Shard(_)));
        for key in viewed.collect::<Vec<_>>() {
            for _ in read..count {
                assert!(Store::read(&mut fleet.store.clone(), &key).is_ok());
            }
            fleet.duty_counts.borrow_mut().insert(key, (count, 0));
        }
        read = count;
    };
    views(&mut fleet, 83);
    let (watch, verdict) = judged(&mut fleet, vec![outage()]);
    assert_eq!((watch.views.faulted, watch.views.splits), (end - 100, 1));
    assert_eq!((watch.views.rounds, watch.views.due()), (300, 84));
    assert_eq!(
        verdict.rule(),
        Some(oracles::VIEW_READS),
        "one view short: {watch:?}"
    );
    views(&mut fleet, 84);
    let (watch, verdict) = judged(&mut fleet, vec![outage()]);
    assert_eq!(verdict.rule(), Some(oracles::TENURE_MOVED), "{watch:?}");
    // The holder's outage and its recovery take 42 rounds, leaving 86 whole periods less one for the split.
    let (watch, verdict) = judged(&mut fleet, vec![held()]);
    assert_eq!((watch.views.faulted, watch.views.splits), (42, 1));
    assert_eq!((watch.views.rounds, watch.views.due()), (300, 85));
    assert_eq!(
        verdict.rule(),
        Some(oracles::VIEW_READS),
        "one view short: {watch:?}"
    );
    views(&mut fleet, 85);
    let (watch, verdict) = judged(&mut fleet, vec![held()]);
    assert_eq!(verdict.rule(), Some(oracles::TENURE_MOVED), "{watch:?}");
    let (watch, verdict) = judged(&mut fleet, Vec::new());
    assert_eq!((watch.views.faulted, watch.views.due()), (0, 100));
    assert_eq!(verdict.rule(), Some(oracles::VIEW_READS), "{watch:?}");
    let planted = Store::read(&mut fleet.store.clone(), &Key::Shard(shard));
    assert!(planted.is_ok(), "a planted read of the shard's record");
    let (watch, verdict) = judged(&mut fleet, vec![outage()]);
    assert!(watch.views.faulted > 0 && watch.requested);
    assert_eq!(verdict.rule(), Some(oracles::STORE_REQUEST), "{watch:?}");
}

/// Every drawn-cycles run logs its reconcilers' ticks, a script with no store or control-plane fault included; a run
/// of another scenario logs them only for such a fault. `Fleet::faulted` reads false for a restart run and for a
/// settle run, whose reconciler runs under an empty script, and true for a store-outage run by its store window and
/// for a control-plane-outage run by its outage, each under the script its scenario gives it.
#[test]
fn a_cycles_run_logs_its_reconciler_ticks_with_no_store_fault() {
    // Each row: the configuration, whether its script is cleared, and whether the run logs its ticks.
    let rows = [
        (Config::large(1), true, true),
        (Config::six(1), true, false),
        (Config::settle(1), false, false),
        (Config::store_outage(1), false, true),
        (Config::plane_outage(1), false, true),
    ];
    for (config, clear, logs) in rows {
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        if clear {
            fleet.faults.episodes.clear();
        }
        assert_eq!(fleet.faulted(), logs, "{:?}", config.scenario);
    }
}

/// A served neighbour GET is judged against the watch of the loss that drew it: with two losses watching one cell and
/// the first released from it, a GET of the first goes unjudged even though the second's watch of the cell is kept,
/// a GET of the second is judged, and an unserved GET of the first is still judged. A GET with no loss keeps the
/// cell rule: it goes unjudged only while some loss released the cell and no watch of the cell was kept. Once the
/// releases are cleared, the filter judges it under an empty watch list, and every GET of the two losses with it.
#[test]
fn a_neighbour_get_is_judged_against_its_own_loss_watch() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let at = 2;
    let shard = fleet.cells[at].placement.shard;
    let settled = |loss: Option<usize>, served: bool| super::Settled {
        at,
        round: 0,
        served,
        inside: true,
        beside: false,
        loss,
    };
    fleet.neighbours = vec![
        settled(Some(0), true),
        settled(Some(1), true),
        settled(Some(0), false),
        settled(None, true),
    ];
    fleet.released.insert((0, at));
    let kept = Watched {
        shard,
        requested: false,
        moved: false,
        views: oracles::Views::default(),
        waits: None,
    };
    let judged = |fleet: &Fleet, watched: &[Watched]| -> Vec<(Option<usize>, bool)> {
        let judged = fleet.judged_neighbours(watched);
        judged
            .iter()
            .map(|settled| (settled.loss, settled.served))
            .collect()
    };
    assert_eq!(
        judged(&fleet, &[kept]),
        [(Some(1), true), (Some(0), false), (None, true)]
    );
    assert_eq!(
        judged(&fleet, &[]),
        [(Some(1), true), (Some(0), false)],
        "no kept watch of the cell"
    );
    fleet.released.clear();
    assert_eq!(
        judged(&fleet, &[]),
        [
            (Some(0), true),
            (Some(1), true),
            (Some(0), false),
            (None, true)
        ],
        "no kept watch of the cell and no loss that released it"
    );
}

/// A shard record version above the host's watermark that fails to decode gives the period's role read a codec
/// error, which leaves the enrollment client in service. The period judges each record its reads returned, and the
/// returned version fails the run.
#[test]
#[should_panic(
    expected = "host 3's view period of s0 read values the layer cannot decode under their keys: [Shard(Shard(1))]"
)]
fn an_unnamed_period_over_a_shard_record_that_fails_to_decode_fails_the_run() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let shard = fleet.record_now(0).shard;
    commit(&fleet, Key::Shard(shard), vec![0; 4]);
    fleet.unnamed_waits();
}

/// A shard record stored under another shard's key gives the period's role read the same codec error. The period
/// compares the key each returned record names with the key it was read under, and the mismatch fails the run.
#[test]
#[should_panic(
    expected = "host 3's view period of s0 read values the layer cannot decode under their keys: [Shard(Shard(1))]"
)]
fn an_unnamed_period_over_a_shard_record_that_names_another_shard_fails_the_run() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let shard = fleet.record_now(0).shard;
    let other = fleet.record_now(1);
    assert_ne!(other.shard, shard);
    commit(&fleet, Key::Shard(shard), other.encode());
    fleet.unnamed_waits();
}

/// A stale shard read returns a version above the host's watermark that fails to decode, while the store's current
/// version decodes. The period judges the returned version, which fails the run.
#[test]
#[should_panic(
    expected = "host 3's view period of s0 read values the layer cannot decode under their keys: [Shard(Shard(1))]"
)]
fn an_unnamed_period_whose_stale_read_returns_a_record_that_fails_to_decode_fails_the_run() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let read = fleet.record_now(0);
    commit(&fleet, Key::Shard(read.shard), vec![0; 4]);
    commit_shard(&fleet, &read);
    let (volume_read, shard_read) = (Arm::Pass, Arm::StaleRead);
    for arm in [volume_read, shard_read] {
        fleet.faults.store.borrow_mut().arm(3, arm);
    }
    fleet.unnamed_waits();
}

/// A stale volume read, the period's first read, returns a version that fails to decode, while the store's current
/// version decodes. The client keeps no watermark for a volume record, so the failure is a codec error at any version
/// and leaves the client in service. The period judges the returned version, and the run fails with the volume key as
/// the one key listed.
#[test]
fn an_unnamed_period_whose_stale_read_returns_a_volume_record_that_fails_to_decode_fails_the_run() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let volume = fleet.volume_now(0);
    let key = Key::Volume(volume.volume);
    commit(&fleet, key, vec![0; 4]);
    commit(&fleet, key, volume.encode());
    fleet.faults.store.borrow_mut().arm(3, Arm::StaleRead);
    let period = std::panic::AssertUnwindSafe(|| fleet.unnamed_waits());
    let failed = std::panic::catch_unwind(period).expect_err("the period fails the run");
    let listed = format!(
        "host 3's view period of s0 read values the layer cannot decode under their keys: {:?}",
        [key]
    );
    assert_eq!(failed.downcast_ref::<String>(), Some(&listed));
}

/// The period's enrollment reads coverage page 0 once the role read's records admit the host. A page version that
/// fails to decode gives that read a codec error, which leaves the enrollment client in service, and the returned
/// page fails the run.
#[test]
#[should_panic(
    expected = "host 3's view period of s0 read values the layer cannot decode under their keys: [Page(Shard(1), 0)]"
)]
fn an_unnamed_period_over_a_coverage_page_that_fails_to_decode_fails_the_run() {
    let config = Config::settle(1);
    let mut fleet = unenrolled(&config);
    let shard = fleet.record_now(0).shard;
    commit(&fleet, Key::Page(shard, 0), vec![0; 4]);
    fleet.unnamed_waits();
}

/// One restart of cell 3 by its seeded owner on a started host-loss fleet, stepped by hand: `Fleet::restart_by`
/// queues the tenure's rise, and each pass steps the rises and then takes one fleet turn, as the host loop does.
/// `waits` are the fleet's wait during the bootstrap and from the session's opening on. `unwatched` are the turns
/// taken with no look at the rises, before the first look and after the look that opened the session, as a look
/// that waits behind another recovery's sweep. Returns the turns taken until the bootstrap's end was seen and
/// until the rise ended, or the stall that stopped the run.
fn rise_turns(waits: (u32, u32), unwatched: (u32, u32)) -> Result<(u32, u32), Stopped> {
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    fleet.wait = waits.0;
    let at = 3;
    let member = fleet.cells[at].placement.owner;
    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    assert!(!fleet.serves_own(&live, member));
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, false, false), member);
    assert!(matches!(restarted, Ok(super::volumes::Restarted::Rising)));
    assert_eq!(fleet.rises.len(), 1);
    let (mut turns, mut booted) = (0, None);
    for _ in 0..unwatched.0 {
        fleet.turn(&mut live);
        turns += 1;
    }
    loop {
        fleet.step_rises(&mut live)?;
        let Some(rise) = fleet.rises.first() else {
            assert!(fleet.serves_own(&live, member), "a tenure whose rise ended");
            return Ok((booted.expect("a bootstrap that ended"), turns));
        };
        // A tenure whose bring-up is in progress serves nothing yet.
        assert!(
            !fleet.serves_own(&live, member),
            "a rising tenure read as serving after {turns} turns"
        );
        let skipped = if rise.opened && booted.is_none() {
            booted = Some(turns);
            fleet.wait = waits.1;
            unwatched.1
        } else {
            0
        };
        for _ in 0..=skipped {
            fleet.turn(&mut live);
            turns += 1;
        }
    }
}

/// A bring-up whose authority withdrew with a flip request before `Live` raises one request. The restart of cell 3
/// by its seeded owner queues the tenure's rise, and a foreign holder then stands on the cell's reservation: the
/// rising owner's Report withdraws the authority on a retirement trigger, and the bring-up parks `Exit::Retire` at
/// the tenure. `Cell::close` counts the authority's flip request, and `Fleet::opened` adds only a request the
/// authority does not carry.
#[test]
fn a_bring_up_whose_authority_withdrew_with_a_flip_request_counts_one_request() {
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    let at = 3;
    let member = fleet.cells[at].placement.owner;
    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, false, false), member);
    assert!(matches!(restarted, Ok(super::volumes::Restarted::Rising)));
    {
        let foreign = crate::storage::gate_fixture::foreign();
        let mut table = fleet.cells[at].world.reservation.borrow_mut();
        let cntlid = table.entries.len() as u16 + 1;
        for own in &mut table.entries {
            own.holder = false;
        }
        let holder = crate::failover::fresh::tests::registrant(foreign, cntlid, true);
        table.entries.push(holder);
    }
    for _ in 0..64 {
        fleet.step_rises(&mut live).expect("a rise inside its wait");
        if fleet.rises.is_empty() {
            break;
        }
        fleet.turn(&mut live);
    }
    assert!(fleet.rises.is_empty(), "the rise ended");
    let cell = &fleet.cells[at];
    assert!(cell.blocked, "{:?}", cell.blockers);
    assert!(live[at].is_none(), "the bring-up ended short of `Live`");
    assert_eq!(cell.flip_requests, 1, "one withdrawal, one request");
}

/// A rise's phase stops at the configured wait as a synchronous bring-up's does (`Fleet::turns_while`): the phase
/// may take `Fleet::wait` turns, and a phase still pending after that many stalls the run. The restart's bootstrap
/// takes a fixed count of turns: under a wait of one turn less it stalls by name.
#[test]
fn a_rise_whose_phase_is_pending_after_the_configured_wait_stalls_as_a_synchronous_bring_up_does() {
    let wait = WAIT_ROUNDS;
    let (booted, _) = rise_turns((wait, wait), (0, 0)).expect("a rise inside the default wait");
    assert!(booted > 1, "{booted}");
    let Err(Stopped::Stalled(stall)) = rise_turns((booted - 1, wait), (0, 0)) else {
        panic!(
            "a bootstrap of {booted} turns ended under a wait of {}",
            booted - 1
        );
    };
    assert_eq!((stall.waited, stall.shard), ("the bootstrap", Some(4)));
}

/// A phase that ends after its wait stalls the run also when the host loop looks at the rise later, as it does
/// behind another recovery's sweep: the fleet keeps the round each phase ended in. A phase that ended inside its
/// wait passes however late the look. Both hold for the bootstrap and for the client session.
#[test]
fn a_phase_that_ended_after_its_wait_stalls_however_late_the_host_loop_looks() {
    let wait = WAIT_ROUNDS;
    let (booted, ended) = rise_turns((wait, wait), (0, 0)).expect("a rise inside the default wait");
    let session = ended - booted;
    assert!(session > 1, "{session}");
    // The bootstrap ends at its last allowed turn and is looked at five turns later; the session becomes active
    // inside a wait of eight turns, which also covers the sweep's GETs, and is looked at five turns after that wait.
    let late_looks = rise_turns((booted, 8), (booted + 5, 8 + 5));
    assert!(late_looks.is_ok(), "{late_looks:?}");
    // The bootstrap ends one turn after its wait, with no look until it has ended.
    let Err(Stopped::Stalled(stall)) = rise_turns((booted - 1, wait), (booted, 0)) else {
        panic!(
            "a bootstrap of {booted} turns ended under a wait of {}",
            booted - 1
        );
    };
    assert_eq!(stall.waited, "the bootstrap");
    // The session becomes active one turn after its wait, with no look until it is active.
    let Err(Stopped::Stalled(stall)) = rise_turns((wait, session - 1), (0, session)) else {
        panic!(
            "a session of {session} turns ended under a wait of {}",
            session - 1
        );
    };
    assert_eq!(stall.waited, "the client session");
}

/// A recovery's rounds end when its client session becomes active, also when the host loop accounts for it later:
/// on the host loss of root 1, H3's two takeover loads and H5's start in one round and their sessions become
/// active together, so the three report the same rounds. A recovery accounted behind another's sweep of eight GETs
/// would read 32 rounds more for each sweep ahead of it.
#[test]
fn overlapping_takeover_loads_report_the_rounds_until_their_own_sessions_became_active() {
    let report = passing(&Config::host_loss(1));
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    assert_eq!(report.hosts.overlapped, 1);
    let rounds = [0, 1, 2].map(|at| report.shards[at].recoveries.last().unwrap().rounds);
    assert_eq!(
        rounds,
        [26, 26, 26],
        "each load reads its suffix's tail and the block behind it once more, two rounds: {}",
        report.summary()
    );
}

/// A recovery's sweep logs its row (`HostLog::sweeps`) from the hosts' start on, whatever round they started in.
/// Before the hosts of a host-loss fleet start, s3's boot recovery turns the fleet and sweeps its eight objects,
/// and the log stays empty. On a fleet whose hosts started in round 0, ahead of every recovery, the restart of s3
/// by its seeded owner ends its rise in a sweep, and the log holds that sweep's one row: s3's shard, the round the
/// step that ended the rise began in and the round it returned in, both counted from the hosts' start.
#[test]
fn a_recovery_sweep_logs_its_row_from_the_hosts_start_on_and_the_log_is_empty_before_it() {
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let at = 3;
    let (mut unstarted, mut draws) = hosted_unstarted(&config);
    let member = unstarted.cells[at].placement.owner;
    let grounds = [Grounds::shared(unstarted.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut live: Live<'_> = unstarted.cells.iter().map(|_| None).collect();
    let booted = unstarted.recover(&mut live, (&grounds[0], &pools[0]), (at, false), &mut draws);
    booted.expect("a boot recovery inside its wait");
    let [boot] = unstarted.cells[at].recoveries[..] else {
        panic!("one boot recovery: {:?}", unstarted.cells[at].recoveries);
    };
    assert_eq!(boot.sweep, Some((8, 8)));
    assert!(unstarted.hosts.is_empty() && unstarted.round > 0);
    assert_eq!(unstarted.log.sweeps, [], "a sweep before the hosts started");

    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    assert_eq!((fleet.round, fleet.host_start), (0, 0));
    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, false, false), member);
    assert!(matches!(restarted, Ok(super::volumes::Restarted::Rising)));
    let (began, ended) = loop {
        let began = fleet.round;
        fleet.step_rises(&mut live).expect("a rise inside its wait");
        if fleet.rises.is_empty() {
            break (began, fleet.round);
        }
        fleet.turn(&mut live);
    };
    let [served] = fleet.cells[at].recoveries[..] else {
        panic!("one recovery: {:?}", fleet.cells[at].recoveries);
    };
    assert!(served.sweep.is_some() && began < ended, "{served:?}");
    let shard = fleet.cells[at].placement.shard.get();
    assert_eq!(fleet.log.sweeps, [(shard, began, ended)]);
}

/// A cell whose standby's local record reads unreadable beside its enrolled pair holds no local record for the
/// standby witness, and a readable record of that pair takes its place at enrollment.
#[test]
fn an_unreadable_local_record_beside_the_enrolled_pair_reads_unheld_and_yields_to_a_readable_one() {
    use crate::failover::restart::{Local, tests::Stored};
    let config = Config::reenroll(1);
    let (mut fleet, _draws) = hosted_unstarted(&config);
    let shard = fleet.cells[0].placement.shard;
    let held = |fleet: &Fleet<'_>| {
        let held = fleet.standby_local().into_iter();
        held.into_iter().any(|(of, held)| of == shard && held)
    };
    assert!(held(&fleet), "the seeded standby holds its local record");
    let good = fleet.cells[0].standby_local.0.clone();
    let good = good.expect("the seeded standby's local record");
    fleet.cells[0].standby_local = Stored(Err(Local::Unreadable));
    assert!(!held(&fleet), "an unreadable local record beside the pair");
    let (member, pair) = (
        fleet.cells[0].placement.standby,
        fleet.cells[0].standby_pair,
    );
    fleet.cells[0].enrolled(member, pair, Stored(Ok(good)));
    assert!(held(&fleet), "the readable record of the same pair");
}

/// The standby-loss crash takes no served shard, and its watch of the shards that serve on lasts until the repair has
/// settled. A read of s1's shard record planted once the crash's GETs have drained and before the reconciler has
/// designated a replacement standby fails the untouched-shards check, and the unplanted run passes it with each watch
/// lasting past every designation.
#[test]
fn a_standby_loss_watch_lasts_through_the_repair_and_sees_a_late_request() {
    const LATE: u64 = 12;
    let config = Config::standby_loss(1);
    let unplanted = run_shared(&config).expect("a run inside the limits");
    assert_eq!(unplanted.verdicts.untouched, Verdict::Pass);
    let crash_round = |report: &Report| report.hosts.fired[0].expect("the crash fired");
    let designated = (unplanted.recon.designations.iter())
        .map(|designation| designation.round)
        .max()
        .expect("the repair designates a standby");
    for watch in &unplanted.evidence.watched {
        let closed = crash_round(&unplanted) + watch.views.rounds;
        assert!(closed > designated, "{watch:?} closed at {closed}");
    }

    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let mut script = Scenario::StandbyLoss.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(|fleet| {
            let drained = fleet.flights.is_empty()
                && (fleet.losses.iter()).all(|loss| loss.episode.due.is_empty());
            let repairing = fleet.recon.designations.iter().all(|d| !d.after_loss);
            let since = fleet.round - fleet.host_start;
            let late = fleet.crashes > 0 && since >= LATE && drained && repairing;
            if late {
                let key = Key::Shard(fleet.cells[0].placement.shard);
                assert!(Store::read(&mut fleet.store.clone(), &key).is_ok());
            }
            late
        }),
        scope: vec![2],
        action: Action::Store(Arm::Pass),
        heal: None,
    });
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let report = fleet.play_script(draws).expect("a run inside the limits");
    let planted = report.hosts.fired[1].expect("the planted read fired");
    assert!(planted == LATE && planted < designated, "{planted}");
    assert_eq!(
        report.verdicts.untouched,
        Verdict::Fail(
            "an untouched shard's records took a store request other than its own record views",
            "shard 1".into()
        ),
        "{}",
        report.summary()
    );
}

/// A crash that takes no served shard and leaves every shard settled ends its watch at the next round's settle
/// sample. Under a census cap of five s5 serves with no standby and carries its `CensusFull` blocker, so H1 holds no
/// role; its crash is the script's last fault change, the settle phase starts in the crash's round with that round's
/// sample settled, and each watch closes inside the fixpoint count, which the run outlasts.
#[test]
fn a_crash_that_leaves_every_shard_settled_ends_its_watch_at_the_next_settled_sample() {
    use super::reconcile::{FIXPOINT_TICKS, SettlePhase, TICK_ROUNDS};
    const CRASH: u64 = 60;
    let config = Config::past_target(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let script = vec![Episode {
        trigger: Trigger::When(|fleet| {
            hosts::booted(fleet) && fleet.round - fleet.host_start >= CRASH
        }),
        scope: vec![1],
        action: Action::Crash,
        heal: None,
    }];
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let report = fleet.play_script(draws).expect("a run inside the limits");
    assert_eq!(report.hosts.fired, [Some(CRASH)]);
    let phase = SettlePhase {
        started: CRASH,
        turns: Some(0),
    };
    assert_eq!(
        report.recon.settle,
        Some(phase),
        "settled in the crash's round"
    );
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    assert_eq!(report.evidence.watched.len(), config.shape.shards as usize);
    for watch in &report.evidence.watched {
        let rounds = watch.views.rounds;
        assert!(
            (2..u64::from(FIXPOINT_TICKS) * TICK_ROUNDS).contains(&rounds),
            "{watch:?}"
        );
    }
}

/// How the duty cell's boot tenure stands in the round whose window of device errors on its volume is in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Windowed {
    /// Its host runs and its pair holds its registration.
    Stepping,
    /// Its host is paused.
    Paused,
    /// Its registration is gone from the volume's reservation, as a successor's preempt leaves it, and its device
    /// answers Reservation Conflict.
    Fenced,
    /// Its registration is gone, and its device scripts no conflict.
    Unfenced,
}

/// The step of a window of device errors on the duty cell's volume in one fleet round (`Fleet::device_errors`), with
/// the cell's boot tenure as `tenure` states. A GET first makes the tenure's owner submit a device read, which waits
/// at the device for the tenure's next device round. Asserts the commands the window's step failed: each that
/// waited when `fails`, and none otherwise. Returns whether the GET was served with its bytes once the window had
/// closed and the tenure's host ran.
fn window_step(tenure: Windowed, fails: bool) -> bool {
    use crate::storage::device::sim::Stage;
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let at = hosts::DUTY_CELL;
    let mut served = None;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let waiting = |live: &Live<'_>| {
            let serving = live[at].as_ref().expect("the boot tenure");
            serving.control.ready(Stage::Execute).len()
        };
        assert_eq!(waiting(live), 0, "no command waits before the GET");
        fleet.send(live, at, 2, Purpose::Neighbour);
        for _ in 0..hosts::TAIL_ROUNDS {
            if waiting(live) > 0 {
                break;
            }
            fleet.turn(live);
        }
        let commands = waiting(live);
        assert!(commands > 0, "the GET's read waits at the device");
        let holder = fleet.cells[at].holder;
        match tenure {
            Windowed::Stepping => {}
            Windowed::Paused => fleet.hosts[holder].up = hosts::Up::Paused,
            Windowed::Fenced | Windowed::Unfenced => {
                let serving = live[at].as_mut().expect("the boot tenure");
                let own = serving.own;
                serving.fence(tenure == Windowed::Fenced);
                let mut table = serving.reservation.borrow_mut();
                table.entries.retain(|entry| entry.pair != own);
            }
        }
        fleet.cells[at].erroring = vec![u64::MAX];
        fleet.device_errors(live);
        fleet.cells[at].erroring.clear();
        let failed = if fails { commands } else { 0 };
        assert_eq!(
            fleet.volumes.errored as usize, failed,
            "{tenure:?}: the commands the window failed"
        );
        fleet.hosts[holder].up = hosts::Up::Running;
        let settled = fleet.neighbours.len();
        fleet.drain(live)?;
        let mut gets = fleet.neighbours[settled..].iter();
        served = Some(gets.any(|get| get.at == at && get.served));
        Ok(())
    });
    ran.expect("a run inside the limits");
    served.expect("the GET's outcome")
}

/// A window of device errors fails a command only in a round in which the command's tenure steps unfenced
/// (`Fleet::device_errors`). The duty cell's boot tenure holds a read at its device when the window's step comes.
/// With its host running the window fails that read and the GET is not served. With its host paused the window
/// fails nothing, counts nothing, and the GET is served with its bytes once the host runs
/// again, so the read carried no fault past the window. A tenure whose registration a preempt removed is fenced:
/// the window fails and counts nothing, and its device then completes the read with Reservation Conflict, which a
/// read that carried the window's fault would refuse. A deposed tenure whose device scripts no conflict steps
/// unfenced, and the window fails its read.
#[test]
fn a_window_of_device_errors_fails_a_command_only_where_its_tenure_steps_unfenced() {
    assert!(!window_step(Windowed::Stepping, true), "a failed read");
    assert!(window_step(Windowed::Paused, false), "a paused tenure");
    assert!(!window_step(Windowed::Fenced, false), "a fenced tenure");
    assert!(!window_step(Windowed::Unfenced, true), "an unfenced tenure");
}

/// What follows the clearing of a stall of s0's volume on the host-loss layout with no episode scripted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cleared {
    /// The restart the clearing queued for the host the record names owner.
    Restart,
    /// A witness queued for s0's standby, which the host loop runs ahead of that restart.
    Takeover,
    /// That witness, with the injector's state of the volume read stalled again while the takeover's tenure rises.
    TakeoverStalled,
}

/// s0's volume stalls and the stall clears in the same round, and `cleared` follows. Returns the stall's window
/// as the volume log holds it once the host loop ended, or for `TakeoverStalled` once the takeover's tenure served,
/// with the host that holds the cell then and the versions s0's record holds. s0's owner H0 has a free tenure slot
/// for the restart its stalled volume refuses, and s0's standby H3 one for its takeover.
fn stall_window(cleared: Cleared) -> ((u32, usize, Option<usize>), u64, usize) {
    use super::volumes::Device;
    let (at, member) = (0, 3);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut seen = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let shard = fleet.cells[at].placement.shard;
        fleet.fail_volume(live, slots, at, Device::Stalled)?;
        let open = [(shard.get(), fleet.volumes.stall_versions[0].1, None)];
        assert_eq!(fleet.volumes.stall_versions, open, "a stalled volume");
        fleet.unstall(at);
        assert_eq!(fleet.restarts, [at], "the clearing queues a restart");
        if cleared != Cleared::Restart {
            let before = fleet.record_now(at);
            let witness = crate::failover::detect::host::Revalidated {
                shard: before.shard,
                target: crate::failover::retire::Target::of(&before),
                until_us: u64::MAX,
            };
            fleet
                .nominated
                .push_back((member, before.active, witness, 0));
        }
        let read = |fleet: &Fleet<'_>, live: &Live<'_>| {
            let holder = fleet.topology.members[fleet.cells[at].holder].host.get();
            let versions = fleet.store.0.borrow().versions(&Key::Shard(shard)).len();
            assert!(live[at].is_some(), "a tenure serves s0");
            (fleet.volumes.stall_versions.clone(), holder, versions)
        };
        if cleared == Cleared::TakeoverStalled {
            // The witness's period, as the host loop runs it ahead of the queued restart, and its tenure's bring-up.
            let (member, volume, witness, received) =
                fleet.nominated.pop_front().expect("the queued witness");
            fleet.take_over(live, slots, member, (volume, witness, received))?;
            fleet.cells[at].device = Device::Stalled;
            while !fleet.rises.is_empty() {
                fleet.turn(live);
                fleet.step_rises(live)?;
            }
            seen = Some(read(fleet, live));
            fleet.cells[at].device = Device::Up;
        }
        fleet.run_hosts(live, slots)?;
        seen.get_or_insert_with(|| read(fleet, live));
        Ok(())
    });
    ran.expect("a run inside the limits");
    let (windows, holder, versions) = seen.expect("the host loop ended");
    let [window] = windows[..] else {
        panic!("one stall: {windows:?}");
    };
    (window, holder, versions)
}

/// A tenure that serves over a volume that is up closes its shard's stall window, whichever path brought it up
/// (`Fleet::risen`). s0's stall clears, which queues the restart of the host its record names. With nothing else
/// queued that restart, H0's, serves and closes the window. With a witness queued for s0's standby H3, the host
/// loop runs H3's takeover first: its tenure serves over the cleared volume, the queued restart then finds the
/// record's owner serving and runs nothing, and the window is closed at the versions the record held when H3's
/// tenure served, the takeover's own write inside it. The same takeover with the injector's state of the volume set
/// to stalled again by hand while its tenure rises leaves the window open: a window closes over a volume that is up.
#[test]
fn a_takeover_that_serves_after_a_stall_cleared_closes_the_stall_s_window() {
    let ((_, from, until), holder, _) = stall_window(Cleared::Restart);
    assert_eq!(holder, H0, "the record's owner restarts");
    assert!(until.is_some_and(|until| from < until), "{until:?}");
    let ((_, from, until), holder, versions) = stall_window(Cleared::Takeover);
    assert_eq!(holder, H3, "the standby took s0 over");
    assert!(
        until.is_some_and(|until| from < until && until <= versions),
        "the takeover's window: from {from} until {until:?} of {versions}"
    );
    let ((_, _, until), holder, _) = stall_window(Cleared::TakeoverStalled);
    assert_eq!((holder, until), (H3, None), "a volume that is not up");
}

/// What the next incarnation of s5's standby H1 met in s5's cell and left there: the fleet turns it took before it
/// started, the GETs still in flight to the cell when it returned, whether the GET sent before it was served with
/// its bytes, and whether the boot tenure of s5's owner stands among the deposed tenures.
#[derive(Debug, PartialEq, Eq)]
struct Incarnated {
    turns: u64,
    in_flight: usize,
    served: bool,
    deposed: bool,
}

/// s5's record is rewritten to name H1, its standby, owner at the next attempt, as a takeover write that committed
/// with no reply leaves it, and H1's next incarnation is queued (`Fleet::refused`). A GET to s5 is in flight to
/// the boot tenure of s5's owner. With `live_tenure` that tenure's duties are set to have named `Deposed`, so it
/// awaits its teardown behind a neighbour GET, as `Fleet::tear_down_ended` leaves a tenure whose GET is in flight;
/// otherwise the tenure dropped with no quiesce, as a crash drops one, and a background GET to it is still listed.
/// `Fleet::rerun_refused` then runs H1's incarnation, which takes s5.
fn incarnated_beside_a_get(live_tenure: bool) -> Incarnated {
    let (at, member) = (5, 1);
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut met = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let owner = fleet.cells[at].holder;
        let before = fleet.record_now(at);
        let taken = ShardRecord {
            owner: fleet.topology.members[member].host,
            standby: None,
            attempts: before.attempts + 1,
            ..before
        };
        commit_shard(fleet, &taken);
        fleet.refused.insert((at, member), (fleet.round - 1, true));
        if live_tenure {
            let serving = live[at].as_mut().expect("the boot tenure");
            serving.duty_exit = Some(crate::host::Exit::Deposed);
            fleet.send(live, at, 2, Purpose::Neighbour);
        } else {
            fleet.send(live, at, 2, Purpose::Background);
            let serving = live[at].take().expect("the boot tenure");
            fleet.cells[at].close(&serving, true);
        }
        let in_flight = |fleet: &Fleet<'_>| fleet.flights.iter().filter(|get| get.at == at).count();
        assert_eq!(in_flight(fleet), 1, "the GET is in flight");
        let (round, settled) = (fleet.round, fleet.neighbours.len());
        let due = fleet.refused_due().expect("the queued incarnation is due");
        assert_eq!(due, (at, member, true));
        fleet.rerun_refused(live, slots, due)?;
        assert_eq!(fleet.cells[at].holder, member, "H1 holds s5");
        let mut gets = fleet.neighbours[settled..].iter();
        met = Some(Incarnated {
            turns: fleet.round - round,
            in_flight: in_flight(fleet),
            served: gets.any(|get| get.at == at && get.served),
            deposed: fleet.deposed.contains(&(at, owner)),
        });
        Ok(())
    });
    ran.expect("a run inside the limits");
    met.expect("the incarnation returned")
}

/// A process's next incarnation starts once the GETs in flight to a live tenure it may depose have their outcomes
/// (`Fleet::restart_by`), as a takeover does. With a GET in flight to the boot tenure of s5's owner, which awaits
/// its teardown, H1's queued incarnation takes fleet turns until that tenure served the GET with its bytes, and no
/// GET is in flight to the cell when the incarnation deposes the tenure. Control of the wait's condition: with no
/// tenure in the cell, the boot tenure dropped and a background GET to it still listed, the incarnation takes no
/// turn and leaves the GET listed, which the fleet's next turn settles interrupted.
#[test]
fn a_next_incarnation_waits_for_the_gets_in_flight_to_the_live_tenure_it_deposes() {
    let live = incarnated_beside_a_get(true);
    assert!(live.turns > 0, "the incarnation took no turn: {live:?}");
    let settled = Incarnated {
        turns: live.turns,
        in_flight: 0,
        served: true,
        deposed: true,
    };
    assert_eq!(live, settled, "a GET to a live tenure");
    let dropped = Incarnated {
        turns: 0,
        in_flight: 1,
        served: false,
        deposed: false,
    };
    assert_eq!(incarnated_beside_a_get(false), dropped, "no live tenure");
}

/// What a report cut to fewer shards and as many shard rows reads from the host rules.
enum Cut {
    /// A run whose reconcilers run. Cut to fewer shard rows it fails by its settled rows, one a shard of the run,
    /// which the dependency-fault judgment reads behind the witnesses. With its settled rows cut to the kept shard
    /// rows as well the judgment passes its rows, and the named witness, which reads the cut row, is unreached.
    Repairs(&'static str),
    /// A run with no reconciler, which holds no settled row: the named witness, which reads the cut row, is
    /// unreached.
    Unrun(&'static str),
    /// An unknown-reply run, which has no reconciler and names no witness that reads the cut row. Its fault is the
    /// duty shard's, so the host rules fail the cut by its shard rows ahead of crediting the fault.
    Faulted,
    /// `Stalled` removes the stalled shard's row from an impairment run.
    Stalled,
}

/// A report cut to fewer shards and as many shard rows holds its shape's rows (`oracles::listed`), so the host
/// rules build its witnesses ahead of the dependency-fault judgment, with one rule of the cut in front of them,
/// the unknown-reply cell's below. A witness that reads a shard's row finds none at a place the cut removed, and
/// reads as unreached:
/// s2's takeover of the quorum loss, the reclaimed attach of the closed attach's cell, the spare's service of
/// the earlier format's s3, the rerun of the duty cell in the two regression scenarios and the namespace
/// scenario, and the recovery of the handed shard in the handoffs, the planned ones and a withdrawn transfer's
/// included. Each case holds its witness unreached as the host rules' verdict (`Cut`). An unknown-reply cell's
/// witnesses read the duties and the hosts' log, and its fault is the duty shard's: cut below that shard's row
/// it fails by its shard rows (`oracles::SHARD_ROWS`), and cut to five rows, which keeps the row, it passes. The
/// earlier format's, the planned handoffs' and the withdrawn transfer's cuts also drop the histories of the cut
/// shards: with those histories the checkpoint rule fails the report ahead of the witnesses. An impairment
/// scenario's cut removes the stalled shard's row, so the missing-row rule (`hosts::UNROWED`) fails the report
/// before and after the settled rows are cut.
#[test]
fn a_report_cut_to_fewer_shards_and_rows_reads_the_witness_of_the_cut_row_unreached() {
    use super::handoff_faults::HandoffFault;
    let withdrawn = Config::handoff_fault(1, HandoffFault::TransferRefused);
    let mut cells = vec![
        (Config::impaired(1), false, 3, Cut::Stalled),
        (Config::impaired_brief(1), false, 3, Cut::Stalled),
        (
            Config::quorum_loss(1),
            false,
            hosts::QUORUM_CELL,
            Cut::Repairs(hosts::TAKEOVERS),
        ),
        (
            Config::attach_closed(1),
            false,
            hosts::ATTACH_CELL,
            Cut::Repairs(hosts::ATTACH_CLOSED),
        ),
        (
            Config::earlier_format(1, false),
            true,
            hosts::FAULTED,
            Cut::Repairs(hosts::SPARE_SERVED),
        ),
        (
            Config::earlier_format(1, true),
            true,
            hosts::FAULTED,
            Cut::Repairs(hosts::SPARE_SERVED),
        ),
        (
            Config::handoff(1),
            false,
            5,
            Cut::Repairs(hosts::TARGET_SERVED),
        ),
        (
            Config::handoff_ended(1),
            false,
            5,
            Cut::Repairs(hosts::DESIGNATED_RECOVERED),
        ),
        (
            Config::planned_handoff(1),
            true,
            2,
            Cut::Repairs(hosts::HANDOFF_TARGET_SERVED),
        ),
        (
            Config::planned_handoff_ended(1),
            true,
            2,
            Cut::Repairs(hosts::DESIGNATED_RECOVERED),
        ),
        (
            withdrawn,
            true,
            2,
            Cut::Repairs(hosts::RESTART_AFTER_WITHDRAWAL),
        ),
        (
            Config::page_regressed(1),
            false,
            hosts::DUTY_CELL,
            Cut::Unrun(hosts::REGRESSION_RERAN),
        ),
        (
            Config::record_regressed(1),
            false,
            hosts::DUTY_CELL,
            Cut::Unrun(hosts::REGRESSION_RERAN),
        ),
        (
            Config::record_namespace(1),
            false,
            hosts::DUTY_CELL,
            Cut::Unrun(hosts::NAMESPACE_RERAN),
        ),
    ];
    let unknown = hosts::Unknown::all().into_iter();
    cells.extend(unknown.map(|cell| {
        let config = Config::store_unknown(1, cell);
        (config, false, hosts::DUTY_CELL, Cut::Faulted)
    }));
    for (config, unrecorded, absent, cut) in cells {
        let report = run_shared(&config).expect("a run inside the limits");
        let id = report.config.scenario;
        assert_eq!(hosts::expected(&report), Verdict::Pass, "{id:?}");
        let rows: Vec<u32> = (report.shards.iter())
            .map(|shard| shard.placement.shard.get())
            .collect();
        for keep in 1..=absent {
            let mut short = report.clone();
            short.config.shape.shards = keep as u32;
            short.shards.truncate(keep);
            for cut in keep as u32 + 1..=rows.len() as u32 {
                for tenure in hosts::publishers(&short, cut) {
                    hosts::carry_publish(&mut short, cut, tenure, None);
                }
            }
            if unrecorded {
                let histories = &mut short.evidence.histories;
                histories.retain(|(shard, _)| shard.get() as usize <= keep);
                let lost = short.volumes.lost.iter_mut();
                lost.filter(|shard| **shard as usize > keep)
                    .for_each(|shard| *shard = 1);
            }
            assert!(oracles::listed(&short), "{id:?} {keep}");
            let expected = match cut {
                Cut::Repairs(witness) => {
                    let at = format!("settled rows {rows:?} of {keep} shards");
                    let unsettled = Verdict::Fail(oracles::SHARD_ROWS, at);
                    assert_eq!(hosts::expected(&short), unsettled, "{id:?} {keep}");
                    short.evidence.settled.truncate(keep);
                    Verdict::Unrun(witness)
                }
                Cut::Unrun(witness) => Verdict::Unrun(witness),
                Cut::Faulted => {
                    let at = format!("missing duty shard {}", hosts::DUTY_SHARD);
                    Verdict::Fail(oracles::SHARD_ROWS, at)
                }
                Cut::Stalled => {
                    let at = format!("a stalled volume of shard {}", absent + 1);
                    let unrowed = Verdict::Fail(hosts::UNROWED, at);
                    assert_eq!(hosts::expected(&short), unrowed, "{id:?} {keep}");
                    short.evidence.settled.truncate(keep);
                    unrowed
                }
            };
            assert_eq!(hosts::expected(&short), expected, "{id:?} {keep}");
        }
        // The cut that keeps the duty shard's row and drops the rows above it.
        if matches!(cut, Cut::Faulted) {
            let keep = absent + 1;
            let mut kept = report.clone();
            kept.config.shape.shards = keep as u32;
            kept.shards.truncate(keep);
            assert!(
                report.shards.len() > keep,
                "{id:?}: no row above the duty shard's"
            );
            assert!(oracles::listed(&kept), "{id:?} {keep}");
            assert_eq!(hosts::expected(&kept), Verdict::Pass, "{id:?} {keep}");
        }
    }
}

/// The stuck-enrollment judgment (`oracles::enroll_verdict`) reads the waiting shard's row by its place, inside
/// the dependency-fault judgment. The judgment of the store windows stands ahead of it: the stuck host's window
/// fires once the attach of the waiting shard is recorded, which that judgment reads from the same row
/// (`holds_from`), so a report that holds no row at that place holds a window that no trigger fired. The
/// stuck-enrollment report cut below the waiting shard, with as many shard rows and settled rows, holds its rows
/// and fails that rule at the stuck host's window, as the judgment's verdict and as the host rules', and its
/// witnesses return.
#[test]
fn a_stuck_enrollment_report_cut_below_the_waiting_shard_fails_the_unfired_rule_ahead_of_that_shard_s_row()
 {
    use super::degraded::{STUCK_CELL, STUCK_HOST};
    let report = run_shared(&Config::enroll_outage(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let reach = super::faults::Reach::Listed(vec![STUCK_HOST as u32]);
    let mut windows = report.degraded.windows.iter();
    let window = (windows.find(|window| window.reach == reach)).expect("the stuck host's window");
    let (action, fired, episode) = (&window.action, window.fired, window.episode);
    let at = format!("{action:?} fired {fired}: episode {episode}");
    let unfired = Verdict::Fail(oracles::UNFIRED, at);
    for keep in 1..=STUCK_CELL {
        let mut short = report.clone();
        short.config.shape.shards = keep as u32;
        short.shards.truncate(keep);
        short.evidence.settled.truncate(keep);
        assert!(oracles::listed(&short), "{keep}");
        assert_eq!(oracles::degraded(&short), Some(unfired.clone()), "{keep}");
        assert!(!oracles::enroll_outage_witnesses(&short).is_empty());
        assert_eq!(hosts::expected(&short), unfired, "{keep}");
    }
}

/// The row of a shard number stands at that number's place among the report's shard rows, and a number the
/// report holds no row at has none: shard 0, and the number above the last row.
#[test]
fn the_row_of_a_shard_number_the_report_holds_no_row_at_is_none() {
    let report = run_shared(&Config::six(1)).expect("a run inside the limits");
    let rows = report.shards.len() as u32;
    for shard in 1..=rows {
        let row = hosts::row_of(&report, shard).expect("a row of the shard");
        assert_eq!(row.placement.shard.get(), shard);
    }
    assert!(hosts::row_of(&report, 0).is_none());
    assert!(hosts::row_of(&report, rows + 1).is_none());
}

fn h0_lost_beside_a_stray(crash: bool, stray: bool) -> Report {
    let mut script = match crash {
        true => Scenario::HostLoss.episodes(false),
        false => Scenario::OwnerPause.episodes(false),
    };
    let at_the_loss = |episode: Episode| Episode {
        trigger: Trigger::When(hosts::acknowledged_on_h0),
        ..episode
    };
    if stray {
        let attached = Scenario::ForeignAttach.episodes(false).into_iter();
        script.extend(attached.map(at_the_loss));
    }
    scripted(&Config::foreign_attach(1), script)
}

fn ends_of_h0_on_s0(report: &Report) -> Vec<crate::failover::zone_loop::actuate::Verdict> {
    use crate::failover::zone_loop::plan::Step;
    let s0 = report.shards[0].placement.shard.get();
    let of_h0 = |stepped: &&super::reconcile::Stepped| matches!(stepped.step, Step::End { shard, host, .. } if shard.get() == s0 && host.get() == H0);
    (report.recon.outcomes.iter().filter(of_h0))
        .map(|stepped| stepped.verdict)
        .collect()
}

fn sent_nothing(report: &Report, shard: u32) {
    let attempts = report.hosts.takeovers.iter();
    for attempt in attempts.filter(|attempt| attempt.shard == shard) {
        let wrote = attempt.consumed.as_ref().and_then(|of| of.wrote.as_ref());
        assert!(attempt.refused.is_some(), "a standby takes the shard over");
        assert!(
            wrote.is_none(),
            "the takeover's write went out: {attempt:?}"
        );
        assert!(
            attempt.commands.is_empty(),
            "a command went out: {attempt:?}"
        );
    }
}

fn fired_over(report: &Report) -> Vec<crate::failover::report::alarm_tests::Fired> {
    let (inputs, refused) = super::alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "{}", report.summary());
    super::alarms::fired(&crate::failover::report::alarm_tests::catalog(), &inputs)
}

#[test]
fn a_stray_attachment_at_a_paused_owner_s_loss_holds_its_end_and_the_owner_s_return_withdraws_under_its_pages()
 {
    use crate::failover::zone_loop::actuate::{Reason, Verdict as Step};
    let report = h0_lost_beside_a_stray(false, true);
    let s0 = report.shards[0].placement.shard.get();
    let ends = ends_of_h0_on_s0(&report);
    assert!(
        !ends.contains(&Step::Advance),
        "the End of H0's attach: {ends:?}"
    );
    assert!(
        ends.contains(&Step::Alarm(Reason::Foreign)),
        "the End's stop: {ends:?}"
    );
    let tried = report.hosts.takeovers.iter();
    assert!(tried.filter(|attempt| attempt.shard == s0).count() > 0);
    sent_nothing(&report, s0);
    let retired = (report.duties.exits.iter())
        .any(|(at, _, exit, _)| *at == s0 && matches!(exit, crate::host::Exit::Retire(_)));
    assert!(retired, "H0's tenure of s0 withdraws with its flip request");
    let fired = super::alarms::rows(&fired_over(&report));
    for row in [
        "enumeration-foreign",
        "retirement-requested",
        "fence-foreign",
    ] {
        assert!(fired.contains(row), "{row}: {fired:?}");
    }
    let clean = h0_lost_beside_a_stray(false, false);
    assert!(ends_of_h0_on_s0(&clean).contains(&Step::Advance));
    assert!(taken(&clean).iter().any(|(shard, _)| *shard == s0));
}

#[test]
fn a_stray_attachment_at_a_crashed_owner_s_loss_fires_fence_foreign_and_a_crash_with_none_reads_it_silent()
 {
    use crate::failover::report::status::{ALARMS, Alarmed, StatusReader};
    use crate::failover::zone_loop::actuate::{Reason, Verdict as Step};
    let report = h0_lost_beside_a_stray(true, true);
    let s0 = report.shards[0].placement.shard.get();
    let ends = ends_of_h0_on_s0(&report);
    assert!(
        !ends.contains(&Step::Advance),
        "the End of H0's attach: {ends:?}"
    );
    assert!(ends.contains(&Step::Alarm(Reason::Foreign)), "{ends:?}");
    sent_nothing(&report, s0);
    let slot = (ALARMS.iter()).position(|reason| *reason == Alarmed::Foreign);
    let slot = slot.expect("the table lists the foreign label");
    let mut reader = StatusReader::default();
    let statuses = (report.alarm_log.sealed.iter())
        .filter(|sealed| sealed.source == super::alarms::Source::Status);
    let mut counted = statuses.filter_map(|sealed| {
        let accepted = reader.accept(
            &sealed.bytes,
            crate::failover::report::status::tests::key_of,
        );
        let part = accepted.ok()?.zones.into_iter().next()?;
        Some((sealed.at_us, part.events.alarms[slot]))
    });
    let first = counted.find(|(_, count)| *count > 0);
    let (counted_at, _) = first.expect("a status counts the End's stop");
    let fired = fired_over(&report);
    let first_firing = (fired.iter()).find(|fired| fired.row == "fence-foreign");
    let fired_at = first_firing.expect("fence-foreign fires").at_us;
    assert_eq!(
        fired_at, counted_at,
        "the row fires on the status that first counts the stop"
    );
    let clean = h0_lost_beside_a_stray(true, false);
    assert!(ends_of_h0_on_s0(&clean).contains(&Step::Advance));
    assert!(taken(&clean).iter().any(|(shard, _)| *shard == s0));
    let silent = super::alarms::rows(&fired_over(&clean));
    assert!(!silent.contains("fence-foreign"), "{silent:?}");
}

/// `config`'s fleet with each host of `holds` crashed at round `at` for two rounds and that many of its next
/// shard-record writes timed out uncommitted.
fn held(config: &Config, at: u64, holds: &[(usize, usize)]) -> Report {
    let _guards = guards(config);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    for &(host, writes) in holds {
        fleet.faults.push(Episode {
            trigger: Trigger::AtTime(at),
            scope: vec![host],
            action: Action::Crash,
            heal: Some(2),
        });
        for _ in 0..writes {
            fleet.faults.push(Episode {
                trigger: Trigger::AtTime(at),
                scope: vec![host],
                action: Action::StoreWrite(Arm::Timeout { commit: false }),
                heal: None,
            });
        }
    }
    fleet.play_script(draws).expect("a run inside the limits")
}

fn held_shards(report: &Report) -> Vec<(u32, u64)> {
    (report.hosts.held.iter())
        .map(|&(_, host, shard)| (shard, host))
        .collect()
}

/// On `small`, H3 stands by for shards 1 and 2, H5 for shard 3 and H0 for shard 4.
#[test]
fn two_hosts_held_on_an_unknown_bump_that_stand_by_for_each_other_are_each_taken_over() {
    let config = Config::unknown_bump(1);
    let alone = held(&config, 0, &[]);
    assert_eq!(taken(&alone), [(4, H0)]);
    let fired = alone.hosts.fired[0].expect("H3's crash fired");
    let both = held(&config, fired, &[(0, 3)]);
    assert_eq!(held_shards(&both), [(1, H0), (2, H0), (3, H0), (4, H3)]);
    assert_eq!(taken(&both), [(1, H3), (2, H3), (3, H5), (4, H0)]);
    let one = held(&config, fired, &[(0, 1)]);
    assert_eq!(held_shards(&one), [(1, H0), (4, H3)]);
    assert_eq!(
        taken(&one),
        [(1, H3), (4, H0)],
        "the shards 2 and 3 that H0 serves keep their owner"
    );
}

/// `Config::settle` runs `small` under one reconciler with no fault of its own.
#[test]
fn two_hosts_held_on_an_unknown_bump_that_stand_by_for_each_other_settle_under_a_reconciler() {
    let config = Config::settle(1);
    let alone = held(&config, 30, &[(3, 1)]);
    assert_eq!(held_shards(&alone), [(4, H3)]);
    assert_eq!(taken(&alone), [(4, H0)]);
    assert_eq!(alone.credit(), Verdict::Pass, "H3 alone holds");
    let both = held(&config, 30, &[(3, 1), (0, 3)]);
    assert_eq!(held_shards(&both), [(1, H0), (2, H0), (3, H0), (4, H3)]);
    assert_eq!(both.credit(), Verdict::Pass, "H0 and H3 hold");
    assert_eq!(taken(&both), [(1, H3), (2, H3), (3, H5), (4, H0)]);
}

fn held_cut(config: &Config, at: u64, lost: u64, cut: Option<(u64, u64)>) -> Report {
    let _guards = guards(config);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let crash = |host: usize, at: u64, heal: Option<u64>| Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![host],
        action: Action::Crash,
        heal,
    };
    fleet.faults.push(crash(0, at, Some(2)));
    fleet.faults.push(Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![0],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
    });
    fleet.faults.push(crash(3, at + lost, None));
    if let Some((from, rounds)) = cut {
        fleet.faults.push(Episode {
            trigger: Trigger::AtTime(from),
            scope: vec![0],
            action: Action::Drop(vec![5]),
            heal: Some(rounds),
        });
    }
    fleet.play_script(draws).expect("a run inside the limits")
}

#[test]
fn a_cut_between_a_declared_host_and_a_standby_moves_no_shard_the_host_serves() {
    let config = Config::unknown_bump(1);
    let alone = held(&config, 0, &[]);
    let fired = alone.hosts.fired[0].expect("H3's crash fired");
    let served = |report: &Report| -> Vec<(u32, u64)> {
        (taken(report).into_iter())
            .filter(|&(shard, _)| shard != 4)
            .collect()
    };
    let kept = held_cut(&config, fired, 4, None);
    assert_eq!(held_shards(&kept), [(1, H0), (4, H3)]);
    assert_eq!(served(&kept), [], "no cut");
    let cut = held_cut(&config, fired, 4, Some((fired + 100, 3)));
    assert_eq!(held_shards(&cut), [(1, H0), (4, H3)]);
    assert_eq!(served(&cut), [], "a cut of three rounds");
    assert_eq!(taken(&kept), [(4, H0)], "H0 takes the shard H3 held");
    assert_eq!(taken(&cut), [(4, H0)]);
}

fn taker_holds(config: &Config, at: u64, also: Option<usize>, again: u64) -> Report {
    let _guards = guards(config);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let crash = |host: usize, at: u64| Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![host],
        action: Action::Crash,
        heal: Some(2),
    };
    let write = |host: usize, at: u64| Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![host],
        action: Action::StoreWrite(Arm::Timeout { commit: false }),
        heal: None,
    };
    for (host, writes) in [(0, 3)].into_iter().chain(also.map(|host| (host, 1))) {
        fleet.faults.push(crash(host, at));
        for _ in 0..writes {
            fleet.faults.push(write(host, at));
        }
    }
    fleet.faults.push(crash(0, again));
    fleet.faults.push(write(0, again));
    fleet.play_script(draws).expect("a run inside the limits")
}

fn owners_of(report: &Report, shard: u32) -> Vec<u64> {
    let histories = report.evidence.histories.iter();
    let mut owners: Vec<u64> = histories
        .filter(|(_, versions)| versions[0].shard.get() == shard)
        .flat_map(|(_, versions)| versions.iter().map(|record| record.owner.get()))
        .collect();
    owners.dedup();
    owners
}

#[test]
fn a_standby_that_holds_shards_of_its_own_and_then_the_shard_it_took_is_taken_over_once_more() {
    let config = Config::unknown_bump(1);
    let fired = held(&config, 0, &[]).hosts.fired[0].expect("H3's crash fired");
    let alone = taker_holds(&config, fired, None, fired + 40);
    assert_eq!(
        held_shards(&alone),
        [(1, H0), (2, H0), (3, H0), (4, H3), (4, H0)]
    );
    assert_eq!(owners_of(&alone, 4), [H3, H0], "no reconciler");
    assert_eq!(taken(&alone), [(1, H3), (2, H3), (3, H5), (4, H0)]);

    let config = Config::settle(1);
    let settled = taker_holds(&config, 30, Some(3), 120);
    assert_eq!(
        held_shards(&settled),
        [(1, H0), (2, H0), (3, H0), (4, H3), (4, H0)]
    );
    let owners = owners_of(&settled, 4);
    assert_eq!(owners[..2], [H3, H0]);
    assert_eq!(owners.len(), 3, "one takeover from H0: {owners:?}");
    assert!(![H0, H3].contains(&owners[2]), "{owners:?}");
    let again = (4, owners[2]);
    assert_eq!(taken(&settled), [(1, H3), (2, H3), (3, H5), (4, H0), again]);
    let failed: Vec<&str> = (settled.verdicts.named().into_iter())
        .filter(|(_, verdict)| **verdict != Verdict::Pass)
        .map(|(name, _)| name)
        .collect();
    assert_eq!(failed, [""; 0]);
    assert_eq!(
        settled.credit().rule(),
        Some(hosts::FIXPOINT),
        "the loop's work on the second hold runs into the settle phase"
    );
}

#[test]
fn a_host_held_on_an_unknown_bump_takes_the_shards_of_an_owner_that_is_lost() {
    let config = Config::unknown_bump(1);
    let fired = held(&config, 0, &[]).hosts.fired[0].expect("H3's crash fired");
    let _guards = guards(&config);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.faults.push(Episode {
        trigger: Trigger::AtTime(fired),
        scope: vec![0],
        action: Action::Crash,
        heal: None,
    });
    let report = fleet.play_script(draws).expect("a run inside the limits");
    assert_eq!(held_shards(&report), [(4, H3)]);
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
}

#[test]
fn a_stall_that_ends_as_its_holder_returns_parks_each_process_of_the_host_once() {
    let stall = Episode {
        trigger: Trigger::AtTime(59),
        scope: Vec::new(),
        action: Action::Stall(1),
        heal: Some(55),
    };
    let crash = Episode {
        trigger: Trigger::AtTime(93),
        scope: vec![0],
        action: Action::Crash,
        heal: Some(21),
    };
    let report = scripted(&Config::settle(1), vec![stall, crash]);
    let parks = report.hosts.parks.iter();
    let mut parked: Vec<(u64, u32)> = parks.map(|park| (park.host, park.shard)).collect();
    parked.sort_unstable();
    assert_eq!(parked, [(H0, 1), (H0, 2), (H0, 3)]);
}
