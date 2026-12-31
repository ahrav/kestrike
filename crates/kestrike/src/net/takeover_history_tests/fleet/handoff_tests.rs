use super::hosts::{self, HANDOFF_CELL};
use super::*;
use crate::failover::restart::{Check, Local};
use crate::host::{Exit, Refusal, Rerun};

const H1: u64 = 1002;
const H4: u64 = 1005;
const S6: u32 = HANDOFF_CELL as u32 + 1;

fn handed(report: &Report) -> &handoff::Handed {
    let handoffs = &report.hosts.handoffs;
    assert_eq!(handoffs.len(), 1, "{handoffs:?}");
    let handed = &handoffs[0];
    assert_eq!(
        (handed.shard, handed.from, handed.to, handed.committed),
        (S6, H4, H1, true),
        "{handed:?}"
    );
    assert_eq!(handed.exit, Some(Exit::Stopped));
    handed
}

fn from_transfer(report: &Report) -> Vec<ShardRecord> {
    let (_, versions) = &report.evidence.histories[HANDOFF_CELL];
    let at = (versions.iter())
        .position(|record| record.owner.get() == H1)
        .expect("a version naming the target owner");
    versions[at - 1..].to_vec()
}

/// The host and the shard of each held entry's start the host log lists ([`hosts::HostLog::held`]).
fn held(report: &Report) -> Vec<(u64, u32)> {
    let starts = report.hosts.held.iter();
    starts.map(|&(_, host, shard)| (host, shard)).collect()
}

#[test]
fn an_admitted_transfer_s_target_reads_its_role_and_serves_through_its_lineage_arm() {
    let report =
        an_admitted_transfer_s_target_reads_its_role_and_serves_through_its_lineage_arm_on(1);
    // H1's recovery counts its rounds from the round its wait read the role change, with no crash before it.
    let last = report.shards[HANDOFF_CELL].recoveries.last();
    let last = last.expect("H1's load");
    assert_eq!(
        (last.after_crash, last.rounds),
        (false, 22),
        "H1's load reads its suffix's tail and the block behind it once more, two rounds"
    );
}

pub(super) fn an_admitted_transfer_s_target_reads_its_role_and_serves_through_its_lineage_arm_on(
    root: u64,
) -> Report {
    let config = Config::handoff(root);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(replay(&config, &report.recording()).as_ref(), Ok(&report));
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    handed(&report);
    let versions = from_transfer(&report);
    let (outgoing, transferred) = (versions[0], versions[1]);
    assert_eq!(outgoing.owner.get(), H4);
    assert_eq!(
        (
            transferred.owner.get(),
            transferred.standby,
            transferred.attempts
        ),
        (H1, None, outgoing.attempts + 1)
    );
    assert_eq!(
        (transferred.generation, transferred.active),
        (outgoing.generation, outgoing.active)
    );
    let restarted = versions[2];
    assert_eq!(
        (restarted.owner.get(), restarted.attempts),
        (H1, transferred.attempts + 1),
        "H1's own bump opens its tenure"
    );
    let shard = &report.shards[HANDOFF_CELL];
    // H1's wait ends once, at its role read after the handoff, and the host log lists that period's role change.
    let [wait] = &shard.wait_exits[..] else {
        panic!("one ended period of H1's wait: {:?}", shard.wait_exits);
    };
    assert_eq!(
        (wait.host, &wait.exit),
        (H1, &Exit::Rerun(Rerun::RoleUnsettled))
    );
    assert!(handed(&report).round <= wait.round, "{wait:?}");
    assert_eq!(report.hosts.role_changes, [(wait.round, S6, H1)]);
    assert!(
        (report.volumes.arm.iter()).any(|&(of, host, _)| of == S6 && host == H1),
        "{:?}",
        report.volumes.arm
    );
    let last = shard.recoveries.last().expect("H1's load");
    assert_eq!(last.host.get(), H1);
    let (requested, served) = last.sweep.expect("H1's sweep");
    assert!(requested > 0 && requested == served, "{:?}", last.sweep);
    let hosts: Vec<u64> = report
        .activated(shard.placement.shard)
        .iter()
        .map(|(_, host)| host.get())
        .collect();
    assert_eq!(hosts, [H4, H1]);
    assert_eq!(handed(&report).attempts, Some(transferred.attempts));
    let (h1, _) = report.activated(shard.placement.shard)[1];
    assert_eq!(
        h1,
        crate::oracle::Tenure {
            g: restarted.generation.get(),
            a: u64::from(restarted.attempts) * 2
        },
        "H1 activates at its own bump, not at the attempt the transfer wrote"
    );
    assert!(report.hosts.takeovers.is_empty());
    assert!(report.hosts.parks.is_empty(), "{:?}", report.hosts.parks);
    // The host loop ran one next incarnation for a rerun exit, the target's, on a free slot of a running host.
    let log = &report.hosts;
    assert_eq!(
        (log.refused_reruns, log.rerun_dropped, log.unslotted),
        (1, 0, 0)
    );
    report
}

