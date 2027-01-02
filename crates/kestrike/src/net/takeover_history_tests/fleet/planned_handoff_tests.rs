//! The planned handoff on `small`: the production gate admits a planned handoff, the deploy phase hands the sealed
//! transfer request to the outgoing owner, and that owner's planned-request driver writes the transfer.

use super::hosts::{self, HANDED, HANDOFF_ADMITTED};
use super::oracles::REFUSED;
use super::volume_tests::{passing, passing_and_replayed};
use super::*;
use crate::failover::rollout::State;
use crate::failover::zone_loop::directory::DirectoryState;

const H0: u64 = 1001;
const H5: u64 = 1006;
const S3: u32 = HANDED as u32 + 1;

/// The blocker of each takeover of `report`'s run whose own period was refused and ended its process for a
/// rerun, as the period's shard, host and blocker in the order the fleet logged the periods: the list the fleet
/// keeps beside its host log (`Fleet::takeover_blockers`), read where the host loop ended in a second run of the
/// report's configuration, which returns that report. The row of such a period reads no refusal in the report
/// once the process's next incarnation acquired a tenure, so the report alone names no blocker for it.
fn refused_takeovers(report: &Report) -> Vec<(u32, u64, String)> {
    let config = &report.config;
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _guards = guards(config);
    let mut refused = Vec::new();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        let rows = &fleet.log.takeovers;
        let kept = fleet.takeover_blockers.iter();
        refused = kept
            .map(|(row, blocker)| (rows[*row].shard, rows[*row].host, blocker.clone()))
            .collect();
        Ok(())
    });
    assert_eq!(
        ran.as_ref(),
        Ok(report),
        "the second run reads another report"
    );
    refused
}

/// H0's takeover of the handed shard behind a transfer that named a target which never served it, over the
/// passing `report` of the scenario's run. The record's first version behind the transfer that names H0 owner, the
/// takeover's write, stands one attempt above the transfer's. The takeover's period issues one reservation
/// command, its first Report, and no Register or preempt, and its own refusal names `Holder`: the fleet keeps
/// that blocker beside its host log, while the period's row reads no refusal, since the process's next
/// incarnation acquired the tenure. That tenure, H0's last recovery of the shard, and the record's last version
/// stand two attempts above the transfer's. The takeover's period is the last of H0's periods on the shard, and
/// each period ahead of it is a wait at the fence: its row reads `Stopped` and no command.
fn h0_takes_the_shard_back_one_attempt_above_the_transfer_and_serves_it_two_above(report: &Report) {
    let (_, versions) = &report.evidence.histories[HANDED];
    let at = (versions.iter()).position(|record| record.owner.get() == H5);
    let at = at.expect("a version naming the target owner");
    let transfer = versions[at].attempts;
    let taken = (versions[at..].iter()).find(|record| record.owner.get() == H0);
    let taken = taken.expect("a version naming the outgoing owner again");
    let last = versions.last().expect("the shard's last record");
    assert_eq!(
        (taken.attempts, last.attempts),
        (transfer + 1, transfer + 2),
        "{versions:?}"
    );
    let served = report.shards[HANDED].recoveries.last();
    let served = served.expect("H0's load");
    assert_eq!(
        (served.host.get(), served.tenure.a),
        (H0, 2 * u64::from(transfer + 2))
    );
    let periods: Vec<&hosts::Attempt> = (report.hosts.takeovers.iter())
        .filter(|attempt| (attempt.shard, attempt.host) == (S3, H0))
        .collect();
    let Some((period, waits)) = periods.split_last() else {
        panic!("no takeover period of H0 on shard {S3}");
    };
    let waited = |wait: &&hosts::Attempt| {
        wait.refused.as_deref() == Some("Stopped") && wait.commands.is_empty()
    };
    assert!(waits.iter().all(waited), "{periods:?}");
    assert_eq!(period.commands, ["report"], "{period:?}");
    assert_eq!(period.refused, None, "{period:?}");
    assert_eq!(refused_takeovers(report), [(S3, H0, "Holder".to_owned())]);
}

/// After boot, the zone loop's deploy phase admits the controller's `Handoff` of shard 3, one of H0's three shards,
/// and delivers the sealed transfer request only to H0's tenure of shard 3. H0's serving duties drain, publish, seal,
/// certify, withdraw, write the transfer to H5, the shard's named standby, and stop. H5's standby wait reads the
/// record that names it owner and ends `Rerun(RoleChanged)`, and its next incarnation restarts the shard through the
/// lineage arm with its own bump and serves every object its sweep asks for. The generation and volume stay, the
/// loop enrolls a standby for the shard again, and the gate reads `Idle` once it graded the transfer healthy. H0's
/// two other shards keep their boot tenures and serve every GET drawn for them during the handoff (fleet oracle F7
/// over the planned exit).
#[test]
fn a_planned_handoff_moves_one_of_h0_s_shards_to_its_named_standby_while_its_other_shards_keep_serving()
 {
    a_planned_handoff_moves_one_of_h0_s_shards_to_its_named_standby_while_its_other_shards_keep_serving_on(1);
}

/// The standalone test runs these checks on root 1, and the scheduled zone case on root 2.
pub(super) fn a_planned_handoff_moves_one_of_h0_s_shards_to_its_named_standby_while_its_other_shards_keep_serving_on(
    root: u64,
) {
    let report = passing(&Config::planned_handoff(root));
    moved_to_its_named_standby(&report);
    // The plain run's directory lists every host active, and the admission's row reads the target so.
    let read = report.waves.transfers[0].target_state;
    assert_eq!(read, Some(DirectoryState::Active));
    // The target recovers from the checkpoint the outgoing duties published, which the World records as a cut of
    // its own, so F3 judges its retained set: the seeded objects outside the INVALIDATE, and the boot tenure's fill.
    assert_eq!(report.verdicts.retained, Verdict::Pass);
    let target = report.shards[HANDED].recoveries.last().unwrap();
    assert_eq!(target.sweep, Some((8, 8)));
}

/// The readings of a planned handoff that lands, over `report`, a run of the planned handoff whose credit passed,
/// read from the report alone, so a prepared run of the same scenario is held to them too. Three readings stay with
/// each history: the directory state its admission's row reads for the target, the verdict on the retained set,
/// which this scenario's credit reads only where it fails, and its own count of the target's sweep.
fn moved_to_its_named_standby(report: &Report) {
    let log = &report.waves;
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    assert_eq!(report.crashes, 0);
    let admitted: Vec<(u16, u64, u32)> = (log.admitted.iter())
        .map(|&(_, zone, host, shard)| (zone, host, shard))
        .collect();
    assert_eq!(admitted, [(1, H0, S3)]);
    let [transfer] = log.transfers[..] else {
        panic!("one admitted transfer: {log:?}");
    };
    assert_eq!((transfer.shard, transfer.from, transfer.to), (S3, H0, H5));
    let (handed, (stopped, _)) = (transfer.handed.unwrap(), transfer.stopped.unwrap());
    assert!(transfer.round < handed && handed < stopped, "{transfer:?}");
    let requests: Vec<(u64, u32, bool)> = (log.handed.iter())
        .map(|handed| (handed.host, handed.shard, handed.taken))
        .collect();
    assert_eq!(
        requests,
        [(H0, S3, true)],
        "one request, to the outgoing owner"
    );
    let shard = &report.shards[HANDED];
    let boot = shard.recoveries[0].tenure;
    let exits: Vec<_> = (report.duties.exits.iter())
        .map(|(of, tenure, exit, _)| (*of, *tenure, exit.clone()))
        .collect();
    assert_eq!(exits, [(S3, boot, crate::host::Exit::Stopped)]);
    // The stop is scripted for the tenure the transfer stopped: the same exit by the target's tenure fails the
    // duty-exit rule.
    assert_eq!(hosts::unscripted_exit(report), None);
    let mut successor = report.clone();
    successor.duties.exits[0].1 = shard.recoveries.last().unwrap().tenure;
    assert_ne!(successor.duties.exits[0].1, boot);
    let failed = hosts::unscripted_exit(&successor).expect("a failed verdict");
    assert_eq!(failed.rule(), Some(hosts::DUTY_EXIT));
    let (_, versions) = &report.evidence.histories[HANDED];
    let at = (versions.iter())
        .position(|record| record.owner.get() == H5)
        .expect("a version naming the target owner");
    let (outgoing, transferred, bumped) = (versions[at - 1], versions[at], versions[at + 1]);
    assert_eq!(
        (outgoing.owner.get(), outgoing.standby.map(|h| h.get())),
        (H0, Some(H5))
    );
    assert_eq!(
        (transferred.standby, transferred.attempts),
        (None, outgoing.attempts + 1),
        "the transfer writes the target owner one attempt higher"
    );
    assert_eq!(
        (bumped.owner.get(), bumped.attempts),
        (H5, transferred.attempts + 1),
        "the target's own bump opens its tenure"
    );
    // The report the loop read of the target states how the target took the shard: by a restart of its own that
    // completed through the lineage arm, at the tenure of its own bump.
    let own_bump = crate::oracle::Tenure {
        g: bumped.generation.get(),
        a: u64::from(bumped.attempts) * 2,
    };
    let Some((read, tenure, kind, outcome)) = transfer.recovered else {
        panic!(
            "no report the loop read of the target names a recovery kind at its tenure: {transfer:?}"
        );
    };
    assert_eq!(
        (tenure, kind, outcome),
        (
            own_bump,
            crate::failover::report::RecoveryKind::Lineage,
            Some(crate::failover::report::RecoveryOutcome::Completed)
        ),
        "the target's own bump, by its restart's lineage arm"
    );
    assert!(stopped < read, "{transfer:?}");
    let last = versions.last().unwrap();
    assert_eq!(last.owner.get(), H5);
    assert!(
        last.standby.is_some(),
        "the loop enrolls a standby again: {last:?}"
    );
    for version in versions {
        assert_eq!(
            (version.generation, version.active),
            (outgoing.generation, outgoing.active)
        );
    }
    let own = crate::net::ownership::session_of(boot.g as u32, boot.a as u32);
    assert!(
        (versions[..at].iter()).any(|v| (v.checkpoint).is_some_and(|named| named.session == own)),
        "the outgoing tenure publishes a checkpoint of its own session: {versions:?}"
    );
    let standby = reconcile::Repair::Need(crate::failover::standbys::Need::Standby);
    let designated = (report.recon.designations.iter())
        .find(|d| d.shard == S3 && d.repair == standby)
        .map(|d| d.round);
    assert!(designated.is_some(), "{:?}", report.recon.designations);
    // The gate keeps the handoff's slot while the loop enrolls a standby again: it reads `Held`, `Enrolling` after
    // the transfer, and `Idle` only after the designation.
    let after = |wanted: State, label: Option<&str>| {
        (log.states.iter())
            .find(|(round, zone, state, reason)| {
                *zone == 1
                    && *round > transfer.round
                    && *state == wanted
                    && label.is_none_or(|label| reason.as_deref() == Some(label))
            })
            .map(|(round, ..)| *round)
    };
    let (enrolling, idle) = (
        after(State::Held, Some("Enrolling")),
        after(State::Idle, None),
    );
    assert!(
        enrolling.is_some() && enrolling < idle && designated < idle,
        "{:?} against the designation at {designated:?}",
        log.states
    );
    // H5's wait ends once, at its role read after the sink handed the transfer, and the host log lists that
    // period's role change.
    let [wait] = &shard.wait_exits[..] else {
        panic!("one ended period of H5's wait: {:?}", shard.wait_exits);
    };
    let changed = crate::host::Exit::Rerun(crate::host::Rerun::RoleChanged);
    assert_eq!((wait.host, &wait.exit), (H5, &changed));
    assert!(handed <= wait.round, "{wait:?}");
    assert_eq!(report.hosts.role_changes, [(wait.round, S3, H5)]);
    assert!((report.volumes.arm.iter()).any(|&(of, host, _)| of == S3 && host == H5));
    let hosts: Vec<u64> = report
        .activated(shard.placement.shard)
        .iter()
        .map(|(_, host)| host.get())
        .collect();
    assert_eq!(hosts, [H0, H5]);
    let target = shard.recoveries.last().expect("H5's load");
    assert_eq!(target.host.get(), H5);
    assert!(
        target
            .sweep
            .is_some_and(|(of, served)| of > 0 && of == served),
        "{:?}",
        target.sweep
    );
    for other in [0, 1] {
        let neighbour = &report.shards[other];
        assert_eq!(
            neighbour.recoveries.len(),
            1,
            "shard {} keeps its boot tenure",
            other + 1
        );
        let (offered, served) = (neighbour.neighbour.offered, neighbour.neighbour.served);
        assert!(
            offered > 0 && served == offered,
            "shard {} serves the window's GETs",
            other + 1
        );
    }
    // The gate ends `Idle`: the zone's last logged state, so a halt behind the `Idle` the designation precedes fails
    // here.
    let last = (log.states.iter()).rfind(|(_, zone, ..)| *zone == 1);
    assert_eq!(
        last.map(|(_, _, state, _)| *state),
        Some(State::Idle),
        "{log:?}"
    );
    assert!(report.hosts.takeovers.is_empty() && report.hosts.parks.is_empty());
    assert!(report.hosts.handoffs.is_empty(), "the scripted episode ran");
    let volumes = &report.volumes;
    assert_eq!((volumes.calls, volumes.made, volumes.flipped), (0, 0, 0));
    assert_eq!(
        (
            report.evidence.volumes.flips,
            report.evidence.volumes.flip_requests
        ),
        (0, 0)
    );
}

/// Control of fleet oracle F7 over the planned exit: under `Plant::NeighborRefusal` at H0 the neighbour that the
/// window's first GET reaches refuses it, and the run fails the untouched-shard rule by name. The handoff itself
/// completes.
#[test]
fn control_a_planned_handoff_whose_neighbour_refuses_a_request_fails_the_untouched_rule() {
    let config = Config::planned_handoff(1).hostile(Plant::NeighborRefusal, 0);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(
        report.credit().rule(),
        Some(REFUSED),
        "{}",
        report.summary()
    );
    assert_eq!(
        REFUSED,
        "an untouched shard did not serve a request its object's bytes"
    );
    let [transfer] = report.waves.transfers[..] else {
        panic!("one admitted transfer: {:?}", report.waves);
    };
    assert!(transfer.stopped.is_some(), "{transfer:?}");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
}

