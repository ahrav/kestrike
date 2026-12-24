//! The gate evaluates `State::Done` against the shard membership fixed at wave installation, keeps the baseline of
//! each shard its view omits, and decides a removal on the names it holds for the shard's volumes.

use super::gate::naming;
use super::rules::{handoff, logged};
use super::*;
use crate::failover::records::VolumeState;
use crate::failover::rollout::{Kept, MAX_KEPT, Member, Members};
use crate::failover::standbys::MAX_SLOTS;
use crate::failover::zone_loop::directory::MAX_HOSTS;

pub(super) type Read = (State, Option<Reason>);

pub(super) const HELD: Read = (State::Held, Some(Reason::Inventory));
pub(super) const MOVED: Read = (State::Held, Some(Reason::Moved));
pub(super) const DONE: Read = (State::Done, None);
pub(super) const TAKEOVER: Read = (State::Halted, Some(Reason::Takeover));

pub(super) fn read(outcome: &TickOutcome) -> Read {
    (outcome.state, outcome.reason)
}

/// Each tick runs 20 us after the previous tick and observes completion of the actions pending at its start.
pub(super) fn run(
    gate: &mut Gate,
    world: &mut World,
    mut pending: Vec<Action>,
    ticks: usize,
) -> (Vec<Read>, Vec<(u64, u32)>) {
    let (mut reads, mut order) = (Vec::new(), Vec::new());
    for _ in 0..ticks {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(gate, world, Vec::new());
        reads.push(read(&outcome));
        order.extend(admitted_pairs(&outcome));
        pending.extend(outcome.admitted.iter().copied());
    }
    (reads, order)
}

/// The volume of a shard that [`apart`] moved off the fixture's shared volume.
pub(super) const APART: &str = "vol-0e";

/// Puts shard `at` on [`APART`], a volume of its own, which the listing shows attached to the instances of the
/// shard's owner and standby alone. A shard the view omits names its volume, and the gate judges every host by the
/// listing's rows of a named volume.
pub(super) fn apart(world: &mut World, at: u32) {
    let record = ShardRecord {
        active: volume(APART),
        ..world.records[&shard(at)]
    };
    world.put(record);
}

/// The listing with [`APART`] attached to no instance.
fn detached(mut rows: Vec<ListedVolume>) -> Option<Vec<ListedVolume>> {
    for row in rows.iter_mut().filter(|row| row.volume == volume(APART)) {
        row.condition.state = ListedVolumeState::Available;
        row.attachments.clear();
    }
    Some(rows)
}

/// Shard 5, on a volume of its own, belongs to the installed wave when the view first omits it.
pub(super) fn held_by_shard_5() -> (Gate, World, Vec<Read>) {
    let mut world = solo();
    apart(&mut world, 5);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.omitted.push(shard(5));
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(order, []);
    (gate, world, reads)
}

pub(super) fn removal(world: &World, at: u32) -> Command {
    Command::Removed {
        shard: shard(at),
        directory: world.directory,
    }
}

pub(super) fn gone(world: &mut World, at: u32) {
    world.entry(at).volume_state = Some(VolumeState::Retired);
    world.unlisted.push(shard(at));
}

pub(super) fn take_over(world: &mut World, at: u32, owner: u64) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.owner = host(owner);
    record.attempts += 1;
}

/// The gate's kept baselines: the recorded owners it marked, each until a tick compares it.
fn marked(gate: &Gate) -> impl Iterator<Item = Kept> + '_ {
    gate.kept().filter(|kept| kept.marked)
}

pub(super) fn kept_shards(gate: &Gate) -> Vec<u32> {
    marked(gate).map(|kept| kept.shard.get()).collect()
}

/// The owed members of release 1 for one color, each `(shard, owner)`, with no canary.
pub(super) fn owed(color: Color, members: &[(u32, u64)]) -> Members {
    let owed: Vec<_> = (members.iter())
        .map(|&(at, owner)| (at, owner, false))
        .collect();
    membership(color, &owed)
}

/// The members of release 1 for one color, each `(shard, owner, complete)`, with no canary.
pub(super) fn membership(color: Color, members: &[(u32, u64, bool)]) -> Members {
    let member = |&(at, owner, complete): &(u32, u64, bool)| Member {
        shard: shard(at),
        owner: host(owner),
        complete,
    };
    Members {
        release: 1,
        target: NEW,
        colors: vec![(color, members.iter().map(member).collect())],
        canary: None,
    }
}

#[test]
fn a_color_with_a_shard_the_view_omits_reads_no_done_and_keeps_the_shard_s_baseline() {
    let (mut gate, mut world, reads) = held_by_shard_5();
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    take_over(&mut world, 5, 4);
    let (omitting, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(omitting, [HELD, HELD]);
    world.omitted.clear();
    let (listed, order) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
    assert_eq!(order, []);
}

#[test]
fn a_shard_listed_again_under_its_owner_is_restarted_before_its_color_reads_done() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.omitted.clear();
    let (reads, order) = run(&mut gate, &mut world, Vec::new(), 4);
    assert_eq!(order, [(1, 5)]);
    assert_eq!(reads.first().map(|read| read.0), Some(State::Admitting));
    assert_eq!(reads.last(), Some(&DONE));
}

#[test]
fn a_later_color_is_refused_while_an_omitted_shard_holds_the_installed_color() {
    let (mut gate, mut world, _) = held_by_shard_5();
    for _ in 0..2 {
        world.later(20);
        let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
        assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
        assert_eq!(read(&later), HELD);
    }
}