/// The hand-driven handoff gives the ownership monitor the outgoing tenure's accepted count at its planned
/// withdrawal. The episode withdraws the owner outside an owner turn, so it emits the tenure's `Commands` and
/// `Withdrawn` steps there, and the teardown of the committed transfer adds the drain's `Commands` step, which the
/// monitor judges against the count at the withdrawal: the device accepted no medium command across the close, the
/// transfer and the drain. The same list with one more accepted command of that tenure fails O2.
#[test]
fn a_handoff_notes_the_outgoing_tenure_s_withdrawal_before_its_close_and_its_teardown_s_drain() {
    use crate::oracle::ownership::{self, Step};
    let config = Config::handoff(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let steps = std::rc::Rc::clone(&fleet.cells[HANDOFF_CELL].world.steps);
    let _inline = Inline::set();
    let report = fleet.play_script(draws).expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    let tenure = handed(&report).tenure;
    let steps = steps.borrow();
    let own: Vec<&Step> = (steps.list.iter())
        .filter(|step| match step {
            Step::Commands { tenure: of, .. } | Step::Withdrawn { tenure: of } => *of == tenure,
            Step::Fenced { .. } | Step::Recovered { .. } | Step::Dropped { .. } => false,
        })
        .collect();
    let [
        ..,
        Step::Commands {
            accepted: before, ..
        },
        Step::Withdrawn { .. },
        Step::Commands {
            accepted: after, ..
        },
    ] = &own[..]
    else {
        panic!("{:?}", &own[own.len().saturating_sub(3)..]);
    };
    assert!(
        *before > 0,
        "the outgoing tenure's device accepted commands"
    );
    assert_eq!(before, after, "the close and the drain accepted no command");
    assert_eq!(ownership::judge(&steps.list), Ok(()));
    let mut later = steps.list.clone();
    later.push(Step::Commands {
        tenure,
        accepted: after + 1,
        succeeded: Vec::new(),
    });
    let judged = ownership::judge(&later).expect_err("a command after the withdrawal");
    assert!(
        matches!(&judged, crate::oracle::Verdict::Violation(broken) if broken.rule == ownership::O2),
        "{judged:?}"
    );
}

/// Boots `config`'s fleet with its script emptied, steps it to the state the scripted handoff episode waits for
/// (the fleet is booted, as `hosts::booted` reads it, and the handoff cell's standby waits) and runs `body` there,
/// which drives the episode by hand. The run ends with `body`: a report would judge an episode its script did not
/// fire.
fn at_the_handoff(
    config: &Config,
    body: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>),
) {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = super::faults::Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut ran = false;
    let _ = fleet.play_script_with(draws, |fleet, live, slots| {
        let mut rounds = 0;
        while !(hosts::booted(fleet) && fleet.cells[HANDOFF_CELL].waiting.is_some()) {
            assert!(rounds < 4 * hosts::TAIL_ROUNDS, "the fleet boots");
            fleet.turn(live);
            rounds += 1;
        }
        body(fleet, live, slots);
        ran = true;
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert!(ran, "the fleet reached the handoff");
}

/// The one row the host log lists for a handoff the test drove, which issued no transfer.
fn unissued(fleet: &Fleet<'_>) -> handoff::Handed {
    let [handed] = &fleet.log.handoffs[..] else {
        panic!("{:?}", fleet.log.handoffs);
    };
    assert_eq!(
        (handed.committed, handed.attempts),
        (false, None),
        "{handed:?}"
    );
    handed.clone()
}

/// A handoff of a tenure that an earlier cause withdrew issues no transfer and leaves the owner open. The tenure
/// withdraws for `Cause::Regression` ahead of the episode, so the episode's planned withdrawal changes nothing: the
/// owner keeps its admission and its volume, the record keeps its owner and standby, and the row carries the exit
/// the earlier cause names.
#[test]
fn a_handoff_of_a_tenure_an_earlier_cause_withdrew_issues_no_transfer_and_leaves_its_owner_open() {
    use crate::failover::serving::{Cause, Event, State};
    at_the_handoff(&Config::handoff(1), |fleet, live, _| {
        let before = fleet.record_now(HANDOFF_CELL);
        let serving = live[HANDOFF_CELL].as_mut().expect("the serving tenure");
        let now = serving.turn * ROUND_US;
        (serving.owner).authority_event(Event::Withdraw(Cause::Regression), now);
        let handed = fleet.hand_off(live, HANDOFF_CELL, false);
        handed.expect("an episode inside the limits");
        let serving = live[HANDOFF_CELL].as_ref().expect("the tenure in its slot");
        assert_eq!(serving.owner.quiesce(), None, "the owner stays open");
        let authority = serving.owner.authority_report();
        assert_eq!(
            (authority.state, authority.withdrawal),
            (State::Withdrawn, Some(Cause::Regression))
        );
        let handed = unissued(fleet);
        let why = "the tenure did not withdraw for the planned exit";
        assert_eq!(handed.refused.as_deref(), Some(why));
        assert_eq!(handed.exit, Some(Exit::Rerun(Rerun::Withdrawn)));
        assert_eq!(fleet.record_now(HANDOFF_CELL), before);
    });
}

/// A handoff of a tenure whose authority closed issues no transfer and leaves the owner open. The authority
/// withdraws for `Cause::Planned` and closes ahead of the episode, so it stands closed, not withdrawn, at the
/// episode's own withdrawal: the planned cause alone does not let the episode close the owner.
#[test]
fn a_handoff_of_a_tenure_whose_authority_closed_issues_no_transfer_and_leaves_its_owner_open() {
    use crate::failover::serving::{Cause, Event, State};
    at_the_handoff(&Config::handoff(1), |fleet, live, _| {
        let before = fleet.record_now(HANDOFF_CELL);
        let serving = live[HANDOFF_CELL].as_mut().expect("the serving tenure");
        let now = serving.turn * ROUND_US;
        (serving.owner).authority_event(Event::Withdraw(Cause::Planned), now);
        serving.owner.authority_event(Event::Close, now);
        let handed = fleet.hand_off(live, HANDOFF_CELL, false);
        handed.expect("an episode inside the limits");
        let serving = live[HANDOFF_CELL].as_ref().expect("the tenure in its slot");
        assert_eq!(serving.owner.quiesce(), None, "the owner stays open");
        let authority = serving.owner.authority_report();
        assert_eq!(
            (authority.state, authority.withdrawal),
            (State::Closed, Some(Cause::Planned))
        );
        let handed = unissued(fleet);
        let why = "the tenure did not withdraw for the planned exit";
        assert_eq!(handed.refused.as_deref(), Some(why));
        assert_eq!(handed.exit, Some(Exit::Rerun(Rerun::Planned)));
        assert_eq!(fleet.record_now(HANDOFF_CELL), before);
    });
}

/// A loss watches the shards that serve when it opens, and draws its GETs among them. It leaves out a tenure whose
/// serving duties named an exit while its authority still reads `Serving`, as after a stop request. It also leaves
/// out a tenure whose authority withdrew while its duties have named no exit, as in the turns between a planned
/// transfer's withdrawal, which closes the owner, and the `Stopped` exit of its committed transfer.
#[test]
fn a_loss_watches_no_shard_whose_duties_named_an_exit_or_whose_authority_withdrew() {
    use crate::failover::serving::{Cause, Event, State};
    const EXITED: usize = 0;
    const WITHDRAWN: usize = 1;
    at_the_handoff(&Config::handoff(1), |fleet, live, _| {
        let exited = live[EXITED].as_mut().expect("a serving tenure");
        exited.duty_exit = Some(Exit::Stopped);
        assert_eq!(exited.owner.authority_state(), State::Serving);
        let withdrawn = live[WITHDRAWN].as_mut().expect("a serving tenure");
        let now = withdrawn.turn * ROUND_US;
        (withdrawn.owner).authority_event(Event::Withdraw(Cause::Planned), now);
        assert_eq!(withdrawn.owner.authority_state(), State::Withdrawn);
        assert_eq!(withdrawn.duty_exit, None);
        let opened = fleet.open_loss(live, Vec::new(), hosts::Ends::Hosts);
        opened.expect("a loss inside the limits");
        let episode = &fleet.losses.last().expect("the opened loss").episode;
        let watched: Vec<usize> = episode.before.iter().map(|sampled| sampled.at).collect();
        assert!(
            !watched.contains(&EXITED),
            "the loss watches a tenure whose duties named an exit: {watched:?}"
        );
        assert!(
            !watched.contains(&WITHDRAWN),
            "the loss watches a tenure whose authority withdrew: {watched:?}"
        );
        let serving: Vec<usize> = (0..fleet.cells.len())
            .filter(|at| ![EXITED, WITHDRAWN].contains(at))
            .collect();
        assert_eq!(watched, serving, "every other shard serves and is watched");
        assert!(!episode.due.is_empty(), "the loss draws its GETs");
        assert!(
            episode.due.iter().all(|due| watched.contains(&due.at)),
            "each GET is drawn for a watched shard"
        );
    });
}

/// The ended-target form ends the target's attach on the volume the shard record names active, on whose record the
/// episode found the target's live enrolled pair. The test hands off the first cell whose named standby holds a
/// live attach on a second volume and holds the cell's own volume apart from the record's by pointing the cell at
/// that second volume. The episode ends the entry on the record's volume and leaves the second volume's entry live.
#[test]
fn an_ended_handoff_ends_the_target_s_attach_on_the_volume_its_shard_record_names_active() {
    use crate::storage::store::Key;
    at_the_handoff(&Config::handoff_ended(1), |fleet, live, _| {
        let attached = |fleet: &Fleet<'_>, volume, host| {
            let mut client = crate::storage::store_tests::client(&fleet.store);
            let read = client.read::<VolumeRecord>(Key::Volume(volume));
            let read = read.expect("the volume's record");
            read.value().live(host).is_some()
        };
        let found = (0..fleet.cells.len()).find_map(|at| {
            let record = fleet.record_now(at);
            let target = record.standby?;
            let volumes = fleet.cells.iter().map(|cell| cell.placement.volume);
            let second = volumes
                .filter(|&volume| volume != record.active)
                .find(|&volume| attached(fleet, volume, target))?;
            Some((at, record.active, target, second))
        });
        let (at, active, target, second) = found.expect("a standby attached to two volumes");
        assert_eq!(fleet.cells[at].placement.volume, active);
        assert!(attached(fleet, active, target));
        fleet.cells[at].placement.volume = second;
        let handed = fleet.hand_off(live, at, true);
        fleet.cells[at].placement.volume = active;
        handed.expect("an episode inside the limits");
        assert!(
            !attached(fleet, active, target),
            "the attach on the record's active volume ended"
        );
        assert!(
            attached(fleet, second, target),
            "the second volume keeps its attach"
        );
        let handoffs = &fleet.log.handoffs;
        assert!(
            matches!(&handoffs[..], [handed] if handed.ended && handed.committed),
            "{handoffs:?}"
        );
    });
}

/// Parks that share only their cell, or only their process, stand side by side: a host runs one process a shard, so
/// one member parks on two cells, and two members park on one cell.
#[test]
fn parks_that_share_only_a_cell_or_only_a_process_stand_side_by_side() {
    at_the_handoff(&Config::handoff(1), |fleet, _, _| {
        let placement = fleet.cells[HANDOFF_CELL].placement;
        fleet.park_retired((HANDOFF_CELL, placement.owner), &Exit::Retired, None);
        fleet.park_retired((0, placement.owner), &Exit::Retired, None);
        fleet.park_retired((HANDOFF_CELL, placement.standby), &Exit::Retired, None);
        let parks: Vec<(usize, usize)> = (fleet.parks.iter())
            .map(|parked| (parked.at, parked.member))
            .collect();
        let expected = [
            (HANDOFF_CELL, placement.owner),
            (0, placement.owner),
            (HANDOFF_CELL, placement.standby),
        ];
        assert_eq!(parks, expected);
    });
}

/// A retired serving tenure's process that holds a park of its cell parks there no second time: the fleet asserts
/// one park a process and cell.
#[test]
#[should_panic(expected = "parks twice on cell")]
fn a_second_park_of_a_retired_tenure_s_process_on_its_cell_fails_the_fleet_s_assertion() {
    at_the_handoff(&Config::handoff(1), |fleet, _, _| {
        let member = fleet.cells[HANDOFF_CELL].placement.owner;
        fleet.park_retired((HANDOFF_CELL, member), &Exit::Retired, None);
        assert_eq!(fleet.parks.len(), 1, "the first park");
        fleet.park_retired((HANDOFF_CELL, member), &Exit::Retired, None);
    });
}

/// A restart that ends with a parking exit while its process holds a park of the cell parks no second time: the
/// fleet asserts one park a process and cell.
#[test]
#[should_panic(expected = "parks twice on cell")]
fn a_second_park_of_a_restart_s_process_on_its_cell_fails_the_fleet_s_assertion() {
    at_the_handoff(&Config::handoff(1), |fleet, _, slots| {
        let member = fleet.cells[HANDOFF_CELL].placement.standby;
        let (grounds, _) = slots.take(member);
        fleet.park(slots, (HANDOFF_CELL, member, 0), grounds, &Exit::Retired);
        assert_eq!(fleet.parks.len(), 1, "the first park");
        fleet.park(slots, (HANDOFF_CELL, member, 0), grounds, &Exit::Retired);
    });
}

/// A restart that parks ends the hold its process's earlier incarnation left on the cell. The ended-target handoff
/// names its target owner over an ended attach, and the target's process holds the cell as an incarnation that
/// ended `Exit::Held` on a stalled volume leaves it, with its device hold. The cell's restart, which a cleared stall
/// queues, refuses at the ended attach and parks: the cell keeps no hold of the member, so the parked process
/// publishes no `Held` status, and the parked-status rule's log lists nothing.
#[test]
fn a_restart_that_parks_ends_the_hold_its_earlier_incarnation_left() {
    use super::volumes::Held;
    at_the_handoff(&Config::handoff_ended(1), |fleet, live, slots| {
        let handed = fleet.hand_off(live, HANDOFF_CELL, true);
        handed.expect("an episode inside the limits");
        let target = fleet.cells[HANDOFF_CELL].placement.standby;
        fleet.held(HANDOFF_CELL, target, Held::of_restart(None));
        fleet.cells[HANDOFF_CELL].device_holds.insert(target);
        let held = |fleet: &Fleet<'_>, live: &Live<'_>| fleet.holds(live, target).count();
        assert_eq!(held(fleet, live), 1, "the earlier incarnation's hold");
        let restarted = fleet.restart_named(live, slots, HANDOFF_CELL);
        restarted.expect("a restart inside the limits");
        assert!(
            fleet.parked_on(HANDOFF_CELL).contains(&target),
            "{:?}",
            fleet.parks
        );
        assert_eq!(held(fleet, live), 0, "the park ended the hold");
        let cell = &fleet.cells[HANDOFF_CELL];
        assert!(!cell.device_holds.contains(&target), "the device hold");
        let t = fleet.detector_now() + fleet.agent_phase(target);
        let statuses = fleet.statuses(live, target, t);
        let shard = fleet.cells[HANDOFF_CELL].placement.shard;
        let held: Vec<_> = (statuses.iter())
            .filter(|status| status.shard == shard && status.entry.is_some())
            .collect();
        assert!(held.is_empty(), "{held:?}");
        let published = &fleet.log.parked_published;
        assert!(published.is_empty(), "{published:?}");
    });
}

/// A parked process runs no standby view period: it is one process, and its park's view periods read its role. The
/// ended-target handoff parks its target. The outgoing owner's member then holds the cell again under a record that
/// names it owner and the parked process's host standby. The view period of the waits runs no period for the parked
/// process and publishes no `Standby` for it, and the park's next view period reads the standby role and ends the
/// park at `Rerun(RoleChanged)`, which queues the process's next incarnation.
#[test]
fn a_parked_process_runs_no_standby_view_period() {
    at_the_handoff(&Config::handoff_ended(1), |fleet, live, slots| {
        let target = park_the_target(fleet, live, slots);
        let owner = fleet.cells[HANDOFF_CELL].placement.owner;
        let record = fleet.record_now(HANDOFF_CELL);
        let members = &fleet.topology.members;
        let taken = ShardRecord {
            owner: members[owner].host,
            standby: Some(members[target].host),
            attempts: record.attempts + 1,
            ..record
        };
        super::host_tests::commit_shard(fleet, &taken);
        fleet.cells[HANDOFF_CELL].holder = owner;
        let periods = fleet.cells[HANDOFF_CELL].waits.len();
        fleet.standby_waits();
        let cell = &fleet.cells[HANDOFF_CELL];
        assert_eq!(cell.waits.len(), periods, "no standby period");
        assert_eq!(cell.waiting, None, "no Standby status");
        assert!(fleet.parked_on(HANDOFF_CELL).contains(&target));
        fleet.park_periods();
        assert!(fleet.parks.is_empty(), "{:?}", fleet.parks);
        let left = fleet.log.parks[0].left.clone();
        let (_, exit) = left.expect("the park's end");
        assert_eq!(exit, Some(Exit::Rerun(Rerun::RoleChanged)));
        assert!(fleet.refused.contains_key(&(HANDOFF_CELL, target)));
    });
}

/// A park whose last view period ended with an exit that names a rerun queues its process's next incarnation as a
/// first refusal that is due in the round the park ended: its entry holds the round before. The recovery of that
/// incarnation counts its rounds from the round the park ended. The entry replaces an earlier one of the process,
/// and the process leaves the refusals that recurred, so the host loop runs on until the incarnation's turn. A park
/// that a crash of its host ended, and one whose period ended with an exit that names no rerun, queue nothing.
#[test]
fn a_park_that_ends_at_a_rerun_exit_queues_a_first_refusal_from_the_round_it_ended() {
    at_the_handoff(&Config::handoff(1), |fleet, _, _| {
        let key = (HANDOFF_CELL, fleet.cells[HANDOFF_CELL].placement.standby);
        let (round, since) = (fleet.round, fleet.round - fleet.host_start);
        assert!(round > 1, "a round with two rounds before it");
        let changed = Exit::Rerun(Rerun::RoleChanged);
        fleet.park_retired(key, &Exit::Retired, None);
        fleet.refused.insert(key, (round - 2, true));
        fleet.recurred.insert(key);
        fleet.leave_park(0, Some(changed.clone()));
        assert!(fleet.parks.is_empty(), "{:?}", fleet.parks);
        assert_eq!(fleet.log.parks[0].left, Some((since, Some(changed))));
        assert_eq!(fleet.refused.get(&key), Some(&(round - 1, false)));
        assert_eq!(fleet.rerun_starts.get(&key), Some(&round));
        assert!(!fleet.recurred.contains(&key), "a first refusal");
        for (entry, exit) in [(1, None), (2, Some(Exit::Deposed))] {
            fleet.refused.clear();
            fleet.rerun_starts.clear();
            fleet.park_retired(key, &Exit::Retired, None);
            fleet.leave_park(0, exit.clone());
            assert_eq!(fleet.log.parks[entry].left, Some((since, exit.clone())));
            assert!(fleet.refused.is_empty(), "{exit:?}: {:?}", fleet.refused);
            let starts = &fleet.rerun_starts;
            assert!(starts.is_empty(), "{exit:?}: {starts:?}");
        }
    });
}

/// Drives the ended-target handoff of the handoff cell by hand until its target parks, and returns the target's
/// member: the target's wait reads the restart role, and its next incarnation refuses at the ended attach and parks.
fn park_the_target<'w>(fleet: &mut Fleet<'_>, live: &mut Live<'w>, slots: &mut Slots<'w>) -> usize {
    let handed = fleet.hand_off(live, HANDOFF_CELL, true);
    handed.expect("an episode inside the limits");
    let mut rounds = 0;
    while fleet.parks.is_empty() {
        assert!(rounds < hosts::TAIL_ROUNDS, "the target parks");
        match fleet.refused_due() {
            Some(due) => {
                let rerun = fleet.rerun_refused(live, slots, due);
                rerun.expect("an incarnation inside the limits");
            }
            None => fleet.turn(live),
        }
        rounds += 1;
    }
    fleet.cells[HANDOFF_CELL].placement.standby
}