/// Control of the handoff witness: under `Plant::RequestDropped` the sink drops the request and answers
/// `Delivered`. The outgoing owner keeps serving, the gate halts at its progress bound, and the run reads `Unrun` by
/// the handoff witness while every rule passes.
pub(super) fn a_planned_handoff_whose_request_is_removed_halts_and_reads_unrun_by_its_witness() {
    let config = Config::planned_handoff(1).hostile(Plant::RequestDropped, 0);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Unrun(HANDOFF_ADMITTED),
        "{}",
        report.summary()
    );
    assert_eq!(
        HANDOFF_ADMITTED,
        "witness planned-handoff-stopped-on-its-transfer missing"
    );
    assert!(report.waves.handed.is_empty() && report.duties.exits.is_empty());
    assert_eq!(report.shards[HANDED].recoveries.len(), 1);
    let last = report.waves.states.last().expect("the gate's states");
    assert_eq!(
        (last.2, last.3.as_deref()),
        (State::Halted, Some("ProgressUnverified"))
    );
}

/// The plain handoff's run on root 1 over a directory that lists H5, shard 3's named standby and the transfer's
/// target, `Draining` from the loop's first tick ([`Fleet::draining`]): the scenario's seeded fleet under its own
/// script, played under the guards a fleet run holds. The run marks its alarm log `scripted`, as the sibling host
/// tests mark a fleet they prepare by hand, so `alarms::verdict` reads it as a run with no expected set: the
/// scenario's expected set is stated for the plain run, and the alarm oracle is not judged here. Its report bears
/// the plain scenario's configuration and identity, which do not encode the named host: the test's name reproduces
/// the run, and a replay of its tape plays the plain scenario. The history and its controls read one run of the
/// test process, a run that stopped included, and each control alters a copy of the report this returns. The
/// calling thread's armed controls are refused ahead of the lookup, as a run refuses them.
///
/// # Panics
///
/// Where the seeding or the run returned a `Stopped`, and unless the run admitted one transfer whose row reads the
/// target `Draining` in the survey of the admitting tick: the witness that the run is a handoff to a draining
/// target, held here at each call for every reader of the report.
fn handed_to_a_draining_target() -> &'static Report {
    static RUN: DrainingRun = DrainingRun::new();
    read_through(&RUN)
}

/// The cache of the draining handoff's one run: its report, or how it stopped.
type DrainingRun = std::sync::OnceLock<Result<Report, Stopped>>;

/// [`handed_to_a_draining_target`] over `cache`: the calling thread's armed controls are refused first, a run fills
/// the cache only where it is empty, and the witness is held on the report the cache then holds. A refused caller
/// neither reads a filled cache nor fills an empty one.
fn read_through(cache: &DrainingRun) -> &Report {
    refuse_armed_controls();
    let run = cache.get_or_init(|| {
        let config = Config::planned_handoff(1);
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS)?;
        fleet.draining = vec![H5];
        fleet.alarms.scripted = true;
        let _guards = super::guards(&config);
        fleet.play_script(draws)
    });
    let report = run.as_ref().expect("a run inside the limits");
    let transfers = &report.waves.transfers;
    let read: Vec<_> = transfers.iter().map(|row| row.target_state).collect();
    assert_eq!(read, [Some(DirectoryState::Draining)], "{transfers:?}");
    report
}

/// The draining run refuses a caller that armed a plant of the planned exit machine, which the outgoing owner's
/// serving duties drive in the run, of the restart, whose lineage arm the target runs, or of one of four further
/// families that a fleet run reaches (the rollout gate, the serving duties' transfer controls, the owner's drain
/// and the deploy phase), by the guard's words for each and ahead of the cache. Each plant of the machine, the
/// restart's `NoLineage`, one plant of each further family and, with no plant, the owner drain's countdown to a
/// lost gate read are refused on an empty cache, which the refusal leaves empty, and on a cache that holds the
/// run's report. The test makes both caches, so the order of the tests decides nothing, and it catches each refusal
/// ahead of the control's clearing, so the control is cleared behind it. An unarmed caller reads the filled cache's
/// report.
#[test]
fn the_draining_run_refuses_an_armed_plant_of_six_listed_families_on_an_empty_and_on_a_filled_cache()
 {
    use crate::failover::planned::machine::tests as machine;
    use crate::failover::restart::tests as restart;
    use crate::failover::rollout::tests as rollout;
    use crate::failover::zone_loop::tests::deploy;
    use crate::host::duties::transfer_tests as transfer;
    use crate::net::owner_drain_tests as drain;
    // What a caller reads through `cache`: the report's summary, or the words it is refused by.
    let read = |cache: &DrainingRun| {
        let read = std::panic::AssertUnwindSafe(|| read_through(cache).summary());
        std::panic::catch_unwind(read).map_err(|refused| refused.downcast_ref::<String>().cloned())
    };
    type Read = Result<String, Option<String>>;
    type Caller = Box<dyn Fn(&DrainingRun) -> Read>;
    let mut callers: Vec<(String, Caller, &str)> = [
        machine::Plant::TransferBeforeCertify,
        machine::Plant::WaitOnBlockers,
        machine::Plant::OwnSuffixRequired,
    ]
    .into_iter()
    .map(|plant| {
        let caller: Caller = Box::new(move |cache| machine::with_plant(plant, || read(cache)));
        let refusal = "a planned exit machine plant is armed: true";
        (format!("the machine's {plant:?}"), caller, refusal)
    })
    .collect();
    let lineage = restart::Plant::NoLineage;
    callers.push((
        format!("the restart's {lineage:?}"),
        Box::new(move |cache| restart::with_plant(lineage, || read(cache))),
        "a restart plant is armed: true",
    ));
    let gate = rollout::Plant::BothInFlight;
    callers.push((
        format!("the rollout gate's {gate:?}"),
        Box::new(move |cache| rollout::with_plant(gate, || read(cache))),
        "a rollout gate plant is armed: true",
    ));
    let emit = transfer::Plant::EmitAfterTransfer;
    callers.push((
        format!("the transfer's {emit:?}"),
        Box::new(move |cache| transfer::with_plant(emit, || read(cache))),
        "a serving duties transfer control is armed: true",
    ));
    let fills = drain::Plant::FillsAdmitted;
    callers.push((
        format!("the owner drain's {fills:?}"),
        Box::new(move |cache| drain::with_plant(fills, || read(cache))),
        "an owner drain plant is armed: true",
    ));
    callers.push((
        "the owner drain's countdown to a lost gate read".to_string(),
        Box::new(move |cache| {
            drain::lose_at_gate_read(1);
            let caught = read(cache);
            drain::lose_at_gate_read(0);
            caught
        }),
        "an owner drain plant is armed: true",
    ));
    let retired = deploy::Plant::RetiredKept;
    callers.push((
        format!("the deploy phase's {retired:?}"),
        Box::new(move |cache| deploy::with_plant(retired, || read(cache))),
        "a deploy phase plant is armed: true",
    ));
    let armed = || {
        [
            machine::armed(),
            restart::armed(),
            rollout::armed(),
            transfer::armed(),
            drain::armed(),
            deploy::armed(),
        ]
    };
    let clean = handed_to_a_draining_target();
    for (plant, caller, refusal) in &callers {
        let named = Err(Some(refusal.to_string()));
        let empty = DrainingRun::new();
        assert_eq!(caller(&empty), named, "{plant}, an empty cache");
        assert_eq!(empty.get(), None, "{plant}: the refusal fills no cache");
        let filled = DrainingRun::from(Ok(clean.clone()));
        assert_eq!(caller(&filled), named, "{plant}, a filled cache");
        assert_eq!(armed(), [false; 6], "{plant} is cleared");
        assert_eq!(read_through(&filled), clean);
    }
}

/// The source files of the four families whose readers joined [`LISTED_CONTROLS`], relative to the crate's source
/// root: each holds its family's thread-local cells and the reader `armed` beside them.
const FAMILY_SOURCES: [&str; 5] = [
    "failover/rollout_tests/mod.rs",
    "failover/zone_loop_tests/deploy.rs",
    "host/duties_roll_tests.rs",
    "host/duties_transfer_tests.rs",
    "net/owner_drain_tests.rs",
];

/// The thread-local cells of [`FAMILY_SOURCES`] that their file's reader `armed` does not read, each by its file,
/// its name and its kind in one word. A `count` is bumped by the code under test or by a harness for a case to
/// read. A `record` holds a value that the code under test or a harness leaves for a case to read. A `script` is an
/// input of the file's own test harness, which alone reads it. A `listed` cell is a switch that another entry's
/// reader reads: the serving duties' `armed` reads the stopped open. A `switch` changes what production code does
/// and stands off the guard's list.
const UNREAD_CELLS: &[(&str, &str, &str)] = &[
    ("failover/rollout_tests/mod.rs", "CHANGED", "record"),
    ("failover/rollout_tests/mod.rs", "ORDERS", "count"),
    ("failover/rollout_tests/mod.rs", "WALKS", "count"),
    ("failover/rollout_tests/mod.rs", "LISTINGS", "count"),
    ("failover/zone_loop_tests/deploy.rs", "STEPS", "count"),
    ("host/duties_roll_tests.rs", "STARTED", "record"),
    ("host/duties_roll_tests.rs", "STARTS", "count"),
    ("host/duties_roll_tests.rs", "STOPPED_OPEN", "listed"),
    ("host/duties_roll_tests.rs", "RESUMED", "record"),
    ("host/duties_roll_tests.rs", "RESUMES", "count"),
    ("host/duties_roll_tests.rs", "LEAST_US", "script"),
    ("host/duties_transfer_tests.rs", "CRASH_AT", "script"),
    ("host/duties_transfer_tests.rs", "BOUND", "record"),
    ("host/duties_transfer_tests.rs", "FLIP_AT", "script"),
    ("host/duties_transfer_tests.rs", "CERTIFY_PAST", "script"),
    ("host/duties_transfer_tests.rs", "STOP_AT", "script"),
    ("host/duties_transfer_tests.rs", "PASS_WALKS", "record"),
    ("host/duties_transfer_tests.rs", "OWN_PUBLICATION", "script"),
    ("host/duties_transfer_tests.rs", "BUSY_SEAL", "script"),
    ("host/duties_transfer_tests.rs", "FREEZE_AT", "script"),
    ("host/duties_transfer_tests.rs", "HOLD_CLOCK", "script"),
    ("host/duties_transfer_tests.rs", "MARKS", "record"),
    ("host/duties_transfer_tests.rs", "VOLUME_GATE", "script"),
    ("host/duties_transfer_tests.rs", "GATED", "script"),
    ("host/duties_transfer_tests.rs", "OUTAGE", "script"),
    ("host/duties_transfer_tests.rs", "DOWN", "script"),
    ("host/duties_transfer_tests.rs", "VOLUME_DOWN", "script"),
    ("host/duties_transfer_tests.rs", "SHARD_DOWN", "script"),
    (
        "host/duties_transfer_tests.rs",
        "FILL_AFTER_RESUME",
        "script",
    ),
    ("host/duties_transfer_tests.rs", "SERVES_ON", "script"),
    ("host/duties_transfer_tests.rs", "GETS_ON", "script"),
    ("host/duties_transfer_tests.rs", "READS_LESS", "script"),
    ("host/duties_transfer_tests.rs", "CLOCK_READS", "script"),
    ("host/duties_transfer_tests.rs", "LARGE_FILL", "script"),
    ("host/duties_transfer_tests.rs", "LARGE_FILLED", "record"),
    ("host/duties_transfer_tests.rs", "LARGE_REFUSED", "record"),
    ("host/duties_transfer_tests.rs", "GATE_SEALED", "script"),
    ("host/duties_transfer_tests.rs", "GATED_TURNS", "count"),
    ("host/duties_transfer_tests.rs", "PARKED_END", "record"),
    ("host/duties_transfer_tests.rs", "END_OUTCOME", "record"),
    ("host/duties_transfer_tests.rs", "PROBE", "script"),
    ("host/duties_transfer_tests.rs", "SEALED_FOR", "record"),
    ("net/owner_drain_tests.rs", "COVER_SCANS", "count"),
    ("net/owner_drain_tests.rs", "ROWS_ENDED", "count"),
    ("net/owner_drain_tests.rs", "LEFT_OPEN", "count"),
];

/// The names of the cells that the `thread_local!` blocks of `text` declare, in the text's order.
fn declared_cells(text: &str) -> Vec<&str> {
    let mut cells = Vec::new();
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("thread_local! {") {
            inside = true;
        } else if line == "}" {
            inside = false;
        } else if inside {
            let item = line.split_once("static ").filter(|(ahead, _)| {
                ahead.is_empty() || (ahead.starts_with("pub") && ahead.ends_with(' '))
            });
            if let Some((name, _)) = item.and_then(|(_, cell)| cell.split_once(':')) {
                cells.push(name);
            }
        }
    }
    cells
}

/// The names in capitals that the body of the reader `armed` of `text` holds, or `None` where the text holds no
/// such reader. The body runs from the reader's first line to the next line that is `}` alone at the margin.
fn cells_read(text: &str) -> Option<Vec<&str>> {
    let opens = |line: &&str| line.ends_with(" fn armed() -> bool {");
    let body = text.lines().skip_while(|line| !opens(line)).skip(1);
    let mut body = body.take_while(|line| *line != "}").peekable();
    body.peek()?;
    let capital = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    let names = body.flat_map(|line| line.split(move |c: char| !capital(c)));
    Some(names.filter(|name| name.len() > 1).collect())
}

/// What the families' sources hold against the stated list, one line a finding: a family source that the walk did
/// not find or that holds no reader, a declared cell that neither its file's reader reads nor [`UNREAD_CELLS`]
/// names, and an entry of that list that names no declared cell, a cell that the reader reads, or a kind outside
/// the list's five words.
fn unregistered_cells(sources: &[(String, String)]) -> Vec<String> {
    let mut findings = Vec::new();
    for family in FAMILY_SOURCES {
        let text = sources.iter().find(|(path, _)| path == family);
        let Some(read) = text.and_then(|(_, text)| cells_read(text)) else {
            findings.push(format!("{family}: no source with a reader `armed`"));
            continue;
        };
        let declared = declared_cells(&text.expect("a source with a reader").1);
        let stated = |cell: &str| {
            let entry = |&(file, name, _): &(&str, &str, &str)| file == family && name == cell;
            UNREAD_CELLS.iter().any(entry)
        };
        for &cell in &declared {
            if !read.contains(&cell) && !stated(cell) {
                findings.push(format!(
                    "{family}: the reader `armed` reads no {cell} and the stated list names none"
                ));
            }
        }
        for &(_, cell, kind) in UNREAD_CELLS.iter().filter(|(file, ..)| *file == family) {
            if !declared.contains(&cell) || read.contains(&cell) {
                findings.push(format!(
                    "{family}: the stated list names {cell}, which is undeclared or read by `armed`"
                ));
            }
            if !["count", "record", "script", "listed", "switch"].contains(&kind) {
                findings.push(format!("{family}: {cell} is stated as `{kind}`"));
            }
        }
    }
    findings
}

