//! The gate's answers to a release and an authorization written by hand with one fault in them. A refused fault
//! names its reason. An accepted fault names its cost: the shards restarted before it shows, the ticks until it
//! shows, and the command that ends it.

use super::*;

const THIRD: [u8; 32] = [0x33; 32];
const STEP_US: u64 = 20;
const HOUR_US: u64 = 3_600_000_000;

/// What a gate showed over the ticks behind one batch of commands.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    decisions: Vec<Decision>,
    /// Each pair of state and reason, with the tick it first stood on, counted from 1.
    pairs: Vec<(usize, State, Option<Reason>)>,
    actions: Vec<Action>,
    /// The first tick that raised the hold alarm.
    alarm: Option<usize>,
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

/// Ticks the gate `ticks` times, `STEP_US` apart, with `commands` on the first tick. `land` completes each
/// admitted action ahead of the next tick.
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
        alarm: None,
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
        if outcome.hold_alarm && shown.alarm.is_none() {
            shown.alarm = Some(at);
        }
        pending.extend(outcome.admitted.iter().copied());
        shown.actions.extend(outcome.admitted);
    }
    shown
}

/// The restarted host returns on the build the test names for it.
fn onto(world: &mut World, action: &Action, digest: [u8; 32]) {
    world.complete(action);
    world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
}

fn onto_old(world: &mut World, action: &Action) {
    onto(world, action, OLD);
}

fn onto_third(world: &mut World, action: &Action) {
    onto(world, action, THIRD);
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

#[test]
fn a_fault_in_the_format_list_is_refused_digest_or_incompatible_with_no_family_beside_it() {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame).writes.1;
    let ahead = set_with(
        Family::Frame,
        Versions {
            reads: (frame, frame + 1),
            writes: (frame + 1, frame + 1),
        },
    );
    let wide = set_with(
        Family::Frame,
        Versions {
            reads: (frame, frame + 1),
            writes: (frame, frame),
        },
    );
    let narrow = set_with(Family::Frame, Versions::one(frame + 1));
    let mut third = World::new();
    third.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
    let rows = [
        (
            "1 no set for the target",
            World::new(),
            vec![(OLD, current)],
            Reason::Digest,
        ),
        (
            "2 two unequal sets for the target",
            World::new(),
            vec![(OLD, current), (NEW, current), (NEW, ahead)],
            Reason::Digest,
        ),
        (
            "3 no set for a digest a fresh host reports",
            third,
            vec![(OLD, current), (NEW, current)],
            Reason::Digest,
        ),
        (
            "4 the present build reads less than the target writes",
            World::new(),
            vec![(OLD, current), (NEW, ahead)],
            Reason::Incompatible,
        ),
        (
            "5 the target reads less than the present build writes",
            World::new(),
            vec![(OLD, wide), (NEW, narrow)],
            Reason::Incompatible,
        ),
    ];
    for (fault, mut world, formats, reason) in rows {
        let mut gate = gate();
        let refused = run(
            &mut gate,
            &mut world,
            vec![start(A, listed(1, NEW, formats))],
            1,
            World::complete,
        );
        assert_eq!(refused.decisions, [Decision::Refused(reason)], "{fault}");
        assert_eq!(
            refused.last(),
            (State::Idle, Some(Reason::NoWave)),
            "{fault}"
        );
        assert_eq!(refused.restarts(), [], "{fault}");
        let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
        let corrected = run(
            &mut gate,
            &mut world,
            vec![start(A, listed(1, NEW, whole))],
            1,
            World::complete,
        );
        assert_eq!(corrected.decisions, [Decision::Accepted], "{fault}");
    }
}

#[test]
fn a_refused_format_list_carries_no_detail() {
    let current = FormatSet::current();
    let mut world = World::new();
    let mut gate = gate();
    world.later(STEP_US);
    let outcome = tick(
        &mut gate,
        &mut world,
        vec![start(A, listed(1, NEW, vec![(OLD, current)]))],
    );
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Digest)]);
    assert_eq!(outcome.details, [None]);
}

