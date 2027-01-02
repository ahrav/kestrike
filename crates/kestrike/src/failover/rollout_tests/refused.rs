//! A tick the gate refuses at the bound of its kept baselines keeps each reading against a move, a transfer and a
//! name, and answers each copy of a command as an ordinary tick does.

use super::baseline::rollback_of;
use super::complete::{
    APART, DONE, HELD, TAKEOVER, apart, crowd, crowded, kept_shards, read, removal, run,
};
use super::gate::naming;
use super::rules::{handoff, retried};
use super::*;
use crate::failover::report::Restart;
use crate::failover::standbys::MAX_SLOTS;
use crate::failover::zone_loop::directory::MAX_HOSTS;

/// [`crowd`] with each further shard in the reports of its owner and its standby.
fn crowd_reported(world: &mut World) -> Vec<Shard> {
    let extra = crowd(world);
    world.unreported.clear();
    world.unlisted.clear();
    extra
}

/// Each standing move's host, stamp and `current` flag.
fn stamps(gate: &Gate) -> Vec<(u64, Option<u64>, bool)> {
    (gate.host_moves())
        .map(|held| (held.host.get(), held.read_us, held.current))
        .collect()
}

/// Host 4 owns no shard and stands under a move the gate stamped. A refused tick reads a record that names host 4
/// owner, or a view without host 4: the move's evidence lapses, and the fitting tick behind it, which shows
/// neither, stamps nothing. A refused tick that reads nothing against the move leaves the stamp at its last
/// fitting tick and clears the move's `current` flag, which the fitting tick behind it sets with its own stamp.
#[test]
fn a_refused_tick_lapses_a_standing_move_s_evidence_and_stamps_none() {
    for against in [Some(false), Some(true), None] {
        let mut world = solo();
        world.records.remove(&shard(4));
        let extra = crowd_reported(&mut world);
        let mut gate = gate();
        let id = MoveId::new([4; 16]);
        let host = host(4);
        let recorded = tick(&mut gate, &mut world, vec![Command::HostMove { host, id }]);
        assert_eq!(recorded.decisions, [Decision::Accepted]);
        assert_eq!(stamps(&gate), [(4, Some(1_000), true)]);
        let owned = world.records[&shard(2)];
        match against {
            Some(false) => world.put(shard_record(2, 4, Some(2))),
            Some(true) => world.retired.push(host),
            None => {}
        }
        world.omitted.clone_from(&extra);
        world.later(1);
        let over = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&over), HELD, "{against:?}");
        let lapsed = against.map_or(Some(1_000), |_| None);
        assert_eq!(stamps(&gate), [(4, lapsed, false)], "{against:?}");
        world.put(owned);
        world.retired.clear();
        world.omitted.clear();
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        let fitting = against.map_or(Some(1_002), |_| None);
        assert_eq!(
            stamps(&gate),
            [(4, fitting, against.is_none())],
            "{against:?}"
        );
    }
}

/// The gate dispatched a handoff of shard 1 to host 3. A refused tick is the only tick on which the owner's fresh
/// report reads the exit resumed in place, or the transfer's write refused. On the fitting tick behind it the
/// owner's report is stale and the record names host 3 owner one attempt above the admission: the handoff
/// explains that change no more, and the gate halts on the takeover. With no such report on the refused tick the
/// handoff explains the change.
#[test]
fn a_refused_tick_keeps_a_reading_against_a_dispatched_handoff() {
    let refusal = ExitStatus::Restarting(Restart::TransferRefused);
    for status in [Some(resumed()), Some(refusal), None] {
        let mut world = World::new();
        let extra = crowd(&mut world);
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(1);
        world.omitted.clone_from(&extra);
        world.entry(1).exit = status.and_then(|status| exit(action.id, status));
        let over = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&over), HELD, "{status:?}");
        assert_eq!(gate.unreleased().count(), 1, "{status:?}");
        world.entry(1).exit = None;
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.omitted.clear();
        world.later(1);
        let listed = tick(&mut gate, &mut world, Vec::new());
        let halted = read(&listed) == TAKEOVER;
        assert_eq!(halted, status.is_some(), "{status:?}: {listed:?}");
        assert_eq!(listed.admitted.len(), 0, "{status:?}");
        assert_eq!(gate.unreleased().count(), 1, "{status:?}");
    }
}