/// Every thread-local cell of the four families' sources is registered: its file's reader `armed`, which stands
/// behind an entry of [`LISTED_CONTROLS`], reads it, or [`UNREAD_CELLS`] names it with its kind. A new switch of
/// such a family therefore fails here until its reader reads it, which is what makes a fleet run refuse it. The
/// case walks the crate's sources as they stand on disk. Its control lays one unread cell into the deploy phase's
/// source, beside the family's plant, and reads that one finding.
#[test]
fn each_thread_local_cell_of_a_listed_family_is_read_by_its_reader_or_stated_by_name() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    for dir in [
        "failover/rollout_tests",
        "failover/zone_loop_tests",
        "host",
        "net",
    ] {
        crate::oracle::guard_tests::sources(&root, &root.join(dir), &mut sources);
    }
    sources.retain(|(path, _)| FAMILY_SOURCES.contains(&path.as_str()));
    assert_eq!(unregistered_cells(&sources), Vec::<String>::new());
    let deploy = "failover/zone_loop_tests/deploy.rs";
    let plant = "    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };\n";
    let unread = "    static UNREAD: Cell<bool> = const { Cell::new(false) };\n";
    for (path, text) in &mut sources {
        if path == deploy {
            assert!(text.contains(plant), "premise: the deploy phase's plant");
            *text = text.replacen(plant, &format!("{plant}{unread}"), 1);
        }
    }
    assert_eq!(
        unregistered_cells(&sources),
        [format!(
            "{deploy}: the reader `armed` reads no UNREAD and the stated list names none"
        )]
    );
}

/// A planned handoff whose target the directory lists `Draining` is admitted, and the target serves exactly the
/// membership the outgoing tenure acknowledged at its withdrawal: every acknowledged FILL in full (fleet oracle F3)
/// and no object an acknowledged INVALIDATE covers. A sweep's GET that served such an object would count as a stale
/// hit in the host log and enter the shard's history as a hit, which the verdict on the retained set judges; the
/// history holds that count at zero and that verdict to a pass. The deploy gate's view of a tick leaves out a
/// retired host alone, so the zone loop's tick over the fleet's directory admits the handoff of shard 3 to H5 as it
/// admits the plain one, and the admission's row holds the witness: the state `Draining` that the admitting tick's
/// survey read for H5. Every reading of a handoff that lands (`moved_to_its_named_standby`) holds on this run, the
/// standby the loop enrolls again and the gate's last state, `Idle`, included.
///
/// The membership is counted from the outgoing tenure's acknowledged mutations and from no sweep
/// ([`held_to_the_acknowledged_membership`]): the seeded objects, less the one its acknowledged INVALIDATE covers,
/// plus its acknowledged FILL. The fleet's own sweep sends a GET of every object of the shard's world, the
/// invalidated one included, and counts the filled object eligible only where the cut the recovering tenure names
/// holds it, so a target whose cut lacks the FILL counts one object fewer eligible and still serves all it counts;
/// holding H5's sweep to that count fails such a target.
///
/// The admission is shown at the zone loop's tick over the fleet's directory. The history does not show that the
/// gate reads the directory state.
#[test]
fn a_planned_handoff_to_a_target_the_directory_lists_draining_is_admitted_and_the_target_serves_exactly_the_acknowledged_membership()
 {
    let report = handed_to_a_draining_target();
    let lines = || report.lines().join("\n");
    assert_eq!(report.credit(), Verdict::Pass, "{}", lines());
    moved_to_its_named_standby(report);
    let [transfer] = report.waves.transfers[..] else {
        panic!("one admitted transfer: {:?}", report.waves);
    };
    let shard = &report.shards[HANDED];
    let (stopped, boot) = transfer.stopped.expect("the outgoing tenure's end");
    assert_eq!(boot, shard.recoveries[0].tenure, "the boot tenure's end");
    assert_eq!(report.duties.torn, [(S3, boot, true)]);
    let [wait] = &shard.wait_exits[..] else {
        panic!("one ended period of H5's wait: {:?}", shard.wait_exits);
    };
    let Some((recovered, ..)) = transfer.recovered else {
        panic!("H5's recovery: {transfer:?}");
    };
    let started = recovered - shard.recoveries[1].rounds;
    assert!(
        stopped <= wait.round && wait.round < started,
        "{transfer:?} against {wait:?} and H5's recovery, which starts at round {started}"
    );
    assert_eq!(report.hosts.stale_hits, 0, "{}", lines());
    assert_eq!(report.verdicts.retained, Verdict::Pass);
    let held = held_to_the_acknowledged_membership(report);
    assert_eq!(held, Verdict::Pass, "{}", lines());
}

/// The rule [`held_to_the_acknowledged_membership`] fails a report by. It states invariant I3 for a transfer that
/// lands (the direction's item E5, recovery event R7): after a planned handoff, the successor serves exactly the
/// membership that was eligible at the withdrawal. The fleet's judgment holds no rule of this text: its sweep counts
/// from the cut the recovering tenure names, so it passes a sweep that agrees with a cut that lacks a FILL.
const OFF_MEMBERSHIP: &str =
    "the target's sweep is not the membership the outgoing tenure acknowledged at its withdrawal";

/// Holds the target's sweep in `report` to the membership the outgoing tenure acknowledged at its withdrawal. The
/// target's sweep is that of the handed shard's last recovery where the host of that recovery is the one the
/// report's one transfer names its target; a report whose last recovery is another host's holds no sweep of the
/// target, whatever that recovery swept. The count is taken from the report's configuration and acknowledged
/// mutations and from no sweep: the seeded objects, less the one the acknowledged INVALIDATE covers, plus the
/// acknowledged FILL. The verdict fails by [`OFF_MEMBERSHIP`], with the sweep and that count, where the target
/// swept nothing, counted another number of objects eligible or served another number of them with their exact
/// bytes.
///
/// # Panics
///
/// Unless every boot tenure acknowledged its workload, one FILL of a new object and the INVALIDATE of its first
/// seeded object, and the report lists no other INVALIDATE of the shard. The boot workload ran before the hosts
/// started, and so before the controller queued the handoff.
fn held_to_the_acknowledged_membership(report: &Report) -> Verdict {
    let shard = &report.shards[HANDED];
    assert_eq!(report.duties.acknowledged as usize, report.shards.len());
    assert_eq!(shard.invalidated, BTreeSet::from([BOOT_INVALIDATE]));
    let seeded = u32::from(report.config.shape.objects);
    let expected = seeded - shard.invalidated.len() as u32 + 1;
    let target = match report.waves.transfers[..] {
        [transfer] => Some(transfer.to),
        _ => None,
    };
    let sweep = (shard.recoveries.last())
        .filter(|recovery| Some(recovery.host.get()) == target)
        .and_then(|recovery| recovery.sweep);
    match sweep == Some((expected, expected)) {
        true => Verdict::Pass,
        false => Verdict::Fail(OFF_MEMBERSHIP, off_membership(sweep, expected)),
    }
}

/// Where [`OFF_MEMBERSHIP`] fails: the handed shard, the target's sweep and the acknowledged count.
fn off_membership(sweep: Option<(u32, u32)>, expected: u32) -> String {
    format!("shard {S3} swept {sweep:?} against {expected} acknowledged")
}

/// The copy keeps the run's own per-shard history judgment, so a control on it shows the report-level rule and
/// the credit, and not the cell's account check on an altered sweep.
fn with_the_target_s_sweep(report: &Report, altered: fn(u32) -> (u32, u32)) -> (Report, u32) {
    let mut copy = report.clone();
    let target = (copy.shards[HANDED].recoveries.last_mut()).expect("H5's load");
    assert_eq!(target.host.get(), H5);
    let (count, served) = target.sweep.expect("the target's sweep");
    assert_eq!(count, served, "the target served its whole sweep");
    target.sweep = Some(altered(count));
    copy.verdicts = copy.judged();
    (copy, count)
}

/// Control of the history's own count of the membership, on the draining handoff's own report: a copy that holds the
/// target's sweep one object below that count in both members of its pair, as the sweep of a target whose cut lacks
/// the acknowledged FILL leaves it, since such a sweep counts the filled object out and serves all it counts. The
/// fleet's verdict on the retained set and its credit pass the copy, and its target-served witness holds on it;
/// [`held_to_the_acknowledged_membership`] fails the copy by its rule, with the lowered sweep and the count, where
/// it passes the unaltered report. The copy alters a report and plants no defect in a run. It keeps the run's own
/// per-shard history judgment, so the control shows the report-level rule and the credit, and not the cell's
/// account check on a lowered sweep.
#[test]
fn control_a_draining_target_s_sweep_one_below_the_acknowledged_membership_passes_the_fleet_s_judgment_and_fails_the_count()
 {
    let report = handed_to_a_draining_target();
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!(report.judged(), report.verdicts);
    assert_eq!(held_to_the_acknowledged_membership(report), Verdict::Pass);
    let (lacking, count) = with_the_target_s_sweep(report, |count| (count - 1, count - 1));
    let summary = lacking.summary();
    assert_eq!(lacking.verdicts.retained, Verdict::Pass, "{summary}");
    assert_eq!(lacking.credit(), Verdict::Pass, "{summary}");
    let witnesses = waves::handoff_witnesses(&lacking);
    let served = (true, hosts::HANDOFF_TARGET_SERVED);
    assert!(witnesses.contains(&served), "{witnesses:?}");
    let lowered = Some((count - 1, count - 1));
    assert_eq!(
        held_to_the_acknowledged_membership(&lacking),
        Verdict::Fail(OFF_MEMBERSHIP, off_membership(lowered, count)),
        "{summary}"
    );
    assert_eq!(
        OFF_MEMBERSHIP,
        "the target's sweep is not the membership the outgoing tenure acknowledged at its withdrawal"
    );
}

/// The count reads the sweep of the transfer's target and of no other recovery: a copy of the draining handoff's
/// report whose handed shard keeps its boot row alone, the outgoing owner's recovery, whose sweep reads the pair
/// the target's reads, fails the count by its rule with no sweep of the target, where the unaltered report
/// passes.
#[test]
fn a_report_cut_back_to_the_boot_row_holds_no_sweep_of_the_target_and_fails_the_count() {
    let report = handed_to_a_draining_target();
    assert_eq!(held_to_the_acknowledged_membership(report), Verdict::Pass);
    let mut cut = report.clone();
    let recoveries = &mut cut.shards[HANDED].recoveries;
    let (boot, target) = (recoveries[0], *recoveries.last().expect("H5's load"));
    assert_eq!((boot.host.get(), target.host.get()), (H0, H5));
    assert_eq!(boot.sweep, target.sweep, "one pair in both rows");
    let (count, _) = target.sweep.expect("the target's sweep");
    recoveries.truncate(1);
    assert_eq!(
        held_to_the_acknowledged_membership(&cut),
        Verdict::Fail(OFF_MEMBERSHIP, off_membership(None, count))
    );
}

/// Control of the stale-hit side of "exactly", on the draining handoff's own report: a copy with one stale hit
/// planted in its host log, the count of a sweep's GET that served an object an acknowledged INVALIDATE covers,
/// fails the fleet's judgment by the stale-hit rule, where the unaltered report passes it.
#[test]
fn control_a_stale_hit_planted_in_the_draining_handoff_s_report_fails_the_stale_hit_rule() {
    let report = handed_to_a_draining_target();
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let mut stale = report.clone();
    stale.hosts.stale_hits += 1;
    assert_eq!(
        stale.credit().rule(),
        Some(hosts::STALE_HIT),
        "{}",
        stale.summary()
    );
    assert_eq!(
        hosts::STALE_HIT,
        "a later tenure served an object an acknowledged INVALIDATE covered"
    );
}

/// Control of the retained side of "exactly", on the draining handoff's own report: a copy that holds the target's
/// sweep one object short, in the shard's recovery row,
/// with its verdicts judged again as the run judges them, fails the fleet's judgment by the rule on a retained entry
/// that was not served. The unaltered report passes the verdict on the retained set and, judged again, holds the
/// run's own verdicts. The copy's credit names that rule ahead of the target-served witness, which its recovery row
/// no longer gives.
#[test]
fn control_the_draining_target_s_sweep_one_short_fails_the_retained_rule_when_the_verdicts_are_judged_again()
 {
    let report = handed_to_a_draining_target();
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    // The scenario's credit reads the verdict on the retained set only where it fails, so the unaltered report's
    // pass is held here by hand.
    assert_eq!(
        report.verdicts.retained,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(report.judged(), report.verdicts);
    let (short, count) = with_the_target_s_sweep(report, |count| (count, count - 1));
    let at = format!("shard {S3} served {} of {count}", count - 1);
    let witnesses = waves::handoff_witnesses(&short);
    let unserved = (false, hosts::HANDOFF_TARGET_SERVED);
    assert!(witnesses.contains(&unserved), "{witnesses:?}");
    assert_eq!(
        short.verdicts.retained,
        Verdict::Fail(oracles::UNSERVED, at)
    );
    assert_eq!(
        short.credit().rule(),
        Some(oracles::UNSERVED),
        "{}",
        short.summary()
    );
    assert_eq!(
        oracles::UNSERVED,
        "a retained entry was not served its exact bytes at the recovered tenure"
    );
}

/// The id of the catalog's record of the draining handoff.
const DRAINING_RECORD: &str = "planned-handoff-to-a-draining-target-is-admitted-and-the-target-serves-exactly-the-acknowledged-membership";

/// The catalog's record of the draining handoff, by [`DRAINING_RECORD`].
fn draining_record() -> &'static serde_json::Value {
    use crate::net::terminal_tests::OBLIGATIONS;
    let records = (OBLIGATIONS["records"].as_array()).expect("the catalog's records");
    (records.iter())
        .find(|record| record["id"] == DRAINING_RECORD)
        .expect("the record")
}

/// The `invariant` of the catalog's record of the draining handoff.
fn draining_invariant() -> &'static str {
    (draining_record()["invariant"].as_str()).expect("the record's invariant")
}