/// Halts a wave on the build of host 3, whose report is stale at the start, and puts each way on to the gate.
/// The wave starts under the list `first` and meets the halt `reason`.
fn ways_on_from_a_build_halt(first: Vec<([u8; 32], FormatSet)>, reason: Reason) {
    let current = FormatSet::current();
    let mut world = World::new();
    let quiet = world.hosts.get_mut(&host(3)).unwrap();
    quiet.digest = Some(THIRD);
    quiet.fresh = false;
    let mut gate = gate();
    let started = run(
        &mut gate,
        &mut world,
        vec![start(A, listed(1, NEW, first))],
        3,
        World::complete,
    );
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(started.pairs, [(1, State::Held, Some(Reason::Stale))]);
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    let fresh = run(&mut gate, &mut world, vec![], 3, World::complete);
    assert_eq!(fresh.pairs, [(1, State::Halted, Some(reason))]);
    assert_eq!(fresh.restarts(), []);

    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let same = || start(A, listed(1, NEW, whole.clone()));
    let other = || start(A, listed(2, NEW, whole.clone()));
    let Command::Start {
        release,
        authorization,
    } = other()
    else {
        unreachable!()
    };
    let back = Command::Rollback {
        release,
        authorization,
    };
    let ways = [
        (
            "the installed id with the entry added",
            vec![same()],
            vec![Decision::Refused(Reason::Halted)],
            (State::Halted, Some(reason)),
        ),
        (
            "a resume alone",
            vec![Command::Resume],
            vec![Decision::Accepted],
            (State::Halted, Some(reason)),
        ),
        (
            "a resume and the installed id with the entry added",
            vec![Command::Resume, same()],
            vec![Decision::Accepted, Decision::Refused(Reason::Authorization)],
            (State::Halted, Some(reason)),
        ),
        (
            "another id with the entry, as a start",
            vec![other()],
            vec![Decision::Refused(Reason::Halted)],
            (State::Halted, Some(reason)),
        ),
        (
            "a resume and another id with the entry",
            vec![Command::Resume, other()],
            vec![Decision::Accepted, Decision::Accepted],
            (State::Admitting, None),
        ),
        (
            "another id with the entry, as a rollback",
            vec![back],
            vec![Decision::Accepted],
            (State::Admitting, None),
        ),
        (
            "a start that carries a return to the old build",
            vec![start(A, listed(3, OLD, whole.clone()))],
            vec![Decision::Refused(Reason::Halted)],
            (State::Halted, Some(reason)),
        ),
    ];
    for (way, commands, decisions, pair) in ways {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(shown.decisions, decisions, "{way}");
        assert_eq!(shown.last(), pair, "{way}");
    }
}

#[test]
fn a_digest_the_list_lacks_passes_the_start_under_a_stale_report_and_halts_the_wave_once_fresh() {
    let current = FormatSet::current();
    ways_on_from_a_build_halt(vec![(OLD, current), (NEW, current)], Reason::Digest);
}

#[test]
fn a_listed_set_that_fails_the_comparison_passes_the_start_under_a_stale_report_and_halts_once_fresh()
 {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame).writes.1;
    let apart = set_with(Family::Frame, Versions::one(frame + 1));
    let first = vec![(OLD, current), (NEW, current), (THIRD, apart)];
    ways_on_from_a_build_halt(first, Reason::Incompatible);
}

#[test]
fn a_host_whose_fresh_report_names_no_digest_passes_the_start_and_holds_the_wave_stale() {
    let mut world = World::new();
    world.hosts.get_mut(&host(3)).unwrap().digest = None;
    let mut gate = gate();
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        300,
        World::complete,
    );
    assert_eq!(shown.decisions, [Decision::Accepted]);
    assert_eq!(shown.pairs, [(1, State::Held, Some(Reason::Stale))]);
    assert_eq!(shown.restarts(), []);
    assert_eq!(shown.alarm, Some(251));
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(OLD);
    let named = run(&mut gate, &mut world, vec![], 1, World::complete);
    assert_eq!(named.last(), (State::Admitting, None));
}

#[test]
fn a_list_with_two_rows_swapped_in_every_set_runs_as_the_list_in_order_does() {
    let current = FormatSet::current();
    let (shard_record, census) = (Family::ShardRecord, Family::Census);
    let mut rows = Family::ALL.map(|each| current.versions(each));
    rows.swap(shard_record.position(), census.position());
    let swapped = FormatSet::new(rows).unwrap();
    assert_ne!(swapped, current);
    let wave = |formats: Vec<([u8; 32], FormatSet)>| {
        let (mut gate, mut world) = (gate(), World::new());
        run(
            &mut gate,
            &mut world,
            vec![start(A, listed(1, NEW, formats))],
            12,
            World::complete,
        )
    };
    let in_order = wave(vec![(OLD, current), (NEW, current)]);
    let out_of_order = wave(vec![(OLD, swapped), (NEW, swapped)]);
    assert_eq!(out_of_order, in_order);
    assert_eq!(out_of_order.restarts(), [(1, 1), (1, 5), (2, 2)]);
    assert_eq!(out_of_order.last(), (State::Done, None));
}