/// An `Abandon` the gate applied reads `Accepted` again on a refused tick, by the action's own id and by the id of
/// the parent its retry replaced. An `Abandon` of an action that still stands unverified is refused there and
/// leaves the action unreleased.
#[test]
fn a_refused_tick_answers_a_copy_of_an_applied_abandon_and_applies_none() {
    let (mut world, action, retry) = retried();
    let extra = crowd(&mut world);
    let mut gate = Gate::new(bounds());
    gate.rebuild([action, retry], [], None, world.now_us)
        .unwrap();
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    let unreleased =
        |gate: &Gate| -> Vec<ExitOperation> { gate.unreleased().map(|held| held.id).collect() };
    let parent = Command::Abandon { id: action.id };
    let refused = Decision::Refused(Reason::Inventory);
    world.omitted.clone_from(&extra);
    world.later(1);
    let live = tick(&mut gate, &mut world, vec![parent.clone()]);
    assert_eq!(live.decisions, [refused]);
    assert_eq!(unreleased(&gate), [retry.id]);
    world.omitted.clear();
    world.later(1);
    let applied = tick(&mut gate, &mut world, vec![parent.clone()]);
    assert_eq!(applied.decisions, [Decision::Accepted]);
    assert_eq!(unreleased(&gate), []);
    world.omitted.clone_from(&extra);
    world.later(1);
    let own = Command::Abandon { id: retry.id };
    let unknown = Command::Abandon {
        id: operation(0x70),
    };
    let copies = tick(&mut gate, &mut world, vec![parent, own, unknown]);
    let accepted = Decision::Accepted;
    assert_eq!(copies.decisions, [accepted, accepted, refused]);
    assert_eq!(copies.admitted, []);
}

/// Color B is installed behind color A. On a refused tick a `Start` of color A under a current authorization
/// reads `Accepted`, as it does on any tick, since it installs nothing. The same `Start` under an expired
/// authorization and a `Start` of another release id are refused.
#[test]
fn a_refused_tick_answers_a_start_of_an_earlier_color_as_any_tick_does() {
    let mut world = World::new();
    let extra = crowd_reported(&mut world);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let (earlier, _) = run(&mut gate, &mut world, first.admitted, 12);
    assert_eq!(earlier.last(), Some(&DONE));
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    let earlier = start(A, release(1, NEW));
    let expired = Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: 0,
        },
        release: release(1, NEW),
    };
    world.later(20);
    let commands = vec![earlier.clone(), expired.clone()];
    let fitting = tick(&mut gate, &mut world, commands);
    let authorization = Decision::Refused(Reason::Authorization);
    assert_eq!(fitting.decisions, [Decision::Accepted, authorization]);
    world.omitted.clone_from(&extra);
    world.later(20);
    let other = start(B, release(2, NEW));
    let commands = vec![anew(earlier), anew(expired), anew(other)];
    let over = tick(&mut gate, &mut world, commands);
    let refused = Decision::Refused(Reason::Inventory);
    assert_eq!(over.decisions, [Decision::Accepted, refused, refused]);
    assert_eq!(read(&over), HELD);
}

/// `Gate::deliverable` reads the view it is given. A view that omits more baselines than the gate keeps, which no
/// tick read, delivers nothing, and so does a view whose reports name one volume more than the gate keeps, each
/// detached from both hosts by the listing. The view at each bound delivers.
#[test]
fn a_delivery_reads_both_bounds_on_the_view_it_is_given() {
    let (mut crowded, mut world, extra) = crowded();
    let id = crowded.unreleased().next().unwrap().id;
    run(&mut crowded, &mut world, Vec::new(), 1);
    assert_eq!(crowded.deliverable(id, &world.observation()), Ok(()));
    let refused = Err(Reason::Inventory);
    world.omitted.extend(&extra[..MAX_SLOTS]);
    assert_eq!(crowded.deliverable(id, &world.observation()), Ok(()));
    world.omitted.push(extra[MAX_SLOTS]);
    assert_eq!(crowded.deliverable(id, &world.observation()), refused);
    for (names, expected) in [(MAX_HOSTS, Ok(())), (MAX_HOSTS + 1, refused)] {
        let mut world = naming(names);
        let named = std::mem::take(&mut world.departed);
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let id = first.admitted[0].id;
        assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
        world.departed = named;
        let read = gate.deliverable(id, &world.observation());
        assert_eq!(read, expected, "{names} names");
    }
}

