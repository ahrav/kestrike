use super::super::gate::retry_identity;
use super::*;
use crate::failover::standbys::MAX_SLOTS;

const THIRD: [u8; 32] = [0x33; 32];
const STEP_US: u64 = 20;
const HOUR_US: u64 = 3_600_000_000;
const LIFE_US: u64 = 2 * HOUR_US;
const SEQUENCES_AHEAD: u64 = 1_000;

struct Shown {
    decisions: Vec<Decision>,
    pairs: Vec<(usize, State, Option<Reason>)>,
    actions: Vec<Action>,
}

impl Shown {
    fn restarts(&self) -> Vec<(u64, u32)> {
        (self.actions.iter())
            .map(|action| (action.host.get(), action.shard.0.get()))
            .collect()
    }

    fn last(&self) -> (State, Option<Reason>) {
        let &(_, state, reason) = self.pairs.last().unwrap();
        (state, reason)
    }
}

fn run(
    gate: &mut Gate,
    world: &mut World,
    commands: Vec<Command>,
    ticks: usize,
    land: fn(&mut World, &Action),
) -> Shown {
    let mut shown = Shown {
        decisions: Vec::new(),
        pairs: Vec::new(),
        actions: Vec::new(),
    };
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = commands;
    for at in 1..=ticks {
        world.later(STEP_US);
        for action in pending.drain(..) {
            land(world, &action);
        }
        let outcome = tick(gate, world, std::mem::take(&mut commands));
        shown.decisions.extend(outcome.decisions.iter().copied());
        let pair = (outcome.state, outcome.reason);
        if (shown.pairs.last()).is_none_or(|&(_, state, reason)| (state, reason) != pair) {
            shown.pairs.push((at, outcome.state, outcome.reason));
        }
        pending.extend(outcome.admitted.iter().copied());
        shown.actions.extend(outcome.admitted);
    }
    shown
}

fn set_with(family: Family, versions: Versions) -> FormatSet {
    let current = FormatSet::current();
    let mut rows = Family::ALL.map(|each| current.versions(each));
    rows[family.position()] = versions;
    FormatSet::new(rows).unwrap()
}

fn listed(id: u64, target: [u8; 32], formats: Vec<([u8; 32], FormatSet)>) -> Release {
    Release {
        formats,
        ..release(id, target)
    }
}

fn ordered(id: u64, colors: Vec<Color>) -> Release {
    Release {
        colors,
        ..release(id, NEW)
    }
}

fn under(release: Release, authorization: Authorization) -> Command {
    Command::Start {
        release,
        authorization,
    }
}

fn granted(color: Color, target: [u8; 32], until_us: u64) -> Authorization {
    Authorization {
        wave: Wave { zone: ZONE, color },
        target,
        until_us,
    }
}

fn second_host_onto_third(world: &mut World, action: &Action) {
    world.complete(action);
    if action.host == host(2) {
        let hosted = world.hosts.get_mut(&action.host).unwrap();
        hosted.digest = Some(THIRD);
        hosted.sequence = 1;
        let (boot, sequence) = action.seen.unwrap();
        assert_ne!([hosted.boot; 16], boot);
        assert!(hosted.sequence + SEQUENCES_AHEAD < sequence);
    }
}

fn halted_on_the_third_restart(first: Vec<([u8; 32], FormatSet)>, reason: Reason) -> (Gate, World) {
    let mut world = World::new();
    let fifth = Hosted {
        placement: placed(5, A),
        ..world.hosts[&host(1)].clone()
    };
    world.hosts.insert(host(5), fifth);
    world.put(sixth(5, 3));
    world.hosts.get_mut(&host(2)).unwrap().sequence = 2 * SEQUENCES_AHEAD;
    let mut gate = super::rules::gate_with(2, 1);
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, listed(1, NEW, first))],
        4,
        second_host_onto_third,
    );
    assert_eq!(shown.restarts(), [(1, 1), (1, 5), (2, 2)]);
    assert_eq!(shown.last(), (State::Halted, Some(reason)));
    (gate, world)
}

fn resume_on_a_stale_report(first: Vec<([u8; 32], FormatSet)>, reason: Reason) {
    let current = FormatSet::current();
    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let (gate, mut world) = halted_on_the_third_restart(first, reason);
    world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let rows = [
        (
            "a resume alone",
            vec![Command::Resume],
            vec![Decision::Accepted],
        ),
        (
            "a resume beside a start of another id, refused for the unreleased restart",
            vec![Command::Resume, start(A, listed(2, NEW, whole))],
            vec![Decision::Accepted, Decision::Refused(Reason::Busy)],
        ),
    ];
    for (row, commands, decisions) in rows {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let resumed = run(&mut gate, &mut world, commands, 3, World::complete);
        assert_eq!(resumed.decisions, decisions, "{row}");
        assert_eq!(
            resumed.pairs,
            [(1, State::Held, Some(Reason::Stale))],
            "{row}"
        );
        assert_eq!(
            resumed.restarts(),
            [],
            "{row}: no host restarts beside the build the release refuses"
        );
        world.hosts.get_mut(&host(2)).unwrap().fresh = true;
        let fresh = run(&mut gate, &mut world, vec![], 1, World::complete);
        assert_eq!(fresh.last(), (State::Halted, Some(reason)), "{row}");
        assert_eq!(fresh.restarts(), [], "{row}");
    }
}

#[test]
fn a_resume_while_the_offending_report_of_a_restarted_host_is_stale_holds_stale_behind_a_digest_halt()
 {
    let current = FormatSet::current();
    resume_on_a_stale_report(vec![(OLD, current), (NEW, current)], Reason::Digest);
}

#[test]
fn a_resume_while_the_offending_report_of_a_restarted_host_is_stale_holds_stale_behind_an_incompatible_halt()
 {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame).writes.1;
    let apart = set_with(Family::Frame, Versions::one(frame + 1));
    let first = vec![(OLD, current), (NEW, current), (THIRD, apart)];
    resume_on_a_stale_report(first, Reason::Incompatible);
}