#[test]
fn a_removal_is_accepted_only_on_fresh_reports_that_list_no_volume_of_the_shard() {
    let (mut gate, mut world, _) = held_by_shard_5();
    let sent = |gate: &mut Gate, world: &mut World, command: Command| {
        world.later(20);
        let outcome = tick(gate, world, vec![command]);
        (outcome.decisions[0], read(&outcome))
    };
    let removed = removal(&world, 5);
    let inventory = Decision::Refused(Reason::Inventory);
    assert_eq!(
        sent(&mut gate, &mut world, removed.clone()),
        (inventory, HELD)
    );
    world.entry(5).volume_state = Some(VolumeState::Retired);
    let standby = sent(&mut gate, &mut world, removed.clone());
    assert_eq!(standby, (inventory, HELD), "the standby's entry");
    world.unlisted.push(shard(5));
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    let stale = sent(&mut gate, &mut world, removed.clone());
    assert_eq!(stale.0, Decision::Refused(Reason::Stale));
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    let second = removal(&world, 2);
    let listed = sent(&mut gate, &mut world, second);
    assert_eq!(listed, (Decision::Refused(Reason::Unknown), HELD));
    let other = Command::Removed {
        shard: shard(5),
        directory: world.directory + 1,
    };
    let revision = sent(&mut gate, &mut world, other);
    assert_eq!(revision, (Decision::Refused(Reason::Unknown), HELD));
    assert_eq!(kept_shards(&gate), [5]);
    let accepted = sent(&mut gate, &mut world, removed.clone());
    assert_eq!(accepted, (Decision::Accepted, DONE));
    assert_eq!(kept_shards(&gate), [] as [u32; 0]);
    assert_eq!(sent(&mut gate, &mut world, removed).0, Decision::Accepted);
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [DONE]);
    assert_eq!(gate.halt(), None);
}

#[test]
fn a_removal_waits_for_the_rebuild_that_may_restore_its_record() {
    let mut world = solo();
    world.omitted.push(shard(5));
    gone(&mut world, 5);
    let mut gate = Gate::new(bounds());
    let command = removal(&world, 5);
    let early = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(early.decisions, [Decision::Refused(Reason::Rebuilding)]);
}

/// The gate checks inventory and host freshness even when the baseline omits the target shard. When a report
/// names shard 6's volume, the gate refuses its removal with `Reason::Inventory`. When host 3 is stale, the gate
/// refuses removal of shard 9 with `Reason::Stale`.
#[test]
fn a_removal_of_a_shard_with_no_baseline_reads_its_proofs_ahead_of_accepted() {
    let mut world = solo();
    world.put(sixth(1, 3));
    world.omitted.push(shard(6));
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    assert!(gate.kept().all(|kept| kept.shard != shard(6)));
    let mut sent = |world: &mut World, at: u32| {
        world.later(20);
        let command = removal(world, at);
        tick(&mut gate, world, vec![command]).decisions
    };
    let named = sent(&mut world, 6);
    assert_eq!(named, [Decision::Refused(Reason::Inventory)]);
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    let stale = sent(&mut world, 9);
    assert_eq!(stale, [Decision::Refused(Reason::Stale)]);
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    assert_eq!(sent(&mut world, 9), [Decision::Accepted]);
}

#[test]
fn a_shard_omitted_under_an_earlier_color_holds_its_own_color_when_that_wave_runs() {
    let mut world = World::new();
    apart(&mut world, 4);
    world.unlisted.push(shard(4));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.push(shard(4));
    let (attached, order) = run(&mut gate, &mut world, first.admitted, 8);
    assert_eq!(
        order,
        [(1, 5)],
        "the listing shows host 2 on shard 4's volume"
    );
    assert_eq!(attached.last(), Some(&HELD));
    world.relist = detached;
    let (earlier, order) = run(&mut gate, &mut world, Vec::new(), 6);
    assert_eq!(order, [(2, 2)]);
    assert_eq!(earlier.last(), Some(&DONE));
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&later), [(3, 3)]);
    let (reads, order) = run(&mut gate, &mut world, later.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
}

#[test]
fn a_wave_s_install_knows_a_shard_the_view_omitted_while_the_gate_was_idle() {
    let mut world = solo();
    apart(&mut world, 5);
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.push(shard(5));
    world.entry(5).volume_state = Some(VolumeState::Retired);
    let (idle, _) = run(&mut gate, &mut world, Vec::new(), 3);
    assert_eq!(idle, [(State::Idle, Some(Reason::NoWave)); 3]);
    assert_eq!(kept_shards(&gate), [5]);
    world.later(20);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
}

#[test]
fn a_first_install_at_a_later_color_is_refused_over_an_omitted_shard_of_an_earlier_color() {
    let mut world = solo();
    world.records.remove(&shard(1));
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.push(shard(5));
    for _ in 0..3 {
        world.later(20);
        let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
        assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    }
    gone(&mut world, 5);
    world.later(20);
    let commands = vec![removal(&world, 5), start(B, release(1, NEW))];
    let removed = tick(&mut gate, &mut world, commands);
    assert_eq!(removed.decisions, [Decision::Accepted, Decision::Accepted]);
}