/// The words the record's class opens with.
const CLASS: &str = "CLASS: a simulation result of one fleet history on its named root, root 1 of the small layout, serial";

/// The headings of the clauses behind the class, in the record's order.
const CLAUSES: [&str; 3] = ["READS:", "FAILS:", "LIMITS:"];

/// The words that open the clause naming the assumptions, which stands last.
const ASSUMPTIONS: &str = " ASSUMPTIONS, none read as established: ";

/// The assumptions the record names: the two premises of the fence, the durability of the checkpoint and the
/// suffix, and the two gates of the deployment assumption.
const ASSUMED: [&str; 5] = [
    "END-foreign",
    "NEW-EXCLUSION",
    "DURABLE",
    "HOST-GATE",
    "STANDBY-GATE",
];

/// Reads the `invariant` of the draining handoff's record and says what it lacks, the first lack it meets. The text
/// opens with [`CLASS`]. Each heading of [`CLAUSES`] follows as a whole word, in order, and each clause holds a word
/// or more between its heading and the next heading, the last one before the assumptions clause. That clause names
/// each of [`ASSUMED`] as a whole identifier, a run of letters, digits, hyphens and underscores: `HOLD-UNTIL-DURABLE`
/// holds the letters of `DURABLE` and names another rule.
fn holds_its_class_clauses_and_assumptions(invariant: &str) -> Result<(), String> {
    let (stated, assumed) = invariant
        .split_once(ASSUMPTIONS)
        .ok_or("no clause names the assumptions")?;
    if !stated.starts_with(CLASS) {
        return Err("the text does not open with the class's words".to_string());
    }
    let words: Vec<&str> = stated.split_whitespace().collect();
    let (mut open, mut rest) = ("CLASS:", words.as_slice());
    for heading in CLAUSES {
        let at = (rest.iter().position(|word| *word == heading))
            .ok_or_else(|| format!("the heading {heading} does not follow {open}"))?;
        if at == 0 {
            return Err(format!("the clause {open} holds no text"));
        }
        (open, rest) = (heading, &rest[at + 1..]);
    }
    if rest.is_empty() {
        return Err(format!("the clause {open} holds no text"));
    }
    let part_of_a_name = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    for name in ASSUMED {
        if !assumed
            .split(|c| !part_of_a_name(c))
            .any(|word| word == name)
        {
            return Err(format!("the assumptions clause does not name {name}"));
        }
    }
    Ok(())
}

/// The catalog's record of the draining handoff cites that history as its one test and its three controls, each
/// with its rule's text, the control of the count as its third row, and its `invariant` states its class, its
/// readings, how it fails and its limits, each clause with text, and then names its assumptions under one clause
/// that reads none as established: END-foreign, NEW-EXCLUSION, DURABLE and the deployment assumption with its two
/// gates, each as a whole name. The catalog's own checks pass a record that cites no test and one whose
/// `invariant` names no assumption, so both are held here.
#[test]
fn the_draining_handoff_s_record_cites_its_history_and_controls_and_names_its_class_and_its_assumptions()
 {
    use crate::net::terminal_tests::{OBLIGATIONS, record_controls, record_tests};
    const HISTORY: &str = "net::takeover_history_tests::fleet::planned_handoff_tests::a_planned_handoff_to_a_target_the_directory_lists_draining_is_admitted_and_the_target_serves_exactly_the_acknowledged_membership";
    const STALE: &str = "net::takeover_history_tests::fleet::planned_handoff_tests::control_a_stale_hit_planted_in_the_draining_handoff_s_report_fails_the_stale_hit_rule";
    const SHORT: &str = "net::takeover_history_tests::fleet::planned_handoff_tests::control_the_draining_target_s_sweep_one_short_fails_the_retained_rule_when_the_verdicts_are_judged_again";
    const COUNT: &str = "net::takeover_history_tests::fleet::planned_handoff_tests::control_a_draining_target_s_sweep_one_below_the_acknowledged_membership_passes_the_fleet_s_judgment_and_fails_the_count";
    assert_eq!(
        record_tests(&OBLIGATIONS, DRAINING_RECORD),
        BTreeSet::from([HISTORY])
    );
    assert_eq!(
        record_controls(&OBLIGATIONS, DRAINING_RECORD),
        BTreeSet::from([
            (STALE, hosts::STALE_HIT),
            (SHORT, oracles::UNSERVED),
            (COUNT, OFF_MEMBERSHIP)
        ])
    );
    let record = draining_record();
    assert_eq!(record["job"], "workspace");
    // The record's text counts three controls and names the count control last, and a set passes a repeated row and
    // another order, so the count of the rows and the last row are held beside the set.
    let rows = (record["controls"].as_array()).expect("the record's controls");
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[2]["test"], COUNT, "the count control");
    assert_eq!(rows[2]["violation"], OFF_MEMBERSHIP, "the count control");
    let invariant = draining_invariant();
    assert_eq!(
        holds_its_class_clauses_and_assumptions(invariant),
        Ok(()),
        "{invariant}"
    );
}

/// The reading of the record's `invariant` fails two alterations of the record's own text, each by its own words.
/// The first replaces `DURABLE` with `HOLD-UNTIL-DURABLE`, the name of another rule, so the clause still holds the
/// letters of the assumption and no longer names it. The second removes the body of the FAILS clause and keeps the
/// three headings in their order. The unaltered text passes the reading.
#[test]
fn a_record_that_names_another_rule_for_durable_or_leaves_a_clause_with_no_text_fails_the_reading_of_its_invariant()
 {
    let invariant = draining_invariant();
    assert_eq!(holds_its_class_clauses_and_assumptions(invariant), Ok(()));
    // The record names DURABLE once, in its assumptions clause, so the replacement alters that one name.
    assert_eq!(invariant.matches("DURABLE").count(), 1, "{invariant}");
    let renamed = invariant.replace("DURABLE", "HOLD-UNTIL-DURABLE");
    assert_eq!(
        holds_its_class_clauses_and_assumptions(&renamed),
        Err("the assumptions clause does not name DURABLE".to_string())
    );
    let (before, behind) = (invariant.split_once(" FAILS: ")).expect("the clause FAILS");
    let (body, behind) = (behind.split_once(" LIMITS: ")).expect("the clause LIMITS");
    // The removed body held text, and the altered text keeps the heading of LIMITS a whole word behind FAILS.
    assert!(body.split_whitespace().next().is_some(), "{invariant}");
    let emptied = format!("{before} FAILS: LIMITS: {behind}");
    assert_eq!(
        holds_its_class_clauses_and_assumptions(&emptied),
        Err("the clause FAILS: holds no text".to_string())
    );
}

/// Shard 3's transfer names H5 as owner while H5's attach entry is ended. H5 parks on `Local(Ended)`, the loop
/// designates H0 for the fresh need because the planner ranks a host with a live attach first, and H0's takeover is
/// refused `Holder` one attempt above the transfer's; H0's same-host restart then serves the shard warm. The gate
/// halts with `Takeover`. The run replays its tape to an equal report, and the checks count that replay.
#[test]
fn a_planned_handoff_to_a_target_whose_attach_ends_parks_it_and_the_outgoing_owner_takes_the_shard_over_warm()
 {
    a_planned_handoff_to_a_target_whose_attach_ends_parks_it_and_the_outgoing_owner_takes_the_shard_over_warm_on(1);
}

/// The standalone test runs these checks on root 1, and the scheduled zone case on root 2.
pub(super) fn a_planned_handoff_to_a_target_whose_attach_ends_parks_it_and_the_outgoing_owner_takes_the_shard_over_warm_on(
    root: u64,
) {
    let before = replays();
    let report = passing_and_replayed(&Config::planned_handoff_ended(root));
    assert_eq!(replays(), before + 1, "the ended handoff's replay");
    assert_eq!(report.verdicts.settles, Verdict::Pass);
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    let [transfer] = report.waves.transfers[..] else {
        panic!("one admitted transfer: {:?}", report.waves);
    };
    assert_eq!((transfer.shard, transfer.from, transfer.to), (S3, H0, H5));
    assert!(transfer.stopped.is_some(), "{transfer:?}");
    let shard = &report.shards[HANDED];
    let exits: Vec<_> = (report.duties.exits.iter())
        .map(|(of, tenure, exit, _)| (*of, *tenure, exit.clone()))
        .collect();
    assert_eq!(
        exits,
        [(S3, shard.recoveries[0].tenure, crate::host::Exit::Stopped)]
    );
    let (_, versions) = &report.evidence.histories[HANDED];
    let at = (versions.iter())
        .position(|record| record.owner.get() == H5)
        .expect("a version naming the target owner");
    assert_eq!(
        versions[at].standby, None,
        "the transfer names the ended target"
    );
    let last = versions.last().unwrap();
    assert_eq!(
        (last.owner.get(), last.generation),
        (H0, versions[0].generation)
    );
    assert!(last.standby.is_some(), "{last:?}");
    let parks = &report.hosts.parks;
    assert_eq!(parks.len(), 1, "{parks:?}");
    let park = &parks[0];
    assert_eq!((park.shard, park.host), (S3, H5));
    assert_eq!(
        park.exit,
        crate::host::Exit::Refused(crate::host::Refusal::Restart(
            crate::failover::restart::Check::Local(crate::failover::restart::Local::Ended)
        ))
    );
    assert!(park.commands.is_empty(), "{park:?}");
    let (_, left) = park.left.clone().expect("the park ends at the takeover");
    assert_eq!(
        left,
        Some(crate::host::Exit::Rerun(crate::host::Rerun::RoleChanged))
    );
    assert!(
        !(report.hosts.held.iter()).any(|&(_, host, of)| host == H5 && of == S3),
        "{:?}",
        report.hosts.held
    );
    let fresh = reconcile::Repair::Need(crate::failover::standbys::Need::Fresh);
    let designated = (report.recon.designations.iter())
        .find(|d| d.shard == S3 && d.repair == fresh)
        .expect("a fresh-host designation of shard 3");
    assert_eq!(
        (designated.host, designated.attached),
        (H0, true),
        "the fresh need prefers the host with a live attach, the outgoing owner"
    );
    assert_eq!(
        report.hosts.nominations, 0,
        "the takeover starts at the mark"
    );
    assert!(hosts::marked(&report, S3, H5));
    let taken: Vec<(u32, u64)> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    assert_eq!(taken, [(S3, H0)]);
    h0_takes_the_shard_back_one_attempt_above_the_transfer_and_serves_it_two_above(&report);
    let recovered = shard.recoveries.last().expect("H0's load");
    assert_eq!(recovered.host.get(), H0);
    assert!(
        recovered
            .sweep
            .is_some_and(|(of, served)| of > 0 && of == served),
        "{:?}",
        recovered.sweep
    );
    for other in [0, 1] {
        assert_eq!(
            report.shards[other].recoveries.len(),
            1,
            "shard {}",
            other + 1
        );
    }
    let (_, zone, state, reason) = report
        .waves
        .states
        .last()
        .expect("the gate's states")
        .clone();
    assert_eq!(
        (zone, state, reason.as_deref()),
        (1, State::Halted, Some("Takeover"))
    );
}

#[test]
fn control_a_planned_handoff_to_an_ended_target_with_no_takeover_at_the_mark_leaves_its_shard_unsettled()
 {
    let config = Config::planned_handoff_ended(1).hostile(Plant::UnscaledGrace, HANDED as u32);
    let marked = run_shared(&config).expect("a run inside the limits");
    assert_eq!(
        marked.verdicts.settles,
        Verdict::Pass,
        "{}",
        marked.summary()
    );
    assert_eq!(marked.hosts.nominations, 0);
    let _no_retry = crate::host::recover::NoRetry::set();
    let report = super::run(&config).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Fail(super::oracles::UNSETTLED, format!("shard {S3}")),
        "{}",
        report.summary()
    );
    assert_eq!(
        super::oracles::UNSETTLED,
        "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound"
    );
    assert!(report.hosts.takeovers.is_empty());
    assert!((report.hosts.parks.iter()).all(|park| park.left.is_none()));
}