/// A restart queued for a cell whose named owner's process is parked starts no second incarnation. The ended-target
/// handoff parks its target: the record names the target's host owner, and its restart refused at the ended attach.
/// The cell's restart, which a cleared stall queues for the host the record names owner, then runs nothing: the
/// parked process is that host's process for the cell, so the fleet keeps its one park and takes no tenure slot.
#[test]
fn a_restart_queued_for_a_cell_whose_named_owner_is_parked_starts_no_second_incarnation() {
    at_the_handoff(&Config::handoff_ended(1), |fleet, live, slots| {
        let target = park_the_target(fleet, live, slots);
        let record = fleet.record_now(HANDOFF_CELL);
        assert_eq!(record.owner, fleet.topology.members[target].host);
        assert!(live[HANDOFF_CELL].is_none(), "no tenure serves the cell");
        let parked = fleet.parks.clone();
        assert!(
            matches!(&parked[..], [park] if (park.at, park.member) == (HANDOFF_CELL, target)),
            "{parked:?}"
        );
        let used = slots.used.clone();
        let restarted = fleet.restart_named(live, slots, HANDOFF_CELL);
        restarted.expect("a restart inside the limits");
        assert_eq!(fleet.parks, parked, "the one park");
        assert_eq!(slots.used, used, "no second tenure slot");
        assert_eq!(fleet.log.parks.len(), 1, "{:?}", fleet.log.parks);
    });
}

/// Hands the handoff cell off to its ended target, lets `queue` add an incarnation of the target's process to a
/// queue, and runs the cell's restart, which a cleared stall queues and the host loop runs ahead of the reruns that
/// are due. The restart refuses at the ended attach and parks the target. Returns the target's member, the tenure
/// the record names and the count of dropped reruns ahead of the restart.
fn park_the_target_behind_a_queued_incarnation<'w>(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'w>,
    slots: &mut Slots<'w>,
    queue: impl FnOnce(&mut Fleet<'_>, usize, Tenure),
) -> (usize, Tenure, u32) {
    let handed = fleet.hand_off(live, HANDOFF_CELL, true);
    handed.expect("an episode inside the limits");
    let target = fleet.cells[HANDOFF_CELL].placement.standby;
    let record = fleet.record_now(HANDOFF_CELL);
    assert_eq!(record.owner, fleet.topology.members[target].host);
    let tenure = super::owners::tenure_at(crate::failover::retire::Target::of(&record));
    assert!(fleet.parks.is_empty(), "{:?}", fleet.parks);
    queue(fleet, target, tenure);
    let (used, dropped) = (slots.used.clone(), fleet.log.rerun_dropped);
    let restarted = fleet.restart_named(live, slots, HANDOFF_CELL);
    restarted.expect("a restart inside the limits");
    let parks = &fleet.parks;
    assert!(
        matches!(&parks[..], [park] if (park.at, park.member) == (HANDOFF_CELL, target)),
        "{parks:?}"
    );
    assert_eq!(fleet.log.parks.len(), 1, "{:?}", fleet.log.parks);
    let taken = slots.used.iter().filter(|used| **used).count();
    let before = used.iter().filter(|used| **used).count();
    assert_eq!(taken, before + 1, "the park's one tenure slot");
    (target, tenure, dropped)
}

/// A restart that parks replaces the incarnation queued for its process. The ended-target handoff's target has a
/// next incarnation of its process queued in `Fleet::refused`, with its start round and its mark of a refusal that
/// recurred, when the cell's restart runs. The restart's incarnation drops the entry with its marks and counts it
/// as it starts, and then refuses at the ended attach and parks: no entry of the parked process is left for the
/// host loop to run, so no second incarnation starts beside the park.
#[test]
fn a_restart_that_parks_drops_the_incarnation_queued_for_its_process() {
    at_the_handoff(&Config::handoff_ended(1), |fleet, live, slots| {
        let queue = |fleet: &mut Fleet<'_>, target: usize, _| {
            let key = (HANDOFF_CELL, target);
            fleet.refused.insert(key, (fleet.round - 1, false));
            fleet.rerun_starts.insert(key, 0);
            fleet.recurred.insert(key);
        };
        let (target, _, dropped) =
            park_the_target_behind_a_queued_incarnation(fleet, live, slots, queue);
        let key = (HANDOFF_CELL, target);
        let left = (
            fleet.refused.contains_key(&key),
            fleet.rerun_starts.contains_key(&key),
            fleet.recurred.contains(&key),
        );
        assert_eq!(left, (false, false, false), "{:?}", fleet.refused);
        assert_eq!(fleet.log.rerun_dropped, dropped + 1, "the entry is counted");
    });
}

/// A restart that parks replaces the rerun queued for its process's ended tenure. The ended-target handoff's target
/// has a rerun of its process queued in `Fleet::reruns`, at the tenure the record names, when the cell's restart
/// runs. The restart's incarnation drops the rerun and counts it as it starts, and then refuses at the ended attach
/// and parks: no rerun of the parked process is left for the host loop to run. A rerun of another member's process
/// for the cell stays queued through that member's restart.
#[test]
fn a_restart_that_parks_drops_the_rerun_queued_for_its_process_s_ended_tenure() {
    at_the_handoff(&Config::handoff_ended(1), |fleet, live, slots| {
        let queue = |fleet: &mut Fleet<'_>, target: usize, tenure| {
            let ended = fleet.round - 1;
            fleet.reruns.insert(HANDOFF_CELL, (target, tenure, ended));
        };
        let (_, _, dropped) =
            park_the_target_behind_a_queued_incarnation(fleet, live, slots, queue);
        assert!(fleet.reruns.is_empty(), "{:?}", fleet.reruns);
        assert_eq!(fleet.log.rerun_dropped, dropped + 1, "the rerun is counted");
    });
    at_the_handoff(&Config::handoff_ended(1), |fleet, live, slots| {
        let other = fleet.cells[HANDOFF_CELL].placement.owner;
        let queue = |fleet: &mut Fleet<'_>, target: usize, tenure| {
            assert_ne!(other, target);
            let ended = fleet.round - 1;
            fleet.reruns.insert(HANDOFF_CELL, (other, tenure, ended));
        };
        let (_, tenure, dropped) =
            park_the_target_behind_a_queued_incarnation(fleet, live, slots, queue);
        let queued: Vec<_> = (fleet.reruns.iter())
            .map(|(&at, &(member, ended, _))| (at, member, ended))
            .collect();
        assert_eq!(queued, [(HANDOFF_CELL, other, tenure)]);
        assert_eq!(fleet.log.rerun_dropped, dropped, "another process's rerun");
    });
}

/// The unwaited target's fast witness: the planned handoff's report altered so that the target reads no role change,
/// as a target whose wait stops at the transfer reads none, leaves the target-lineage witness `Unrun`. The scheduled
/// case runs the live control ([`target_unwaited_on`]) on root 1.
#[test]
fn a_handoff_report_with_no_role_change_of_its_target_reads_the_lineage_witness_unrun() {
    let report = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let mut unwaited = report.clone();
    (unwaited.hosts.role_changes).retain(|&(_, shard, _)| shard != S6);
    assert_eq!(
        hosts::TARGET_SERVED,
        "witness target-lineage-served missing"
    );
    assert_eq!(
        hosts::expected(&unwaited),
        Verdict::Unrun(hosts::TARGET_SERVED)
    );
}