#[test]
fn the_install_of_another_release_id_keeps_an_omitted_member_and_its_baseline() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.later(20);
    let next = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(next.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&next), [(1, 1)]);
    let (reads, order) = run(&mut gate, &mut world, next.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn an_accepted_removal_stands_through_an_install_decided_later_in_its_tick() {
    let renewed = |release: Release| Command::Start {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: release.target,
            until_us: 2_000_000_000,
        },
        release,
    };
    let (mut gate, mut world, _) = held_by_shard_5();
    gone(&mut world, 5);
    world.later(20);
    let commands = vec![removal(&world, 5), renewed(release(1, NEW))];
    let both = tick(&mut gate, &mut world, commands);
    assert_eq!(both.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(read(&both), DONE);
    let (mut gate, mut world, _) = held_by_shard_5();
    gone(&mut world, 5);
    world.later(20);
    let commands = vec![removal(&world, 5), start(B, release(1, NEW))];
    let next = tick(&mut gate, &mut world, commands);
    assert_eq!(
        (read(&next), next.decisions),
        (
            DONE,
            vec![Decision::Accepted, Decision::Refused(Reason::Order)]
        ),
        "the removal completes color A on this tick, which publishes its Done"
    );
    world.later(1);
    let behind = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(behind.decisions, [Decision::Accepted]);
}

#[test]
fn a_copy_of_a_removal_is_refused_at_a_later_directory_revision() {
    let mut world = solo();
    world.put(shard_record(6, 1, Some(3)));
    gone(&mut world, 5);
    gone(&mut world, 6);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.extend([shard(5), shard(6)]);
    let (reads, _) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(reads.last(), Some(&HELD));
    let old = removal(&world, 5);
    world.later(20);
    let accepted = tick(&mut gate, &mut world, vec![old.clone()]);
    assert_eq!(accepted.decisions, [Decision::Accepted]);
    assert_eq!(read(&accepted), HELD);
    assert_eq!(kept_shards(&gate), [6]);
    world.omitted.retain(|at| *at != shard(5));
    world.directory += 1;
    run(&mut gate, &mut world, Vec::new(), 1);
    world.omitted.push(shard(5));
    world.directory += 1;
    run(&mut gate, &mut world, Vec::new(), 1);
    world.later(20);
    let late = tick(&mut gate, &mut world, vec![old]);
    assert_eq!(late.decisions, [Decision::Refused(Reason::Unknown)]);
    assert_eq!(kept_shards(&gate), [5, 6]);
    world.later(20);
    let command = removal(&world, 5);
    let approved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(approved.decisions, [Decision::Accepted]);
    assert_eq!(kept_shards(&gate), [6]);
}

/// Host 4 is retired and its held report lists shard 5's volume in the standby role. The owner's report holds
/// no entry of the shard, so no fresh report reads the volume, and the gate is opened anew, so the held report
/// is the one source of the volume's name. The removal is refused on every tick. Once the
/// owner's fresh report reads that volume retired, the reading stands over the retired host's older entry
/// (SUPERSEDED) and the removal is accepted while the held report still lists the volume.
#[test]
fn a_retired_host_s_held_entry_refuses_a_removal_until_a_fresh_report_reads_its_volume_ended() {
    let (earlier, mut world, _) = held_by_shard_5();
    world.retired.push(host(4));
    world.unreported.push(shard(5));
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], earlier.kept(), earlier.members(), world.now_us)
        .unwrap();
    world.later(20);
    let again = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(again.decisions, [Decision::Accepted]);
    let (reads, _) = run(&mut gate, &mut world, again.admitted, 4);
    assert_eq!(reads.last(), Some(&HELD));
    let sent = |gate: &mut Gate, world: &mut World| {
        let command = removal(world, 5);
        world.now_us += 20;
        for number in [1, 2, 3] {
            world.hosts.get_mut(&host(number)).unwrap().sequence += 1;
        }
        tick(gate, world, vec![command])
    };
    for _ in 0..3 {
        let retired = sent(&mut gate, &mut world);
        assert_eq!(retired.decisions, [Decision::Refused(Reason::Inventory)]);
        assert_eq!(read(&retired), HELD);
        assert_eq!(kept_shards(&gate), [5]);
    }
    world.unreported.clear();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    let held = world.observation().retired[0].entries.clone();
    assert!(held.iter().any(|entry| entry.shard == shard(5)), "{held:?}");
    let ended = sent(&mut gate, &mut world);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(kept_shards(&gate), [] as [u32; 0]);
    assert_eq!(
        admitted_pairs(&ended),
        [(1, 1)],
        "the name held host 1's restart"
    );
    let (reads, _) = run(&mut gate, &mut world, ended.admitted, 4);
    assert_eq!(reads.last(), Some(&DONE));
}

/// The gate read shard 5's volume named while the view omitted the shard. Every entry of the shard then leaves
/// the reports: the name stands, and the removal is refused though every zone host holds a fresh report with no
/// entry of the shard. A gate built anew holds no name and accepts on the same view, and the first gate accepts
/// once a fresh report reads the volume retired.
#[test]
fn a_kept_name_refuses_a_removal_after_its_entries_leave_the_reports() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.unreported.push(shard(5));
    world.unlisted.push(shard(5));
    for _ in 0..2 {
        world.later(20);
        let command = removal(&world, 5);
        let named = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(named.decisions, [Decision::Refused(Reason::Inventory)]);
        assert_eq!(kept_shards(&gate), [5]);
    }
    let mut anew = Gate::new(bounds());
    anew.rebuild([], [], gate.kept(), gate.members(), world.now_us)
        .unwrap();
    let command = removal(&world, 5);
    let mut later = world.clone();
    let first = tick(&mut anew, &mut later, vec![command.clone()]);
    assert_eq!(first.decisions, [Decision::Refused(Reason::Rebuilding)]);
    later.later(20);
    let unnamed = tick(&mut anew, &mut later, vec![command]);
    assert_eq!(unnamed.decisions, [Decision::Accepted]);
    world.unreported.clear();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.later(20);
    let command = removal(&world, 5);
    let ended = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(read(&ended), DONE);
}