/// Shard 2, on a volume of its own that the listing shows attached to its standby, host 4, is omitted, and the
/// gate keeps the volume's name once every entry of it leaves the reports. The view then lists the shard on one
/// tick and omits it again. Where the gate refused that tick at its bound, or the tick held no record of the
/// shard, the name stands: the removal and a handoff onto host 4 read `inventory`. Where the tick judged the
/// listed shard, the name ended there.
#[test]
pub(super) fn a_listing_the_gate_does_not_judge_keeps_the_name_of_the_shard_s_volume() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Listing {
        Refused,
        Unread,
        Judged,
        RefusedRetired,
        UnreadRetired,
    }
    use Listing::{Judged, Refused, RefusedRetired, Unread, UnreadRetired};
    for listing in [Refused, Unread, Judged, RefusedRetired, UnreadRetired] {
        let mut world = World::new();
        apart(&mut world, 2);
        let extra = crowd(&mut world);
        let mut gate = gate();
        tick(&mut gate, &mut world, Vec::new());
        world.omitted.push(shard(2));
        run(&mut gate, &mut world, Vec::new(), 1);
        world.unreported.push(shard(2));
        world.unlisted.push(shard(2));
        run(&mut gate, &mut world, Vec::new(), 1);
        world.omitted.clear();
        match listing {
            Refused | RefusedRetired => world.omitted.clone_from(&extra),
            Unread | UnreadRetired => {
                world.unread.push(shard(2));
                world.inputs.store = false;
            }
            Judged => {}
        }
        if matches!(listing, RefusedRetired | UnreadRetired) {
            let retired = VolumeEntry {
                volume_state: Some(crate::failover::records::VolumeState::Retired),
                role: None,
                ..standby_entry(&world.records[&shard(2)])
            };
            world.departed.push((host(4), retired));
        }
        run(&mut gate, &mut world, Vec::new(), 1);
        world.departed.clear();
        world.unread.clear();
        world.inputs.store = true;
        world.omitted = vec![shard(2)];
        world.later(20);
        let rows = world.rows();
        let attached = rows.iter().find(|row| row.volume == volume(APART));
        assert_eq!(attached.map(|row| row.attachments.len()), Some(2));
        let commands = vec![removal(&world, 2), handoff(&world, 5, 9)];
        let decided = tick(&mut gate, &mut world, commands);
        let named = matches!(listing, Refused | Unread);
        let refused = Decision::Refused(Reason::Inventory);
        let removal = if named { refused } else { Decision::Accepted };
        assert_eq!(decided.decisions[0], removal, "{listing:?}");
        assert_eq!(decided.decisions[1] == refused, named, "{listing:?}");
        assert_eq!(decided.admitted.len(), usize::from(!named), "{listing:?}");
        assert_eq!(kept_shards(&gate) == [2], named, "{listing:?}");
    }
}

/// The store client's alarm stands on a refused tick alone. The gate latches that halt on the tick, and reads
/// halted on the fitting tick behind it until a `Resume`. A refused tick with no alarm latches nothing. An action
/// past its progress bound on a refused tick latches nothing either: the refused tick verified nothing, and the
/// first tick that grades reads the action again. With the alarm on that same refused tick the gate latches the
/// alarm, which stands behind the action's halt in a tick's order.
#[test]
fn a_refused_tick_latches_the_halt_its_view_shows() {
    for alarmed in [true, false] {
        let (mut gate, mut world, extra) = crowded();
        world.omitted.clone_from(&extra);
        world.inputs.store_alarm = alarmed;
        let (over, _) = run(&mut gate, &mut world, Vec::new(), 1);
        let halted = (State::Halted, Some(Reason::StoreRegression));
        assert_eq!(over == [halted], alarmed, "{over:?}");
        assert_eq!(over == [HELD], !alarmed, "{over:?}");
        world.inputs.store_alarm = false;
        world.omitted.clear();
        let (fitting, _) = run(&mut gate, &mut world, Vec::new(), 1);
        assert_eq!(fitting == [halted], alarmed, "{fitting:?}");
        assert_eq!(gate.halt().is_some(), alarmed);
    }
    for alarmed in [false, true] {
        let (mut gate, mut world, extra) = crowded();
        let canary = gate.unreleased().next().copied().unwrap();
        world.omitted.clone_from(&extra);
        world.inputs.store_alarm = alarmed;
        world.later(20_000);
        let late = tick(&mut gate, &mut world, Vec::new());
        let alarm = alarmed.then_some(Reason::StoreRegression);
        assert_eq!(
            gate.halt(),
            alarm,
            "an alarm behind an action past its bound"
        );
        assert_eq!(read(&late) == HELD, !alarmed, "{late:?}");
        world.inputs.store_alarm = false;
        world.omitted.clear();
        world.later(20);
        world.complete(&canary);
        let graded = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), alarm, "{graded:?}");
        let admitted = if alarmed { vec![] } else { vec![(1, 5)] };
        assert_eq!(admitted_pairs(&graded), admitted, "the canary verified");
    }
}

