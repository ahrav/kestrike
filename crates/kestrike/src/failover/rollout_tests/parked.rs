//! A parked or held owner's kept entry is no present service to the grader.
//!
//! A parked status keeps the entry of the tenure that ended, with the serving state its last turn left, so an entry
//! can read `Serving` behind the phase `Parked` or `Held`. The grader holds no basic evidence on such an entry: it
//! states no present service. The grader's reading of a takeover by a transfer's target asks what the written
//! tenure did, so there the kept serving state still names the takeover. An entry that reports no phase, or the
//! serving phase, reads as its serving state does. The gate's own refusals of such an entry are rows of the
//! admission table in `gate` and of the move table in `host_move`.

use super::host_move::{host_move, ownerless};
use super::rules::{gate_with, handoff, taken_over_by_target};
use super::*;

/// The wave restart of host 1's shard 1, admitted and completed: the record one attempt up on host 1, whose later
/// report holds the owner entry at that tenure, serving after a completed recovery of kind `restart`, on the
/// release's build, with a standby enrolled and the window passed. `phase` is the phase that entry reports.
fn restarted_under(phase: Option<Phase>) -> (World, Action) {
    let mut world = solo();
    let mut gate = gate();
    let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(20);
    world.complete(&action);
    world.entry(1).recovery.kind = Some(RecoveryKind::Restart);
    world.entry(1).phase = phase;
    (world, action)
}

/// The handoff of shard 1 to host 3, admitted, and the record at the tenure the transfer writes: host 3 owner one
/// attempt up, with host 2 named standby. Host 3's later report holds the owner entry at that tenure, serving after
/// a completed recovery of `kind`, under `phase`.
fn target_at_the_written_tenure(phase: Option<Phase>, kind: RecoveryKind) -> (World, Gate, Action) {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    taken_over_by_target(&mut world);
    world.entry(1).recovery.kind = Some(kind);
    world.entry(1).phase = phase;
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    (world, gate, action)
}

/// A restart that meets every other term of the basic evidence stays inconclusive while its host's entry reports
/// the phase parked or held: such an entry is one a park or a hold kept, and its serving state states no present
/// service.
#[test]
fn a_completed_restart_whose_entry_is_parked_or_held_holds_no_basic_evidence() {
    let phases = [Phase::Parked, Phase::Held];
    let graded = phases.map(|phase| {
        let (mut world, action) = restarted_under(Some(phase));
        (phase, grade(&action, &world.observation(), &bounds()))
    });
    assert_eq!(graded, phases.map(|phase| (phase, Grade::Inconclusive)));
}

/// A transfer's target whose entry at the tenure the transfer wrote is parked or held is read for a takeover as an
/// entry of any phase is: by its serving state there or by its recovery kind. An entry that reads serving halts as
/// a takeover with the slot kept, also with the kind `restart`, since the planned transfer's target cannot have
/// served on that tenure. An entry that holds no serving state halts only with the kind `takeover`; with the kind
/// `restart` it grades inconclusive, and the gate halts on nothing and keeps the slot.
#[test]
fn a_transfer_s_target_parked_or_held_at_the_tenure_the_transfer_wrote_is_a_takeover_by_its_serving_state_or_its_kind()
 {
    use RecoveryKind::{Restart, Takeover};
    let takeover = Reason::Takeover;
    let served = Some(Serving::Serving);
    let waiting = (Grade::Inconclusive, (State::Verifying, None, None), 1);
    let halted = (
        Grade::Unhealthy(takeover),
        (State::Halted, Some(takeover), Some(takeover)),
        1,
    );
    let cases = [
        (Phase::Parked, served, Restart, halted),
        (Phase::Held, served, Restart, halted),
        (Phase::Parked, None, Restart, waiting),
        (Phase::Held, None, Restart, waiting),
        (Phase::Parked, None, Takeover, halted),
        (Phase::Held, None, Takeover, halted),
    ];
    let read = cases.map(|(phase, serving, kind, _)| {
        let (mut world, mut gate, action) = target_at_the_written_tenure(Some(phase), kind);
        world.entry(1).serving = serving;
        let graded = grade(&action, &world.observation(), &bounds());
        let ticked = tick(&mut gate, &mut world, Vec::new());
        let kept = gate.unreleased().count();
        let ticked = (ticked.state, ticked.reason, gate.halt());
        (phase, serving, kind, (graded, ticked, kept))
    });
    assert_eq!(read, cases);
}