#[test]
fn a_successor_that_takes_the_halted_gate_s_record_holds_stale_on_the_restarted_host_s_stale_report()
 {
    let current = FormatSet::current();
    let first = vec![(OLD, current), (NEW, current)];
    let (gate, mut world) = halted_on_the_third_restart(first, Reason::Digest);
    world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let mut successor = Gate::new(Bounds::new(2, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    successor
        .rebuild(gate.logged(), [], gate.handover(), world.now_us)
        .unwrap();
    assert_eq!(successor.halt(), Some(Reason::Digest));
    let commands = vec![Command::Resume, renewal(A, release(1, NEW), 1)];
    let resumed = run(&mut successor, &mut world, commands, 3, World::complete);
    assert_eq!(resumed.decisions, [Decision::Accepted; 2]);
    assert_eq!(resumed.pairs, [(1, State::Held, Some(Reason::Stale))]);
    assert_eq!(resumed.restarts(), []);
    world.hosts.get_mut(&host(2)).unwrap().fresh = true;
    let fresh = run(&mut successor, &mut world, vec![], 1, World::complete);
    assert_eq!(fresh.last(), (State::Halted, Some(Reason::Digest)));
}

#[test]
fn a_host_under_restart_whose_last_report_is_stale_and_of_the_admission_s_boot_holds_no_admission()
{
    let mut world = World::new();
    let mut gate = super::rules::gate_with(2, 1);
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        2,
        World::complete,
    );
    assert_eq!(shown.restarts(), [(1, 1), (1, 5)]);
    let unreleased = shown.actions[1];
    let read = unreleased.seen.map(|(boot, _)| boot);
    assert_eq!(read, Some([world.hosts[&host(1)].boot; 16]));
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    let beside = run(&mut gate, &mut world, vec![], 1, |_, _| {});
    assert_eq!(beside.last(), (State::Admitting, None));
    assert_eq!(beside.restarts(), [(2, 2)]);
    let other = beside.actions[0];
    assert_eq!(gate.deliverable(other.id, &world.observation()), Ok(()));
}

#[test]
fn a_resume_beside_a_refused_start_holds_stale_where_the_offending_host_holds_no_restart() {
    let mut world = World::new();
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
    let mut gate = super::rules::gate_with(2, 1);
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        1,
        World::complete,
    );
    assert_eq!(shown.decisions, [Decision::Refused(Reason::Digest)]);
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    let started = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        1,
        World::complete,
    );
    assert_eq!(started.decisions, [Decision::Accepted]);
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    let halted = run(&mut gate, &mut world, vec![], 1, World::complete);
    assert_eq!(halted.last(), (State::Halted, Some(Reason::Digest)));

    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    let ended = under(release(2, NEW), granted(A, NEW, world.now_us));
    let batch = run(
        &mut gate,
        &mut world,
        vec![Command::Resume, ended],
        3,
        World::complete,
    );
    assert_eq!(
        batch.decisions,
        [Decision::Accepted, Decision::Refused(Reason::Authorization)]
    );
    assert_eq!(batch.pairs, [(1, State::Held, Some(Reason::Stale))]);
    assert_eq!(batch.restarts(), []);
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    let fresh = run(&mut gate, &mut world, vec![], 1, World::complete);
    assert_eq!(fresh.last(), (State::Halted, Some(Reason::Digest)));
    assert_eq!(fresh.restarts(), []);
}

fn bounded(life_us: u64) -> Gate {
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, 0, life_us).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    gate
}

fn back(release: Release, authorization: Authorization) -> Command {
    Command::Rollback {
        release,
        authorization,
    }
}

#[test]
fn an_authorization_is_taken_up_to_the_longest_life_above_the_clock_and_refused_beyond_it() {
    let now_us = World::new().now_us + STEP_US;
    let wall_us = 1_798_000_000_000_000;
    let refused = Decision::Refused(Reason::Authorization);
    let rows = [
        (
            "an hour above the clock",
            now_us + HOUR_US,
            Decision::Accepted,
        ),
        ("the longest life", now_us + LIFE_US, Decision::Accepted),
        ("one past the longest life", now_us + LIFE_US + 1, refused),
        ("an hour above a wall clock", wall_us + HOUR_US, refused),
        ("the largest end", u64::MAX, refused),
    ];
    for (row, until_us, decision) in rows {
        for send in [under, back] {
            let (mut gate, mut world) = (bounded(LIFE_US), World::new());
            let command = send(release(1, NEW), granted(A, NEW, until_us));
            let shown = run(&mut gate, &mut world, vec![command], 2, World::complete);
            assert_eq!(world.now_us, now_us + STEP_US, "{row}");
            assert_eq!(shown.decisions, [decision], "{row}");
            if decision == refused {
                assert_eq!(
                    shown.pairs,
                    [(1, State::Idle, Some(Reason::NoWave))],
                    "{row}"
                );
                assert_eq!(shown.restarts(), [], "{row}");
                continue;
            }
            assert_eq!(shown.restarts(), [(1, 1), (1, 5)], "{row}");
            world.complete(&shown.actions[1]);
            world.later(until_us - world.now_us - 1);
            let last = tick(&mut gate, &mut world, vec![]);
            assert_eq!(admitted_pairs(&last), [(2, 2)], "{row}");
            world.later(1);
            let ended = tick(&mut gate, &mut world, vec![]);
            assert_eq!(
                (ended.state, ended.reason),
                (State::Held, Some(Reason::Authorization)),
                "{row}"
            );
        }
    }
}

#[test]
fn a_renewal_beyond_the_longest_life_is_refused_and_leaves_the_authorization_the_gate_holds() {
    let (mut gate, mut world) = (bounded(LIFE_US), World::new());
    let first = under(release(1, NEW), granted(A, NEW, world.now_us + HOUR_US));
    let shown = run(&mut gate, &mut world, vec![first], 1, World::complete);
    assert_eq!(shown.decisions, [Decision::Accepted]);
    let held = gate.installed().map(|(_, granted)| granted.until_us);
    let far = under(
        release(1, NEW),
        granted(A, NEW, world.now_us + STEP_US + LIFE_US + 1),
    );
    let refused = run(&mut gate, &mut world, vec![far], 1, World::complete);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Authorization)]
    );
    assert_eq!(gate.installed().map(|(_, granted)| granted.until_us), held);
    let near = world.now_us + STEP_US + LIFE_US;
    let renewed = run(
        &mut gate,
        &mut world,
        vec![under(release(1, NEW), granted(A, NEW, near))],
        1,
        World::complete,
    );
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(
        gate.installed().map(|(_, granted)| granted.until_us),
        Some(near)
    );
}