/// `Plant::TargetUnwaited` marks a run planted only in a view period whose wait it withholds: the waiting process is
/// the handoff's target, a running process on the host the record names owner, and the record names no running
/// standby, whose period would run ahead of the target's. Each case holds one of those apart on the handoff cell and
/// runs one view period of the waits. After the committed transfer the plant withholds the target's period and
/// marks the run, and with no plant that period runs. A running standby the record names, a waiting process on a
/// host the record does not name owner and a target whose host is paused each leave the run unplanted: the plant
/// withheld no period there.
#[test]
fn the_unwaited_target_plant_marks_a_run_only_where_it_withholds_the_target_s_period() {
    use crate::failover::retire::Target;
    let planted = Config::handoff(1).hostile(Plant::TargetUnwaited, HANDOFF_CELL as u32);
    type Arrange = fn(&mut Fleet<'_>, &mut Live<'_>);
    // Whether one view period in the state `arrange` leaves marks the run planted, and the wait periods it ran.
    let period = |config: &Config, arrange: Arrange| {
        let mut read = None;
        at_the_handoff(config, |fleet, live, _| {
            arrange(fleet, live);
            let periods = fleet.cells[HANDOFF_CELL].waits.len();
            fleet.standby_waits();
            let ran = fleet.cells[HANDOFF_CELL].waits.len() - periods;
            read = Some((fleet.planted, ran));
        });
        read.expect("the view period ran")
    };
    let transfer: Arrange = |fleet, live| {
        let handed = fleet.hand_off(live, HANDOFF_CELL, false);
        handed.expect("an episode inside the limits");
        let cell = &fleet.cells[HANDOFF_CELL];
        let target = cell.placement.standby;
        assert_eq!(
            fleet.record_now(HANDOFF_CELL).owner,
            fleet.topology.members[target].host
        );
        assert!(cell.waiting.is_some_and(|(of, ..)| of == target));
    };
    assert_eq!(period(&planted, transfer), (true, 0), "the target");
    assert_eq!(
        period(&Config::handoff(1), transfer),
        (false, 1),
        "no plant"
    );
    let beside_a_standby: Arrange = |fleet, live| {
        let handed = fleet.hand_off(live, HANDOFF_CELL, false);
        handed.expect("an episode inside the limits");
        let placement = fleet.cells[HANDOFF_CELL].placement;
        let third = (0..fleet.topology.members.len())
            .find(|&member| member != placement.owner && member != placement.standby);
        let standby = fleet.topology.members[third.expect("a third host")].host;
        let record = fleet.record_now(HANDOFF_CELL);
        super::host_tests::commit_shard(
            fleet,
            &ShardRecord {
                standby: Some(standby),
                ..record
            },
        );
    };
    let (marked, _) = period(&planted, beside_a_standby);
    assert!(
        !marked,
        "a running standby's period runs ahead of the target"
    );
    let elsewhere: Arrange = |fleet, _| {
        let placement = fleet.cells[HANDOFF_CELL].placement;
        let record = fleet.record_now(HANDOFF_CELL);
        assert_eq!(record.owner, fleet.topology.members[placement.owner].host);
        fleet.hosts[placement.standby].up = hosts::Up::Paused;
        let third = (0..fleet.topology.members.len())
            .find(|&member| member != placement.owner && member != placement.standby);
        let waiting = (
            third.expect("a third host"),
            Target::of(&record),
            record.active,
        );
        fleet.cells[HANDOFF_CELL].waiting = Some(waiting);
    };
    assert_eq!(
        period(&planted, elsewhere),
        (false, 0),
        "a waiting process on a host the record does not name owner"
    );
    let paused: Arrange = |fleet, live| {
        let handed = fleet.hand_off(live, HANDOFF_CELL, false);
        handed.expect("an episode inside the limits");
        let target = fleet.cells[HANDOFF_CELL].placement.standby;
        fleet.hosts[target].up = hosts::Up::Paused;
    };
    assert_eq!(period(&planted, paused), (false, 0), "a paused target");
}

/// The live control on `root`: a target whose wait stops at the transfer never serves through its lineage arm. The
/// host rules read the lineage witness missing, and the credit reads the failed settle verdict ahead of them, since
/// no owner serves s6 when the run ends.
pub(super) fn target_unwaited_on(root: u64) {
    let config = Config::handoff(root).hostile(Plant::TargetUnwaited, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted);
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun(hosts::TARGET_SERVED),
        "{}",
        report.lines().join("\n")
    );
    assert_eq!(
        report.credit(),
        Verdict::Fail(
            "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound",
            format!("shard {S6}")
        ),
        "{}",
        report.summary()
    );
    handed(&report);
    assert!(report.hosts.role_changes.is_empty());
    let hosts: Vec<u64> = (report.activated_at(HANDOFF_CELL).iter())
        .map(|(_, host)| host.get())
        .collect();
    assert_eq!(hosts, [H4]);
}

#[test]
fn a_transfer_to_an_ended_target_parks_it_and_the_designated_host_takes_the_shard_over_warm() {
    a_transfer_to_an_ended_target_parks_it_and_the_designated_host_takes_the_shard_over_warm_on(1);
}

pub(super) fn a_transfer_to_an_ended_target_parks_it_and_the_designated_host_takes_the_shard_over_warm_on(
    root: u64,
) {
    let config = Config::handoff_ended(root);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(replay(&config, &report.recording()).as_ref(), Ok(&report));
    the_designated_host_took_the_ended_target_s_shard_over(&report, true);
    let _no_retry = crate::host::recover::NoRetry::set();
    let report = super::run(&config).expect("a run inside the limits");
    the_designated_host_took_the_ended_target_s_shard_over(&report, false);
}

/// The outcome of the ended-target handoff `report` logs: with `at_mark`, H4's takeover starts at the mark of H1's
/// ended attach; without it, at the nomination behind the drop of H1's health bit.
fn the_designated_host_took_the_ended_target_s_shard_over(report: &Report, at_mark: bool) {
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    assert!(handed(report).ended);
    let versions = from_transfer(report);
    assert_eq!(
        (versions[1].owner.get(), versions[1].standby),
        (H1, None),
        "the record names the ended target"
    );
    // The ended target writes nothing: no version names H1 at a later attempt than the transfer's.
    let bumped = (versions.iter())
        .any(|record| record.owner.get() == H1 && record.attempts != versions[1].attempts);
    assert!(!bumped, "{versions:?}");
    let parks = &report.hosts.parks;
    assert_eq!(parks.len(), 1, "{parks:?}");
    let park = &parks[0];
    assert_eq!((park.shard, park.host), (S6, H1));
    assert_eq!(
        park.exit,
        Exit::Refused(Refusal::Restart(Check::Local(Local::Ended)))
    );
    assert!(park.commands.is_empty(), "{:?}", park.commands);
    // Two next incarnations ran for a rerun exit: the target's restart that parks, and its rerun when the park ends.
    // Each found a free slot of its running host.
    let log = &report.hosts;
    assert_eq!(
        (log.refused_reruns, log.rerun_dropped, log.unslotted),
        (2, 0, 0)
    );
    let (left, exit) = park.left.clone().expect("the park ends at the takeover");
    assert_eq!(exit, Some(Exit::Rerun(Rerun::RoleChanged)));
    assert!(park.periods > 1 && left > park.round, "{park:?}");
    assert!(!held(report).contains(&(H1, S6)), "{:?}", report.hosts.held);
    assert!(report.hosts.parked_published.is_empty());
    let exempt = match at_mark {
        true => std::collections::BTreeSet::new(),
        false => std::collections::BTreeSet::from([S6]),
    };
    assert_eq!(
        report.hosts.exempt, exempt,
        "H1's health bit drops only where its silence passes the scaled grace"
    );
    let fresh = crate::failover::standbys::Need::Fresh;
    let designated = (report.recon.designations.iter())
        .find(|d| d.shard == S6 && d.repair == reconcile::Repair::Need(fresh))
        .expect("a fresh-host designation of s6");
    assert_eq!(
        designated.host, H4,
        "the fresh need prefers the host with a live attach, the outgoing owner"
    );
    assert_eq!(report.hosts.nominations == 0, at_mark);
    assert!(hosts::marked(report, S6, H1));
    let taken: Vec<(u32, u64)> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    assert_eq!(taken, [(S6, H4)]);
    let last = report.shards[HANDOFF_CELL]
        .recoveries
        .last()
        .expect("H4's load");
    assert_eq!(last.host.get(), H4);
    let (requested, served) = last.sweep.expect("H4's sweep");
    assert!(requested > 0 && requested == served, "{:?}", last.sweep);
    // The parked target activates no tenure: s6's activations are the boot's and the takeover's, both H4's.
    let activated = report.activated_at(HANDOFF_CELL);
    let hosts: Vec<u64> = activated.iter().map(|(_, host)| host.get()).collect();
    assert_eq!(hosts, [H4, H4]);
    assert_eq!(report.verdicts.settles, Verdict::Pass);
}