/// One fault cell of the planned handoff on `root`, and its outcome. In every cell the shard keeps its generation and
/// volume, and no volume flips. In every cell but the unread takeover, the run earns credit with the cell's witnesses.
/// The unread takeover's run earns no credit: it reaches its two other witnesses and reads unrun by the witness
/// `target-takeover-unread-by-the-loop`, which it leaves missing. In every cell but the unread takeover, H0's two
/// other shards keep their boot tenures and serve the window's GETs. A cell stopped before the withdrawal keeps H0's
/// boot tenure serving without an exit, restart or attempt bump. The refused request shows no exit status. Each of the
/// other four cells resumes for its stated reason; its reported exit statuses are `Received`, `Draining` or `Resumed`.
/// A cell stopped after the withdrawal exits once the record names the target, and
/// otherwise runs exactly one same-host restart and never resumes. A crash at a boundary before the transfer commits
/// ends in H0's one same-host restart, and one after it in H5's restart through the lineage arm. When the target dies
/// before its device steps, its crash's loss draws no GET for shard 3, whose owner withdrew, the loop designates H0
/// by the fresh-host path, H0's takeover is refused `Holder` one attempt above the transfer's and H0's same-host
/// restart serves the shard warm; every surviving host then keeps live hosts in two
/// partitions other than H5's, the detector's premise. Each cell's run replays its tape to an equal report. In every
/// cell but the unread takeover, the check also counts that replay.
pub(super) fn a_planned_handoff_fault_cell_ends_as_its_cell_states_on(
    root: u64,
    fault: super::handoff_faults::HandoffFault,
) {
    use super::handoff_faults::{Answered, Boundary, HandoffFault, Reply, Step};
    use crate::failover::planned::Binding;
    use crate::failover::report::{ExitStatus, Resume};
    if fault == HandoffFault::UnreadTakeover {
        return a_refused_transfer_s_target_takes_the_shard_over_behind_the_fence_on(root);
    }
    let name = fault.name();
    let before = replays();
    let report = passing_and_replayed(&Config::handoff_fault(root, fault));
    assert_eq!(replays(), before + 1, "{name}: the cell's replay");
    assert_eq!(report.verdicts.untouched, Verdict::Pass, "{name}");
    let (_, versions) = &report.evidence.histories[HANDED];
    let first = versions[0];
    for version in versions {
        assert_eq!(
            (version.generation, version.active),
            (first.generation, first.active),
            "{name}"
        );
    }
    let volumes = &report.volumes;
    assert_eq!((volumes.made, volumes.flipped), (0, 0), "{name}");
    assert_eq!(report.evidence.volumes.flips, 0, "{name}");
    for other in [0, 1] {
        let neighbour = &report.shards[other];
        assert_eq!(neighbour.recoveries.len(), 1, "{name}: shard {}", other + 1);
    }
    let shard = &report.shards[HANDED];
    let hosts: Vec<u64> = (shard.recoveries.iter()).map(|r| r.host.get()).collect();
    let boot = shard.recoveries[0].tenure;
    let last = *versions.last().unwrap();
    let statuses: Vec<ExitStatus> = (report.waves.exits.iter())
        .filter(|(_, of, _)| *of == S3)
        .map(|(.., status)| *status)
        .collect();
    let resumed = statuses
        .iter()
        .any(|status| matches!(status, ExitStatus::Resumed(_)));
    let requests: Vec<(u64, u64, u32)> = (report.waves.handed.iter())
        .map(|handed| (handed.round, handed.host, handed.shard))
        .collect();
    let resend = u64::from(super::waves::DEADLINE_US) / ROUND_US;
    match (fault, &requests[..]) {
        (HandoffFault::Refused, &[(first, H0, S3), (second, H0, S3)]) => {
            assert_eq!(second - first, resend, "{name}: {requests:?}");
        }
        (HandoffFault::Refused, _) => panic!("{name}: {requests:?}"),
        (_, requests) => assert!(matches!(requests, [(_, H0, S3)]), "{name}: {requests:?}"),
    }
    // The gate's last state. A drain that resumed is abandoned and the gate reads idle, as it does once it verified
    // the transfer that committed with an unknown answer. A handoff that gives the gate no positive evidence halts
    // it: at the progress bound for the refused request, the refused or lost transfer write and the crashed outgoing
    // process, and on the takeover no transfer explains when the target dies. In the unread takeover the takeovers
    // no transfer explains are those of H0's two other shards.
    let (_, _, state, reason) = (report.waves.states.last())
        .expect("the gate's states")
        .clone();
    let gate = match fault {
        HandoffFault::TargetDies => (State::Halted, "Takeover"),
        HandoffFault::TransferUnknown => (State::Idle, "NoWave"),
        HandoffFault::Refused => (State::Halted, "ProgressUnverified"),
        fault if fault.before() => (State::Idle, "NoWave"),
        _ => (State::Halted, "ProgressUnverified"),
    };
    assert_eq!((state, reason.as_deref()), (gate.0, Some(gate.1)), "{name}");
    let step = |step, reply, wrote| vec![Answered { step, reply, wrote }];
    let answered = match fault {
        HandoffFault::Unpublished
        | HandoffFault::StoreDown
        | HandoffFault::Crash(Boundary::FillsStopped) => step(Step::Publish, Reply::Unknown, false),
        HandoffFault::TransferRefused | HandoffFault::UnreadTakeover => {
            step(Step::Transfer, Reply::Refused, false)
        }
        HandoffFault::TransferLost | HandoffFault::Crash(Boundary::Withdrawn) => {
            step(Step::Transfer, Reply::Unknown, false)
        }
        HandoffFault::TransferUnknown => step(Step::Transfer, Reply::Unknown, true),
        HandoffFault::Crash(Boundary::Published) => step(Step::Publish, Reply::Committed, true),
        HandoffFault::Crash(Boundary::Certified) => step(Step::Certify, Reply::Committed, true),
        HandoffFault::Crash(Boundary::TransferSent) => step(Step::Transfer, Reply::Committed, true),
        HandoffFault::Refused
        | HandoffFault::Deadline
        | HandoffFault::StandbyChanged
        | HandoffFault::TargetDies => Vec::new(),
    };
    assert_eq!(report.waves.answered, answered, "{name}");
    let down = match fault {
        HandoffFault::StoreDown => super::handoff_faults::OUTAGE_ROUNDS,
        _ => 0,
    };
    assert_eq!(report.waves.down_rounds, down, "{name}");
    let bound = match fault {
        HandoffFault::Refused => vec![Binding::Stale; 2],
        _ => vec![Binding::Accept],
    };
    assert_eq!(report.waves.bound, bound, "{name}");
    // The fault witness reads another answer at the step, a write that reached the store or not against the cell's
    // statement, and a store-down cell whose store stayed up, as no fault met.
    let unmet = |altered: &Report| {
        let witnesses = super::waves::fault_witnesses(altered, fault);
        assert_eq!(witnesses[0], (false, hosts::FAULT_MET), "{name}");
    };
    if let Some(first) = answered.first() {
        let mut other = report.clone();
        other.waves.answered[0].reply = match first.reply {
            Reply::Unknown => Reply::Refused,
            _ => Reply::Unknown,
        };
        unmet(&other);
        let mut unwritten = report.clone();
        unwritten.waves.answered[0].wrote = !first.wrote;
        unmet(&unwritten);
    }
    if fault == HandoffFault::StoreDown {
        let mut up = report.clone();
        up.waves.down_rounds = 0;
        unmet(&up);
    }
    // The refusal witness requires the request and its resent copy, a `Stale` binding in the tenure's ledger for each.
    if fault == HandoffFault::Refused {
        let accepted = vec![Binding::Stale, Binding::Accept];
        let first = vec![Binding::Accept, Binding::Stale];
        let once = vec![Binding::Stale];
        for bound in [Vec::new(), vec![Binding::Accept], accepted, first, once] {
            let mut altered = report.clone();
            altered.waves.bound = bound;
            let witnesses = super::waves::fault_witnesses(&altered, fault);
            assert_eq!(
                witnesses,
                [(true, hosts::FAULT_MET), (false, hosts::REQUEST_REFUSED)],
                "{name}"
            );
        }
    }
    let exits: Vec<_> = (report.duties.exits.iter())
        .filter(|(of, ..)| *of == S3)
        .map(|(_, tenure, exit, _)| (*tenure, exit.clone()))
        .collect();
    let at_boot = versions[1].attempts;
    match fault {
        fault if fault.before() => {
            assert_eq!(hosts, [H0], "{name}: no restart and no takeover");
            assert!(
                exits.is_empty(),
                "{name}: the tenure keeps serving: {exits:?}"
            );
            assert_eq!(
                (last.owner.get(), last.attempts),
                (H0, at_boot),
                "{name}: no attempt consumed"
            );
            let drained = statuses.iter().all(|status| {
                matches!(
                    status,
                    ExitStatus::Received | ExitStatus::Draining | ExitStatus::Resumed(_)
                )
            });
            assert!(drained, "{name}: {statuses:?}");
            assert_eq!(
                resumed,
                fault != HandoffFault::Refused,
                "{name}: {statuses:?}"
            );
            // Each resume names the stop its cell injects.
            let reasons: Vec<Resume> = (statuses.iter())
                .filter_map(|status| match status {
                    ExitStatus::Resumed(reason) => Some(*reason),
                    _ => None,
                })
                .collect();
            let stop = super::waves::resume_of(fault);
            assert_eq!(reasons, Vec::from_iter(stop), "{name}");
            // The resume witness reads a resume for another reason as no resume of the cell.
            if let Some(reason) = stop {
                let other = match reason {
                    Resume::Deadline => Resume::Store,
                    _ => Resume::Deadline,
                };
                let mut relabeled = report.clone();
                for (.., status) in &mut relabeled.waves.exits {
                    if matches!(status, ExitStatus::Resumed(_)) {
                        *status = ExitStatus::Resumed(other);
                    }
                }
                let witnesses = super::waves::fault_witnesses(&relabeled, fault);
                assert_eq!(
                    witnesses,
                    [(true, hosts::FAULT_MET), (false, hosts::HANDOFF_RESUMED)],
                    "{name}: a resume for {other:?} is not the cell's"
                );
            }
        }
        HandoffFault::TransferRefused | HandoffFault::TransferLost => {
            assert!(!resumed, "{name}: no resume after the withdrawal");
            assert_eq!(hosts, [H0, H0], "{name}: one same-host restart");
            assert_eq!(
                exits,
                [(boot, crate::host::Exit::Rerun(crate::host::Rerun::Planned))],
                "{name}"
            );
            // The planned exit is scripted for the shard whose tenure took a request, and for no other: the same
            // exit on a shard the sink handed nothing, or with the request not taken, fails the duty-exit rule.
            assert_eq!(hosts::unscripted_exit(&report), None, "{name}");
            let mut elsewhere = report.clone();
            let exit = (elsewhere.duties.exits.iter_mut())
                .find(|(of, ..)| *of == S3)
                .unwrap();
            exit.0 = 1;
            let mut untaken = report.clone();
            untaken.waves.handed[0].taken = false;
            // The same exit by the successor tenure, which took no request.
            let mut successor = report.clone();
            let exit = (successor.duties.exits.iter_mut())
                .find(|(of, ..)| *of == S3)
                .unwrap();
            exit.1 = shard.recoveries[1].tenure;
            assert_ne!(exit.1, boot);
            for altered in [elsewhere, untaken, successor] {
                let failed = hosts::unscripted_exit(&altered).expect("a failed verdict");
                assert_eq!(failed.rule(), Some(hosts::DUTY_EXIT), "{name}");
            }
            assert_eq!(
                (last.owner.get(), last.attempts),
                (H0, at_boot + 1),
                "{name}"
            );
        }
        HandoffFault::TransferUnknown => {
            assert!(!resumed, "{name}: no resume after the withdrawal");
            assert_eq!(hosts, [H0, H5], "{name}: H0 exits and H5 restarts");
            assert_eq!(last.owner.get(), H5, "{name}");
            // The outgoing tenure learns of the committed transfer from a later read, which deposes it.
            assert_eq!(exits, [(boot, crate::host::Exit::Deposed)], "{name}");
        }
        HandoffFault::Crash(boundary) => {
            assert_eq!(report.crashes, 1, "{name}");
            assert!(!resumed, "{name}");
            let committed = boundary == Boundary::TransferSent;
            let successor = if committed { H5 } else { H0 };
            assert_eq!(hosts, [H0, successor], "{name}");
            assert_eq!(last.owner.get(), successor, "{name}");
            // The crash takes the outgoing process alone: the successor tenure's duties open over the store, as the
            // duties of every other tenure did.
            let recoveries: usize = (report.shards.iter()).map(|s| s.recoveries.len()).sum();
            assert_eq!(report.duties.opened as usize, recoveries, "{name}");
            if !committed {
                assert_eq!(last.attempts, at_boot + 1, "{name}: the own restart's bump");
            }
            // The cell's record versions up to its crash are the unfaulted handoff's on the same root, cut at the
            // cell's boundary, and the successor's bump follows. In the unfaulted handoff one write lies between the
            // Publish and the transfer, and the driver transfers only over its acknowledged certify, so the write
            // the certify cell crashes after is the certify.
            let unfaulted = passing(&Config::planned_handoff(root));
            let (_, plain) = &unfaulted.evidence.histories[HANDED];
            let publish = (plain.iter())
                .position(|v| v.checkpoint != plain[0].checkpoint)
                .unwrap();
            let transfer = plain.iter().position(|v| v.owner.get() == H5).unwrap();
            assert_eq!(transfer, publish + 2, "{name}: {plain:?}");
            let kept = match boundary {
                Boundary::FillsStopped => publish,
                Boundary::Published => publish + 1,
                Boundary::Certified | Boundary::Withdrawn => transfer,
                Boundary::TransferSent => transfer + 1,
            };
            assert_eq!(versions[..kept], plain[..kept], "{name}");
            assert_eq!(
                (versions[kept].owner.get(), versions[kept].attempts),
                (successor, versions[kept - 1].attempts + 1),
                "{name}: the successor's bump follows the crash"
            );
            let checkpoint = |record: &crate::failover::records::ShardRecord| record.checkpoint;
            let published = (versions.iter()).any(|v| checkpoint(v) != checkpoint(&versions[1]));
            let after_publish = matches!(
                boundary,
                Boundary::Published
                    | Boundary::Certified
                    | Boundary::Withdrawn
                    | Boundary::TransferSent
            );
            assert_eq!(
                published, after_publish,
                "{name}: the Publish committed or not"
            );
        }
        HandoffFault::TargetDies => {
            assert_eq!(report.crashes, 1, "{name}");
            // Neither loss of the run watches shard 3: the handoff's window lists it lost, and the crash's loss opens
            // after H0's tenure of it withdrew for the transfer, so no GET is drawn for it.
            let drawn: Vec<_> = (report.hosts.arrivals.iter())
                .filter(|(_, of, _)| *of == S3)
                .collect();
            assert!(
                drawn.is_empty(),
                "{name}: a GET was drawn for the withdrawn shard: {drawn:?}"
            );
            let at = (versions.iter()).position(|v| v.owner.get() == H5).unwrap();
            assert_eq!(versions[at].standby, None, "{name}: no standby recorded");
            let fresh = reconcile::Repair::Need(crate::failover::standbys::Need::Fresh);
            let designated = (report.recon.designations.iter())
                .find(|d| d.shard == S3 && d.repair == fresh)
                .expect("a fresh-host designation");
            assert_eq!((designated.host, designated.attached), (H0, true), "{name}");
            let taken: Vec<(u32, u64)> = (report.hosts.takeovers.iter())
                .filter(|attempt| attempt.refused.is_none())
                .map(|attempt| (attempt.shard, attempt.host))
                .collect();
            assert_eq!(taken, [(S3, H0)], "{name}");
            h0_takes_the_shard_back_one_attempt_above_the_transfer_and_serves_it_two_above(&report);
            assert_eq!(hosts, [H0, H0], "{name}: H5 never restarts");
            assert_eq!(exits, [(boot, crate::host::Exit::Stopped)], "{name}");
            let topology = super::topology::Topology::draw(
                &report.config.shape,
                &mut super::draws::Draws::record(root),
            )
            .expect("the run's layout");
            let lost = (topology.members.iter())
                .find(|m| m.host.get() == H5)
                .unwrap()
                .partition;
            for survivor in topology.members.iter().filter(|m| m.host.get() != H5) {
                let partitions: std::collections::BTreeSet<_> = (topology.members.iter())
                    .filter(|m| {
                        m.host != survivor.host && m.host.get() != H5 && m.partition != lost
                    })
                    .map(|m| m.partition.0)
                    .collect();
                assert!(partitions.len() >= 2, "{name}: {survivor:?}");
            }
        }
        _ => unreachable!(),
    }
}