/// The handoff of shard 1 to host 3 is admitted and sent, and the record then names host 3 owner at the tenure the
/// transfer writes, one attempt up. Host 3's fresh report holds its owner entry there with the serving state
/// `Serving`, served reads and no recovery kind, under `phase`. A planned transfer writes that tenure unactivated
/// and its target serves only from its own bump, so service on it happened by a takeover, and a park behind it
/// leaves that state as its witness. The gate halts as a takeover under the phase parked and held as under none,
/// keeps the slot, and refuses a first move of a host that owns nothing and stands by for another owner alone.
#[test]
fn a_target_that_served_at_the_tenure_the_transfer_wrote_and_then_parked_halts_as_a_takeover_and_refuses_a_first_move()
 {
    let takeover = Reason::Takeover;
    let phases = [Some(Phase::Parked), Some(Phase::Held), None];
    let read = phases.map(|phase| {
        let mut world = ownerless();
        for at in [4, 5] {
            world.records.remove(&shard(at));
            world.entries.remove(&shard(at));
            world.states.remove(&shard(at));
        }
        let mut gate = gate_with(2, 2);
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(20);
        taken_over_by_target(&mut world);
        world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
        let entry = world.entry(1);
        (entry.recovery, entry.phase) = (Recovery::UNAVAILABLE, phase);
        assert_eq!(
            (entry.serving, entry.served),
            (Some(Serving::Serving), Some(1_000))
        );
        let graded = grade(&action, &world.observation(), &bounds());
        let ticked = tick(&mut gate, &mut world, Vec::new());
        let ticked = (ticked.state, ticked.reason, gate.halt());
        world.later(1);
        let moved = tick(&mut gate, &mut world, vec![host_move(4)]);
        let recorded = gate.host_moves().count();
        (
            phase,
            graded,
            ticked,
            gate.unreleased().count(),
            moved.decisions,
            recorded,
        )
    });
    let halted = (State::Halted, Some(takeover), Some(takeover));
    let refused = vec![Decision::Refused(Reason::Halted)];
    assert_eq!(
        read,
        phases.map(|phase| (
            phase,
            Grade::Unhealthy(takeover),
            halted,
            1,
            refused.clone(),
            0
        ))
    );
}

/// The controls of the parked and held rows, here and in the tables of `gate` and `host_move`: an owner entry that
/// reports no phase, as a writer that sets none seals it, or the serving phase reads as its serving state does. A
/// move of the standby's host is accepted, a restart of a host that stands by for the entry's shard is admitted, a
/// completed restart grades healthy, and a transfer's target that serves at the tenure the transfer wrote after a
/// recovery of kind `restart` halts as a takeover with the slot kept.
#[test]
fn an_owner_entry_with_no_phase_or_the_serving_phase_reads_as_its_serving_state_does() {
    for phase in [None, Some(Phase::Serving)] {
        let mut world = ownerless();
        (world.entry(2).phase, world.entry(5).phase) = (phase, phase);
        let moved = tick(&mut gate_with(2, 2), &mut world, vec![host_move(4)]);
        assert_eq!(moved.decisions, [Decision::Accepted], "{phase:?}");

        let mut world = solo();
        (world.entry(1).phase, world.entry(3).phase) = (phase, phase);
        let started = tick(&mut gate(), &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&started), [(1, 1)], "{phase:?}");

        let (mut world, action) = restarted_under(phase);
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Healthy { full: true },
            "{phase:?}"
        );

        let (mut world, mut handing, _) =
            target_at_the_written_tenure(phase, RecoveryKind::Restart);
        let taken = tick(&mut handing, &mut world, Vec::new());
        assert_eq!(
            (taken.state, taken.reason),
            (State::Halted, Some(Reason::Takeover)),
            "{phase:?}"
        );
        assert_eq!(handing.unreleased().count(), 1, "{phase:?}");
    }
}