/// On a refused tick a copy of a standing `HostMove` and a copy of an ended move's `HostMoved` read `Accepted`,
/// and a `HostMoved` of a standing move is refused and leaves the move.
#[test]
fn a_refused_tick_answers_a_copy_of_a_move_s_commands_and_ends_no_move() {
    let mut world = solo();
    world.records.remove(&shard(4));
    let extra = crowd_reported(&mut world);
    let mut gate = gate();
    let (host, id) = (host(4), MoveId::new([4; 16]));
    let moving = Command::HostMove { host, id };
    let moved = Command::HostMoved { host, id };
    let recorded = tick(&mut gate, &mut world, vec![moving.clone()]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    world.omitted.clone_from(&extra);
    world.later(1);
    let over = tick(&mut gate, &mut world, vec![moving.clone(), moved.clone()]);
    let refused = Decision::Refused(Reason::Inventory);
    assert_eq!(over.decisions, [Decision::Accepted, refused]);
    assert_eq!(gate.host_moves().count(), 1);
    world.omitted.clear();
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![moved.clone()]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(gate.host_moves().count(), 0);
    world.omitted.clone_from(&extra);
    world.later(1);
    let copies = tick(&mut gate, &mut world, vec![moved, moving]);
    assert_eq!(copies.decisions, [Decision::Accepted, refused]);
    assert_eq!(gate.host_moves().count(), 0);
}

/// Color A's wave of release 1 over the crowded zone, with shard 5 on a volume of its own, run until the gate
/// admits the restart `last`: the gate, the world, that restart and the crowd's shards. The wave admits host 1's
/// restart of shard 5 behind the canary, and host 2's restart of shard 2 behind that.
pub(super) fn color_a_admitting(last: (u64, u32)) -> (Gate, World, Vec<Action>, Vec<Shard>) {
    let mut world = World::new();
    apart(&mut world, 5);
    let extra = crowd(&mut world);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let mut pending = first.admitted;
    let mut order = Vec::new();
    for _ in 0..8 {
        if order.last() == Some(&last) {
            break;
        }
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, Vec::new());
        order.extend(admitted_pairs(&outcome));
        pending.extend(outcome.admitted);
    }
    let expected = [(1, 5), (2, 2)];
    let reached = expected.iter().position(|pair| *pair == last);
    assert_eq!(Some(&order[..]), reached.map(|at| &expected[..=at]));
    (gate, world, pending, extra)
}

/// Writes shard `at`'s record one attempt on under `owner`, with `owner`'s entry at that tenure behind a completed
/// takeover. A standby that takes the shard leaves it with none, and the survey reads another host reserved for it.
pub(super) fn taken_by(world: &mut World, at: u32, owner: u64) {
    let before = world.records[&shard(at)];
    let owner = host(owner);
    let taken = ShardRecord {
        owner,
        attempts: before.attempts + 1,
        standby: before.standby.filter(|&standby| standby != owner),
        ..before
    };
    assert_eq!(ShardRecord::decode(&taken.encode()), Ok(taken));
    world.put(taken);
    world.entry(at).recovery = completed_by(Some(RecoveryKind::Takeover));
    if taken.standby.is_none() {
        let next = world.bystander(before.owner, owner);
        world
            .states
            .insert(shard(at), (enrolling(next.get()), None));
    }
}

/// The host recorded for shard `at` in the first color of the gate's record of members.
pub(super) fn owing(gate: &Gate, at: u32) -> Option<(Host, bool)> {
    let handed = gate.members()?;
    let mut members = handed.colors.first()?.1.iter();
    let member = members.find(|member| member.shard == shard(at))?;
    Some((member.owner, member.complete))
}