#[test]
fn a_start_renews_a_lapsed_wave_on_a_successor_s_clock_three_days_behind_and_a_rollback_keeps_the_comparison()
 {
    let ahead_us = 72 * HOUR_US;
    let mut world = World::new();
    world.later(ahead_us);
    let mut gate = bounded(LIFE_US);
    let held = world.now_us + STEP_US + HOUR_US;
    let first = under(release(1, NEW), granted(A, NEW, held));
    let shown = run(&mut gate, &mut world, vec![first], 1, World::complete);
    assert_eq!(shown.decisions, [Decision::Accepted]);
    assert_eq!(shown.restarts(), [(1, 1)]);
    let canary = shown.actions[0].id;

    world.now_us -= ahead_us;
    let bounds = Bounds::new(1, 1, 10, 10_000, 5_000, 100, 0, LIFE_US).unwrap();
    let mut successor = Gate::new(bounds);
    successor
        .rebuild(gate.logged(), [], gate.handover(), world.now_us)
        .unwrap();
    let near = world.now_us + STEP_US + HOUR_US;
    assert!(near < held);
    let accepted = Decision::Accepted;
    let refused = Decision::Refused(Reason::Authorization);
    let lapsed = Err(Reason::Authorization);
    let start: fn(Release, Authorization) -> Command = under;
    let rows = [
        (
            "the held start again, decided as new: its end lies beyond the longest life on this clock",
            start,
            held,
            refused,
            held,
            lapsed,
        ),
        (
            "a start inside the bound",
            start,
            near,
            accepted,
            near,
            Ok(()),
        ),
        (
            "a rollback inside the bound",
            back,
            near,
            accepted,
            held,
            lapsed,
        ),
        (
            "a start above the record's end",
            start,
            held + 1,
            refused,
            held,
            lapsed,
        ),
        (
            "the held end as a rollback: a copy, which installs nothing",
            back,
            held,
            accepted,
            held,
            lapsed,
        ),
    ];
    for (row, send, until_us, decision, installed, delivery) in rows {
        let (mut successor, mut world) = (successor.clone(), world.clone());
        let command = send(release(1, NEW), granted(A, NEW, until_us));
        let shown = run(
            &mut successor,
            &mut world,
            vec![command],
            1,
            World::complete,
        );
        assert_eq!(shown.decisions, [decision], "{row}");
        let end = successor.installed().map(|(_, granted)| granted.until_us);
        assert_eq!(end, Some(installed), "{row}");
        let answer = successor.deliverable(canary, &world.observation());
        assert_eq!(answer, delivery, "{row}");
    }
}

#[test]
fn an_order_without_a_zone_color_reads_done_and_reaches_that_color_under_another_id_alone() {
    let (mut gate, mut world) = (gate(), World::new());
    let short = run(
        &mut gate,
        &mut world,
        vec![start(A, ordered(1, vec![A]))],
        12,
        World::complete,
    );
    assert_eq!(short.decisions, [Decision::Accepted]);
    assert_eq!(short.restarts(), [(1, 1), (1, 5), (2, 2)]);
    assert_eq!(short.last(), (State::Done, None));
    assert_eq!(world.hosts[&host(3)].digest, Some(OLD));
    assert_eq!(world.hosts[&host(4)].digest, Some(OLD));

    let ways = [
        (
            "the installed id for the other color",
            start(B, ordered(1, vec![A])),
            Decision::Refused(Reason::Authorization),
            Vec::<(u64, u32)>::new(),
        ),
        (
            "the installed id with the color added",
            start(B, ordered(1, vec![A, B])),
            Decision::Refused(Reason::Authorization),
            vec![],
        ),
        (
            "another id with both colors, for the other color",
            start(B, ordered(2, vec![A, B])),
            Decision::Refused(Reason::Order),
            vec![],
        ),
        (
            "another id with both colors, for the first color",
            start(A, ordered(2, vec![A, B])),
            Decision::Accepted,
            vec![(1, 1), (1, 5), (2, 2)],
        ),
        (
            "another id with the other color alone",
            start(B, ordered(2, vec![B])),
            Decision::Accepted,
            vec![(3, 3), (4, 4)],
        ),
    ];
    for (way, command, decision, restarts) in ways {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, vec![command], 12, World::complete);
        assert_eq!(shown.decisions, [decision], "{way}");
        assert_eq!(shown.restarts(), restarts, "{way}");
    }
}

#[test]
fn a_color_no_zone_host_holds_reads_done_on_the_tick_of_its_start_with_no_restart() {
    let absent = Color(9);
    let (mut gate, mut world) = (gate(), World::new());
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(absent, ordered(1, vec![absent, A, B]))],
        3,
        World::complete,
    );
    assert_eq!(shown.decisions, [Decision::Accepted]);
    assert_eq!(shown.pairs, [(1, State::Done, None)]);
    assert_eq!(shown.restarts(), []);
    let (mut gate, mut world) = (super::gate(), World::new());
    let skipped = run(
        &mut gate,
        &mut world,
        vec![start(A, ordered(1, vec![absent, A, B]))],
        1,
        World::complete,
    );
    assert_eq!(skipped.decisions, [Decision::Accepted]);
    assert_eq!(skipped.restarts(), [(1, 1)]);
}

#[test]
fn a_rollback_of_a_new_release_id_installs_past_an_absent_first_color_and_past_no_color_that_owns_a_shard()
 {
    let absent = Color(9);
    let grant = |color: Color| granted(color, NEW, 1_000_000_000);
    let installed = |gate: &Gate| {
        let held = gate.installed();
        held.map(|(release, granted)| (release.id, granted.wave.color))
    };
    let another = |gate: &mut Gate, world: &mut World| {
        let earlier = vec![start(A, release(7, NEW))];
        let shown = run(gate, world, earlier, 12, World::complete);
        assert_eq!(shown.last(), (State::Done, None));
    };
    type Prepare = fn(&mut Gate, &mut World);
    let gates: [(&str, Prepare); 2] = [
        ("a fresh gate", |_, _| ()),
        ("a gate that holds another release", another),
    ];
    for (way, prepare) in gates {
        let (mut gate, mut world) = (gate(), World::new());
        prepare(&mut gate, &mut world);
        let held = installed(&gate);
        let populated = back(ordered(2, vec![B, absent, A]), grant(A));
        let refused = run(&mut gate, &mut world, vec![populated], 1, World::complete);
        assert_eq!(
            refused.decisions,
            [Decision::Refused(Reason::Order)],
            "{way}"
        );
        assert_eq!(installed(&gate), held, "{way}");
        let order = || ordered(3, vec![absent, A, B]);
        let first = back(order(), grant(A));
        let shown = run(&mut gate, &mut world, vec![first], 12, World::complete);
        assert_eq!(shown.decisions, [Decision::Accepted], "{way}");
        assert_eq!(shown.restarts(), [(1, 1), (1, 5), (2, 2)], "{way}");
        assert_eq!(shown.last(), (State::Done, None), "{way}");
        assert_eq!(installed(&gate), Some((3, A)), "{way}");
        let passed = back(order(), grant(absent));
        let copy = run(&mut gate, &mut world, vec![passed], 1, World::complete);
        assert_eq!(copy.decisions, [Decision::Accepted], "{way}");
        assert_eq!(installed(&gate), Some((3, A)), "{way}");
        let next = back(order(), grant(B));
        let last = run(&mut gate, &mut world, vec![next], 12, World::complete);
        assert_eq!(last.decisions, [Decision::Accepted], "{way}");
        assert_eq!(last.restarts(), [(3, 3), (4, 4)], "{way}");
        assert_eq!(last.last(), (State::Done, None), "{way}");
    }
}