/// The cell whose target dies before its device steps ends as it states on roots 8, 12 and 14. On each of them a
/// draw of the crash's GETs over all six shards names shard 3 for the first round of the loss, while H0's withdrawn
/// tenure of that shard still holds its slot of the live table.
#[test]
fn a_planned_handoff_whose_target_dies_ends_as_its_cell_states_on_roots_8_12_and_14() {
    for root in [8, 12, 14] {
        a_planned_handoff_fault_cell_ends_as_its_cell_states_on(
            root,
            super::handoff_faults::HandoffFault::TargetDies,
        );
    }
}

/// A crash of the outgoing process at a boundary of the planned handoff ends that process for its supervisor
/// at the crash, as a kill does: under no label and with no final status. On root 1, H0's supervisor for the
/// handed shard holds its boot child when the crash drops the tenure. In the cell that crashes behind the
/// publish the record still names H0, and H0's rerun takes the next start, under a greater incarnation and no
/// label, behind that end. In the cell that crashes behind the sent transfer the record names the target and
/// no rerun is queued: the boot child's end stands in the log all the same, and the process H0 next runs for
/// the cell, a wait, takes a start of its own behind it and publishes no `Starting` status. No entry of H0's
/// behind the end carries the boot child's incarnation.
#[test]
fn a_crash_at_a_handoff_boundary_ends_the_outgoing_process_for_its_supervisor_under_no_label() {
    use super::handoff_faults::{Boundary, HandoffFault};
    use super::supervised::{Supervised, starting_order};
    for boundary in [Boundary::Published, Boundary::TransferSent] {
        let report = passing(&Config::handoff_fault(1, HandoffFault::Crash(boundary)));
        assert_eq!(report.crashes, 1, "{boundary:?}");
        assert_eq!(starting_order(&report), None, "{}", report.summary());
        let shard = &report.shards[HANDED];
        let own: Vec<Supervised> = (shard.supervised.iter())
            .filter(|entry| entry.host().get() == H0)
            .copied()
            .collect();
        let [
            Supervised::Start {
                incarnation: boot, ..
            },
            Supervised::Starting { .. },
            Supervised::Recovered { .. },
            Supervised::End {
                incarnation: ended,
                label: None,
                unpublished: false,
                ..
            },
            behind @ ..,
        ] = &own[..]
        else {
            panic!("{boundary:?}: the boot child's end under no label: {own:?}");
        };
        assert_eq!(ended, boot, "{boundary:?}");
        let later = |entry: &Supervised| match *entry {
            Supervised::Start { incarnation, .. }
            | Supervised::End { incarnation, .. }
            | Supervised::HandedOver { incarnation, .. } => incarnation > *boot,
            Supervised::Starting { run, .. } | Supervised::Recovered { run, .. } => run.1 > *boot,
        };
        assert!(behind.iter().all(later), "{boundary:?}: {own:?}");
        // H0's own restart announces behind the end; under the target's record H0 runs a wait alone.
        let announces = behind
            .iter()
            .any(|entry| matches!(entry, Supervised::Starting { .. }));
        assert_eq!(
            announces,
            boundary == Boundary::Published,
            "{boundary:?}: {own:?}"
        );
        let next = matches!(behind.first(), Some(Supervised::Start { ended: None, .. }));
        assert!(next, "{boundary:?}: {own:?}");
    }
}

/// The loss a dying target opens draws no GET for the shard whose owner withdrew for the transfer: the withdrawal
/// closed that owner, so the shard serves through no loss until its next tenure does. On roots 3 and 6 a draw over
/// all six shards names shard 3 for a later round of the loss, after the withdrawn tenure has left the live table,
/// and the cell's check reads the arrivals the run drew.
#[test]
fn a_dying_target_s_loss_draws_no_get_for_the_shard_whose_owner_withdrew_on_roots_3_and_6() {
    for root in [3, 6] {
        a_planned_handoff_fault_cell_ends_as_its_cell_states_on(
            root,
            super::handoff_faults::HandoffFault::TargetDies,
        );
    }
}

/// Control of the checkpoint rule in a planned run, whose tenures name each checkpoint they publish: the passing
/// handoff's histories pass the rule, a version of the seeded generation that names no checkpoint fails it, and so
/// does a version that names a checkpoint of a session no tenure of the shard activated, or of a tenure later than
/// the version's own.
#[test]
fn control_a_planned_run_whose_record_drops_or_misnames_its_checkpoint_fails_the_checkpoint_rule() {
    let report = passing(&Config::planned_handoff(1));
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let failed = Verdict::Fail(hosts::CHECKPOINT, format!("shard {S3}"));
    let mut dropped = report.clone();
    let last = dropped.evidence.histories[HANDED].1.last_mut().unwrap();
    assert!(last.checkpoint.is_some());
    last.checkpoint = None;
    assert_eq!(hosts::expected(&dropped), failed);
    let mut misnamed = report.clone();
    let last = misnamed.evidence.histories[HANDED].1.last_mut().unwrap();
    let named = last.checkpoint.as_mut().unwrap();
    named.session += 1 << 20;
    assert_eq!(hosts::expected(&misnamed), failed);
    // The version that first names the outgoing tenure's checkpoint, renamed to the target's later tenure, which
    // activated after that version was written.
    let mut early = report.clone();
    let later = report.activated_at(HANDED).last().unwrap().0;
    let versions = &mut early.evidence.histories[HANDED].1;
    let seed = versions[0].checkpoint;
    let published = (versions.iter_mut())
        .find(|version| version.checkpoint != seed)
        .unwrap();
    assert!(u64::from(published.attempts) * 2 < later.a);
    published.checkpoint.as_mut().unwrap().session = (later.g << 32) | later.a;
    assert_eq!(hosts::expected(&early), failed);
    assert_eq!(
        hosts::CHECKPOINT,
        "a shard record dropped or replaced its named checkpoint"
    );
}

/// Control of the checkpoint rule's order between versions. Each version that names another checkpoint than the one
/// before it names a later one, by session and then by capture. The passing handoff's record names the seeded
/// checkpoint and then the one the outgoing tenure published; with one version more that returns to the seeded
/// checkpoint, or that keeps the published checkpoint's session and capture under other units or another slot, the
/// report fails the rule. The passing wave's record of shard 1 names the checkpoints of two tenures in turn; a
/// version more that names the earlier tenure's session under a higher capture fails the rule, a later capture of
/// the last session passes it, and a return from that capture to the one before fails it. Each added version names
/// the seeded checkpoint or a session a tenure of the shard activated, and the copy records a capture of each
/// checkpoint it adds, so none is a misnamed or an unrecorded checkpoint. The own-tenure clause fails the
/// handoff's three copies and the wave's earlier-session copy as well, each a checkpoint of another session than
/// its version's own tenure. The order alone decides the wave's other copies: the later capture, the earlier
/// capture, and the last checkpoint under other units or another slot, which keep the session of the last
/// version's own tenure.
#[test]
fn control_a_planned_run_whose_record_returns_to_an_earlier_checkpoint_or_alters_one_fails_the_checkpoint_rule()
 {
    use crate::failover::records::{NamedCheckpoint, ShardRecord};
    let rule = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(hosts::CHECKPOINT, rule);
    let order = |named: NamedCheckpoint| (named.session, named.capture);
    // `report` with one version more of cell `at`'s record for each listed checkpoint, each a copy of the last
    // version but for the checkpoint it names, under the store version after the one before it, and with a
    // recorded capture of each that the added version publishes, landed at the store version before that one. A
    // checkpoint the run recorded keeps its own row.
    let with = |report: &Report, at: usize, named: &[NamedCheckpoint]| {
        let mut edited = report.clone();
        let stored = &mut edited.evidence.shard_versions[at].1;
        let next = stored.last().expect("a stored version") + 1;
        let added: Vec<u64> = (next..).take(named.len()).collect();
        stored.extend(&added);
        let captures = &mut edited.evidence.captures[at];
        captures.extend(
            named
                .iter()
                .zip(added)
                .map(|(&named, at)| (named, 0, Some(at - 1))),
        );
        let versions = &mut edited.evidence.histories[at].1;
        let last = *versions.last().unwrap();
        versions.extend(named.iter().map(|&named| ShardRecord {
            checkpoint: Some(named),
            ..last
        }));
        hosts::expected(&edited)
    };
    let handoff = passing(&Config::planned_handoff(1));
    let versions = &handoff.evidence.histories[HANDED].1;
    let seeded = versions[0].checkpoint.expect("a seeded checkpoint");
    let published = (versions.last().unwrap().checkpoint).expect("a published checkpoint");
    assert!(order(published) > order(seeded), "{versions:?}");
    let units = NamedCheckpoint {
        units: published.units + 1,
        ..published
    };
    let slot = NamedCheckpoint {
        slot: published.slot + 1,
        ..published
    };
    let wave = passing(&Config::wave(1));
    let versions = &wave.evidence.histories[0].1;
    let last = (versions.last().unwrap().checkpoint).expect("the new tenure's checkpoint");
    let before = (versions.iter().rev())
        .filter_map(|version| version.checkpoint)
        .find(|named| named.session != last.session)
        .expect("the boot tenure's checkpoint");
    assert!(
        before.session < last.session && before != seeded,
        "{versions:?}"
    );
    let earlier = NamedCheckpoint {
        capture: last.capture + 1,
        ..before
    };
    let next = NamedCheckpoint {
        capture: last.capture + 1,
        ..last
    };
    // The wave's last version names a checkpoint of its own tenure's session, so the own-tenure clause passes a
    // copy that keeps that session, and the order alone decides the two below.
    let newest = versions.last().unwrap();
    let own = (newest.generation.get() << 32) | (u64::from(newest.attempts) * 2);
    assert_eq!(last.session, own, "{versions:?}");
    let own_units = NamedCheckpoint {
        units: last.units + 1,
        ..last
    };
    let own_slot = NamedCheckpoint {
        slot: last.slot + 1,
        ..last
    };
    let judged = [
        ("the seeded one again", with(&handoff, HANDED, &[seeded])),
        ("other units", with(&handoff, HANDED, &[units])),
        ("another slot", with(&handoff, HANDED, &[slot])),
        ("the same one", with(&handoff, HANDED, &[published])),
        ("an earlier session", with(&wave, 0, &[earlier])),
        ("a later capture", with(&wave, 0, &[next])),
        ("an earlier capture", with(&wave, 0, &[next, last])),
        (
            "other units of its own tenure",
            with(&wave, 0, &[own_units]),
        ),
        (
            "another slot of its own tenure",
            with(&wave, 0, &[own_slot]),
        ),
    ];
    let handed = Verdict::Fail(rule, format!("shard {S3}"));
    let first = Verdict::Fail(rule, "shard 1".into());
    assert_eq!(
        judged,
        [
            ("the seeded one again", handed.clone()),
            ("other units", handed.clone()),
            ("another slot", handed),
            ("the same one", Verdict::Pass),
            ("an earlier session", first.clone()),
            ("a later capture", Verdict::Pass),
            ("an earlier capture", first.clone()),
            ("other units of its own tenure", first.clone()),
            ("another slot of its own tenure", first),
        ]
    );
}

/// `Plant::TargetUnwaited` reads unplanted on a run in which it withholds no period. The standby-changed fault cell
/// clears the record's standby while the named standby's process waits, and the outgoing owner keeps the shard: the
/// cell's next view period meets a waiting process, no named standby and no handoff target. With the plant on that
/// cell the run counts the same wait periods and role changes as the run without it and does not read planted.
#[test]
fn the_unwaited_target_plant_reads_unplanted_on_a_run_whose_cleared_standby_leaves_no_target() {
    use super::handoff_faults::HandoffFault;
    let config = Config::handoff_fault(1, HandoffFault::StandbyChanged);
    let legal = passing(&config);
    let (_, versions) = &legal.evidence.histories[HANDED];
    let cleared = versions.windows(2).any(|pair| {
        pair[0].owner == pair[1].owner && pair[0].standby.is_some() && pair[1].standby.is_none()
    });
    assert!(cleared, "{versions:?}");
    let waited = &legal.shards[HANDED].waits;
    assert!(!waited.is_empty(), "the named standby waited");
    let planted = config.hostile(Plant::TargetUnwaited, HANDED as u32);
    let planted = run_shared(&planted).expect("a run inside the limits");
    assert_eq!(&planted.shards[HANDED].waits, waited);
    assert_eq!(planted.hosts.role_changes, legal.hosts.role_changes);
    assert!(!planted.planted, "{}", planted.summary());
}

/// A fault cell's crash or store loss stops the duty store of the armed cell alone: the stores of the other cells its
/// host serves, and a store that serves no cell, keep answering.
#[test]
fn a_fault_cell_s_dead_store_is_the_armed_cell_s_alone() {
    use super::handoff_faults::{Boundary, FaultHook, HandoffFault, dead};
    let shard = crate::net::ownership::Shard::new(S3).unwrap();
    let host = |h| crate::failover::records::Host::new(h).unwrap();
    let hook = FaultHook::default();
    let fault = HandoffFault::Crash(Boundary::Published);
    hook.borrow_mut().armed = Some((fault, HANDED, shard, host(H0), host(H5)));
    assert!(!dead(&hook, Some(HANDED)), "no fault met yet");
    hook.borrow_mut().crashed = true;
    assert!(dead(&hook, Some(HANDED)));
    assert!(!dead(&hook, Some(0)) && !dead(&hook, Some(1)));
    assert!(!dead(&hook, None));
}

/// Control of the fault cells' witnesses: under `Plant::FaultUnarmed` the fault of each cell stays unarmed, the
/// handoff runs unfaulted, and the run reads `Unrun` by the fault witness while every rule passes. The unarmed
/// unpublished cell also reads its resume witness missing.
#[test]
fn control_a_handoff_fault_cell_whose_fault_stays_unarmed_reads_unrun_by_its_fault_witness() {
    use super::handoff_faults::HandoffFault;
    use super::hosts::{FAULT_MET, HANDOFF_RESUMED};
    let config =
        Config::handoff_fault(1, HandoffFault::Unpublished).hostile(Plant::FaultUnarmed, 0);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Unrun(FAULT_MET),
        "{}",
        report.summary()
    );
    assert_eq!(FAULT_MET, "witness handoff-fault-met missing");
    let witnesses = super::waves::fault_witnesses(&report, HandoffFault::Unpublished);
    assert_eq!(witnesses, [(false, FAULT_MET), (false, HANDOFF_RESUMED)]);
}