#[test]
fn a_fault_in_the_color_order_is_refused_authorization_and_a_later_color_first_is_refused_order() {
    let rows = [
        ("9 an empty order", vec![], A, Reason::Authorization),
        (
            "10 an order without the wave's color",
            vec![B],
            A,
            Reason::Authorization,
        ),
        (
            "11 an order that repeats a color",
            vec![A, B, A],
            A,
            Reason::Authorization,
        ),
        (
            "14 the first start names the second color",
            vec![A, B],
            B,
            Reason::Order,
        ),
    ];
    for (fault, colors, color, reason) in rows {
        let (mut gate, mut world) = (gate(), World::new());
        let refused = run(
            &mut gate,
            &mut world,
            vec![start(color, ordered(1, colors))],
            1,
            World::complete,
        );
        assert_eq!(refused.decisions, [Decision::Refused(reason)], "{fault}");
        assert_eq!(refused.restarts(), [], "{fault}");
        let corrected = run(
            &mut gate,
            &mut world,
            vec![start(A, release(1, NEW))],
            1,
            World::complete,
        );
        assert_eq!(corrected.decisions, [Decision::Accepted], "{fault}");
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
fn a_fault_in_the_authorization_is_refused_authorization() {
    let mut world = World::new();
    world.later(STEP_US);
    let now_us = world.now_us;
    let elsewhere = Authorization {
        wave: Wave {
            zone: Zone(2),
            color: A,
        },
        target: NEW,
        until_us: 1_000_000_000,
    };
    let rows = [
        (
            "15 the target of another build",
            granted(A, OLD, 1_000_000_000),
        ),
        ("16 another zone", elsewhere),
        ("17 an end at the gate's clock", granted(A, NEW, now_us)),
    ];
    for (fault, authorization) in rows {
        let mut gate = gate();
        let outcome = tick(
            &mut gate,
            &mut world,
            vec![under(release(1, NEW), authorization)],
        );
        assert_eq!(
            outcome.decisions,
            [Decision::Refused(Reason::Authorization)],
            "{fault}"
        );
        let next = granted(A, NEW, now_us + 1);
        let outcome = tick(&mut gate, &mut world, vec![under(release(1, NEW), next)]);
        assert_eq!(outcome.decisions, [Decision::Accepted], "{fault}");
    }
}

/// The wave's state on the first tick `jump_us` behind its second restart, under an authorization that ends at
/// `until_us`.
fn behind(until_us: u64, jump_us: u64) -> (Decision, State, Option<Reason>) {
    let (mut gate, mut world) = (gate(), World::new());
    let command = under(release(1, NEW), granted(A, NEW, until_us));
    let shown = run(&mut gate, &mut world, vec![command], 2, World::complete);
    assert_eq!(shown.restarts(), [(1, 1), (1, 5)]);
    world.complete(&shown.actions[1]);
    world.later(jump_us);
    let outcome = tick(&mut gate, &mut world, vec![]);
    (shown.decisions[0], outcome.state, outcome.reason)
}

#[test]
fn an_authorization_takes_any_end_above_the_clock_and_the_wave_admits_up_to_it() {
    let loop_us = World::new().now_us;
    let wall_us = 1_798_000_000_000_000;
    let year_us = 24 * 365 * HOUR_US;
    assert_eq!(
        behind(loop_us + HOUR_US, HOUR_US),
        (Decision::Accepted, State::Held, Some(Reason::Authorization)),
        "an hour on the loop's clock ends in an hour"
    );
    assert_eq!(
        behind(wall_us + HOUR_US, 50 * year_us),
        (Decision::Accepted, State::Admitting, None),
        "18 an hour on the wall clock stands fifty years on"
    );
    assert_eq!(
        behind(u64::MAX, 500 * year_us),
        (Decision::Accepted, State::Admitting, None),
        "19 the largest end stands five hundred years on"
    );
}

#[test]
fn a_target_that_every_host_reports_restarts_each_shard_of_the_color_onto_its_present_build() {
    let (mut gate, mut world) = (gate(), World::new());
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, OLD))],
        12,
        onto_old,
    );
    assert_eq!(shown.decisions, [Decision::Accepted]);
    assert_eq!(shown.restarts(), [(1, 1), (1, 5), (2, 2)]);
    assert_eq!(shown.last(), (State::Done, None));
    assert!(
        world
            .hosts
            .values()
            .all(|hosted| hosted.digest == Some(OLD))
    );
}