#[test]
fn a_refused_format_list_names_the_digest_its_host_the_family_and_the_build_that_reads_less() {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame);
    let above = frame.writes.1 + 1;
    let writes_above = Versions {
        reads: (frame.reads.0, above),
        writes: (above, above),
    };
    let listed_with = |third: FormatSet| vec![(OLD, current), (NEW, current), (THIRD, third)];
    let volume = current.versions(Family::VolumeRecord);
    let beyond = volume.reads.1 + 1;
    let mut both = Family::ALL.map(|family| current.versions(family));
    both[Family::VolumeRecord.position()] = Versions {
        reads: (volume.reads.0, beyond),
        writes: (beyond, beyond),
    };
    both[Family::Frame.position()] = Versions::one(above);
    let both_apart = FormatSet::new(both).unwrap();
    assert!(Family::VolumeRecord.position() < Family::Frame.position());
    let digest = |host: Option<Host>, digest: [u8; 32]| Detail::Digest { host, digest };
    let apart = |refusal: FormatRefusal| Detail::Incompatible {
        host: host(3),
        digest: THIRD,
        refusal,
    };
    let rows = [
        (
            "no set for the target",
            vec![(OLD, current)],
            Reason::Digest,
            digest(None, NEW),
        ),
        (
            "no set for a reported digest",
            vec![(OLD, current), (NEW, current)],
            Reason::Digest,
            digest(Some(host(3)), THIRD),
        ),
        (
            "two unequal sets for a reported digest",
            vec![
                (OLD, current),
                (NEW, current),
                (THIRD, current),
                (THIRD, set_with(Family::Frame, writes_above)),
            ],
            Reason::Digest,
            digest(Some(host(3)), THIRD),
        ),
        (
            "the reported build reads less than the target writes",
            listed_with(set_with(Family::Frame, Versions::one(above))),
            Reason::Incompatible,
            apart(FormatRefusal::PresentReads(Family::Frame)),
        ),
        (
            "the target reads less than the reported build writes",
            listed_with(set_with(Family::Frame, writes_above)),
            Reason::Incompatible,
            apart(FormatRefusal::TargetReads(Family::Frame)),
        ),
        (
            "two families fail and the earlier one of the table is named",
            listed_with(both_apart),
            Reason::Incompatible,
            apart(FormatRefusal::TargetReads(Family::VolumeRecord)),
        ),
    ];
    for (row, formats, reason, detail) in rows {
        for send in [under, back] {
            let mut world = World::new();
            world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
            let command = send(listed(1, NEW, formats.clone()), granted(A, NEW, 1_000_000));
            let outcome = tick(&mut gate(), &mut world, vec![command.clone()]);
            assert_eq!(outcome.decisions, [Decision::Refused(reason)], "{row}");
            assert_eq!(outcome.details, [Some(detail)], "{row}");
            if detail == digest(None, NEW) {
                continue;
            }
            world.hosts.get_mut(&host(3)).unwrap().fresh = false;
            let unread = tick(&mut gate(), &mut world, vec![command]);
            assert_eq!(unread.decisions, [Decision::Accepted], "{row}");
            assert_eq!(unread.details, [None], "{row}");
        }
    }
    let mut world = World::new();
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
    let ended = under(release(1, NEW), granted(A, NEW, world.now_us));
    let outcome = tick(&mut gate(), &mut world, vec![ended]);
    assert_eq!(
        outcome.decisions,
        [Decision::Refused(Reason::Authorization)]
    );
    assert_eq!(outcome.details, [None]);
}

fn successor_of(gate: &Gate, now_us: u64) -> Gate {
    let bounds = Bounds::new(1, 1, 10, 10_000, 5_000, 100, 0, LIFE_US).unwrap();
    let mut successor = Gate::new(bounds);
    successor
        .rebuild(gate.logged(), [], gate.handover(), now_us)
        .unwrap();
    successor
}

fn end_of(gate: &Gate) -> Option<u64> {
    gate.installed().map(|(_, granted)| granted.until_us)
}