/// The control of one fault cell: unarmed, the cell reads `Unrun(FAULT_MET)` and every witness of the cell reads
/// missing.
pub(super) fn control_a_handoff_fault_cell_whose_fault_stays_unarmed_reads_unrun_on(
    fault: super::handoff_faults::HandoffFault,
    unarmed: &str,
) {
    use super::hosts::FAULT_MET;
    let config = Config::handoff_fault(1, fault).hostile(Plant::FaultUnarmed, 0);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Unrun(FAULT_MET),
        "{}",
        report.summary()
    );
    assert_eq!(FAULT_MET, unarmed);
    let witnesses = super::waves::fault_witnesses(&report, fault);
    let missing = witnesses.iter().filter(|(held, _)| !*held).count();
    assert!(missing >= 2, "{}: {witnesses:?}", fault.name());
}

/// The witnesses of a recovery after the transfer read the handed shard's recoveries after its first: the first is
/// the boot tenure's, on H0, the outgoing host, with a full sweep. Each passing run's report holds that boot row and
/// one recovery more, and with the list cut to its boot row the report reads the witness of that recovery missing:
/// H0's restart after the withdrawal in the cells whose transfer never committed and in the crash cells before it,
/// and the designated host's takeover, H0's, in the cell whose target dies and in the ended form. The boot row
/// alone names H0 with every object served, so a read of the list's last row would credit it.
#[test]
fn a_handed_shard_whose_recoveries_end_at_its_boot_row_reads_no_recovery_after_the_transfer() {
    use super::handoff_faults::{Boundary, HandoffFault};
    let restarted = "witness restart-after-withdrawal missing";
    let recovered = "witness designated-host-recovered missing";
    assert_eq!(
        (hosts::RESTART_AFTER_WITHDRAWAL, hosts::DESIGNATED_RECOVERED),
        (restarted, recovered)
    );
    let boot_alone = |report: &Report| {
        let mut cut = report.clone();
        let recoveries = &mut cut.shards[HANDED].recoveries;
        assert_eq!(recoveries.len(), 2, "{recoveries:?}");
        let boot = recoveries[0];
        assert_eq!(boot.host.get(), H0);
        assert!(
            boot.sweep
                .is_some_and(|(of, served)| of > 0 && of == served)
        );
        recoveries.truncate(1);
        cut
    };
    let unreached = |witnesses: Vec<(bool, &'static str)>| -> Vec<&'static str> {
        (witnesses.into_iter())
            .filter(|(reached, _)| !reached)
            .map(|(_, name)| name)
            .collect()
    };
    let cells = [
        HandoffFault::TransferRefused,
        HandoffFault::TransferLost,
        HandoffFault::Crash(Boundary::Published),
        HandoffFault::TargetDies,
    ]
    .map(|fault| {
        let report = passing(&Config::handoff_fault(1, fault));
        let whole = unreached(super::waves::fault_witnesses(&report, fault));
        assert!(whole.is_empty(), "{}: {whole:?}", fault.name());
        let cut = super::waves::fault_witnesses(&boot_alone(&report), fault);
        (fault.name(), unreached(cut))
    });
    assert_eq!(
        cells,
        [
            ("transfer-refused", vec![restarted]),
            ("transfer-lost", vec![restarted]),
            ("crash-after-publish", vec![restarted]),
            ("target-dies", vec![recovered]),
        ]
    );
    let ended = passing(&Config::planned_handoff_ended(1));
    let designated = (ended.recon.designations.iter()).any(|d| d.shard == S3 && d.host == H0);
    assert!(designated, "the loop designates the outgoing host");
    let whole = unreached(super::waves::handoff_witnesses(&ended));
    assert!(whole.is_empty(), "{whole:?}");
    let cut = super::waves::handoff_witnesses(&boot_alone(&ended));
    assert_eq!(unreached(cut), [recovered]);
    assert_eq!(
        hosts::expected(&boot_alone(&ended)),
        Verdict::Unrun(recovered)
    );
}

/// The witnesses of a recovery after the transfer read a recovery only at a tenure above the one the handed request
/// binds. Each passing run's report holds the boot row, at the tenure the request binds, and one recovery above it.
/// With every request the sink handed for the shard bound to that second recovery's tenure, as when the recovery
/// came before the transfer and the outgoing owner took the request in the tenure it opened, nothing recovered after
/// the transfer, and the report reads the witness of that recovery missing: in the cells whose transfer never
/// committed, in a crash cell before it, in the cell whose target dies and in the ended form. The second row names
/// the witness's host with every object served, so a read of the last row after the boot row would credit it.
#[test]
fn a_handed_shard_whose_last_recovery_stands_at_the_tenure_its_request_binds_reads_no_recovery_after_the_transfer()
 {
    use super::handoff_faults::{Boundary, HandoffFault};
    let restarted = "witness restart-after-withdrawal missing";
    let recovered = "witness designated-host-recovered missing";
    assert_eq!(
        (hosts::RESTART_AFTER_WITHDRAWAL, hosts::DESIGNATED_RECOVERED),
        (restarted, recovered)
    );
    let before = |report: &Report| {
        let mut early = report.clone();
        let recoveries = &early.shards[HANDED].recoveries;
        assert_eq!(recoveries.len(), 2, "{recoveries:?}");
        let (boot, last) = (recoveries[0].tenure, recoveries[1].tenure);
        let handed: Vec<_> = (early.waves.handed.iter_mut())
            .filter(|handed| handed.shard == S3)
            .collect();
        assert!(!handed.is_empty());
        for handed in handed {
            assert!(handed.tenure == boot && boot < last, "{handed:?}");
            handed.tenure = last;
        }
        early
    };
    let unreached = |witnesses: Vec<(bool, &'static str)>| -> Vec<&'static str> {
        (witnesses.into_iter())
            .filter(|(reached, _)| !reached)
            .map(|(_, name)| name)
            .collect()
    };
    let cells = [
        HandoffFault::TransferRefused,
        HandoffFault::TransferLost,
        HandoffFault::Crash(Boundary::Published),
        HandoffFault::TargetDies,
    ]
    .map(|fault| {
        let report = passing(&Config::handoff_fault(1, fault));
        let early = super::waves::fault_witnesses(&before(&report), fault);
        (fault.name(), unreached(early))
    });
    assert_eq!(
        cells,
        [
            ("transfer-refused", vec![restarted]),
            ("transfer-lost", vec![restarted]),
            ("crash-after-publish", vec![restarted]),
            ("target-dies", vec![recovered]),
        ]
    );
    let ended = passing(&Config::planned_handoff_ended(1));
    let early = super::waves::handoff_witnesses(&before(&ended));
    assert_eq!(unreached(early), [recovered]);
}

#[test]
fn a_refused_transfer_s_target_takes_the_shard_over_behind_the_loop_s_read_and_fence_of_the_restart_and_keeps_the_transfer_unreleased_on_roots_1_to_3()
 {
    for root in 1..=3 {
        a_refused_transfer_s_target_takes_the_shard_over_behind_the_fence_on(root);
    }
}

pub(super) fn a_refused_transfer_s_target_takes_the_shard_over_behind_the_fence_on(root: u64) {
    use super::handoff_faults::{Answered, HandoffFault, Reply, Step as Write, UNREAD_ROUNDS};
    use crate::failover::planned::Binding;
    use crate::failover::report::ExitStatus;
    use crate::failover::zone_loop::plan::Step;
    let order = "H0's transfer write is refused and H0 restarts shard 3 in place; the loop reads H0's exit withdrawn, \
                 and its store requests then fail for the outage's rounds while H0's host is lost and H5, the \
                 record's standby, waits on the fence's mark. Once the outage heals the loop reads the record at the \
                 tenure of H0's restart, ends H0's attach in that tick, detaches it and marks it, and H5's takeover \
                 commits behind the mark; the loop's next read names H5 two attempts above the admitted tenure, and \
                 the gate halts Takeover and keeps the transfer unreleased";
    let fault = HandoffFault::UnreadTakeover;
    let config = Config::handoff_fault(root, fault);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(
        replay(&config, &report.recording()),
        Ok(report.clone()),
        "root {root}: the run's replay"
    );
    assert_eq!(report.failures().next(), None, "root {root}");
    assert_eq!(hosts::unscripted_exit(&report), None, "root {root}");
    for (name, verdict) in report.verdicts.named() {
        if report.config.scenario.judges(name) {
            assert_eq!(verdict, &Verdict::Pass, "root {root}: {name}");
        }
    }
    assert_eq!(report.verdicts.untouched, Verdict::Pass, "root {root}");
    assert_eq!(
        super::waves::fault_witnesses(&report, fault),
        [
            (true, hosts::FAULT_MET),
            (true, hosts::OUTGOING_LOST),
            (false, hosts::TAKEOVER_UNREAD)
        ],
        "{order}: root {root}"
    );
    assert_eq!(
        report.credit(),
        Verdict::Unrun(hosts::TAKEOVER_UNREAD),
        "{}",
        report.summary()
    );
    let (_, versions) = &report.evidence.histories[HANDED];
    let first = versions[0];
    for version in versions {
        assert_eq!(
            (version.generation, version.active),
            (first.generation, first.active),
            "root {root}"
        );
    }
    let volumes = &report.volumes;
    assert_eq!((volumes.made, volumes.flipped), (0, 0), "root {root}");
    assert_eq!(report.evidence.volumes.flips, 0, "root {root}");
    for other in [0, 1] {
        let neighbour = &report.shards[other].recoveries;
        assert_eq!(neighbour.len(), 2, "root {root}: shard {}", other + 1);
    }
    let shard = &report.shards[HANDED];
    let served: Vec<u64> = (shard.recoveries.iter()).map(|r| r.host.get()).collect();
    assert_eq!(served, [H0, H0, H5], "root {root}");
    let boot = shard.recoveries[0].tenure;
    let exits: Vec<_> = (report.duties.exits.iter())
        .filter(|(of, ..)| *of == S3)
        .map(|(_, tenure, exit, _)| (*tenure, exit.clone()))
        .collect();
    let planned = crate::host::Exit::Rerun(crate::host::Rerun::Planned);
    assert_eq!(exits, [(boot, planned)], "root {root}");
    let requests: Vec<(u64, u32)> = (report.waves.handed.iter())
        .map(|handed| (handed.host, handed.shard))
        .collect();
    assert_eq!(requests, [(H0, S3)], "root {root}");
    let refused = Answered {
        step: Write::Transfer,
        reply: Reply::Refused,
        wrote: false,
    };
    let log = &report.waves;
    assert_eq!(log.answered, [refused], "root {root}");
    assert_eq!(log.down_rounds, 0, "root {root}");
    assert_eq!(log.bound, [Binding::Accept], "root {root}");
    assert_eq!(report.crashes, 1, "root {root}");
    let statuses: Vec<ExitStatus> = (log.exits.iter())
        .filter(|(_, of, _)| *of == S3)
        .map(|(.., status)| *status)
        .collect();
    assert_eq!(
        statuses,
        [ExitStatus::Draining, ExitStatus::Withdrawn],
        "root {root}"
    );
    let at_boot = versions[1].attempts;
    let at = (versions.iter()).position(|v| v.owner.get() == H5).unwrap();
    let (bumped, taken_version) = (versions[at - 1], versions[at]);
    assert_eq!(
        (bumped.owner.get(), bumped.attempts, bumped.standby),
        (H0, at_boot + 1, Some(taken_version.owner)),
        "root {root}: the restart's bump keeps H5 the record's standby"
    );
    assert_eq!(
        (taken_version.attempts, taken_version.standby),
        (at_boot + 2, None),
        "root {root}: the takeover's write names H5 owner one attempt higher with no standby"
    );
    let last = *versions.last().unwrap();
    assert_eq!(
        (last.owner.get(), last.attempts),
        (H5, at_boot + 2),
        "root {root}"
    );
    assert!(
        last.standby.is_some(),
        "root {root}: a standby is enrolled again"
    );
    let acquired: Vec<(u32, u64, u64)> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host, attempt.round))
        .collect();
    let [(1, 1004, _), (2, 1004, _), (S3, H5, taken)] = acquired[..] else {
        panic!("root {root}: H3's takeovers of shards 1 and 2, then H5's of shard 3: {acquired:?}");
    };
    let [transfer] = log.transfers[..] else {
        panic!("root {root}: one admitted transfer: {log:?}");
    };
    let withdrawn = (log.exits.iter())
        .find(|(.., status)| *status == ExitStatus::Withdrawn)
        .map(|(round, ..)| *round)
        .unwrap();
    let [Some(outage), Some(crash)] = report.hosts.fired[..] else {
        panic!("root {root}: both episodes fire: {:?}", report.hosts.fired);
    };
    let healed = outage + UNREAD_ROUNDS;
    let swept: Vec<u64> = (report.hosts.sweeps.iter())
        .filter(|(of, ..)| *of == S3)
        .map(|&(_, _, ended)| ended)
        .collect();
    let [restarted, _] = swept[..] else {
        panic!("root {root}: two sweeps of shard 3 after the boot: {swept:?}");
    };
    assert!(
        outage < restarted && restarted <= crash,
        "root {root}: the restart's sweep ended at {restarted}, outage from {outage}, crash at {crash}"
    );
    let [
        (listed, S3, H0, admitted),
        (fenced, S3, H0, restart),
        (read, S3, H5, next),
    ] = log.owners[..]
    else {
        panic!(
            "{order}: root {root}: three reads of the record: {:?}",
            log.owners
        );
    };
    assert_eq!(
        (listed, admitted, restart, next),
        (transfer.round, at_boot, at_boot + 1, at_boot + 2),
        "{order}: root {root}"
    );
    let advanced = |fence: &dyn Fn(&Step) -> bool| {
        (report.recon.outcomes.iter())
            .find(|row| fence(&row.step) && row.advanced())
            .map(|row| row.round)
    };
    let of_h0 = |shard: &crate::net::ownership::Shard, host: &crate::failover::records::Host| {
        (shard.get(), host.get()) == (S3, H0)
    };
    let ended =
        advanced(&|step| matches!(step, Step::End { shard, host, .. } if of_h0(shard, host)));
    let detached =
        advanced(&|step| matches!(step, Step::Detach { shard, host } if of_h0(shard, host)));
    let marked =
        advanced(&|step| matches!(step, Step::ReleaseAttach { shard, host } if of_h0(shard, host)));
    let (Some(ended), Some(detached), Some(marked)) = (ended, detached, marked) else {
        panic!("{order}: root {root}: the loop's fence of H0: {ended:?} {detached:?} {marked:?}");
    };
    assert!(
        withdrawn < outage
            && outage < crash
            && healed <= fenced
            && fenced == ended
            && ended < detached
            && detached < marked
            && marked < taken
            && marked < read,
        "{order}: root {root}: withdrawal read at {withdrawn}, outage from {outage} to {healed}, crash at \
         {crash}, the restart's tenure read at {fenced}, End at {ended}, Detach at {detached}, mark at {marked}, \
         takeover at {taken}, H5 read at {read}"
    );
    let waited: Vec<_> = (report.hosts.takeovers.iter())
        .filter(|attempt| (attempt.shard, attempt.host) == (S3, H5) && attempt.round < taken)
        .collect();
    assert!(
        !waited.is_empty()
            && waited.iter().all(|attempt| {
                attempt.refused.as_deref() == Some("Stopped")
                    && attempt.commands.is_empty()
                    && crash < attempt.round
            })
            && waited[0].round < fenced,
        "{order}: root {root}: H5's periods end Stopped with no device command until the mark at {marked}: \
         {waited:?}"
    );
    let held = (log.states.iter()).any(|(round, _, state, reason)| {
        (outage..healed).contains(round)
            && *state == State::Held
            && reason.as_deref() == Some("Store")
    });
    assert!(held, "root {root}: {:?}", log.states);
    let (halted, _, state, reason) = log.states.last().expect("the gate's states").clone();
    assert_eq!(
        (halted, state, reason.as_deref()),
        (read, State::Halted, Some("Takeover")),
        "{order}: root {root}: {:?}",
        log.states
    );
    let tenure = crate::oracle::Tenure {
        g: last.generation.get(),
        a: u64::from(last.attempts) * 2,
    };
    let Some((reported, at_tenure, kind, outcome)) = transfer.recovered else {
        panic!("root {root}: no report the loop read of H5 names a recovery kind: {transfer:?}");
    };
    assert_eq!(
        (at_tenure, kind, outcome),
        (
            tenure,
            crate::failover::report::RecoveryKind::Takeover,
            Some(crate::failover::report::RecoveryOutcome::Completed)
        ),
        "root {root}"
    );
    assert!(taken < reported, "root {root}: {transfer:?}");
    assert_eq!(
        log.released,
        [],
        "{order}: root {root}: the transfer stays unreleased"
    );
    assert_eq!(super::waves::checked(&report), None, "root {root}");
}