/// Shard 5 is a member of color A's wave and holds its restart on host 1 when host 2, of the same color, takes it
/// over. The gate halts on the takeover. The `Resume` tick omits shard 5, so the refused tick is the gate's only
/// view of shard 5 on host 2.
#[test]
fn a_refused_tick_follows_a_member_to_the_host_of_its_color_that_took_it_over() {
    let (mut gate, mut world, pending, extra) = color_a_admitting((2, 2));
    assert_eq!(owing(&gate, 5), Some((host(1), true)));
    taken_by(&mut world, 5, 2);
    world.omitted.clone_from(&extra);
    let (over, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(over, [TAKEOVER]);
    world.omitted = vec![shard(5)];
    world.later(20);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(gate.halt(), None);
    let (reads, admitted) = run(&mut gate, &mut world, pending, 4);
    assert_eq!(admitted, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    assert_eq!(owing(&gate, 5), Some((host(2), false)));
}

/// Host 1's report shows the restart that its shard's tenure ran, and no takeover.
pub(super) fn shows_a_restart(world: &mut World) {
    let entry = world.entry(1);
    entry.recovery = completed_by(Some(RecoveryKind::Restart));
    assert_eq!(entry.encode().err(), None);
}

/// The canary's restart completes, and its host's report shows a takeover recovery at the new tenure on one tick
/// alone. The record names the same owner before and behind, so no later tick reads the takeover. The gate halts
/// on that tick, whether it refuses the tick at its bound or not, and admits nothing behind it.
#[test]
fn a_refused_tick_latches_a_takeover_that_a_restart_s_report_alone_shows() {
    for refused in [true, false] {
        let (mut gate, mut world, extra) = crowded();
        let canary = gate.unreleased().next().copied().unwrap();
        world.later(20);
        world.complete(&canary);
        world.entry(1).recovery.kind = Some(RecoveryKind::Takeover);
        if refused {
            world.omitted.clone_from(&extra);
        }
        let shown = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&shown), TAKEOVER, "refused {refused}");
        shows_a_restart(&mut world);
        world.omitted.clear();
        let (reads, order) = run(&mut gate, &mut world, Vec::new(), 3);
        assert_eq!(reads, [TAKEOVER; 3], "refused {refused}");
        assert_eq!(order, [], "refused {refused}");
        assert_eq!(gate.halt(), Some(Reason::Takeover));
    }
}

/// The one tick that shows a takeover by the canary's own host is a tick under a halt of another reason that the
/// gate refuses at its bound. Tick by tick: the `Start` admits host 1's restart of shard 1; the store client's
/// alarm latches `StoreRegression` and clears; the restart completes, host 1's report reads a takeover recovery
/// at the new tenure, and the view omits one baseline more than the bound; the view lists every shard and the
/// report reads no takeover; a `Resume`; a second `Resume`. The record names host 1 before and behind, so no
/// fitting tick reads the takeover. The first `Resume` reads `Takeover` and admits nothing, and the second ends
/// that halt. A gate that reads no grade on a refused tick under a halt admits the next restart behind the first
/// `Resume`.
#[test]
fn a_refused_tick_under_another_halt_notes_a_takeover_that_a_restart_s_report_alone_shows() {
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let rows = [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, false, true),
    ];
    for (ended, later, in_place) in rows {
        let row = format!("ended {ended}, later {later}, resumed in place {in_place}");
        let (mut gate, mut world, extra) = crowded();
        let canary = gate.unreleased().next().copied().unwrap();
        if in_place {
            world.later(1);
            world.entry(1).exit = exit(canary.id, resumed());
            let held = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(read(&held), (State::Held, Some(Reason::Resumed)), "{row}");
        }
        world.later(1);
        world.inputs.store_alarm = true;
        let alarmed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&alarmed), standing, "{row}");
        world.inputs.store_alarm = false;
        if ended {
            let mut reopened = Gate::succeeding(bounds(), &gate);
            assert_eq!(
                reopened.rebuild([], [], None, world.now_us),
                Ok(()),
                "{row}"
            );
            assert_eq!(
                (reopened.unreleased().count(), reopened.halt()),
                (0, Some(Reason::StoreRegression)),
                "{row}: the rebuild ends the restart and keeps the store halt"
            );
            gate = reopened;
        }
        world.later(20);
        world.complete(&canary);
        world.entry(1).recovery.kind = Some(RecoveryKind::Takeover);
        world.omitted.clone_from(&extra);
        let over = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&over), over.decisions),
            (standing, vec![Decision::Refused(Reason::Inventory)]),
            "{row}: the gate refuses the tick at its bound, so it refuses the resume and keeps the store halt"
        );
        shows_a_restart(&mut world);
        world.omitted.clear();
        if later {
            world.later(1);
            let fitting = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                read(&fitting),
                standing,
                "{row}: a fitting tick with no command keeps the store halt"
            );
        }
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (
                read(&resumed),
                &resumed.decisions[..],
                admitted_pairs(&resumed),
                gate.halt()
            ),
            (
                TAKEOVER,
                &[Decision::Accepted][..],
                vec![],
                Some(Reason::Takeover)
            ),
            "{row}: the resume that ends the store halt reads the takeover that the refused tick's report showed"
        );
        world.later(1);
        let again = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (again.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "{row}: one further resume ends that halt"
        );
    }
}

#[test]
fn a_takeover_that_a_fitting_tick_latched_halts_once_behind_a_rebuild_and_a_refused_tick() {
    halts_once_behind_a_rebuild_and_a_refused_tick(false);
}