#[test]
fn control_a_restart_that_reports_after_its_ended_refusal_fails_the_parked_device_rule() {
    let config = Config::handoff_ended(1).hostile(Plant::ParkedCommand, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    let parks = &report.hosts.parks;
    assert_eq!(parks.len(), 1, "{parks:?}");
    // One Report from the restart, before the park, and one from the park's first view period, each on its list.
    assert_eq!(parks[0].commands, ["report"]);
    assert_eq!(parks[0].in_periods, ["report"]);
    let restart = "a restart that refused its ended attach issued a reservation command";
    let period = "a parked process issued a reservation command in a view period";
    let failed = |report: &Report, rule: &str| match hosts::expected(report) {
        Verdict::Fail(failed, at) => {
            assert_eq!(failed, rule);
            assert!(at.starts_with(&format!("shard {S6} host {H1}")), "{at}");
        }
        other => panic!("{rule}: {other:?}\n{}", report.lines().join("\n")),
    };
    // The restart's command is judged first, and each list alone fails the rule that reads it.
    failed(&report, restart);
    let mut waited = report.clone();
    waited.hosts.parks[0].commands.clear();
    failed(&waited, period);
    let mut restarted = report.clone();
    restarted.hosts.parks[0].in_periods.clear();
    failed(&restarted, restart);
}

/// The parked-period rule's live control: a parked process that issues a reservation command in a view period fails
/// the rule, whichever exit parked it. In the foreign-attachment run s0's serving tenure ends `Retire` and its
/// process parks with no restart. Under `Plant::ParkedCommand` on s0 the park's first view period issues one
/// extended Report through its host's device double: the park lists no command of a restart and that one period
/// command, the run reads planted, and the host rules fail `PARKED_PERIOD` by name.
#[test]
fn control_a_retired_tenure_s_park_that_reports_in_a_view_period_fails_the_parked_period_rule() {
    let config = Config::foreign_attach(1).hostile(Plant::ParkedCommand, 0);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    let parks = &report.hosts.parks;
    let [park] = &parks[..] else {
        panic!("{parks:?}");
    };
    assert!(matches!(park.exit, Exit::Retire(_)), "{park:?}");
    assert!(park.commands.is_empty(), "{park:?}");
    assert_eq!(park.in_periods, ["report"]);
    match hosts::expected(&report) {
        Verdict::Fail(rule, at) => {
            assert_eq!(
                rule,
                "a parked process issued a reservation command in a view period"
            );
            assert!(at.starts_with("shard 1 host 1001"), "{at}");
        }
        other => panic!("{other:?}\n{}", report.lines().join("\n")),
    }
}

/// The two rules on a park's reservation commands read its two lists by its exit. A restart that refused at its
/// ended attach refused ahead of its device step, so a command on its restart's list fails `PARKED_DEVICE`; a park
/// at another exit may follow a device step, so the same list fails no rule there. A command on the period list
/// fails `PARKED_PERIOD` for either park. Each case alters one list of a passing report: the ended-target handoff's,
/// whose park refused `Local(Ended)`, and the foreign-attachment run's, whose park follows a `Retire` exit.
#[test]
fn the_parked_rules_read_a_restart_s_commands_by_its_exit_and_a_period_s_for_every_park() {
    let ended = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    let retired = run_shared(&Config::foreign_attach(1)).expect("a run inside the limits");
    // The exit of the one park of a report that passes the host rules with both of the park's lists empty.
    let parked = |report: &Report| {
        let parks = &report.hosts.parks;
        let [park] = &parks[..] else {
            panic!("{parks:?}");
        };
        assert!(park.commands.is_empty(), "{park:?}");
        assert!(park.in_periods.is_empty(), "{park:?}");
        assert_eq!(hosts::expected(report), Verdict::Pass, "{park:?}");
        park.exit.clone()
    };
    let refused = Exit::Refused(Refusal::Restart(Check::Local(Local::Ended)));
    assert_eq!(parked(&ended), refused);
    assert!(matches!(parked(&retired), Exit::Retire(_)));
    let judged = |report: &Report, alter: fn(&mut handoff::Park)| {
        let mut altered = report.clone();
        alter(&mut altered.hosts.parks[0]);
        hosts::expected(&altered).rule()
    };
    let restart = Some(hosts::PARKED_DEVICE);
    let period = Some(hosts::PARKED_PERIOD);
    assert_eq!(judged(&ended, |park| park.commands.push("report")), restart);
    assert_eq!(judged(&retired, |park| park.commands.push("report")), None);
    assert_eq!(
        judged(&ended, |park| park.in_periods.push("report")),
        period
    );
    assert_eq!(
        judged(&retired, |park| park.in_periods.push("report")),
        period
    );
    assert_eq!(
        hosts::PARKED_PERIOD,
        "a parked process issued a reservation command in a view period"
    );
}

/// Both command lists of a park stand inside a run's digest: the host line and the host log's `Debug` form print each
/// park whole, and a report's hash line reads that form. The summary line names a failing rule with the list that
/// rule read, so each case adds a command to a list no rule reads on its report, and the summary stays as it was.
/// The period list is altered on the ended-target handoff's report once its park lists a command of its restart,
/// which fails `PARKED_DEVICE` ahead of the period rule; the restart's list is altered on the foreign-attachment
/// run's report, whose park follows a `Retire` exit.
#[test]
fn the_digest_of_a_run_changes_with_each_command_list_of_a_park() {
    let mut ended = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    let retired = run_shared(&Config::foreign_attach(1)).expect("a run inside the limits");
    for report in [&ended, &retired] {
        let parks = &report.hosts.parks;
        assert_eq!(parks.len(), 1, "{parks:?}");
        assert_eq!(hosts::expected(report), Verdict::Pass, "{parks:?}");
    }
    ended.hosts.parks[0].commands.push("report");
    type Edit = fn(&mut handoff::Park);
    let cases: [(&str, &Report, Option<&str>, Edit); 2] = [
        (
            "the period list",
            &ended,
            Some(hosts::PARKED_DEVICE),
            |park| park.in_periods.push("report"),
        ),
        ("the restart's list", &retired, None, |park| {
            park.commands.push("report")
        }),
    ];
    for (list, report, rule, edit) in cases {
        let mut edited = report.clone();
        edit(&mut edited.hosts.parks[0]);
        assert_eq!(hosts::expected(report).rule(), rule, "{list}");
        assert_eq!(hosts::expected(&edited).rule(), rule, "{list}");
        assert_eq!(edited.summary(), report.summary(), "{list}");
        assert_ne!(edited.digest(), report.digest(), "{list}");
    }
}

/// `Plant::ParkedCommand` marks the run planted where a park's first view period issues its Report, however the park
/// began. A retired serving tenure's park begins with no restart, so no restart marked the run before it: the
/// handoff cell's holder parks as `Fleet::park_retired` parks it, the park's first period issues the planted Report,
/// and the run reads planted with that one command on the park's period list.
#[test]
fn a_planted_report_in_a_retired_tenure_s_park_marks_the_run_planted() {
    use crate::failover::retire::Target;
    let config = Config::handoff(1).hostile(Plant::ParkedCommand, HANDOFF_CELL as u32);
    at_the_handoff(&config, |fleet, _, _| {
        let member = fleet.cells[HANDOFF_CELL].holder;
        let retire = Exit::Retire(Target::of(&fleet.record_now(HANDOFF_CELL)));
        assert!(!fleet.planted, "no restart parked under the plant");
        fleet.park_retired((HANDOFF_CELL, member), &retire, None);
        fleet.park_periods();
        let parks = &fleet.log.parks;
        assert!(
            matches!(&parks[..], [park] if park.periods == 1 && park.in_periods == ["report"]),
            "{parks:?}"
        );
        assert!(
            fleet.planted,
            "the park's first period issued the plant's Report"
        );
    });
}

/// The unscaled grace's fast witness: the ended-target handoff's report altered so that s6 ends unserved with no
/// blocker, as with every agent left at its unscaled restart grace, fails F5 by `UNSETTLED`. The scheduled case
/// runs the live control ([`unscaled_grace_on`]) on root 1.
#[test]
fn an_ended_handoff_report_whose_shard_ends_unserved_with_no_blocker_fails_f5_unsettled() {
    let report = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    let judged = |report: &Report| report.judged().settles;
    assert_eq!(judged(&report), Verdict::Pass);
    let mut stranded = report.clone();
    let settled = (stranded.evidence.settled.iter_mut()).find(|of| of.shard.get() == S6);
    let settled = settled.expect("s6's settle state");
    (settled.served, settled.blocker) = (false, None);
    assert_eq!(
        judged(&stranded),
        Verdict::Fail(
            "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound",
            format!("shard {S6}")
        )
    );
}

/// The live control on `root`: a parked target whose health bit never drops leaves its shard unsettled where the
/// designated host starts no takeover at the mark.
pub(super) fn unscaled_grace_on(root: u64) {
    let config = Config::handoff_ended(root).hostile(Plant::UnscaledGrace, HANDOFF_CELL as u32);
    let _no_retry = crate::host::recover::NoRetry::set();
    let report = super::run(&config).expect("a run inside the limits");
    assert!(report.planted);
    assert!(handed(&report).ended);
    let fresh = crate::failover::standbys::Need::Fresh;
    let designated = (report.recon.designations.iter())
        .find(|d| d.shard == S6 && d.repair == reconcile::Repair::Need(fresh))
        .expect("a fresh-host designation of s6");
    // Both sides count rounds since the hosts started.
    assert!(
        report.degraded.end > designated.round + hosts::HANDOFF_GRACE_ROUNDS,
        "the run outlasts the scaled grace after the designation: it ends at host round {}, designated at {}",
        report.degraded.end,
        designated.round
    );
    assert_eq!(
        report.verdicts.settles,
        Verdict::Fail(
            "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound",
            format!("shard {S6}")
        ),
        "{}",
        report.lines().join("\n")
    );
    let park = &report.hosts.parks[0];
    assert_eq!(park.host, H1);
    assert_eq!(
        park.exit,
        Exit::Refused(Refusal::Restart(Check::Local(Local::Ended)))
    );
    assert!(park.left.is_none(), "{park:?}");
    assert!(!report.hosts.exempt.contains(&S6));
    assert_eq!(report.hosts.nominations, 0);
    assert!(report.hosts.takeovers.is_empty());
}

/// The `Held` status's live control: the run of a parked process that publishes a `Held` status with a volume entry
/// lists the first one in the round its park began, and the parked-status rule fails it by that status's shard, its
/// host and its round since the hosts started.
#[test]
fn control_a_parked_process_that_publishes_a_status_fails_the_parked_status_rule() {
    let config = Config::handoff_ended(1).hostile(Plant::ParkedPublishes, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    let began = report.hosts.parks[0].round;
    assert_eq!(
        hosts::expected(&report),
        Verdict::Fail(
            "a parked process published a status",
            format!("shard {S6} host {H1} round {began}")
        ),
        "{}",
        report.lines().join("\n")
    );
    // The planted status carries a volume entry in phase `Held`, and H1's agent seals it into an accepted report.
    assert!(held(&report).contains(&(H1, S6)), "{:?}", report.hosts.held);
}

/// The entryless withdrawn status's fast witness: the ended-target handoff's report altered so that it lists one
/// status of its park's process, s6's on H1, in the round the park began, as the run of a parked process that
/// publishes an entryless withdrawn status does, fails the parked-status rule at that shard, host and round. The
/// scheduled case runs the live control ([`parked_withdraws_on`]) on root 1.
#[test]
fn an_ended_handoff_report_listing_a_status_of_the_parked_host_fails_the_parked_status_rule() {
    let report = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let park = &report.hosts.parks[0];
    let mut published = report.clone();
    (published.hosts.parked_published).push((park.round, park.host, park.shard));
    assert_eq!(
        hosts::expected(&published),
        Verdict::Fail(
            "a parked process published a status",
            format!("shard {S6} host {H1} round {}", park.round)
        )
    );
}

/// The live control on `root`: the run of a parked process that publishes an entryless withdrawn status lists the
/// first one in the round its park began, and the parked-status rule fails it by that status's shard, its host and
/// its round since the hosts started.
pub(super) fn parked_withdraws_on(root: u64) {
    let config = Config::handoff_ended(root).hostile(Plant::ParkedWithdraws, HANDOFF_CELL as u32);
    let report = run_shared(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    let began = report.hosts.parks[0].round;
    assert_eq!(
        hosts::expected(&report),
        Verdict::Fail(
            "a parked process published a status",
            format!("shard {S6} host {H1} round {began}")
        ),
        "{}",
        report.lines().join("\n")
    );
    // The planted status carries no volume entry, so H1's reports seal no held entry of s6.
    assert!(
        !held(&report).contains(&(H1, S6)),
        "{:?}",
        report.hosts.held
    );
}

/// The serving recovery of a handoff is a later tenure than the one the transfer's record names. The plain and the
/// ended-target reports pass with the target's own bump and the designated host's takeover, each above the attempt
/// the transfer committed. With the last recovery of s6 at the transfer's own tenure, the outgoing generation at
/// that attempt, the plain report reads the lineage witness missing and the ended one the recovery witness: the
/// record at that attempt is the transfer's write, which no recovering host made. A handoff row with no committed
/// attempt reads the same witness missing.
#[test]
fn a_handoff_recovery_at_the_tenure_the_transfer_wrote_reads_its_witness_unrun() {
    let plain = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    let ended = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    let cases = [
        (&plain, hosts::TARGET_SERVED),
        (&ended, hosts::DESIGNATED_RECOVERED),
    ];
    for (report, witness) in cases {
        assert_eq!(hosts::expected(report), Verdict::Pass);
        let handed = handed(report);
        let written = crate::oracle::Tenure {
            g: handed.tenure.g,
            a: u64::from(handed.attempts.expect("a committed counter")) * 2,
        };
        let last = report.shards[HANDOFF_CELL].recoveries.last();
        let last = last.expect("the serving recovery").tenure;
        assert!(
            (last.g, last.a) > (written.g, written.a) && written.a > handed.tenure.a,
            "{last:?} above {written:?} above {:?}",
            handed.tenure
        );
        let mut altered = report.clone();
        let recoveries = &mut altered.shards[HANDOFF_CELL].recoveries;
        recoveries.last_mut().expect("the serving recovery").tenure = written;
        assert_eq!(hosts::expected(&altered), Verdict::Unrun(witness));
        // A row that names no committed attempt names no tenure for the recovery to be above. The target's ended
        // wait goes with the counter, which is what scripts that wait's exit.
        let mut unnamed = report.clone();
        unnamed.hosts.handoffs[0].attempts = None;
        unnamed.shards[HANDOFF_CELL].wait_exits.clear();
        assert_eq!(hosts::expected(&unnamed), Verdict::Unrun(witness));
    }
}

/// Each handoff witness reads `Unrun` under its own name when the evidence it reads is taken out of a passing
/// report, and when the one field a clause of the witness compares is altered. The handoff committed, ended as its
/// scenario's target did, and its outgoing tenure ended `Stopped`; a rerun exit reads `Unrun`. The target's role
/// change and its lineage arm name the handoff's shard and the target. The shard's last recovery is by the host that
/// serves after the handoff, the target or the designated host, at a later tenure than the outgoing one, with a
/// sweep that requested an object and received every object it requested. The park is the target's park of the
/// handoff's shard, its restart refused `Local(Ended)`, and its last view period ended `Rerun(RoleChanged)`; a
/// restart that refused `Local(Unenrolled)`, a last period that ended `Rerun(Records)` and a park that a crash of
/// its host ended each read `Unrun`. The fresh-need designation names the handoff's shard and a host other than the
/// target; a standby-need designation reads `Unrun`. A detector published a nomination, and the designated host's
/// takeover of the shard acquired a tenure. In the ended-target form the designated host is the outgoing owner, so
/// its boot recovery has that host and a whole sweep, and the case that gives the last recovery the outgoing tenure
/// alters that alone.
#[test]
fn each_handoff_witness_reads_unrun_by_its_name_when_its_evidence_is_missing() {
    use crate::failover::sim::host;
    use crate::failover::standbys::Need;
    use reconcile::{Designation, Repair};
    fn last(report: &mut Report) -> &mut Recovered {
        let recoveries = &mut report.shards[HANDOFF_CELL].recoveries;
        recoveries.last_mut().expect("the shard's last recovery")
    }
    fn fresh(report: &mut Report) -> &mut Designation {
        let mut designated = report.recon.designations.iter_mut();
        let fresh = designated.find(|d| d.shard == S6 && d.repair == Repair::Need(Need::Fresh));
        fresh.expect("s6's fresh-need designation")
    }
    let plain = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    let ended = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    for report in [&plain, &ended] {
        assert_eq!(hosts::expected(report), Verdict::Pass);
    }
    let without = |report: &Report, take: fn(&mut Report)| {
        let mut altered = report.clone();
        take(&mut altered);
        hosts::expected(&altered)
    };
    type Case<'r> = (&'r Report, fn(&mut Report), &'static str);
    let cases: [Case<'_>; 33] = [
        (
            &plain,
            |r| r.hosts.handoffs[0].committed = false,
            hosts::HANDED_OFF,
        ),
        (
            &ended,
            |r| r.hosts.handoffs[0].committed = false,
            hosts::HANDED_OFF,
        ),
        (
            &plain,
            |r| r.hosts.handoffs[0].ended = true,
            hosts::HANDED_OFF,
        ),
        (
            &plain,
            |r| r.hosts.handoffs[0].exit = Some(Exit::Rerun(Rerun::Withdrawn)),
            hosts::HANDED_OFF,
        ),
        (
            &plain,
            |r| r.hosts.role_changes.clear(),
            hosts::TARGET_SERVED,
        ),
        (
            &plain,
            |r| r.hosts.role_changes[0].1 = S6 - 1,
            hosts::TARGET_SERVED,
        ),
        (
            &plain,
            |r| r.hosts.role_changes[0].2 = H4,
            hosts::TARGET_SERVED,
        ),
        (&plain, |r| r.volumes.arm.clear(), hosts::TARGET_SERVED),
        (
            &plain,
            |r| r.volumes.arm[0].0 = S6 - 1,
            hosts::TARGET_SERVED,
        ),
        (&plain, |r| r.volumes.arm[0].1 = H4, hosts::TARGET_SERVED),
        (&plain, |r| last(r).host = host(H4), hosts::TARGET_SERVED),
        (
            &plain,
            |r| last(r).tenure = r.hosts.handoffs[0].tenure,
            hosts::TARGET_SERVED,
        ),
        (&plain, |r| last(r).sweep = None, hosts::TARGET_SERVED),
        (
            &ended,
            |r| r.hosts.parks[0].left = None,
            hosts::TARGET_PARKED,
        ),
        (
            &ended,
            |r| r.hosts.parks[0].shard = S6 - 1,
            hosts::TARGET_PARKED,
        ),
        (&ended, |r| r.hosts.parks[0].host = H4, hosts::TARGET_PARKED),
        (
            &ended,
            |r| {
                r.hosts.parks[0].exit =
                    Exit::Refused(Refusal::Restart(Check::Local(Local::Unenrolled)))
            },
            hosts::TARGET_PARKED,
        ),
        (
            &ended,
            |r| {
                r.hosts.parks[0].left.as_mut().expect("the park's end").1 =
                    Some(Exit::Rerun(Rerun::Records))
            },
            hosts::TARGET_PARKED,
        ),
        (
            &ended,
            |r| r.hosts.parks[0].left.as_mut().expect("the park's end").1 = None,
            hosts::TARGET_PARKED,
        ),
        (
            &ended,
            |r| r.recon.designations.retain(|d| d.shard != S6),
            hosts::FRESH_DESIGNATED,
        ),
        (&ended, |r| fresh(r).shard = S6 - 1, hosts::FRESH_DESIGNATED),
        (&ended, |r| fresh(r).host = H1, hosts::FRESH_DESIGNATED),
        (
            &ended,
            |r| fresh(r).repair = Repair::Need(Need::Standby),
            hosts::FRESH_DESIGNATED,
        ),
        (
            &ended,
            |r| r.recon.reclaims.retain(|&(_, _, host)| host != H1),
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| r.hosts.takeovers.clear(),
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| r.hosts.takeovers[0].shard = S6 - 1,
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| r.hosts.takeovers[0].host = H1,
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| r.hosts.takeovers[0].refused = Some("Stopped".to_owned()),
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| last(r).host = host(H1),
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| last(r).tenure = r.hosts.handoffs[0].tenure,
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| last(r).sweep = None,
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| last(r).sweep = Some((0, 0)),
            hosts::DESIGNATED_RECOVERED,
        ),
        (
            &ended,
            |r| last(r).sweep.as_mut().expect("the last recovery's sweep").1 -= 1,
            hosts::DESIGNATED_RECOVERED,
        ),
    ];
    for (at, (report, take, witness)) in cases.into_iter().enumerate() {
        assert_eq!(without(report, take), Verdict::Unrun(witness), "case {at}");
    }
}

/// A handoff scripts its target's `Rerun(RoleChanged)` and no other: the scripted and the planned handoff pass with
/// the one ended period of the target's wait, and each report fails the wait-exit rule at that period once the
/// handoff's row is gone, names another shard or another target, or is later than the period, once the row's
/// outgoing host is a host the record's transfer did not move the shard from, a third host or the target itself, and
/// once the shard's history holds no version naming the target owner directly after one naming the outgoing host,
/// with a third host in the outgoing host's versions or the outgoing host in the target's. The planned handoff's row
/// is its transfer, which also scripts nothing while the sink handed it to no tenure. A period of another host fails
/// too: no handoff names that host its target, and no transfer moved the shard from the outgoing host to itself. A
/// history that keeps both owners' versions scripts nothing either once a third host's version lies between the
/// outgoing host's and the target's, or once the versions stand in the opposite order. And a handoff scripts no
/// `Rerun(Records)`: the scripted handoff's report fails at its target's entry once that entry reads that exit.
#[test]
fn a_handoff_scripts_its_target_s_role_change_only_through_its_own_row_and_the_record_s_transfer() {
    const H0: u64 = 1001;
    const H5: u64 = 1006;
    const HANDED: usize = hosts::HANDED;
    const S3: u32 = HANDED as u32 + 1;
    assert_eq!(
        hosts::WAIT_EXIT,
        "a standby's wait with no witness ended at a rerun exit its scenario does not script"
    );
    let scripted = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    let planned = run_shared(&Config::planned_handoff(1)).expect("a run inside the limits");
    let changed = Exit::Rerun(Rerun::RoleChanged);
    let unsettled = Exit::Rerun(Rerun::RoleUnsettled);
    let ended = [
        (&scripted, HANDOFF_CELL, H1, &unsettled),
        (&planned, HANDED, H5, &changed),
    ];
    for (report, cell, target, exit) in ended {
        assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
        assert_eq!(hosts::unscripted_wait(report), None);
        let [wait] = &report.shards[cell].wait_exits[..] else {
            panic!("one ended period: {:?}", report.shards[cell].wait_exits);
        };
        assert_eq!((wait.host, &wait.exit), (target, exit));
    }
    // The rule's failure at the ended period of `cell`'s wait in `report`.
    let failure = |report: &Report, cell: usize| {
        let wait = &report.shards[cell].wait_exits[0];
        let place = format!(
            "shard {} host {} round {} exit {:?}",
            cell + 1,
            wait.host,
            wait.round,
            wait.exit
        );
        Verdict::Fail(hosts::WAIT_EXIT, place)
    };
    handed(&scripted);
    let [transfer] = planned.waves.transfers[..] else {
        panic!("one transfer: {:?}", planned.waves.transfers);
    };
    assert_eq!((transfer.shard, transfer.from, transfer.to), (S3, H0, H5));
    type Case<'r> = (&'r Report, usize, fn(&mut Report));
    let cases: [Case<'_>; 18] = [
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs.clear()),
        (&scripted, HANDOFF_CELL, |r| {
            r.hosts.handoffs[0].shard = S6 - 1;
        }),
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs[0].to = H4),
        (&scripted, HANDOFF_CELL, |r| {
            r.hosts.handoffs[0].round = r.shards[HANDOFF_CELL].wait_exits[0].round + 1;
        }),
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs[0].from = H0),
        (&scripted, HANDOFF_CELL, |r| r.hosts.handoffs[0].from = H1),
        (&scripted, HANDOFF_CELL, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDOFF_CELL];
            let outgoing = versions.iter_mut().filter(|v| v.owner.get() == H4);
            outgoing.for_each(|v| v.owner = crate::failover::sim::host(H0));
        }),
        (&scripted, HANDOFF_CELL, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDOFF_CELL];
            let target = versions.iter_mut().filter(|v| v.owner.get() == H1);
            target.for_each(|v| v.owner = crate::failover::sim::host(H4));
        }),
        (&scripted, HANDOFF_CELL, |r| {
            r.shards[HANDOFF_CELL].wait_exits[0].host = H4;
        }),
        (&planned, HANDED, |r| r.waves.transfers.clear()),
        (&planned, HANDED, |r| r.waves.transfers[0].shard = S3 - 1),
        (&planned, HANDED, |r| r.waves.transfers[0].to = H0),
        (&planned, HANDED, |r| {
            r.waves.transfers[0].handed = Some(r.shards[HANDED].wait_exits[0].round + 1);
        }),
        (&planned, HANDED, |r| r.waves.transfers[0].handed = None),
        (&planned, HANDED, |r| r.waves.transfers[0].from = H1),
        (&planned, HANDED, |r| r.waves.transfers[0].from = H5),
        (&planned, HANDED, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDED];
            let outgoing = versions.iter_mut().filter(|v| v.owner.get() == H0);
            outgoing.for_each(|v| v.owner = crate::failover::sim::host(H1));
        }),
        (&planned, HANDED, |r| {
            let (_, versions) = &mut r.evidence.histories[HANDED];
            let target = versions.iter_mut().filter(|v| v.owner.get() == H5);
            target.for_each(|v| v.owner = crate::failover::sim::host(H0));
        }),
    ];
    for (at, (report, cell, alter)) in cases.into_iter().enumerate() {
        let mut altered = report.clone();
        alter(&mut altered);
        assert_eq!(
            hosts::expected(&altered),
            failure(&altered, cell),
            "case {at}"
        );
    }
    // The history's pair is the target's version directly after the outgoing host's. Each history below keeps the
    // versions of both owners: one with a third host's version between the two, one in the opposite order.
    let mut between = scripted.clone();
    let (_, versions) = &mut between.evidence.histories[HANDOFF_CELL];
    let at = (versions.iter()).position(|v| v.owner.get() == H1);
    let at = at.expect("the transfer's version");
    let mut third = versions[at - 1];
    third.owner = crate::failover::sim::host(H0);
    versions.insert(at, third);
    let mut reversed = planned.clone();
    reversed.evidence.histories[HANDED].1.reverse();
    for (altered, cell, from, to) in [
        (&between, HANDOFF_CELL, H4, H1),
        (&reversed, HANDED, H0, H5),
    ] {
        let (_, versions) = &altered.evidence.histories[cell];
        let owned = |host: u64| versions.iter().any(|v| v.owner.get() == host);
        assert!(owned(from) && owned(to), "{versions:?}");
        assert_eq!(
            hosts::unscripted_wait(altered),
            Some(failure(altered, cell)),
            "shard {}",
            cell + 1
        );
    }
    let mut records = scripted.clone();
    records.shards[HANDOFF_CELL].wait_exits[0].exit = Exit::Rerun(Rerun::Records);
    let round = records.shards[HANDOFF_CELL].wait_exits[0].round;
    let place = format!("shard {S6} host {H1} round {round} exit Rerun(Records)");
    assert_eq!(
        hosts::expected(&records),
        Verdict::Fail(hosts::WAIT_EXIT, place)
    );
}

