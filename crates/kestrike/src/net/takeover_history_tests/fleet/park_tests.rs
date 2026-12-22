//! The tenure slot of a parked restart: the parked process keeps the slot its incarnation took, and the host loop
//! frees it once the park ended, before it next reads or takes a slot of that host. Each test leaves the parked
//! process's host with no other free slot, so a slot that stayed taken shows as a restart with none to take.

use super::faults::{Action, Episode, Faults, Trigger};
use super::hosts::{self, HANDOFF_CELL, Scenario};
use super::*;
use crate::failover::restart::{Check, Local};
use crate::host::{Exit, Refusal, Rerun};

const H1: u64 = 1002;
const H4: u64 = 1005;
const S6: u32 = HANDOFF_CELL as u32 + 1;
/// H1's member index, the handoff's target.
const TARGET: usize = 1;

/// The exit of a restart that refused its ended attach, which parks.
fn ended() -> Exit {
    Exit::Refused(Refusal::Restart(Check::Local(Local::Ended)))
}

#[unit_fixture]
/// Takes every free tenure slot of `member` but `keep` of them.
fn leave_free(slots: &mut Slots<'_>, member: usize, keep: usize) {
    let mut spare = Vec::new();
    while slots.free(member) {
        spare.push(slots.take(member).0);
    }
    for _ in 0..keep {
        slots.put_back(member, spare.pop().expect("a spare slot"));
    }
}

#[unit_fixture]
/// The ended-target handoff's fleet under `script`, with its hosts unstarted.
fn seeded(config: &Config, script: Vec<Episode>) -> (Fleet<'_>, Draws) {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    assert_eq!(fleet.topology.members[TARGET].host.get(), H1);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    (fleet, draws)
}

#[unit_fixture]
/// Runs `then` on the ended-target handoff's fleet once H1's restart parked on the one free slot H1 had: s6 is handed
/// off to the ended target, and H1's incarnation runs under the record that names it owner.
fn with_the_target_parked(
    then: impl for<'w> FnOnce(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
) {
    let config = Config::handoff_ended(1);
    let (fleet, draws) = seeded(&config, Vec::new());
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        fleet.hand_off(live, HANDOFF_CELL, true)?;
        assert!(fleet.log.handoffs[0].committed, "{:?}", fleet.log.handoffs);
        leave_free(slots, TARGET, 1);
        fleet.restart_by(live, slots, (HANDOFF_CELL, false, false), TARGET)?;
        let [park] = &fleet.log.parks[..] else {
            panic!("one park: {:?}", fleet.log.parks);
        };
        assert_eq!((park.shard, park.host, &park.exit), (S6, H1, &ended()));
        assert_eq!(fleet.parks.len(), 1);
        then(fleet, live, slots)
    });
    ran.expect("a run inside the limits");
}

/// A parked restart keeps its tenure slot: H1's restart parks on the one free slot H1 has, and H1 has none through
/// a view period of the park, at the park's end, and until the host loop frees the ended park's slot.
#[test]
fn a_parked_restart_holds_its_tenure_slot_until_its_park_ends_and_the_host_loop_frees_it() {
    with_the_target_parked(|fleet, live, slots| {
        assert!(!slots.free(TARGET), "the parked restart holds the slot");
        for _ in 0..DUTY_VIEW_US / ROUND_US {
            fleet.turn(live);
        }
        assert_eq!(fleet.log.parks[0].periods, 1);
        assert!(!slots.free(TARGET), "a view period keeps the slot");
        fleet.leave_park(0, None);
        assert!(fleet.parks.is_empty());
        assert!(!slots.free(TARGET), "the ended park's slot waits");
        fleet.free_unparked(slots);
        assert!(slots.free(TARGET), "the host loop freed the slot");
        Ok(())
    });
}

/// A volume fault's incarnation takes its slot after the fault's drain, in which a park of its host can end: with
/// H1's park ended and H1's only slot the one the park held, the stall of s6's volume runs H1's incarnation on that
/// slot and gives it back.
#[test]
fn a_volume_fault_after_an_ended_park_runs_its_incarnation_on_the_slot_the_park_held() {
    with_the_target_parked(|fleet, live, slots| {
        fleet.leave_park(0, Some(Exit::Rerun(Rerun::RoleChanged)));
        assert!(!slots.free(TARGET), "the ended park's slot waits");
        fleet.fail_volume(live, slots, HANDOFF_CELL, volumes::Device::Stalled)?;
        assert_eq!(fleet.volumes.stalled, [S6]);
        assert!(slots.free(TARGET), "the incarnation gave the slot back");
        Ok(())
    });
}