#[test]
fn a_takeover_that_a_refused_tick_latched_halts_once_behind_a_rebuild_and_a_refused_tick() {
    halts_once_behind_a_rebuild_and_a_refused_tick(true);
}

fn halts_once_behind_a_rebuild_and_a_refused_tick(first_refused: bool) {
    let (mut gate, mut world, extra) = crowded();
    let canary = gate.unreleased().next().copied().unwrap();
    world.later(20);
    world.complete(&canary);
    world.entry(1).recovery.kind = Some(RecoveryKind::Takeover);
    if first_refused {
        world.omitted.clone_from(&extra);
    }
    let shown = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&shown),
        TAKEOVER,
        "the first tick, refused at the bound {first_refused}, latches the takeover"
    );
    let mut reopened = Gate::succeeding(bounds(), &gate);
    assert_eq!(reopened.rebuild([], [], None, world.now_us), Ok(()));
    assert_eq!(
        (reopened.unreleased().count(), reopened.halt()),
        (0, Some(Reason::Takeover)),
        "the rebuild ends the restart and keeps the halt"
    );
    gate = reopened;
    world.later(1);
    world.omitted.clone_from(&extra);
    let over = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&over), TAKEOVER, "a tick refused at the bound");
    shows_a_restart(&mut world);
    world.omitted.clear();
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "one resume ends the halt of the one takeover"
    );
    let (reads, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert!(!reads.contains(&TAKEOVER), "{reads:?}");
}

#[test]
fn a_refused_tick_answers_a_copy_of_the_carried_rollback_as_any_tick_does() {
    let rollback = |until_us: u64| Command::Rollback {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us,
        },
        release: release(1, NEW),
    };
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let mut world = solo();
    let extra = crowd_reported(&mut world);
    let mut gate = gate();
    let carried = rollback(u64::MAX - 1);
    let first = tick(&mut gate, &mut world, vec![carried.clone()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    let mut reopened = Gate::succeeding(bounds(), &gate);
    reopened.rebuild([], [], None, 0).unwrap();
    world.later(1);
    let fitting = tick(&mut reopened, &mut world, vec![carried.clone()]);
    assert_eq!(
        (read(&fitting), fitting.decisions),
        (standing, vec![Decision::Accepted])
    );
    world.omitted.clone_from(&extra);
    world.later(1);
    let renewed = rollback(u64::MAX);
    let commands = vec![carried.clone(), renewed.clone(), carried];
    let over = tick(&mut reopened, &mut world, commands);
    let refused = Decision::Refused(Reason::Inventory);
    let overtaken = Decision::Refused(Reason::Overtaken);
    assert_eq!(
        (read(&over), over.decisions),
        (standing, vec![Decision::Accepted, refused, overtaken]),
        "the refused tick answers the carried copy, installs no renewed rollback and reads the carried one below it"
    );
    assert_eq!(reopened.halt(), Some(Reason::StoreRegression));
    world.omitted.clear();
    world.later(1);
    let fitting = tick(&mut reopened, &mut world, vec![renewed.clone()]);
    assert_eq!(
        (read(&fitting), fitting.decisions),
        (standing, vec![refused]),
        "a fitting tick answers the copy of the command that the refused tick decided as that tick did"
    );
    world.later(1);
    let again = tick(&mut reopened, &mut world, vec![anew(renewed)]);
    assert_eq!(again.decisions, [Decision::Accepted]);
    assert_eq!(reopened.halt(), None);
}

#[test]
fn a_refused_tick_ahead_of_the_first_rebuild_decides_no_order() {
    let mut world = solo();
    world.inputs.operator = true;
    let extra = crowd_reported(&mut world);
    let mut earlier = gate();
    let held = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    let mut gate = Gate::new(bounds());
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.clone_from(&extra);
    world.later(1);
    let sent = rollback_of(release(2, NEW));
    let over = tick(&mut gate, &mut world, vec![sent.clone()]);
    let refused = (State::Held, Some(Reason::Rebuilding));
    assert_eq!(
        (read(&over), over.decisions),
        (refused, vec![Decision::Refused(Reason::Rebuilding)])
    );
    world.omitted.clear();
    let log = earlier.unreleased().copied();
    gate.rebuild(log, [], earlier.handover(), world.now_us)
        .unwrap();
    world.later(1);
    let fitting = tick(&mut gate, &mut world, vec![sent]);
    assert_eq!(fitting.decisions, [Decision::Accepted]);
    assert_eq!(gate.installed().map(|(release, _)| release.id), Some(2));
}

#[test]
fn a_refused_tick_keeps_a_restart_s_resume_on_a_view_without_the_shard_s_record() {
    for unread in [false, true] {
        let (mut gate, mut world, mut extra) = crowded();
        let canary = gate.unreleased().next().copied().unwrap();
        world.later(1);
        world.entry(1).exit = exit(canary.id, resumed());
        match unread {
            true => world.unread.push(shard(1)),
            false => extra.push(shard(1)),
        }
        world.omitted.clone_from(&extra);
        let over = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&over), HELD, "unread {unread}");
        world.entry(1).exit = None;
        world.omitted.clear();
        world.unread.clear();
        world.later(20_000);
        let fitting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "unread {unread}: {fitting:?}");
        let retries: Vec<u8> = fitting.admitted.iter().map(|action| action.retry).collect();
        assert_eq!(retries, [1], "unread {unread}: the resumed restart's retry");
    }
}