#[test]
fn a_removal_queued_ahead_of_a_reopen_is_refused_on_the_new_gate_s_first_tick() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.unreported.push(shard(5));
    world.unlisted.push(shard(5));
    world.later(20);
    let command = removal(&world, 5);
    let named = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(named.decisions, [Decision::Refused(Reason::Inventory)]);
    let mut reopened = Gate::succeeding(bounds(), &gate);
    let log = gate.unreleased().copied();
    let rebuilt = reopened.rebuild(log, [], gate.kept(), gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(20);
    let carried = tick(&mut reopened, &mut world, vec![command.clone()]);
    assert_eq!(carried.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(kept_shards(&reopened), [5]);
    world.later(20);
    let behind = tick(&mut reopened, &mut world, vec![command]);
    assert_eq!(behind.decisions, [Decision::Accepted]);
    assert_eq!(kept_shards(&reopened), [] as [u32; 0]);
}

#[test]
fn a_removal_queued_ahead_of_a_reopen_over_a_latched_halt_is_read_against_the_names_the_gate_keeps()
{
    let (mut gate, mut world, _) = held_by_shard_5();
    world.unreported.push(shard(5));
    world.unlisted.push(shard(5));
    world.later(20);
    let command = removal(&world, 5);
    let named = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(named.decisions, [Decision::Refused(Reason::Inventory)]);
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    let mut reopened = Gate::succeeding(bounds(), &gate);
    world.later(1);
    let waiting = tick(&mut reopened, &mut world, vec![command.clone()]);
    assert_eq!(
        waiting.decisions,
        [Decision::Refused(Reason::Rebuilding)],
        "the kept gate decides no removal in its rebuild wait"
    );
    let log = gate.unreleased().copied();
    let rebuilt = reopened.rebuild(log, [], gate.kept(), gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(20);
    let on_replaced = tick(&mut gate, &mut world.clone(), vec![command.clone()]);
    let behind = tick(&mut reopened, &mut world, vec![command]);
    assert_eq!(
        (behind.decisions.clone(), behind.decisions),
        (
            on_replaced.decisions,
            vec![Decision::Refused(Reason::Inventory)]
        ),
        "on its first tick behind the rebuild the kept gate reads the removal against the names it kept"
    );
    assert_eq!(kept_shards(&reopened), [5]);
}

/// Host 4's report names volumes under a shard that no record holds. At `MAX_HOSTS` names the gate keeps each and
/// accepts the removal of shard 5, whose own volume a fresh report reads retired. One name more has no place, and
/// the gate refuses the removal: the name it could not keep may be one of shard 5's.
#[test]
fn a_gate_whose_names_passed_their_bound_refuses_a_removal() {
    let refused = Decision::Refused(Reason::Inventory);
    for (names, expected) in [(MAX_HOSTS, Decision::Accepted), (MAX_HOSTS + 1, refused)] {
        let mut world = naming(names);
        let mut gate = gate();
        tick(&mut gate, &mut world, Vec::new());
        world.omitted.push(shard(5));
        gone(&mut world, 5);
        world.later(20);
        let command = removal(&world, 5);
        let removed = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(removed.decisions, [expected], "{names} names");
        let mut world = naming(names);
        let member = owed(A, &[(9, 1)]);
        let mut reopened = Gate::new(bounds());
        reopened
            .rebuild([], [], [], Some(member.clone()), world.now_us)
            .unwrap();
        tick(&mut reopened, &mut world, Vec::new());
        world.later(20);
        let command = removal(&world, 9);
        let removed = tick(&mut reopened, &mut world, vec![command]);
        assert_eq!(removed.decisions, [expected], "a member with no baseline");
        let left = (expected == refused).then_some(member);
        assert_eq!(reopened.members(), left, "{names} names");
    }
}

/// Color A is done and color B is installed; the gate admitted host 3's restart on the install's tick.
fn color_b_started() -> (Gate, World, Vec<Action>) {
    color_b_started_in(World::new())
}

/// [`color_b_started`] over `world`.
fn color_b_started_in(mut world: World) -> (Gate, World, Vec<Action>) {
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let (earlier, _) = run(&mut gate, &mut world, first.admitted, 12);
    assert_eq!(earlier.last(), Some(&DONE));
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&later), [(3, 3)]);
    (gate, world, later.admitted)
}

#[test]
fn a_member_handed_to_a_host_of_a_done_color_holds_its_wave() {
    let (mut gate, mut world, pending) = color_b_started();
    world.later(20);
    world.complete(&pending[0]);
    let command = handoff(&world, 4, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(4, 4)]);
    let (reads, order) = run(&mut gate, &mut world, moved.admitted, 4);
    assert_eq!(order, []);
    assert_eq!(world.records[&shard(4)].owner, host(2));
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&MOVED));
}

#[test]
fn a_member_restarted_before_its_handoff_leaves_its_wave_complete() {
    let (mut gate, mut world, pending) = color_b_started();
    world.later(20);
    world.complete(&pending[0]);
    let command = handoff(&world, 3, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(3, 3)]);
    let (reads, order) = run(&mut gate, &mut world, moved.admitted, 8);
    assert_eq!(world.records[&shard(3)].owner, host(1));
    assert_eq!(order, [(4, 4)]);
    assert_eq!(reads.last(), Some(&DONE));
}

/// Shard 6 is a member of color A's wave under host 1 when host 2, of the same color, takes it over. Behind the
/// `Resume` the wave restarts it on host 2, and that restart completes the member: the host that owes a member's
/// restart is the host of the wave's color that the view last listed it under.
#[test]
fn a_member_taken_over_by_another_host_of_its_color_is_complete_by_its_restart_there() {
    let mut world = World::new();
    world.put(shard_record(6, 1, Some(4)));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let installed = owed(A, &[(1, 1), (2, 2), (5, 1), (6, 1)]);
    assert_eq!(gate.members(), Some(installed));
    take_over(&mut world, 6, 2);
    let taken = world.records[&shard(6)];
    world.put(taken);
    let (halted, _) = run(&mut gate, &mut world, first.admitted, 1);
    assert_eq!(halted, [TAKEOVER]);
    world.later(20);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    let (reads, order) = run(&mut gate, &mut world, resumed.admitted.clone(), 16);
    let restarted = [admitted_pairs(&resumed), order].concat();
    assert!(restarted.contains(&(2, 6)), "{restarted:?}");
    assert_eq!(reads.last(), Some(&DONE), "{restarted:?}");
}

#[test]
fn a_first_color_install_is_refused_while_a_listed_shard_s_owner_is_unknown() {
    let cases = [
        (false, true, Decision::Refused(Reason::Store)),
        (true, true, Decision::Accepted),
        (false, false, Decision::Accepted),
    ];
    for (seen, unread, expected) in cases {
        let mut world = solo();
        world.put(shard_record(6, 1, Some(3)));
        let mut gate = gate();
        if seen {
            tick(&mut gate, &mut world, Vec::new());
        }
        if unread {
            world.unread.push(shard(6));
        }
        world.inputs.store = false;
        world.later(20);
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(first.decisions, [expected], "seen {seen} unread {unread}");
        assert_eq!(first.reason, Some(Reason::Store));
        let installed = expected == Decision::Accepted;
        let members = match installed {
            true => Some(owed(A, &[(1, 1), (5, 1), (6, 1)])),
            false => None,
        };
        assert_eq!(gate.members(), members, "seen {seen} unread {unread}");
    }
}