/// A park that ends with an exit queues its process's next incarnation for the round it ended in, and that rerun
/// reads its host's slots. The host loop frees the ended park's slot first; `rerun_refused` refuses by name to run
/// with the slot still taken, where it would count the rerun unslotted and drop it.
#[test]
#[should_panic(expected = "a rerun reads its host's slots with an ended park's slot still taken")]
fn a_park_s_rerun_ahead_of_the_freeing_of_its_slot_is_refused_by_name() {
    with_the_target_parked(|fleet, live, slots| {
        fleet.leave_park(0, Some(Exit::Rerun(Rerun::RoleChanged)));
        let due = fleet.refused_due().expect("the park's rerun is due");
        assert_eq!((due.0, due.1), (HANDOFF_CELL, TARGET));
        fleet.rerun_refused(live, slots, due)
    });
}

/// A crash of its host ends a parked restart's park with no exit, and the crash frees the slot the park held. H1
/// parks on its one free slot and crashes after the park's first view period, and the crash heals in the step it
/// fires in: H1's return restarts s6 in that step, on the slot the park held, and that restart refuses its ended
/// attach and parks again. No rerun is dropped or finds no slot. The second park ends as the scenario's one park
/// does: the designated host H4 takes s6 over, the park reads another role, and the run passes.
#[test]
fn a_crash_of_a_parked_restart_s_host_ends_its_park_and_the_return_restarts_on_the_slot_it_held() {
    let config = Config::handoff_ended(1);
    let mut script = Scenario::HandoffEnded.episodes(false);
    script.push(Episode {
        trigger: Trigger::When(|fleet| {
            let parks = &fleet.log.parks;
            parks.first().is_some_and(|park| park.periods >= 1)
        }),
        scope: vec![TARGET],
        action: Action::Crash,
        heal: Some(0),
    });
    let (fleet, draws) = seeded(&config, script);
    let _agent = AgentPlant::set(&config);
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        leave_free(slots, TARGET, 1);
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(
        report.credit(),
        Verdict::Pass,
        "{}",
        report.lines().join("\n")
    );
    let [crashed, taken] = &report.hosts.parks[..] else {
        panic!("two parks of H1: {:?}", report.hosts.parks);
    };
    for park in [crashed, taken] {
        assert_eq!((park.shard, park.host, &park.exit), (S6, H1, &ended()));
        assert!(park.commands.is_empty(), "{:?}", park.commands);
    }
    let (left, exit) = crashed.left.clone().expect("the crash ends the first park");
    assert_eq!((crashed.periods, exit), (1, None));
    assert_eq!(taken.round, left, "the return restarts in the crash's step");
    let (_, exit) = taken
        .left
        .clone()
        .expect("the takeover ends the second park");
    assert_eq!(exit, Some(Exit::Rerun(Rerun::RoleChanged)));
    let log = &report.hosts;
    assert_eq!(
        (log.host_losses, log.rerun_dropped, log.unslotted),
        (1, 0, 0)
    );
    let taken: Vec<(u32, u64)> = (log.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    assert_eq!(taken, [(S6, H4)]);
    let activated = &report.shards[HANDOFF_CELL].activated;
    let hosts: Vec<u64> = activated.iter().map(|(_, host)| host.get()).collect();
    assert_eq!(hosts, [H4, H4], "the parked target activates no tenure");
}

/// A takeover takes its slot after its wait for the GETs in flight to the tenure it deposes, in which a park of its
/// host can end. On the host loss's fleet with no fault, a parked process of H1 holds H1's one free slot, and a GET
/// is in flight to s5 when H1's takeover of s5 starts in a view period's round: the park's period reads another role
/// and ends the park inside the takeover's wait, and the takeover's period runs on the slot the park held.
#[test]
fn a_takeover_whose_wait_ends_a_park_of_its_host_runs_on_the_slot_the_park_held() {
    let (at, member) = (5, TARGET);
    let config = Config::host_loss(1);
    let (fleet, draws) = seeded(&config, Vec::new());
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let period = DUTY_VIEW_US / ROUND_US;
        while !fleet.round.is_multiple_of(period) {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let before = fleet.record_now(at);
        leave_free(slots, member, 1);
        let ground = slots.take(member);
        let from = fleet.cells[at].world.reservation.borrow().log.len();
        fleet.park(slots, (at, member, from), ground.0, &ended());
        assert!(!slots.free(member), "the park holds H1's one slot");
        let n = fleet.cells[at].world.objects[0].n;
        fleet.cells[at].requested.push(n);
        fleet.send(live, at, n, Purpose::Neighbour);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        let (_, exit) = fleet.log.parks[0]
            .left
            .clone()
            .expect("the wait ends the park");
        assert_eq!(exit, Some(Exit::Rerun(Rerun::RoleChanged)));
        assert_eq!(fleet.cells[at].holder, member);
        assert!(
            fleet.rising_at(at),
            "the takeover's bring-up is in progress"
        );
        Ok(())
    });
    ran.expect("a run inside the limits");
}