/// A handoff scripts its target's `Rerun(RoleChanged)` only on evidence that its transfer committed. On H0's loss H3
/// takes s0 over from H0: s0's history holds a version naming H3 owner directly after one naming H0, and the passing
/// report lists no handoff. With a period of H3's wait ended `Rerun(RoleChanged)`, that report fails the wait-exit
/// rule beside a host-log row of a handoff of s0 from H0 to H3 whose transfer committed nothing, and beside a wave-log
/// transfer the sink handed that stopped no tenure and whose write no fault cell's store took. The scripted
/// handoff's row scripts nothing once it names no committed attempt counter, or another counter than the history's
/// version naming its target. The planned handoff's transfer scripts nothing once it stopped no tenure; it then
/// scripts the exit again beside a fault cell's transfer write that reached the store, and not beside a transfer
/// write that did not or beside a write of another step that did.
#[test]
fn a_handoff_scripts_its_target_s_role_change_only_on_evidence_that_its_transfer_committed() {
    use super::handoff_faults::{Answered, Reply, Step};
    const H0: u64 = 1001;
    const H3: u64 = 1004;
    const HANDED: usize = hosts::HANDED;
    assert_eq!(
        hosts::WAIT_EXIT,
        "a standby's wait with no witness ended at a rerun exit its scenario does not script"
    );
    let changed = Exit::Rerun(Rerun::RoleChanged);
    // The rule's failure at the first ended period of `cell`'s wait in `report`.
    let failure = |report: &Report, cell: usize| {
        let wait = &report.shards[cell].wait_exits[0];
        let place = format!(
            "shard {} host {} round {} exit {:?}",
            cell + 1,
            wait.host,
            wait.round,
            wait.exit
        );
        Some(Verdict::Fail(hosts::WAIT_EXIT, place))
    };
    let lost = run_shared(&Config::host_loss(1)).expect("a run inside the limits");
    assert_eq!(lost.credit(), Verdict::Pass, "{}", lost.summary());
    assert!(lost.hosts.handoffs.is_empty() && lost.waves.transfers.is_empty());
    let (_, versions) = &lost.evidence.histories[0];
    let taken =
        (versions.windows(2)).any(|pair| pair[0].owner.get() == H0 && pair[1].owner.get() == H3);
    assert!(taken, "H3's takeover of s0 from H0: {versions:?}");
    let mut ended = lost.clone();
    ended.shards[0].wait_exits.push(owners::WaitExit {
        round: 0,
        host: H3,
        exit: changed,
    });
    let mut refused = ended.clone();
    refused.hosts.handoffs.push(handoff::Handed {
        round: 0,
        shard: 1,
        from: H0,
        to: H3,
        tenure: crate::oracle::Tenure { g: 0, a: 0 },
        attempts: None,
        ended: false,
        committed: false,
        exit: None,
        refused: Some(handoff::NOT_TRANSFERABLE.to_owned()),
    });
    let mut unwritten = ended.clone();
    unwritten.waves.transfers.push(waves::Transfer {
        round: 0,
        shard: 1,
        from: H0,
        to: H3,
        target_state: None,
        handed: Some(0),
        stopped: None,
        recovered: None,
    });
    for (at, altered) in [&ended, &refused, &unwritten].into_iter().enumerate() {
        assert_eq!(
            hosts::unscripted_wait(altered),
            failure(altered, 0),
            "case {at}"
        );
    }
    let scripted = run_shared(&Config::handoff(1)).expect("a run inside the limits");
    let planned = run_shared(&Config::planned_handoff(1)).expect("a run inside the limits");
    for report in [&scripted, &planned] {
        assert_eq!(hosts::unscripted_wait(report), None);
    }
    let named = handed(&scripted).attempts.expect("a committed counter");
    let (_, versions) = &scripted.evidence.histories[HANDOFF_CELL];
    let target: Vec<u32> = (versions.windows(2))
        .filter(|pair| pair[0].owner.get() == H4 && pair[1].owner.get() == H1)
        .map(|pair| pair[1].attempts)
        .collect();
    assert_eq!(target, [named], "{versions:?}");
    for (at, attempts) in [None, Some(named + 1)].into_iter().enumerate() {
        let mut altered = scripted.clone();
        altered.hosts.handoffs[0].attempts = attempts;
        assert_eq!(
            hosts::unscripted_wait(&altered),
            failure(&altered, HANDOFF_CELL),
            "case {at}"
        );
    }
    assert!(planned.waves.transfers[0].stopped.is_some() && planned.waves.answered.is_empty());
    let mut unstopped = planned.clone();
    unstopped.waves.transfers[0].stopped = None;
    assert_eq!(
        hosts::unscripted_wait(&unstopped),
        failure(&unstopped, HANDED)
    );
    let answer = |step, wrote| {
        let mut altered = unstopped.clone();
        let reply = Reply::Unknown;
        altered.waves.answered = vec![Answered { step, reply, wrote }];
        altered
    };
    assert_eq!(hosts::unscripted_wait(&answer(Step::Transfer, true)), None);
    for (at, (step, wrote)) in [(Step::Transfer, false), (Step::Certify, true)]
        .into_iter()
        .enumerate()
    {
        let altered = answer(step, wrote);
        assert_eq!(
            hosts::unscripted_wait(&altered),
            failure(&altered, HANDED),
            "case {at}"
        );
    }
}