#[test]
fn a_restart_that_returns_on_the_present_build_halts_the_wave_at_the_progress_bound() {
    let (mut gate, mut world) = (gate(), World::new());
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        520,
        onto_old,
    );
    assert_eq!(shown.decisions, [Decision::Accepted]);
    assert_eq!(
        shown.restarts(),
        [(1, 1)],
        "21 the canary restarts and no host follows"
    );
    assert_eq!(
        shown.pairs,
        [
            (1, State::Admitting, None),
            (2, State::Verifying, Some(Reason::Canary)),
            (502, State::Halted, Some(Reason::ProgressUnverified)),
        ]
    );
    let canary = shown.actions[0].id;
    assert_eq!(
        gate.unreleased()
            .map(|action| action.id)
            .collect::<Vec<_>>(),
        [canary]
    );

    let (mut near, mut zone) = (super::gate(), World::new());
    let two = run(
        &mut near,
        &mut zone,
        vec![start(A, release(1, NEW))],
        3,
        World::complete,
    );
    assert_eq!(two.restarts(), [(1, 1), (1, 5), (2, 2)]);
    onto_old(&mut zone, &two.actions[2]);
    let neighbor = run(&mut near, &mut zone, vec![], 520, World::complete);
    assert_eq!(
        neighbor.restarts(),
        [],
        "the third restart returns on the present build"
    );
    assert_eq!(neighbor.last(), shown.last(), "both read the same pair");
    let third = two.actions[2].id;
    assert_eq!(
        near.unreleased()
            .map(|action| action.id)
            .collect::<Vec<_>>(),
        [third]
    );
    assert_eq!(zone.hosts[&host(1)].digest, Some(NEW));
    assert_eq!(world.hosts[&host(1)].digest, Some(OLD));
    let mended = run(
        &mut near,
        &mut zone,
        vec![Command::Abandon { id: third }, Command::Resume],
        4,
        World::complete,
    );
    assert_eq!(mended.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(
        mended.restarts(),
        [(2, 2)],
        "the installed id restarts the shard again"
    );
    assert_eq!(mended.last(), (State::Done, None));

    let ended = run(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: canary }, Command::Resume],
        2,
        World::complete,
    );
    assert_eq!(ended.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(ended.last(), (State::Verifying, Some(Reason::Canary)));
    assert_eq!(ended.restarts(), []);
    let again = run(
        &mut gate,
        &mut world,
        vec![start(A, release(2, NEW))],
        1,
        World::complete,
    );
    assert_eq!(again.decisions, [Decision::Accepted]);
    assert_eq!(
        again.restarts(),
        [(1, 1)],
        "another id restarts the canary's shard at its new tenure"
    );
}

#[test]
fn a_restart_that_returns_on_a_build_the_list_lacks_halts_the_wave_digest_behind_one_restart() {
    let (mut gate, mut world) = (gate(), World::new());
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        4,
        onto_third,
    );
    assert_eq!(shown.restarts(), [(1, 1)]);
    assert_eq!(
        shown.pairs,
        [
            (1, State::Admitting, None),
            (2, State::Halted, Some(Reason::Digest))
        ]
    );
}