#[test]
fn a_removed_canary_short_of_full_evidence_holds_its_color() {
    let mut world = solo();
    world.records.remove(&shard(5));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&basic), (State::Verifying, None));
    world.omitted.push(shard(1));
    gone(&mut world, 1);
    world.later(20);
    let omitted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&omitted), HELD);
    world.later(20);
    let command = removal(&world, 1);
    let removed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(read(&removed), MOVED);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    assert_eq!(read(&later), MOVED);
}

#[test]
fn a_successor_gate_takes_the_kept_baselines_from_the_controller() {
    let (earlier, mut world, _) = held_by_shard_5();
    let kept: Vec<Kept> = earlier.kept().collect();
    assert_eq!(kept_shards(&earlier), [5]);
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], kept.clone(), None, world.now_us)
        .unwrap();
    assert_eq!(gate.kept().collect::<Vec<_>>(), kept);
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.later(20);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_successor_gate_compares_a_shard_its_predecessor_listed_again_under_a_halt() {
    let (mut earlier, mut world, _) = held_by_shard_5();
    take_over(&mut world, 5, 4);
    world.inputs.store_alarm = true;
    run(&mut earlier, &mut world, Vec::new(), 1);
    world.omitted.clear();
    let (halted, _) = run(&mut earlier, &mut world, Vec::new(), 1);
    assert_eq!(halted, [(State::Halted, Some(Reason::StoreRegression))]);
    assert_eq!(kept_shards(&earlier), [5]);
    world.inputs.store_alarm = false;
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], earlier.kept(), None, world.now_us)
        .unwrap();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_rebuild_refuses_kept_baselines_past_its_bound_and_a_shard_under_two_tenures() {
    let row = |at: u32, owner: u64| {
        let record = shard_record(at, owner, None);
        Kept {
            shard: record.shard,
            owner: record.owner,
            generation: record.generation,
            attempts: record.attempts,
            marked: true,
        }
    };
    let rows = |count: usize| (1..=count as u32).map(move |at| row(at, 1));
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([], [], rows(MAX_KEPT), None, 0), Ok(()));
    assert_eq!(gate.kept().count(), MAX_KEPT);
    let mut gate = Gate::new(bounds());
    let past = gate.rebuild([], [], rows(MAX_KEPT + 1), None, 0);
    assert_eq!(past, Err(RebuildError::Length));
    assert!(!gate.rebuilt());
    assert_eq!(gate.kept().count(), 0);
    let twice = gate.rebuild([], [], [row(7, 1), row(7, 2)], None, 0);
    assert_eq!(twice, Err(RebuildError::Kept(shard(7))));
    let at_bound = Kept {
        attempts: crate::failover::records::ATTEMPTS_MAX,
        ..row(8, 1)
    };
    let past = Kept {
        attempts: at_bound.attempts + 1,
        ..at_bound
    };
    let mut bounded = Gate::new(bounds());
    let refused = bounded.rebuild([], [], [past], None, 0);
    assert_eq!(refused, Err(RebuildError::Kept(shard(8))));
    assert_eq!(bounded.kept().count(), 0);
    assert_eq!(bounded.rebuild([], [], [at_bound], None, 0), Ok(()));
    assert_eq!(
        gate.rebuild([], [], [row(7, 1), row(7, 1)], None, 0),
        Ok(())
    );
    assert_eq!(kept_shards(&gate), [7]);
    assert_eq!(gate.rebuild([], [], [row(7, 2)], None, 0), Ok(()));
    let held: Vec<Kept> = gate.kept().collect();
    assert_eq!(held, [row(7, 1)]);
}