/// The handoff scenarios and the fault cells on `root`, by name, that listed a dropped target
/// (`HostLog::dropped_targets`), each with its rows, and those that listed a role change: a waiting process whose
/// host the record named owner lost its period to the record's standby in the first, and ran it in the second.
fn dropped_and_changed_on(root: u64) -> (Vec<String>, Vec<&'static str>) {
    let mut kinds = vec![
        ("handoff", Config::handoff(root)),
        ("handoff-ended", Config::handoff_ended(root)),
        ("planned-handoff", Config::planned_handoff(root)),
        ("planned-handoff-ended", Config::planned_handoff_ended(root)),
    ];
    let cells = handoff_faults::HandoffFault::all().into_iter();
    kinds.extend(cells.map(|fault| (fault.name(), Config::handoff_fault(root, fault))));
    let (mut dropped, mut changed) = (Vec::new(), Vec::new());
    for (kind, config) in kinds {
        let report = run_shared(&config).expect("a run inside the limits");
        if !report.hosts.dropped_targets.is_empty() {
            dropped.push(format!("{kind} {:?}", report.hosts.dropped_targets));
        }
        if !report.hosts.role_changes.is_empty() {
            changed.push(kind);
        }
    }
    (dropped, changed)
}

/// No handoff scenario and no fault cell drops a waiting target on root 1: no view period of the waits finds the
/// record naming a running standby beside a waiting process whose host it names owner. The four scenarios and the
/// two cells whose transfer commits do hold such a waiting process, and its own period reads the role change.
#[test]
fn no_handoff_scenario_and_no_fault_cell_drops_a_waiting_target_for_the_record_s_standby() {
    let (dropped, changed) = dropped_and_changed_on(1);
    assert_eq!(dropped, [] as [String; 0]);
    assert_eq!(
        changed,
        [
            "handoff",
            "handoff-ended",
            "planned-handoff",
            "planned-handoff-ended",
            "transfer-unknown",
            "crash-after-transfer-request"
        ]
    );
}