#[test]
fn the_installed_id_takes_a_later_end_and_no_other_changed_field() {
    let current = FormatSet::current();
    let (mut gate, mut world) = (gate(), World::new());
    let first = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        1,
        World::complete,
    );
    assert_eq!(first.decisions, [Decision::Accepted]);
    let later = granted(A, NEW, 2_000_000_000);
    let longer = listed(
        1,
        NEW,
        vec![(OLD, current), (NEW, current), (THIRD, current)],
    );
    let configured = Release {
        configuration: [0x23; 32],
        ..release(1, NEW)
    };
    let ruled = Release {
        policy: 2,
        ..release(1, NEW)
    };
    let retargeted = listed(
        1,
        THIRD,
        vec![(OLD, current), (NEW, current), (THIRD, current)],
    );
    let refused = Decision::Refused(Reason::Authorization);
    let rows = [
        (
            "a later end alone",
            under(release(1, NEW), later),
            Decision::Accepted,
        ),
        ("22 one more format entry", under(longer, later), refused),
        (
            "23 another configuration digest",
            under(configured, later),
            refused,
        ),
        ("23 another policy number", under(ruled, later), refused),
        (
            "24 another target",
            under(retargeted, granted(A, THIRD, 2_000_000_000)),
            refused,
        ),
    ];
    for (change, command, decision) in rows {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, vec![command], 1, World::complete);
        assert_eq!(shown.decisions, [decision], "{change}");
    }
}

#[test]
fn a_wave_reads_neither_the_configuration_digest_nor_the_policy_number_of_its_release() {
    let wave = |release: Release| {
        let (mut gate, mut world) = (gate(), World::new());
        run(
            &mut gate,
            &mut world,
            vec![start(A, release)],
            12,
            World::complete,
        )
    };
    let plain = wave(release(1, NEW));
    let other = wave(Release {
        configuration: [0xEE; 32],
        policy: u32::MAX,
        ..release(1, NEW)
    });
    assert_eq!(other, plain);
    assert_eq!(plain.last(), (State::Done, None));
}

#[test]
fn another_id_for_the_same_target_restarts_each_shard_the_installed_id_verified() {
    let (mut gate, mut world) = (gate(), World::new());
    let first = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        12,
        World::complete,
    );
    assert_eq!(first.restarts(), [(1, 1), (1, 5), (2, 2)]);
    assert_eq!(first.last(), (State::Done, None));
    let (mut early, mut zone) = (gate.clone(), world.clone());
    let later = run(
        &mut early,
        &mut zone,
        vec![start(B, release(2, NEW))],
        1,
        World::complete,
    );
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    let second = run(
        &mut gate,
        &mut world,
        vec![start(A, release(2, NEW))],
        12,
        World::complete,
    );
    assert_eq!(second.decisions, [Decision::Accepted]);
    assert_eq!(
        second.restarts(),
        [(1, 1), (1, 5), (2, 2)],
        "25 each restarts a second time"
    );
    assert_eq!(second.last(), (State::Done, None));

    let (mut gate, mut world) = (super::gate(), World::new());
    let canary = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        1,
        World::complete,
    );
    assert_eq!(canary.restarts(), [(1, 1)]);
    world.complete(&canary.actions[0]);
    let swapped = run(
        &mut gate,
        &mut world,
        vec![start(A, release(2, NEW))],
        1,
        World::complete,
    );
    assert_eq!(swapped.decisions, [Decision::Accepted]);
    assert_eq!(
        swapped.restarts(),
        [(1, 1)],
        "the verified canary restarts again on the tick of the install"
    );
}

fn back(command: Command) -> Command {
    let Command::Start {
        release,
        authorization,
    } = command
    else {
        unreachable!()
    };
    Command::Rollback {
        release,
        authorization,
    }
}

#[test]
fn a_rollback_from_a_digest_halt_ahead_of_any_restart_restarts_each_shard_onto_its_present_build() {
    let current = FormatSet::current();
    let mut world = World::new();
    let quiet = world.hosts.get_mut(&host(3)).unwrap();
    quiet.digest = Some(THIRD);
    quiet.fresh = false;
    let mut gate = gate();
    run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        1,
        World::complete,
    );
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    let halted = run(&mut gate, &mut world, vec![], 1, World::complete);
    assert_eq!(halted.last(), (State::Halted, Some(Reason::Digest)));
    assert_eq!(halted.restarts(), []);

    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let home = back(start(A, listed(2, OLD, whole.clone())));
    let first = run(&mut gate, &mut world, vec![home], 12, onto_old);
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(first.restarts(), [(1, 1), (1, 5), (2, 2)]);
    assert_eq!(first.last(), (State::Done, None));
    let home = back(start(B, listed(2, OLD, whole)));
    let second = run(&mut gate, &mut world, vec![home], 12, onto_old);
    assert_eq!(second.decisions, [Decision::Accepted]);
    assert_eq!(second.restarts(), [(3, 3), (4, 4)]);
    assert_eq!(second.last(), (State::Done, None));
}