/// The unread takeover's run on root 1 and the acquired takeover of shard 3 by H5 in its host log, by index.
fn unread_takeover() -> (Report, usize) {
    use super::handoff_faults::HandoffFault;
    let report = run_shared(&Config::handoff_fault(1, HandoffFault::UnreadTakeover))
        .expect("a run inside the limits");
    let at = (report.hosts.takeovers.iter())
        .position(|attempt| (attempt.shard, attempt.host) == (S3, H5) && attempt.refused.is_none())
        .expect("H5's takeover of shard 3");
    (report, at)
}

/// [`unread_takeover`] with its transfer written into the wave log as released: the row a gate that graded the
/// transfer verified would have left, 48 rounds after the tick that halted it. The run itself logs no such row.
fn released_takeover() -> (Report, usize) {
    let (mut report, at) = unread_takeover();
    assert_eq!(report.waves.released, []);
    let [transfer] = report.waves.transfers[..] else {
        panic!("one admitted transfer: {:?}", report.waves.transfers);
    };
    let (halted, ..) = *report.waves.states.last().expect("the gate's states");
    report.waves.released.push(super::waves::Released {
        round: halted + 48,
        zone: 1,
        shard: S3,
        to: H5,
        admitted: transfer.round,
    });
    (report, at)
}

/// Control of the release rule, one case for each clause of its reading of the takeover log. The unread takeover's
/// report passes the wave checks as its run logged it, with the transfer unreleased. With the transfer of shard 3
/// to H5 written in as released ([`released_takeover`]) it fails the rule: the hosts' log holds H5's acquired
/// takeover of that shard between the admission and the release. That report passes the wave checks with that
/// takeover logged for another shard, for another host, refused, in the round of the admission, or one round after
/// the release, and with no released transfer; it fails the rule again with the takeover logged in the round of
/// the release. The completed handoff, whose gate released the transfer with no takeover in the log, passes, and so
/// does that report with a takeover of the shard by its target logged after the release.
#[test]
fn control_the_release_rule_reads_only_an_acquired_takeover_of_the_shard_by_its_target_between_admission_and_release()
 {
    let rule = "a deploy phase released a transfer whose shard its target took over";
    assert_eq!(super::oracles::WAVE_RELEASED_TAKEOVER, rule);
    let (logged, _) = unread_takeover();
    assert_eq!(super::waves::checked(&logged), None);
    let (report, at) = released_takeover();
    let [released] = report.waves.released[..] else {
        panic!("one released transfer: {:?}", report.waves.released);
    };
    let taken = report.hosts.takeovers[at].round;
    assert!(released.admitted < taken && taken < released.round);
    let failed = |taken: u64| {
        let at = format!(
            "round {} zone 1 shard {S3} taken over by host {H5} at round {taken}",
            released.round
        );
        Some(Verdict::Fail(rule, at))
    };
    let judged = |edit: &dyn Fn(&mut Report)| {
        let mut altered = report.clone();
        edit(&mut altered);
        super::waves::checked(&altered)
    };
    let cases = [
        ("with the transfer released", judged(&|_| ()), failed(taken)),
        (
            "another shard's takeover",
            judged(&|r| r.hosts.takeovers[at].shard = S3 + 1),
            None,
        ),
        (
            "another host's takeover",
            judged(&|r| r.hosts.takeovers[at].host = H0),
            None,
        ),
        (
            "a refused takeover",
            judged(&|r| r.hosts.takeovers[at].refused = Some("Stopped".into())),
            None,
        ),
        (
            "a takeover in the round of the admission",
            judged(&|r| r.hosts.takeovers[at].round = released.admitted),
            None,
        ),
        (
            "a takeover one round after the release",
            judged(&|r| r.hosts.takeovers[at].round = released.round + 1),
            None,
        ),
        (
            "a takeover in the round of the release",
            judged(&|r| r.hosts.takeovers[at].round = released.round),
            failed(released.round),
        ),
        (
            "no released transfer",
            judged(&|r| r.waves.released.clear()),
            None,
        ),
    ];
    for (case, judged, expected) in cases {
        assert_eq!(judged, expected, "{case}");
    }
    let moved = passing(&Config::planned_handoff(1));
    let [done] = moved.waves.released[..] else {
        panic!("one released transfer: {:?}", moved.waves.released);
    };
    assert_eq!((done.shard, done.to), (S3, H5));
    assert!(moved.hosts.takeovers.is_empty());
    assert_eq!(super::waves::checked(&moved), None);
    let mut later = moved.clone();
    later.hosts.takeovers.push(hosts::Attempt {
        shard: S3,
        host: H5,
        refused: None,
        commands: Vec::new(),
        round: done.round + 1,
        firings: 0,
        consumed: None,
    });
    assert_eq!(super::waves::checked(&later), None);
    later.hosts.takeovers[0].round = done.round;
    let inside = super::waves::checked(&later);
    assert_eq!(inside.and_then(|failed| failed.rule()), Some(rule));
}

/// Control of the released-transfer rows, one run for each clause of their reading of the gate. A row is a transfer
/// the gate listed unreleased and then no longer lists, with no `Abandon` sent, under the round it was first
/// listed. The wave, whose gate releases restarts alone, logs none. The deadline cell, whose controller abandons
/// the resumed handoff, logs none though its gate lists the transfer no longer. The refused transfer, whose gate
/// keeps the transfer unreleased to the run's end, logs none. The completed handoff logs its one transfer once,
/// under the round of its admission, at a round after the target's first read at its own tenure.
#[test]
fn control_a_released_row_is_a_transfer_its_gate_listed_and_lists_no_longer_with_no_abandon_sent() {
    use super::handoff_faults::HandoffFault;
    let wave = passing(&Config::wave(1));
    assert!(!wave.waves.admitted.is_empty() && wave.waves.transfers.is_empty());
    assert_eq!(wave.waves.released, []);
    let abandoned = passing(&Config::handoff_fault(1, HandoffFault::Deadline));
    let last = abandoned.waves.states.last().expect("the gate's states");
    assert_eq!((last.2, last.3.as_deref()), (State::Idle, Some("NoWave")));
    assert_eq!(abandoned.waves.transfers.len(), 1);
    assert_eq!(abandoned.waves.released, []);
    let kept = passing(&Config::handoff_fault(1, HandoffFault::TransferRefused));
    let last = kept.waves.states.last().expect("the gate's states");
    assert_eq!(
        (last.2, last.3.as_deref()),
        (State::Halted, Some("ProgressUnverified"))
    );
    assert_eq!(kept.waves.transfers.len(), 1);
    assert_eq!(kept.waves.released, []);
    let moved = passing(&Config::planned_handoff(1));
    let [transfer] = moved.waves.transfers[..] else {
        panic!("one admitted transfer: {:?}", moved.waves);
    };
    let [released] = moved.waves.released[..] else {
        panic!("one released transfer: {:?}", moved.waves.released);
    };
    let expected = super::waves::Released {
        round: released.round,
        zone: 1,
        shard: S3,
        to: H5,
        admitted: transfer.round,
    };
    assert_eq!(released, expected);
    let idle = (moved.waves.states.iter())
        .find(|(round, _, state, _)| *round > transfer.round && *state == State::Idle)
        .map(|(round, ..)| *round);
    assert_eq!(idle, Some(released.round), "{:?}", moved.waves.states);
}

#[test]
fn control_the_loop_s_read_of_the_restart_ahead_of_the_fenced_takeover_leaves_the_unread_takeover_witness_missing_and_each_clause_has_its_control()
 {
    use super::handoff_faults::HandoffFault;
    use crate::failover::report::ExitStatus;
    let lost = "witness outgoing-host-lost-after-its-restart missing";
    let unread = "witness target-takeover-unread-by-the-loop missing";
    assert_eq!(
        (hosts::OUTGOING_LOST, hosts::TAKEOVER_UNREAD),
        (lost, unread)
    );
    let clauses = "the unread takeover's witness reads the host's loss, the target's acquired takeover, the owner's \
                   exit withdrawn and the loop's first two reads of the record, H0 at the admitted tenure and then \
                   H5 two attempts higher; the fenced run's loop reads H0 at the tenure of its restart between the \
                   two, so the run reads the witness missing, and its reads with that one taken out reach it";
    let (logged, at) = unread_takeover();
    let [
        (_, S3, H0, admitted),
        (fenced, S3, H0, restart),
        (read, S3, H5, _),
    ] = logged.waves.owners[..]
    else {
        panic!(
            "{clauses}: three reads of the record: {:?}",
            logged.waves.owners
        );
    };
    assert!(
        restart == admitted + 1 && fenced < logged.hosts.takeovers[at].round && fenced < read,
        "{clauses}: the restart's tenure read at {fenced}, the takeover at {}",
        logged.hosts.takeovers[at].round
    );
    let mut report = logged.clone();
    report.waves.owners.remove(1);
    let missing = |report: &Report, edit: &dyn Fn(&mut Report)| -> Vec<&'static str> {
        let mut altered = report.clone();
        edit(&mut altered);
        let witnesses = super::waves::fault_witnesses(&altered, HandoffFault::UnreadTakeover);
        (witnesses.into_iter())
            .filter(|(reached, _)| !reached)
            .map(|(_, witness)| witness)
            .collect()
    };
    let cases = [
        (
            "as the run logged it",
            missing(&logged, &|_| ()),
            vec![unread],
        ),
        (
            "with the restart's read taken out",
            missing(&report, &|_| ()),
            vec![],
        ),
        ("no crash", missing(&report, &|r| r.crashes = 0), vec![lost]),
        (
            "no withdrawn exit read",
            missing(&report, &|r| {
                (r.waves.exits).retain(|(.., status)| *status != ExitStatus::Withdrawn)
            }),
            vec![unread],
        ),
        (
            "another shard's takeover",
            missing(&report, &|r| r.hosts.takeovers[at].shard = S3 + 1),
            vec![unread],
        ),
        (
            "another host's takeover",
            missing(&report, &|r| r.hosts.takeovers[at].host = H0),
            vec![unread],
        ),
        (
            "a refused takeover",
            missing(&report, &|r| {
                r.hosts.takeovers[at].refused = Some("Stopped".into())
            }),
            vec![unread],
        ),
        (
            "a first read of another owner",
            missing(&report, &|r| r.waves.owners[0].2 = H5),
            vec![unread],
        ),
        (
            "a second read of the outgoing owner",
            missing(&report, &|r| r.waves.owners[1].2 = H0),
            vec![unread],
        ),
        (
            "a second read at the tenure a transfer writes",
            missing(&report, &|r| r.waves.owners[1].3 = admitted + 1),
            vec![unread],
        ),
        (
            "one read alone",
            missing(&report, &|r| r.waves.owners.truncate(1)),
            vec![unread],
        ),
    ];
    for (case, missing, expected) in cases {
        assert_eq!(missing, expected, "{clauses}: {case}");
    }
    assert_eq!(hosts::expected(&logged), Verdict::Unrun(unread));
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let mut uncrashed = report.clone();
    uncrashed.crashes = 0;
    assert_eq!(hosts::expected(&uncrashed), Verdict::Unrun(lost));
}

#[test]
fn a_planned_handoff_moves_a_shard_past_an_ended_resident_and_its_gate_grades_it_healthy() {
    let past = super::wave_tests::played_past_an_ended_member(&Config::planned_handoff(1), HANDED);
    assert_eq!(past.standing, Some(1), "the member ended in place");
    let (installed, omitted, expired) = past.load;
    assert!(installed > 0, "the target installed the living members");
    assert_eq!((omitted, expired), (0, 1), "the target's load");
    let log = &past.report.waves;
    let halted: Vec<_> = (log.states.iter())
        .filter(|(_, _, state, _)| *state == State::Halted)
        .collect();
    assert!(halted.is_empty(), "{halted:?}");
    let [transfer] = log.transfers[..] else {
        panic!("one admitted transfer: {log:?}");
    };
    assert_eq!((transfer.shard, transfer.from, transfer.to), (S3, H0, H5));
    let released: Vec<(u32, u64)> = (log.released.iter())
        .map(|released| (released.shard, released.to))
        .collect();
    assert_eq!(released, [(S3, H5)]);
    let last = log.states.last().map(|&(_, _, state, _)| state);
    assert_eq!(last, Some(State::Idle));
}