/// The record of shard 3 names host 4 its owner, and host 4's entry states a completed takeover, or no recovery and
/// so no kind. The gate reads the change from the two owners, so the tick halts beside either entry.
#[test]
fn a_refused_tick_halts_on_an_owner_change_that_its_view_alone_shows() {
    for (back, stated) in [(true, true), (true, false), (false, true), (false, false)] {
        let row = format!("back {back}, a kind {stated}");
        let change = |world: &mut World, owner| {
            taken_by(world, 3, owner);
            if !stated {
                world.entry(3).recovery = Recovery::UNAVAILABLE;
                assert_eq!(world.entry(3).encode().err(), None);
            }
        };
        let (mut gate, mut world, extra) = crowded();
        change(&mut world, 4);
        world.omitted.clone_from(&extra);
        world.later(1);
        let over = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&over), TAKEOVER, "{row}");
        world.omitted.clear();
        match back {
            true => change(&mut world, 3),
            false => world.omitted.push(shard(3)),
        }
        world.later(1);
        let fitting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&fitting), TAKEOVER, "{row}");
        world.omitted.clear();
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(resumed.decisions, [Decision::Accepted]);
        assert_eq!(gate.halt(), None, "{row}: one halt for one change");
    }
}

#[test]
fn an_owner_change_that_a_refused_tick_reads_beside_another_halt_halts_as_a_takeover_behind_the_resume()
 {
    let held = (State::Halted, Some(Reason::ReplacementHeld));
    let alarmed = (State::Halted, Some(Reason::StoreRegression));
    let rows = [
        (
            "the tick latches a held replacement ahead of the change",
            held,
        ),
        ("under a latched halt", alarmed),
    ];
    let mut wrong = Vec::new();
    for (name, halt) in rows {
        for (back, refused) in [(false, true), (false, false), (true, true), (true, false)] {
            let row = format!("{name}, back {back}, refused {refused}");
            let (mut gate, mut world, extra) = crowded();
            world.later(1);
            if halt == alarmed {
                world.inputs.store_alarm = true;
                let halted = tick(&mut gate, &mut world, Vec::new());
                assert_eq!(read(&halted), alarmed, "{row}");
                world.inputs.store_alarm = false;
                world.later(1);
            } else {
                world.states.get_mut(&shard(2)).unwrap().0 = ShardState::ReplacementHeld;
            }
            taken_by(&mut world, 3, 4);
            let (commands, decisions) = match refused {
                true => {
                    world.omitted.clone_from(&extra);
                    let refusal = Decision::Refused(Reason::Inventory);
                    (vec![resumption()], vec![refusal])
                }
                false => (Vec::new(), Vec::new()),
            };
            let shown = tick(&mut gate, &mut world, commands);
            assert_eq!((read(&shown), shown.decisions), (halt, decisions), "{row}");
            let recorded = gate.kept().find(|kept| kept.shard == shard(3));
            let owner = if refused { 3 } else { 4 };
            if recorded.map(|kept| kept.owner) != Some(host(owner)) {
                wrong.push(format!("{row}: the gate records {recorded:?}"));
            }
            world.omitted.clear();
            world.states.get_mut(&shard(2)).unwrap().0 = ShardState::Protected;
            if back {
                taken_by(&mut world, 3, 3);
            }
            world.later(1);
            let resumed = tick(&mut gate, &mut world, vec![resumption()]);
            let first = (read(&resumed), resumed.decisions, resumed.admitted.len());
            world.later(1);
            let again = tick(&mut gate, &mut world, vec![resumption()]);
            let ends = (first, again.decisions, gate.halt());
            let accepted = vec![Decision::Accepted];
            if ends != ((TAKEOVER, accepted.clone(), 0), accepted, None) {
                wrong.push(format!("{row}: {ends:?}"));
            }
        }
    }
    assert_eq!(wrong, [] as [String; 0]);
}