#[test]
fn a_rollback_at_or_below_an_expiry_its_wave_has_held_leaves_a_halt_behind_a_lower_renewal() {
    let (mut gate, mut world) = (bounded(LIFE_US), World::new());
    let first = world.now_us + STEP_US + HOUR_US;
    let replaced = back(release(1, NEW), granted(A, NEW, first));
    let shown = run(
        &mut gate,
        &mut world,
        vec![replaced.clone()],
        1,
        World::complete,
    );
    assert_eq!(shown.decisions, [Decision::Accepted]);
    let canary = shown.actions[0].id;
    let halted = Some(Reason::StoreRegression);
    let mut held = first;
    let mut copy = replaced;
    for succession in 1..=2 {
        let mut successor = successor_of(&gate, world.now_us);
        let lower = world.now_us + STEP_US + HOUR_US / 2;
        assert!(lower < held, "succession {succession}");
        for until_us in [lower - 1, lower] {
            let renewal = under(release(1, NEW), granted(A, NEW, until_us));
            let renewed = run(
                &mut successor,
                &mut world,
                vec![renewal],
                1,
                World::complete,
            );
            assert_eq!(
                renewed.decisions,
                [Decision::Accepted],
                "succession {succession}"
            );
            let end = end_of(&successor);
            assert_eq!(end, Some(until_us), "succession {succession}");
        }
        let between = lower + 1;
        assert!(between < held, "succession {succession}");
        let start: fn(Release, Authorization) -> Command = under;
        for (send, installed) in [(start, between), (back, lower)] {
            let (mut live, mut view) = (successor.clone(), world.clone());
            let command = send(release(1, NEW), granted(A, NEW, between));
            let sent = tick(&mut live, &mut view, vec![command]);
            assert_eq!(sent.decisions, [Decision::Accepted]);
            assert_eq!(end_of(&live), Some(installed), "succession {succession}");
        }

        world.inputs.store_alarm = true;
        let alarmed = run(&mut successor, &mut world, vec![], 1, World::complete);
        assert_eq!(
            alarmed.last(),
            (State::Halted, halted),
            "succession {succession}"
        );
        world.inputs.store_alarm = false;
        let copied = run(&mut successor, &mut world, vec![copy], 1, World::complete);
        assert_eq!(
            copied.decisions,
            [Decision::Accepted],
            "succession {succession}"
        );
        assert_eq!(successor.halt(), halted, "succession {succession}");
        assert_eq!(end_of(&successor), Some(lower), "succession {succession}");
        let delivery = successor.deliverable(canary, &world.observation());
        assert_eq!(delivery, Err(Reason::Halted), "succession {succession}");
        let mut next = successor_of(&successor, world.now_us);
        let mut view = world.clone();
        let replay = back(release(1, NEW), granted(A, NEW, held));
        let replayed = run(&mut next, &mut view, vec![replay], 1, World::complete);
        assert_eq!(
            replayed.decisions,
            [Decision::Accepted],
            "succession {succession}"
        );
        assert_eq!(next.halt(), halted, "succession {succession}");
        assert_eq!(end_of(&next), Some(lower), "succession {succession}");

        held += 1;
        let above = back(release(1, NEW), granted(A, NEW, held));
        let installed = run(
            &mut successor,
            &mut world,
            vec![above.clone()],
            1,
            World::complete,
        );
        assert_eq!(
            installed.decisions,
            [Decision::Accepted],
            "succession {succession}"
        );
        assert_eq!(successor.halt(), None, "succession {succession}");
        assert_eq!(end_of(&successor), Some(held), "succession {succession}");
        (gate, copy) = (successor, above);
    }
}

fn installed_of(gate: &Gate) -> Option<(u64, u64)> {
    (gate.installed()).map(|(release, granted)| (release.id, granted.until_us))
}

#[test]
fn a_rollback_at_or_below_its_mark_installs_nothing_behind_the_install_of_another_release() {
    let halted = Some(Reason::StoreRegression);
    for again in [false, true] {
        let (mut gate, mut world) = (bounded(LIFE_US), World::new());
        world.inputs.operator = true;
        let high = world.now_us + HOUR_US;
        let lower = high - HOUR_US / 2;
        let replayed = back(release(1, NEW), granted(A, NEW, high));
        let mut installs = vec![
            replayed.clone(),
            under(release(2, NEW), granted(A, NEW, high + 1)),
        ];
        if again {
            installs.push(under(release(1, NEW), granted(A, NEW, lower)));
        }
        for command in installs {
            let shown = run(&mut gate, &mut world, vec![command], 1, World::complete);
            assert_eq!(shown.decisions, [Decision::Accepted], "again {again}");
        }
        let installed = match again {
            true => (1, lower),
            false => (2, high + 1),
        };
        assert_eq!(installed_of(&gate), Some(installed), "again {again}");
        world.inputs.store_alarm = true;
        let alarmed = run(&mut gate, &mut world, vec![], 1, World::complete);
        assert_eq!(alarmed.last(), (State::Halted, halted), "again {again}");
        world.inputs.store_alarm = false;

        let copied = run(&mut gate, &mut world, vec![replayed], 1, World::complete);
        let answer = match again {
            true => Decision::Accepted,
            false => Decision::Refused(Reason::Authorization),
        };
        assert_eq!(copied.decisions, [answer], "again {again}");
        assert_eq!(gate.halt(), halted, "again {again}");
        assert_eq!(installed_of(&gate), Some(installed), "again {again}");

        let above = back(release(1, NEW), granted(A, NEW, high + 2));
        let taken = run(&mut gate, &mut world, vec![above], 1, World::complete);
        assert_eq!(taken.decisions, [Decision::Accepted], "again {again}");
        assert_eq!(gate.halt(), None, "again {again}");
        assert_eq!(installed_of(&gate), Some((1, high + 2)), "again {again}");
    }
}

#[test]
fn a_rollback_between_the_end_its_pair_held_and_the_floor_is_refused_and_one_at_that_end_is_a_copy()
{
    let halted = Some(Reason::StoreRegression);
    let pairs = [
        ("a pair the gate never installed", 10),
        ("the pair whose mark left the list", 1),
    ];
    for (pair, id) in pairs {
        let (mut gate, mut world) = (bounded(LIFE_US), World::new());
        world.inputs.operator = true;
        let base = world.now_us + HOUR_US;
        for id in 1..=9 {
            let command = back(release(id, NEW), granted(A, NEW, base + id));
            let shown = run(&mut gate, &mut world, vec![command], 1, World::complete);
            assert_eq!(shown.decisions, [Decision::Accepted], "release {id}");
        }
        let started = under(release(id, NEW), granted(A, NEW, base));
        let shown = run(&mut gate, &mut world, vec![started], 1, World::complete);
        assert_eq!(shown.decisions, [Decision::Accepted], "{pair}");
        assert_eq!(installed_of(&gate), Some((id, base)), "{pair}");
        world.inputs.store_alarm = true;
        let alarmed = run(&mut gate, &mut world, vec![], 1, World::complete);
        assert_eq!(alarmed.last(), (State::Halted, halted), "{pair}");
        world.inputs.store_alarm = false;
        let rows = [
            (
                "between the pair's own end and the floor",
                base + 1,
                Decision::Refused(Reason::Authorization),
                halted,
                base,
            ),
            (
                "at the pair's own end",
                base,
                Decision::Accepted,
                halted,
                base,
            ),
            (
                "above the floor",
                base + 2,
                Decision::Accepted,
                None,
                base + 2,
            ),
        ];
        for (name, until_us, answer, halt, end) in rows {
            let (mut gate, mut world) = (gate.clone(), world.clone());
            let command = back(release(id, NEW), granted(A, NEW, until_us));
            let shown = run(&mut gate, &mut world, vec![command], 1, World::complete);
            let read = (shown.decisions, gate.halt(), installed_of(&gate));
            let expected = (vec![answer], halt, Some((id, end)));
            assert_eq!(read, expected, "{pair}: {name}");
        }
    }
}