#[test]
fn finishing_the_last_color_keeps_the_baseline_of_an_omitted_shard() {
    let mut world = World::new();
    apart(&mut world, 2);
    let (mut gate, mut world, pending) = color_b_started_in(world);
    world.omitted.push(shard(2));
    world.unlisted.push(shard(2));
    let (attached, order) = run(&mut gate, &mut world, pending, 6);
    assert_eq!(order, [], "the listing shows host 4 on shard 2's volume");
    assert_eq!(attached.last(), Some(&HELD));
    world.relist = detached;
    let (reads, order) = run(&mut gate, &mut world, Vec::new(), 6);
    assert_eq!(order, [(4, 4)]);
    assert_eq!(reads.last(), Some(&DONE));
    assert_eq!(kept_shards(&gate), [2]);
    take_over(&mut world, 2, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_renewed_authorization_keeps_the_wave_s_membership() {
    let (mut gate, mut world, pending) = color_b_started();
    world.later(20);
    world.complete(&pending[0]);
    let command = handoff(&world, 4, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    let (reads, _) = run(&mut gate, &mut world, moved.admitted, 4);
    assert_eq!(reads.last(), Some(&MOVED));
    let renewal = Command::Start {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: B,
            },
            target: NEW,
            until_us: 2_000_000_000,
        },
        release: release(1, NEW),
    };
    world.later(20);
    let renewed = tick(&mut gate, &mut world, vec![renewal]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(read(&renewed), MOVED);
}

#[test]
fn a_member_listed_again_under_an_owner_the_view_does_not_list_holds_its_wave() {
    let mut world = World::new();
    apart(&mut world, 2);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.push(shard(2));
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 8);
    assert_eq!(order, [(1, 5)]);
    assert_eq!(reads.last(), Some(&HELD));
    world.retired.push(host(2));
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(listed, [MOVED, MOVED]);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
}

#[test]
fn a_shard_listed_again_unread_on_an_idle_gate_keeps_its_baseline() {
    let mut world = World::new();
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.push(shard(2));
    run(&mut gate, &mut world, Vec::new(), 1);
    take_over(&mut world, 2, 4);
    world.omitted.clear();
    world.unread.push(shard(2));
    let (unread, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(unread, [(State::Idle, Some(Reason::NoWave)); 2]);
    assert_eq!(kept_shards(&gate), [2]);
    world.unread.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
    assert_eq!(kept_shards(&gate), [] as [u32; 0]);
}

/// Gives host 3 `MAX_SLOTS + 1` further shards, numbered from 6, and returns them. No report lists a volume of
/// them, so the gate holds no name for them and a view that omits them all passes the bound of the kept baselines
/// alone.
pub(super) fn crowd(world: &mut World) -> Vec<Shard> {
    let extra: Vec<Shard> = (0..=MAX_SLOTS as u32).map(|at| shard(6 + at)).collect();
    for at in &extra {
        world.put(shard_record(at.get(), 3, Some(4)));
    }
    world.unreported.extend(&extra);
    world.unlisted.extend(&extra);
    extra
}

/// The solo zone under [`crowd`], with the canary of color A's wave admitted.
pub(super) fn crowded() -> (Gate, World, Vec<Shard>) {
    let mut world = solo();
    let extra = crowd(&mut world);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    (gate, world, extra)
}

#[test]
fn a_removal_on_a_refused_tick_makes_room_under_the_bound() {
    let (mut gate, mut world, extra) = crowded();
    world.omitted.clone_from(&extra);
    let (over, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(over, [HELD, HELD]);
    assert_eq!(marked(&gate).count(), MAX_SLOTS + 1);
    let last = extra[MAX_SLOTS].get();
    gone(&mut world, last);
    let commands = vec![removal(&world, last), Command::Resume];
    world.later(20);
    let removed = tick(&mut gate, &mut world, commands);
    let refused = Decision::Refused(Reason::Inventory);
    assert_eq!(removed.decisions, [Decision::Accepted, refused]);
    assert_eq!(read(&removed), HELD);
    let (fits, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(fits, [HELD]);
    assert_eq!(marked(&gate).count(), MAX_SLOTS);
}

#[test]
fn a_shard_listed_again_frees_its_place_on_the_tick_that_omits_another() {
    let (mut gate, mut world, extra) = crowded();
    world.omitted.extend(&extra[..MAX_SLOTS]);
    let (fits, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(fits, [HELD]);
    assert_eq!(marked(&gate).count(), MAX_SLOTS);
    world.omitted.remove(0);
    world.omitted.push(extra[MAX_SLOTS]);
    let (swapped, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(swapped, [HELD]);
    let kept = kept_shards(&gate);
    assert_eq!(kept.len(), MAX_SLOTS);
    assert!(!kept.contains(&extra[0].get()), "the shard listed again");
    assert!(kept.contains(&extra[MAX_SLOTS].get()), "the shard omitted");
}

#[test]
fn a_first_rebuild_s_kept_baseline_replaces_what_the_gate_s_own_ticks_read() {
    let (earlier, mut world, _) = held_by_shard_5();
    let kept: Vec<Kept> = marked(&earlier).collect();
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let mut gate = Gate::new(bounds());
    run(&mut gate, &mut world, Vec::new(), 1);
    world.omitted.push(shard(5));
    run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(
        marked(&gate).map(|kept| kept.owner).collect::<Vec<_>>(),
        [host(4)]
    );
    gate.rebuild([], [], kept.clone(), None, world.now_us)
        .unwrap();
    assert_eq!(marked(&gate).collect::<Vec<_>>(), kept);
    let mine = Kept {
        owner: host(4),
        ..kept[0]
    };
    gate.rebuild([], [], [mine], None, world.now_us).unwrap();
    assert_eq!(
        marked(&gate).collect::<Vec<_>>(),
        kept,
        "a rebuilt gate's own baseline stands"
    );
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_refused_tick_delivers_no_action() {
    let (mut gate, mut world, extra) = crowded();
    let id = gate.unreleased().next().unwrap().id;
    world.omitted.extend(&extra[..MAX_SLOTS]);
    run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
    world.omitted.push(extra[MAX_SLOTS]);
    let (over, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(over, [HELD]);
    let refused = Err(Reason::Inventory);
    assert_eq!(gate.deliverable(id, &world.observation()), refused);
    let last = extra[MAX_SLOTS].get();
    gone(&mut world, last);
    let command = removal(&world, last);
    world.later(20);
    let removed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(gate.deliverable(id, &world.observation()), refused);
    run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
}

/// The view omits shard 5 first on a tick the gate refuses at the bound of its kept baselines, and the shard's
/// entries leave the reports before the next tick. The refused tick read the volume's name, so the listing's row
/// of that volume, which shows host 1 attached, holds the delivery of host 1's restart on the ticks behind it.
#[test]
fn a_refused_tick_keeps_the_names_its_view_gives() {
    let (mut gate, mut world, extra) = crowded();
    let id = gate.unreleased().next().unwrap().id;
    apart(&mut world, 5);
    run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
    world.omitted.clone_from(&extra);
    world.omitted.push(shard(5));
    let (over, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(over, [HELD]);
    world.unreported.push(shard(5));
    world.unlisted.push(shard(5));
    world.omitted = vec![shard(5)];
    let (fits, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(fits, [HELD]);
    let named = Err(Reason::Inventory);
    assert_eq!(gate.deliverable(id, &world.observation()), named);
}

#[test]
fn a_refused_tick_answers_a_replayed_handoff_from_its_receipt() {
    let extra: Vec<Shard> = (0..=MAX_SLOTS as u32).map(|at| shard(6 + at)).collect();
    let mut world = solo();
    for at in &extra {
        world.put(shard_record(at.get(), 3, Some(4)));
    }
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.omitted.clone_from(&extra);
    world.later(20);
    let commands = vec![command, handoff(&world, 2, 7), handoff(&world, 2, 8)];
    let over = tick(&mut gate, &mut world, commands);
    let answers = [
        Decision::Admitted(first.admitted[0]),
        Decision::Refused(Reason::Unknown),
        Decision::Refused(Reason::Inventory),
    ];
    assert_eq!(over.decisions, answers);
    assert_eq!((read(&over), over.admitted.len()), (HELD, 0));
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn a_kept_baseline_stands_over_a_restored_row_of_its_shard() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let logged = tick(&mut earlier, &mut world, vec![command]).admitted[0];
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    let (written, _) = run(&mut earlier, &mut world, Vec::new(), 1);
    assert_ne!(written[0].0, State::Halted);
    world.omitted.push(shard(1));
    run(&mut earlier, &mut world, Vec::new(), 1);
    let kept: Vec<Kept> = marked(&earlier).collect();
    assert_eq!(
        kept.iter().map(|row| row.owner).collect::<Vec<_>>(),
        [host(3)]
    );
    let mut gate = Gate::new(bounds());
    gate.rebuild([logged], [], kept.clone(), None, world.now_us)
        .unwrap();
    assert_eq!(gate.kept().collect::<Vec<_>>(), kept);
    take_over(&mut world, 1, 1);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_rebuilt_gate_keeps_its_own_record_through_a_failed_and_a_repeated_rebuild() {
    let (earlier, mut world, _) = held_by_shard_5();
    let kept: Vec<Kept> = marked(&earlier).collect();
    let other = Kept {
        owner: host(4),
        ..kept[0]
    };
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], kept.clone(), None, world.now_us)
        .unwrap();
    let twice = gate.rebuild([], [], [kept[0], other], None, world.now_us);
    assert_eq!(twice, Err(RebuildError::Kept(shard(5))));
    assert!(!gate.rebuilt());
    gate.rebuild([], [], [other], None, world.now_us).unwrap();
    assert_eq!(gate.kept().collect::<Vec<_>>(), kept);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(listed, [TAKEOVER]);
    assert_eq!(kept_shards(&gate), [] as [u32; 0]);
    gate.rebuild([], [], kept, None, world.now_us).unwrap();
    assert_eq!(
        kept_shards(&gate),
        [] as [u32; 0],
        "a compared baseline stays ended"
    );
}

#[test]
fn the_gate_holds_at_most_max_kept_owners_through_a_rebuild_and_a_tick() {
    let row = |at: u32| {
        let record = shard_record(at, 1, Some(3));
        Kept {
            shard: record.shard,
            owner: record.owner,
            generation: record.generation,
            attempts: record.attempts,
            marked: true,
        }
    };
    let rows = || (100..100 + MAX_KEPT as u32).map(row);
    let mut world = World::new();
    for at in 100..100 + MAX_SLOTS as u32 {
        world.put(shard_record(at, 1, Some(3)));
    }
    let mut ticked = Gate::new(bounds());
    tick(&mut ticked, &mut world, Vec::new());
    let past = ticked.rebuild([], [], rows(), None, world.now_us);
    assert_eq!(past, Err(RebuildError::Length));
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([], [], rows(), None, world.now_us), Ok(()));
    let mut full = gate.clone();
    let held = full.rebuild([logged(&world, 7, 100)], [], [], None, world.now_us);
    assert_eq!(held, Ok(()), "a restored row of a shard the gate holds");
    assert_eq!(
        (full.kept().count(), full.unreleased().count()),
        (MAX_KEPT, 1)
    );
    let mut full = gate.clone();
    let past = full.rebuild([logged(&world, 8, 1)], [], [], None, world.now_us);
    assert_eq!(
        past,
        Err(RebuildError::Length),
        "a restored row of one shard more"
    );
    assert!(!full.rebuilt());
    assert_eq!(
        (full.kept().count(), full.unreleased().count()),
        (MAX_KEPT, 0)
    );
    let mut within = world.clone();
    for at in 1..=5 {
        within.records.remove(&shard(at));
    }
    let mut overlapping = Gate::new(bounds());
    tick(&mut overlapping, &mut within, Vec::new());
    assert_eq!(overlapping.kept().count(), MAX_SLOTS);
    let taken = overlapping.rebuild([], [], rows(), None, within.now_us);
    assert_eq!(taken, Ok(()), "rows that overlap the gate's own owners");
    assert_eq!(overlapping.kept().count(), MAX_KEPT);
    let over = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&over), HELD, "five further records pass the bound");
    assert_eq!(gate.kept().count(), MAX_KEPT);
    for at in 1..=5 {
        world.records.remove(&shard(at));
    }
    world.later(20);
    let fits = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(read(&fits), HELD);
    assert!(gate.kept().count() <= MAX_KEPT);
    let mut successor = Gate::new(bounds());
    let taken = successor.rebuild([], [], gate.kept(), None, world.now_us);
    assert_eq!(taken, Ok(()));
}

#[test]
fn a_removal_waits_for_the_release_of_an_action_on_its_shard() {
    let mut world = solo();
    world.records.remove(&shard(5));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.omitted.push(shard(1));
    gone(&mut world, 1);
    let command = removal(&world, 1);
    world.later(20);
    let busy = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    assert_eq!(kept_shards(&gate), [1]);
    let id = first.admitted[0].id;
    let unreleased: Vec<ExitOperation> = gate.unreleased().map(|held| held.id).collect();
    assert_eq!(unreleased, [id], "the refused removal released nothing");
    world.later(20);
    let commands = vec![Command::Abandon { id }, command];
    let removed = tick(&mut gate, &mut world, commands);
    assert_eq!(removed.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(kept_shards(&gate), [] as [u32; 0]);
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn a_reopened_gate_takes_the_installed_wave_s_owed_members() {
    let mut world = World::new();
    let mut earlier = gate();
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.push(shard(2));
    run(&mut earlier, &mut world, first.admitted, 8);
    world.retired.push(host(2));
    world.omitted.clear();
    let (listed, _) = run(&mut earlier, &mut world, Vec::new(), 2);
    assert_eq!(listed.last(), Some(&MOVED));
    let handed = earlier.members();
    let members = [(1, 1, true), (2, 2, false), (5, 1, true)];
    assert_eq!(handed, Some(membership(A, &members)));
    for (members, read) in [(handed.clone(), MOVED), (None, DONE)] {
        let mut gate = Gate::new(bounds());
        let recovered = members.is_some();
        gate.rebuild([], [], earlier.kept(), members, world.now_us)
            .unwrap();
        assert_eq!(gate.members().is_some(), recovered);
        let mut world = world.clone();
        world.later(20);
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(first.decisions, [Decision::Accepted]);
        let (reads, _) = run(&mut gate, &mut world, first.admitted, 12);
        assert_eq!(reads.last(), Some(&read), "recovered {recovered}");
    }
    let later = owed(B, &[(3, 3)]);
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], [], Some(later), world.now_us).unwrap();
    world.later(20);
    let other = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(other.decisions, [Decision::Accepted]);
    assert_eq!(gate.members().map(|members| members.release), Some(2));
    let (reads, _) = run(&mut gate, &mut world, other.admitted, 12);
    assert_eq!(reads.last(), Some(&DONE));
    assert_eq!(
        gate.members(),
        None,
        "another release id ends the recovered members"
    );
}

#[test]
fn a_reopened_gate_holds_a_recovered_member_under_a_retired_owner_until_its_removal() {
    let (earlier, mut world, _) = held_by_shard_5();
    let handed = earlier.members();
    assert_eq!(handed, Some(membership(A, &[(1, 1, true), (5, 1, false)])));
    world.records.remove(&shard(1));
    world.retired.push(host(1));
    gone(&mut world, 5);
    world.entries.remove(&shard(5));
    let record = world.records.remove(&shard(5)).unwrap();
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], earlier.kept(), handed, world.now_us)
        .unwrap();
    world.later(20);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(read(&first), HELD);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    let command = Command::Removed {
        shard: record.shard,
        directory: world.directory,
    };
    world.later(20);
    let removed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(read(&removed), DONE);
    assert_eq!(gate.members(), None);
}

/// A reopened gate takes shard 5 as an owed member with no kept baseline of it, and no tick lists the shard. The
/// removal reads its proofs as it does for a shard with a baseline: a name of the shard's volume refuses it, also
/// once the entry has left the reports, a stale host refuses it, and the accepted removal takes the shard out of
/// the membership, so the color reads done.
#[test]
fn a_removal_of_a_recovered_member_with_no_baseline_reads_its_proofs_and_ends_the_membership() {
    for stale in [true, false] {
        let (earlier, mut world, _) = held_by_shard_5();
        let handed = earlier.members();
        world.records.remove(&shard(1));
        world.retired.push(host(1));
        world.entries.remove(&shard(5));
        world.unlisted.push(shard(5));
        let record = world.records.remove(&shard(5)).unwrap();
        let mut gate = Gate::new(bounds());
        gate.rebuild([], [], [], handed.clone(), world.now_us)
            .unwrap();
        world.later(20);
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(first.decisions, [Decision::Accepted]);
        assert_eq!(read(&first), HELD);
        assert_eq!(kept_shards(&gate), [] as [u32; 0]);
        let command = Command::Removed {
            shard: record.shard,
            directory: world.directory,
        };
        world.departed.push((host(4), standby_entry(&record)));
        world.later(20);
        let named = tick(&mut gate, &mut world, vec![command.clone()]);
        assert_eq!(named.decisions, [Decision::Refused(Reason::Inventory)]);
        world.departed.clear();
        world.later(20);
        let kept = tick(&mut gate, &mut world, vec![command.clone()]);
        assert_eq!(kept.decisions, [Decision::Refused(Reason::Inventory)]);
        assert_eq!(gate.members(), handed);
        let mut ended = standby_entry(&record);
        ended.volume_state = Some(VolumeState::Retired);
        world.departed.push((host(4), ended));
        world.hosts.get_mut(&host(3)).unwrap().fresh = !stale;
        world.later(20);
        let removed = tick(&mut gate, &mut world, vec![command]);
        if stale {
            assert_eq!(removed.decisions, [Decision::Refused(Reason::Stale)]);
            assert_eq!(gate.members(), handed);
            continue;
        }
        assert_eq!(removed.decisions, [Decision::Accepted]);
        assert_eq!(read(&removed), DONE);
        assert_eq!(gate.members(), None);
    }
}

#[test]
fn a_rebuild_refuses_more_owed_members_than_its_bound() {
    let listed =
        |count: usize| -> Vec<(u32, u64)> { (1..=count as u32).map(|at| (at, 1)).collect() };
    let mut gate = Gate::new(bounds());
    let refused = gate.rebuild([], [], [], Some(owed(A, &listed(MAX_KEPT + 1))), 0);
    assert_eq!(refused, Err(RebuildError::Length));
    assert!(!gate.rebuilt());
    let both = Members {
        colors: vec![
            (A, Vec::new()),
            (B, owed(B, &listed(MAX_KEPT + 1)).colors.remove(0).1),
        ],
        ..owed(A, &[])
    };
    assert_eq!(
        gate.rebuild([], [], [], Some(both), 0),
        Err(RebuildError::Length)
    );
    let twice = Members {
        colors: vec![(A, Vec::new()), (A, Vec::new())],
        ..owed(A, &[])
    };
    let refused = gate.rebuild([], [], [], Some(twice), 0);
    assert_eq!(refused, Err(RebuildError::Members(A)));
    let repeated = gate.rebuild([], [], [], Some(owed(B, &[(7, 3), (7, 4)])), 0);
    assert_eq!(repeated, Err(RebuildError::Members(B)));
    assert!(!gate.rebuilt());
    let fits = gate.rebuild([], [], [], Some(owed(A, &listed(MAX_KEPT))), 0);
    assert_eq!(fits, Ok(()));
    assert_eq!(gate.members(), Some(owed(A, &listed(MAX_KEPT))));
}