#[test]
fn a_refused_tick_latches_an_owner_change_ahead_of_the_store_alarm_as_a_fitting_tick_does() {
    for refused in [true, false] {
        let (mut gate, mut world, extra) = crowded();
        taken_by(&mut world, 3, 4);
        world.inputs.store_alarm = true;
        if refused {
            world.omitted.clone_from(&extra);
        }
        world.later(1);
        let shown = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&shown), TAKEOVER, "refused {refused}");
    }
}

#[test]
fn a_refused_tick_advances_the_baseline_of_a_record_under_the_same_owner() {
    let held = (State::Halted, Some(Reason::ReplacementHeld));
    let alarmed = (State::Halted, Some(Reason::StoreRegression));
    let rows = [
        ("compared", 1, 3, 4, None),
        ("under a latched halt", 1, 3, 4, Some(alarmed)),
        ("behind the scan's stop", 2, 4, 3, Some(held)),
    ];
    let mut wrong = Vec::new();
    for (name, at, target, beside, halt) in rows {
        for (restarted, refused) in [(true, true), (true, false), (false, true), (false, false)] {
            let row = format!("{name}, restarted {restarted}, refused {refused}");
            let mut world = World::new();
            let extra = crowd(&mut world);
            let mut gate = gate();
            let command = handoff(&world, at, 7);
            tick(&mut gate, &mut world, vec![command]);
            let admitted = [at, beside].map(|n| world.records[&shard(n)].attempts);
            world.later(1);
            world.inputs.store_alarm = halt == Some(alarmed);
            world.omitted.push(shard(beside));
            tick(&mut gate, &mut world, Vec::new());
            let standing = halt.filter(|_| halt == Some(alarmed));
            assert_eq!(
                gate.halt(),
                standing.and_then(|(_, reason)| reason),
                "{row}"
            );
            world.inputs.store_alarm = false;
            world.omitted.clear();
            world.later(1);
            if halt == Some(held) {
                world.states.get_mut(&shard(1)).unwrap().0 = ShardState::ReplacementHeld;
            }
            if refused {
                world.omitted.clone_from(&extra);
            }
            world.records.get_mut(&shard(beside)).unwrap().attempts += 1;
            if restarted {
                world.records.get_mut(&shard(at)).unwrap().attempts += 1;
            }
            let over = tick(&mut gate, &mut world, Vec::new());
            let unhalted = if refused {
                HELD
            } else {
                (State::Verifying, None)
            };
            assert_eq!(read(&over), halt.unwrap_or(unhalted), "{row}");
            let recorded = [at, beside].map(|n| {
                let kept = gate.kept().find(|kept| kept.shard == shard(n)).unwrap();
                (kept.attempts, kept.marked)
            });
            let expected = [
                (admitted[0] + u32::from(restarted), false),
                (admitted[1] + 1, halt.is_some()),
            ];
            if recorded != expected {
                wrong.push(format!("{row}: the gate records {recorded:?}"));
            }
            world.omitted.clear();
            world.states.get_mut(&shard(1)).unwrap().0 = ShardState::Protected;
            world.hosts.get_mut(&host(target)).unwrap().fresh = false;
            let record = world.records.get_mut(&shard(at)).unwrap();
            record.owner = host(target);
            record.attempts += 1;
            record.standby = None;
            world.later(1);
            let commands = halt.map(|_| resumption()).into_iter().collect();
            let listed = tick(&mut gate, &mut world, commands);
            let halted = read(&listed) == TAKEOVER;
            if halted != restarted || gate.unreleased().count() != 1 {
                wrong.push(format!("{row}: {:?}", read(&listed)));
            }
        }
    }
    assert_eq!(wrong, [] as [String; 0]);
}

#[test]
fn a_refused_tick_that_reads_a_displacement_halts_takeover_on_that_tick_and_once() {
    let mut world = World::new();
    for hosted in world.hosts.values_mut() {
        hosted.schema = 10;
    }
    let extra = crowd(&mut world);
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    world.omitted.clone_from(&extra);
    world.entry(1).exit = exit(action.id, ExitStatus::Overtaken);
    let over = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&over), TAKEOVER);
    assert_eq!(gate.unreleased().count(), 1);
    world.omitted.clear();
    world.later(1);
    let fitting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&fitting), TAKEOVER);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    for _ in 0..3 {
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!((gate.halt(), gate.unreleased().count()), (None, 1));
    }
}