#[test]
fn a_successor_whose_clock_stands_below_the_marks_it_took_installs_no_rollback_of_any_release() {
    let halted = Some(Reason::StoreRegression);
    let ahead_us = 72 * HOUR_US;
    let mut world = World::new();
    world.inputs.operator = true;
    let mut gate = bounded(LIFE_US);
    let early = world.now_us + STEP_US + HOUR_US;
    let old = back(release(1, NEW), granted(A, NEW, early));
    let shown = run(&mut gate, &mut world, vec![old.clone()], 1, World::complete);
    assert_eq!(shown.decisions, [Decision::Accepted]);
    world.later(ahead_us);
    let base = world.now_us + HOUR_US;
    for id in 2..=10 {
        let command = back(release(id, NEW), granted(A, NEW, base + id));
        let shown = run(&mut gate, &mut world, vec![command], 1, World::complete);
        assert_eq!(shown.decisions, [Decision::Accepted], "release {id}");
    }
    world.inputs.store_alarm = true;
    let alarmed = run(&mut gate, &mut world, vec![], 1, World::complete);
    assert_eq!(alarmed.last(), (State::Halted, halted));
    world.inputs.store_alarm = false;

    world.now_us -= ahead_us;
    let successor = successor_of(&gate, world.now_us);
    let longest = world.now_us + STEP_US + LIFE_US;
    assert!(early < longest && longest < base);
    let held = Some((10, base + 10));
    let refused = Decision::Refused(Reason::Authorization);
    let rows = [
        (
            "a pair the list holds, at the longest life",
            back(release(3, NEW), granted(A, NEW, longest)),
        ),
        (
            "a pair the gate never installed, at the longest life",
            back(release(11, NEW), granted(A, NEW, longest)),
        ),
        (
            "the earlier loop's first rollback, whose end reads current on this clock",
            old,
        ),
    ];
    for (name, command) in rows {
        let (mut successor, mut world) = (successor.clone(), world.clone());
        let shown = run(
            &mut successor,
            &mut world,
            vec![command],
            1,
            World::complete,
        );
        let read = (shown.decisions, successor.halt(), installed_of(&successor));
        assert_eq!(read, (vec![refused], halted, held), "{name}");
    }
    let (mut successor, mut world) = (successor, world);
    let batch = vec![
        Command::Resume,
        under(release(11, NEW), granted(A, NEW, longest)),
    ];
    let shown = run(&mut successor, &mut world, batch, 1, World::complete);
    let read = (shown.decisions, successor.halt(), installed_of(&successor));
    let installed = (vec![Decision::Accepted; 2], None, Some((11, longest)));
    assert_eq!(read, installed, "a resume and a start in one batch");
}

#[test]
fn the_install_of_a_ninth_pair_leaves_the_lowest_mark_as_a_floor_for_every_pair_the_list_lacks() {
    let (mut gate, mut world) = (bounded(LIFE_US), World::new());
    world.inputs.operator = true;
    let base = world.now_us + HOUR_US;
    for id in 1..=9 {
        let command = back(release(id, NEW), granted(A, NEW, base + id));
        let shown = run(&mut gate, &mut world, vec![command], 1, World::complete);
        assert_eq!(shown.decisions, [Decision::Accepted], "release {id}");
    }
    assert_eq!(installed_of(&gate), Some((9, base + 9)));
    let refused = Decision::Refused(Reason::Authorization);
    let rows = [
        ("the pair whose mark left the list", 1, base + 1, refused),
        ("a pair the gate never installed", 10, base + 1, refused),
        ("a pair the list holds, at its mark", 2, base + 2, refused),
        (
            "the pair that left, above the floor",
            1,
            base + 2,
            Decision::Accepted,
        ),
        (
            "a new pair above the floor",
            10,
            base + 2,
            Decision::Accepted,
        ),
    ];
    for (name, id, until_us, answer) in rows {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let command = back(release(id, NEW), granted(A, NEW, until_us));
        let shown = run(&mut gate, &mut world, vec![command], 1, World::complete);
        assert_eq!(shown.decisions, [answer], "{name}");
        let installed = match answer {
            Decision::Accepted => (id, until_us),
            _ => (9, base + 9),
        };
        assert_eq!(installed_of(&gate), Some(installed), "{name}");
    }
}

fn two_restarts_in_flight(
    first: Vec<([u8; 32], FormatSet)>,
    crowded: bool,
) -> (Gate, World, [Action; 2]) {
    let mut world = World::new();
    let fifth = Hosted {
        placement: placed(5, A),
        ..world.hosts[&host(1)].clone()
    };
    world.hosts.insert(host(5), fifth);
    world.put(sixth(5, 3));
    world.hosts.get_mut(&host(2)).unwrap().sequence = 2 * SEQUENCES_AHEAD;
    let crowd: Vec<Shard> = (0..=MAX_SLOTS as u32)
        .filter(|_| crowded)
        .map(|at| shard(100 + at))
        .collect();
    for at in &crowd {
        world.put(shard_record(at.get(), 3, Some(4)));
    }
    world.unreported.extend(&crowd);
    world.unlisted.extend(&crowd);
    let mut gate = super::rules::gate_with(2, 1);
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, listed(1, NEW, first))],
        3,
        World::complete,
    );
    assert_eq!(shown.restarts(), [(1, 1), (1, 5), (2, 2)]);
    world.later(1);
    let beside = tick(&mut gate, &mut world, vec![]);
    assert_eq!(admitted_pairs(&beside), [(5, 6)]);
    (gate, world, [shown.actions[2], beside.admitted[0]])
}

fn two_restarts_in_flight_and_a_build_halt(
    first: Vec<([u8; 32], FormatSet)>,
    reason: Reason,
) -> (Gate, World, [Action; 2]) {
    let (mut gate, mut world, [returned, other]) = two_restarts_in_flight(first, false);
    world.later(1);
    second_host_onto_third(&mut world, &returned);
    world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let unread = gate.deliverable(other.id, &world.observation());
    assert_eq!(unread, Err(Reason::Stale));
    world.hosts.get_mut(&host(2)).unwrap().fresh = true;
    let halted = tick(&mut gate, &mut world, vec![]);
    assert_eq!((halted.state, halted.reason), (State::Halted, Some(reason)));
    (gate, world, [returned, other])
}

fn replaced_by_a_process_that_names_no_build(world: &mut World, number: u64) {
    let hosted = world.hosts.get_mut(&host(number)).unwrap();
    hosted.digest = None;
    hosted.boot += 1;
    hosted.sequence = 1;
}