#[test]
fn a_fence_end_inside_the_transfer_holds_the_target_and_a_third_host_takes_the_shard_over() {
    use crate::failover::records::Host;
    use crate::failover::zone_loop::plan::Step;
    const H2: u64 = 1003;
    let config = Config::handoff(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.former_ends = true;
    fleet.held_rerun_rounds = Some(hosts::HELD_RERUN_ROUNDS);
    let _inline = Inline::set();
    let report = fleet.play_script(draws).expect("a run inside the limits");
    let transferred = handed(&report).round;
    let shard = &report.shards[HANDOFF_CELL];
    let (last, held_runs) = shard
        .blockers
        .split_last()
        .expect("the target's incarnations");
    assert_eq!(
        (held_runs, last.as_str()),
        (&["Unfenced"; 5].map(String::from)[..], "Local"),
        "the target's restart holds at each rerun until H2 takes the shard, and its next incarnation refuses its \
         local record"
    );
    let held: Vec<(u64, u64)> = (report.hosts.held.iter())
        .filter(|&&(_, _, shard)| shard == S6)
        .map(|&(round, host, _)| (round, host))
        .collect();
    let [(held, H1)] = held[..] else {
        panic!("the target holds once: {held:?}");
    };
    let designated = (report.recon.designations.iter())
        .find(|designation| designation.shard == S6)
        .expect("a third host designated for s6");
    assert_eq!((designated.host, designated.attached), (H2, false));
    let nominated = (report.hosts.addressed_witnesses.iter())
        .find(|witness| witness.2 == S6)
        .expect("the held target nominated");
    assert_eq!((nominated.1, nominated.3.owner.get()), (H2, H1));
    let advanced = |of: &dyn Fn(Step) -> Option<Host>| {
        let rows = report.recon.outcomes.iter().filter(|row| row.advanced());
        rows.filter(|row| row.step.shard().get() == S6)
            .find(|row| of(row.step).is_some_and(|host| host.get() == H1))
            .map(|row| row.round)
    };
    let ended = advanced(&|step| match step {
        Step::End { host, .. } => Some(host),
        _ => None,
    });
    let marked = advanced(&|step| match step {
        Step::ReleaseAttach { host, .. } => Some(host),
        _ => None,
    });
    let taken: Vec<(u64, u64)> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == S6 && attempt.refused.is_none())
        .map(|attempt| (attempt.round, attempt.host))
        .collect();
    let [(taken, H2)] = taken[..] else {
        panic!("the third host takes s6 over once: {taken:?}");
    };
    let rounds = [
        transferred,
        held,
        designated.round,
        nominated.0,
        ended.expect("the fence's End of the held target"),
        marked.expect("the fence's mark of the held target"),
        taken,
    ];
    assert!(rounds.is_sorted(), "{rounds:?}");
    println!("fleet: a fence End inside the transfer: rounds {rounds:?}");
    let last = shard.recoveries.last().expect("H2's load");
    let (requested, served) = last.sweep.expect("H2's sweep");
    assert_eq!(last.host.get(), H2);
    assert!(requested > 0 && requested == served, "{:?}", last.sweep);
    let hosts: Vec<u64> = report
        .activated(shard.placement.shard)
        .iter()
        .map(|(_, host)| host.get())
        .collect();
    assert_eq!(hosts, [H4, H2], "the held target activates no tenure");
    let verdicts = &report.verdicts;
    assert_eq!(verdicts.one_owner, Verdict::Pass, "{}", report.summary());
    assert_eq!(verdicts.settles, Verdict::Pass, "{}", report.summary());
    let (first, now) = (
        from_transfer(&report)[0],
        *from_transfer(&report).last().unwrap(),
    );
    assert_eq!(
        (now.generation, now.active),
        (first.generation, first.active)
    );
}

#[test]
fn a_handoff_over_a_record_the_lane_refuses_issues_no_transfer() {
    at_the_handoff(&Config::handoff(1), |fleet, live, _| {
        let record = fleet.record_now(HANDOFF_CELL);
        let target = record.standby.expect("the target");
        let ended = fleet.end_former(fleet.store.clone(), &record, target);
        assert_eq!(ended, Ok(()));
        let record = fleet.record_now(HANDOFF_CELL);
        let handed = fleet.hand_off(live, HANDOFF_CELL, false);
        handed.expect("an episode inside the limits");
        let handed = unissued(fleet);
        assert_eq!(handed.refused.as_deref(), Some(handoff::NOT_TRANSFERABLE));
        assert_eq!(fleet.record_now(HANDOFF_CELL), record);
        assert!(live[HANDOFF_CELL].is_some(), "the outgoing owner stays");
    });
}

/// A restart that parks on a request to retire publishes no status in the fleet, and the fleet's rules on a
/// parked restart read its run clean. The fleet calls `host::incarnation::begin` and never the blocking driver, so
/// no fleet run reaches the driver's handover of the request: this case holds what the fleet does model of that
/// park. The fleet's step of an incarnation takes by name the parked status that `begin` selected for a request,
/// which a fresh acquisition alone may hold, and fails where one comes back for a restart's own request: so this
/// case fails on a `begin` that builds a status for the request its restart parks on. The handoff commits its
/// transfer to H1, and the volume's record then takes a modification record, so
/// H1's restart refuses at its record reads with a flip request, `Exit::Retire`, and parks. The record names the
/// outgoing owner's host standby, and every agent holds the handoff's scaled restart grace. Across that grace the
/// park runs its view periods and the host log lists no status of the parked process: the park counts none, and
/// the parked-status rule's list stays empty. H1's health bit reads true inside the grace and false past it, as
/// silence behind a `Starting` status reads. The host rules read the run past both rules on a parked restart, to
/// the lineage witness the parked target cannot give, and the same report with one status listed for the park
/// fails the parked-status rule.
#[test]
fn a_restart_s_handover_publishes_no_status() {
    use crate::failover::records::Modification;
    let config = Config::handoff(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = super::faults::Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let grace = hosts::HANDOFF_GRACE_ROUNDS;
    // Whether the fleet's log held H1's shard exempt as the restart parked, half a grace on and a grace behind
    // that. The log exempts a shard in the first turn whose agent reads its holder's host unhealthy and keeps
    // it, so the first two reads show that no turn up to them read H1 unhealthy.
    let mut unhealthy = [false; 3];
    // H1's health bit at the same three points, read from its agent at the detector time of the agent's own
    // turn, and the round of the last stretch behind which it first reads false: the grace's end, which the
    // samples on either side stand clear of by more than one round.
    let mut healthy = [false; 3];
    let mut ended = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        let mut rounds = 0;
        while !(hosts::booted(fleet) && fleet.cells[HANDOFF_CELL].waiting.is_some()) {
            assert!(rounds < 4 * hosts::TAIL_ROUNDS, "the fleet boots");
            fleet.turn(live);
            rounds += 1;
        }
        fleet.hand_off(live, HANDOFF_CELL, false)?;
        assert!(fleet.log.handoffs[0].committed, "{:?}", fleet.log.handoffs);
        let (target, outgoing) = {
            let placement = &fleet.cells[HANDOFF_CELL].placement;
            (placement.standby, placement.owner)
        };
        let record = fleet.record_now(HANDOFF_CELL);
        let held = fleet.volume_record(record.active);
        let modified = VolumeRecord {
            modification: Some(Modification::InProgress),
            ..held.expect("the active volume's record")
        };
        super::host_tests::commit(fleet, Key::Volume(record.active), modified.encode());
        let named = ShardRecord {
            standby: Some(fleet.topology.members[outgoing].host),
            ..record
        };
        super::host_tests::commit_shard(fleet, &named);
        fleet.reread_hosts(HANDOFF_CELL);
        fleet.grace_us = Some(grace * ROUND_US);
        for host in &mut fleet.hosts {
            if let Some(agent) = host.agent.as_mut() {
                agent.set_restart_grace(grace * ROUND_US);
            }
        }
        let mut rounds = 0;
        while fleet.parks.is_empty() {
            assert!(rounds < hosts::TAIL_ROUNDS, "the target parks");
            match fleet.refused_due() {
                Some(due) => fleet.rerun_refused(live, slots, due)?,
                None => fleet.turn(live),
            }
            rounds += 1;
        }
        assert_eq!(fleet.parked_on(HANDOFF_CELL), [target]);
        let health = |fleet: &Fleet<'_>| {
            let agent = fleet.hosts[target].agent.as_ref();
            let at = fleet.detector_now() + fleet.agent_phase(target);
            agent.expect("the target's agent").healthy(at)
        };
        unhealthy[0] = fleet.log.exempt.contains(&S6);
        healthy[0] = health(fleet);
        for _ in 0..grace / 2 {
            fleet.turn(live);
        }
        unhealthy[1] = fleet.log.exempt.contains(&S6);
        healthy[1] = health(fleet);
        for round in 0..grace {
            fleet.turn(live);
            if ended.is_none() && !health(fleet) {
                ended = Some(round);
            }
        }
        unhealthy[2] = fleet.log.exempt.contains(&S6);
        healthy[2] = health(fleet);
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    let [park] = &report.hosts.parks[..] else {
        panic!("one park: {:?}", report.hosts.parks);
    };
    assert_eq!((park.shard, park.host), (S6, H1));
    assert!(matches!(park.exit, Exit::Retire(_)), "{park:?}");
    assert!(park.periods > 1, "{park:?}");
    assert_eq!((park.published, park.left.clone()), (0, None), "{park:?}");
    let published = &report.hosts.parked_published;
    assert!(published.is_empty(), "{published:?}");
    assert!(
        !held(&report).contains(&(H1, S6)),
        "{:?}",
        report.hosts.held
    );
    assert_eq!(
        healthy,
        [true, true, false],
        "H1 reads healthy as its restart parks and inside the grace, and unhealthy once its silence passed it"
    );
    let ended = ended.expect("the grace ends inside the last stretch");
    assert!(
        ended > 1 && ended + 2 < grace,
        "the grace ends {ended} rounds into the last stretch of {grace}, more than a round from each sample"
    );
    assert_eq!(
        unhealthy,
        [false, false, true],
        "the log exempts H1's shard in no turn up to the sample inside the grace, and holds it exempt past it"
    );
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness target-lineage-served missing"),
        "{}",
        report.lines().join("\n")
    );
    let mut listed = report.clone();
    (listed.hosts.parked_published).push((park.round, park.host, park.shard));
    assert_eq!(
        hosts::expected(&listed),
        Verdict::Fail(
            hosts::PARKED_STATUS,
            format!("shard {S6} host {H1} round {}", park.round)
        )
    );
}