#[test]
fn a_start_of_the_installed_release_under_a_nearer_end_ends_a_far_authorization() {
    let (mut gate, mut world) = (gate(), World::new());
    let far = under(release(1, NEW), granted(A, NEW, u64::MAX));
    let shown = run(&mut gate, &mut world, vec![far], 1, World::complete);
    assert_eq!(shown.restarts(), [(1, 1)]);
    world.complete(&shown.actions[0]);
    let near = under(release(1, NEW), granted(A, NEW, world.now_us + STEP_US + 1));
    let renewed = run(&mut gate, &mut world, vec![near], 3, World::complete);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(
        renewed.pairs,
        [
            (1, State::Admitting, None),
            (2, State::Held, Some(Reason::Authorization)),
        ]
    );
    assert_eq!(renewed.restarts(), [(1, 5)]);
}

#[test]
fn a_resume_beside_a_refused_start_of_another_id_leaves_the_build_halt_latched() {
    let current = FormatSet::current();
    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let (mut gate, mut world) = (gate(), World::new());
    let shown = run(
        &mut gate,
        &mut world,
        vec![start(A, release(1, NEW))],
        2,
        onto_third,
    );
    assert_eq!(shown.last(), (State::Halted, Some(Reason::Digest)));
    let canary = shown.actions[0].id;
    let rows = [
        (
            "the other id lacks the digest too",
            vec![Command::Resume, start(A, release(2, NEW))],
            vec![Decision::Accepted, Decision::Refused(Reason::Digest)],
            (State::Halted, Some(Reason::Digest)),
        ),
        (
            "the canary of the installed id stands unreleased",
            vec![Command::Resume, start(A, listed(2, NEW, whole.clone()))],
            vec![Decision::Accepted, Decision::Refused(Reason::Busy)],
            (State::Halted, Some(Reason::Digest)),
        ),
        (
            "the canary is abandoned in the same batch",
            vec![
                Command::Abandon { id: canary },
                Command::Resume,
                start(A, listed(2, NEW, whole.clone())),
            ],
            vec![Decision::Accepted, Decision::Accepted, Decision::Accepted],
            (State::Admitting, None),
        ),
    ];
    for (row, commands, decisions, pair) in rows {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(shown.decisions, decisions, "{row}");
        assert_eq!(shown.last(), pair, "{row}");
    }
}

fn second_host_onto_third(world: &mut World, action: &Action) {
    match action.host == host(2) {
        true => onto(world, action, THIRD),
        false => world.complete(action),
    }
}

/// Halts a wave on the build its third restart returns on, turns that host's report stale and resumes. The wave
/// starts under the list `first` and meets the halt `reason`.
fn resume_on_a_stale_report(first: Vec<([u8; 32], FormatSet)>, reason: Reason) {
    let current = FormatSet::current();
    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let mut world = World::new();
    let fifth = Hosted {
        placement: placed(5, A),
        ..world.hosts[&host(1)].clone()
    };
    world.hosts.insert(host(5), fifth);
    world.put(sixth(5, 3));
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
        let resumed = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(resumed.decisions, decisions, "{row}");
        assert_eq!(resumed.last(), (State::Admitting, None), "{row}");
        assert_eq!(
            resumed.restarts(),
            [(5, 6)],
            "{row}: a host restarts beside the build the release refuses"
        );
        world.hosts.get_mut(&host(2)).unwrap().fresh = true;
        let fresh = run(&mut gate, &mut world, vec![], 1, World::complete);
        assert_eq!(fresh.last(), (State::Halted, Some(reason)), "{row}");
    }
}

#[test]
fn a_resume_while_the_offending_report_is_stale_clears_a_digest_halt_and_the_wave_admits_again() {
    let current = FormatSet::current();
    resume_on_a_stale_report(vec![(OLD, current), (NEW, current)], Reason::Digest);
}

#[test]
fn a_resume_while_the_offending_report_is_stale_clears_an_incompatible_halt_and_the_wave_admits_again()
 {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame).writes.1;
    let apart = set_with(Family::Frame, Versions::one(frame + 1));
    let first = vec![(OLD, current), (NEW, current), (THIRD, apart)];
    resume_on_a_stale_report(first, Reason::Incompatible);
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