fn a_later_report_with_no_build_keeps_the_exemption_ended(
    first: Vec<([u8; 32], FormatSet)>,
    reason: Reason,
) {
    let (gate, mut world, [returned, other]) =
        two_restarts_in_flight_and_a_build_halt(first.clone(), reason);
    replaced_by_a_process_that_names_no_build(&mut world, 2);
    let boot = [world.hosts[&host(2)].boot; 16];
    assert!(returned.seen.is_some_and(|(read, _)| read != boot));
    let mut taken = Gate::new(Bounds::new(2, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    taken
        .rebuild(gate.logged(), [], gate.handover(), world.now_us)
        .unwrap();
    let gates = [
        ("the gate that read the build", gate, vec![Command::Resume]),
        (
            "a successor that took its record",
            taken,
            vec![Command::Resume, renewal(A, listed(1, NEW, first), 1)],
        ),
    ];
    for (row, mut gate, commands) in gates {
        let mut world = world.clone();
        let held = run(&mut gate, &mut world, commands, 2, |_, _| {});
        assert_eq!(held.pairs, [(1, State::Held, Some(Reason::Stale))], "{row}");
        assert_eq!(held.restarts(), [], "{row}");
        let delivery = gate.deliverable(other.id, &world.observation());
        assert_eq!(delivery, Err(Reason::Stale), "{row}");

        world.entry(6).exit = exit(other.id, resumed());
        let backoff = run(&mut gate, &mut world, vec![], 1, |_, _| {});
        assert_eq!(
            backoff.last(),
            (State::Held, Some(Reason::Resumed)),
            "{row}"
        );
        world.later(100);
        let retried = run(&mut gate, &mut world, vec![], 1, |_, _| {});
        assert_eq!(retried.last(), (State::Held, Some(Reason::Stale)), "{row}");
        assert_eq!(retried.restarts(), [], "{row}");
        let unreleased: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(unreleased, [returned.id, other.id], "{row}");

        let hosted = world.hosts.get_mut(&host(2)).unwrap();
        hosted.boot += 1;
        hosted.sequence = 1;
        hosted.digest = Some(OLD);
        let named = run(&mut gate, &mut world, vec![], 1, |_, _| {});
        assert_eq!(named.last(), (State::Admitting, None), "{row}");
        assert_eq!(named.restarts(), [(5, 6)], "{row}");
        assert_eq!(named.actions[0].retry, 1, "{row}");
        assert!(
            gate.unreleased().any(|action| action.id == returned.id),
            "{row}"
        );
    }
}

#[derive(Debug, Clone, Copy)]
enum Seen {
    Stale,
    Refused,
}

fn a_named_report_read_on_one_tick_alone_keeps_the_exemption_ended(seen: Seen) {
    let current = FormatSet::current();
    let first = vec![(OLD, current), (NEW, current)];
    let refused = matches!(seen, Seen::Refused);
    let (mut gate, mut world, [returned, other]) = two_restarts_in_flight(first.clone(), refused);
    world.later(1);
    second_host_onto_third(&mut world, &returned);
    let crowd: Vec<Shard> = (world.records.keys().copied())
        .filter(|at| at.get() >= 100)
        .collect();
    assert_eq!(crowd.len(), if refused { MAX_SLOTS + 1 } else { 0 });
    match seen {
        Seen::Stale => world.hosts.get_mut(&host(2)).unwrap().fresh = false,
        Seen::Refused => world.omitted.clone_from(&crowd),
    }
    let named = tick(&mut gate, &mut world, vec![Command::Resume]);
    let read = match seen {
        Seen::Stale => (State::Held, Some(Reason::Stale), Decision::Accepted),
        Seen::Refused => {
            let bound = Decision::Refused(Reason::Inventory);
            (State::Halted, Some(Reason::Digest), bound)
        }
    };
    let decided = named.decisions[0];
    assert_eq!((named.state, named.reason, decided), read, "{seen:?}");
    replaced_by_a_process_that_names_no_build(&mut world, 2);
    world.hosts.get_mut(&host(2)).unwrap().fresh = true;
    world.omitted.clear();
    let boot = [world.hosts[&host(2)].boot; 16];
    assert!(returned.seen.is_some_and(|(read, _)| read != boot));
    let mut taken = Gate::new(Bounds::new(2, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    taken
        .rebuild(gate.logged(), [], gate.handover(), world.now_us)
        .unwrap();
    let resume: Vec<Command> = match seen {
        Seen::Stale => vec![],
        Seen::Refused => vec![Command::Resume],
    };
    let renewed = renewal(A, listed(1, NEW, first), 1);
    let gates = [
        ("the gate that read the build", gate, resume.clone()),
        (
            "a successor that took its record",
            taken,
            [resume, vec![renewed]].concat(),
        ),
    ];
    for (row, mut gate, commands) in gates {
        let mut world = world.clone();
        let held = run(&mut gate, &mut world, commands, 2, |_, _| {});
        let stale = [(1, State::Held, Some(Reason::Stale))];
        assert_eq!(held.pairs, stale, "{seen:?}, {row}");
        assert_eq!(held.restarts(), [], "{seen:?}, {row}");
        let delivery = gate.deliverable(other.id, &world.observation());
        assert_eq!(delivery, Err(Reason::Stale), "{seen:?}, {row}");
    }
}

#[test]
fn a_named_report_that_one_stale_tick_read_keeps_a_restarted_host_s_exemption_ended() {
    a_named_report_read_on_one_tick_alone_keeps_the_exemption_ended(Seen::Stale);
}

#[test]
fn a_named_report_that_one_refused_tick_read_keeps_a_restarted_host_s_exemption_ended() {
    a_named_report_read_on_one_tick_alone_keeps_the_exemption_ended(Seen::Refused);
}

#[test]
fn a_restart_row_that_a_rebuild_adds_takes_the_ended_exemption_of_its_host() {
    let current = FormatSet::current();
    let first = vec![(OLD, current), (NEW, current)];
    let (gate, mut world, [returned, other]) =
        two_restarts_in_flight_and_a_build_halt(first, Reason::Digest);
    replaced_by_a_process_that_names_no_build(&mut world, 2);
    world.put(shard_record(7, 2, Some(3)));
    let forgotten = super::rules::logged(&world, 77, 7);
    let mut replayed = gate.clone();
    let added = replayed.rebuild([forgotten], [], None, world.now_us);
    assert_eq!(added, Ok(()));
    assert!(replayed.unreleased().any(|row| row.id == forgotten.id));
    let retry = Action {
        id: retry_identity(returned.id, 1),
        retry: 1,
        ..returned
    };
    let mut retried = gate.clone();
    let replaced = retried.rebuild([retry], [], None, world.now_us);
    assert_eq!(replaced, Ok(()));
    let unreleased: Vec<_> = retried.unreleased().map(|row| row.id).collect();
    assert!(unreleased.contains(&retry.id) && !unreleased.contains(&returned.id));
    let gates = [
        ("the gate that read the build", gate.clone()),
        (
            "that gate behind a log that restores a row of host 2 on another shard",
            replayed,
        ),
        (
            "that gate behind a log that holds the retry of the row that read the build, under that row's boot",
            retried,
        ),
    ];
    for (row, mut gate) in gates {
        let mut world = world.clone();
        let held = run(&mut gate, &mut world, vec![Command::Resume], 2, |_, _| {});
        assert_eq!(held.pairs, [(1, State::Held, Some(Reason::Stale))], "{row}");
        assert_eq!(held.restarts(), [], "{row}");
        let delivery = gate.deliverable(other.id, &world.observation());
        assert_eq!(delivery, Err(Reason::Stale), "{row}");
    }
    let later = [world.hosts[&host(2)].boot; 16];
    let (boot, sequence) = returned.seen.unwrap();
    assert_ne!(later, boot);
    let fresh = Action {
        seen: Some((later, sequence)),
        ..retry
    };
    let mut exempt = gate.clone();
    assert_eq!(exempt.rebuild([fresh], [], None, world.now_us), Ok(()));
    let resumed = run(&mut exempt, &mut world, vec![Command::Resume], 2, |_, _| {});
    let stale = (resumed.pairs.iter()).any(|&(_, _, reason)| reason == Some(Reason::Stale));
    assert!(
        !stale,
        "a retry under the later boot keeps its host exempt: {:?}",
        resumed.pairs
    );
    let delivery = exempt.deliverable(other.id, &world.observation());
    assert_ne!(delivery, Err(Reason::Stale));
}

#[test]
fn a_report_with_no_build_behind_a_refused_one_keeps_a_restarted_host_s_exemption_ended_for_a_digest_halt()
 {
    let current = FormatSet::current();
    let first = vec![(OLD, current), (NEW, current)];
    a_later_report_with_no_build_keeps_the_exemption_ended(first, Reason::Digest);
}

#[test]
fn a_report_with_no_build_behind_a_refused_one_keeps_a_restarted_host_s_exemption_ended_for_an_incompatible_halt()
 {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame).writes.1;
    let apart = set_with(Family::Frame, Versions::one(frame + 1));
    let first = vec![(OLD, current), (NEW, current), (THIRD, apart)];
    a_later_report_with_no_build_keeps_the_exemption_ended(first, Reason::Incompatible);
}

#[test]
fn a_host_that_returned_on_the_target_under_another_boot_holds_the_wave_while_its_report_is_stale()
{
    let mut world = World::new();
    let mut gate = super::rules::gate_with(2, 1);
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        2,
        World::complete,
    );
    assert_eq!(shown.restarts(), [(1, 1), (1, 5)]);
    let unreleased = shown.actions[1];
    world.complete(&unreleased);
    let (boot, sequence) = unreleased.seen.unwrap();
    let hosted = world.hosts.get_mut(&host(1)).unwrap();
    hosted.sequence = 1;
    hosted.fresh = false;
    assert_eq!(hosted.digest, Some(NEW));
    assert_ne!([hosted.boot; 16], boot);
    let stale = run(&mut gate, &mut world, vec![], 2, |_, _| {});
    assert!(world.hosts[&host(1)].sequence < sequence);
    assert_eq!(stale.pairs, [(1, State::Held, Some(Reason::Stale))]);
    assert_eq!(stale.restarts(), []);
    assert_eq!(gate.halt(), None);
    world.hosts.get_mut(&host(1)).unwrap().fresh = true;
    let fresh = run(&mut gate, &mut world, vec![], 1, |_, _| {});
    assert_eq!(fresh.last(), (State::Admitting, None));
    assert_eq!(fresh.restarts(), [(2, 2)]);
}

#[test]
fn an_installed_release_reaches_a_later_color_only_behind_the_empty_wave_of_an_absent_color() {
    let absent = Color(9);
    let order = || ordered(1, vec![A, absent, B]);
    let grant = |color: Color| granted(color, NEW, 1_000_000_000);
    for send in [under, back] {
        let (mut gate, mut world) = (gate(), World::new());
        let first = run(
            &mut gate,
            &mut world,
            vec![send(order(), grant(A))],
            12,
            World::complete,
        );
        assert_eq!(first.restarts(), [(1, 1), (1, 5), (2, 2)]);
        assert_eq!(first.last(), (State::Done, None));
        let early = run(
            &mut gate,
            &mut world,
            vec![send(order(), grant(B))],
            1,
            World::complete,
        );
        assert_eq!(early.decisions, [Decision::Refused(Reason::Order)]);
        assert_eq!(early.restarts(), []);
        let empty = run(
            &mut gate,
            &mut world,
            vec![send(order(), grant(absent))],
            1,
            World::complete,
        );
        assert_eq!(empty.decisions, [Decision::Accepted]);
        assert_eq!(empty.pairs, [(1, State::Done, None)]);
        assert_eq!(empty.restarts(), []);
        let last = run(
            &mut gate,
            &mut world,
            vec![send(order(), grant(B))],
            12,
            World::complete,
        );
        assert_eq!(last.decisions, [Decision::Accepted]);
        assert_eq!(last.restarts(), [(3, 3), (4, 4)]);
        assert_eq!(last.last(), (State::Done, None));
    }
}

#[test]
fn a_start_at_or_below_the_held_expiry_installs_nothing_on_a_wave_that_is_not_lapsed() {
    let (mut gate, mut world) = (bounded(LIFE_US), World::new());
    let held = world.now_us + STEP_US + HOUR_US;
    let first = under(release(1, NEW), granted(A, NEW, held));
    let shown = run(&mut gate, &mut world, vec![first], 1, World::complete);
    assert_eq!(shown.decisions, [Decision::Accepted]);
    let earlier = under(release(1, NEW), granted(A, NEW, held - 1));
    let copied = run(&mut gate, &mut world, vec![earlier], 1, World::complete);
    assert_eq!(copied.decisions, [Decision::Accepted]);
    assert_eq!(end_of(&gate), Some(held));
    assert_eq!(gate.halt(), None);
}
