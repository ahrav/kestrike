//! These probes exercise release waves in zones that include hosts with single-reach shards.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::OnceLock;

use super::*;
use crate::failover::records::Reach;
use crate::failover::report::Hold;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// `Present` forces [`in_place`] to return `false` even when `OUTSIDE_WAVE_IN_PLACE` selects another form.
    Present,
    /// A single-reach record whose `standby` is `None` and whose shard reads `Protected` passes the standby check.
    Stated,
    /// `EveryRecord` relaxes the reach, standby, and state requirements of `Stated`.
    EveryRecord,
    /// `EveryState` relaxes the state requirement of `Stated`.
    EveryState,
}

thread_local! {
    static FORM: Cell<Option<Form>> = const { Cell::new(None) };
}

fn named() -> Option<Form> {
    static READ: OnceLock<Option<Form>> = OnceLock::new();
    *READ.get_or_init(|| {
        let value = std::env::var_os("OUTSIDE_WAVE_IN_PLACE")?;
        Some(match value.to_str() {
            Some("1" | "stated") => Form::Stated,
            Some("every-record") => Form::EveryRecord,
            Some("every-state") => Form::EveryState,
            _ => panic!("OUTSIDE_WAVE_IN_PLACE names no form of the probe rule: {value:?}"),
        })
    })
}

/// The form set by [`under`] takes precedence over the form named by `OUTSIDE_WAVE_IN_PLACE`, except that a
/// named `EveryRecord` or `EveryState` replaces a set `Stated`.
pub(crate) fn in_place(fact: &ShardFact<'_>, record: &ShardRecord) -> bool {
    let single = record.reach != Reach::Shared && record.standby.is_none();
    let form = match (FORM.with(Cell::get), named()) {
        (Some(Form::Stated), Some(planted @ (Form::EveryRecord | Form::EveryState))) => {
            Some(planted)
        }
        (set, named) => set.or(named),
    };
    match form {
        None | Some(Form::Present) => false,
        Some(Form::Stated) => single && fact.state == ShardState::Protected,
        Some(Form::EveryRecord) => true,
        Some(Form::EveryState) => single,
    }
}

pub(crate) fn standby_or_in_place(
    fact: &ShardFact<'_>,
    record: &ShardRecord,
    observation: &Observation<'_>,
) -> Result<(), Reason> {
    match in_place(fact, record) {
        true => Ok(()),
        false => crate::failover::rollout::grade::standby_of(fact, record, observation).map(|_| ()),
    }
}

fn under<T>(form: Form, f: impl FnOnce() -> T) -> T {
    let before = FORM.with(|cell| cell.replace(Some(form)));
    let out = f();
    FORM.with(|cell| cell.set(before));
    out
}

/// A zone: `pairs` hosts of each color that each own one shard of shared reach and stand by for their partner of
/// the other color, then `local_a` hosts of color A and `local_b` of color B that each own one shard of `reach`.
#[derive(Debug, Clone, Copy)]
struct Shape {
    pairs: u64,
    local_a: u64,
    local_b: u64,
    reach: Reach,
}

fn hosted(number: u64, color: Color) -> Hosted {
    Hosted {
        placement: placed(number as u32, color),
        digest: Some(OLD),
        boot: 1,
        sequence: 1,
        fresh: true,
        reported: true,
        recovery: Gauge::known(0, 1),
    }
}

fn local(number: u32, owner: u64, reach: Reach) -> ShardRecord {
    ShardRecord {
        reach,
        spare: None,
        active: volume(&format!("vol-{:x}", 0x1000 + number)),
        ..shard_record(number, owner, None)
    }
}

fn zone(shape: Shape) -> World {
    let mut world = World::new();
    world.hosts.clear();
    world.records.clear();
    world.states.clear();
    world.entries.clear();
    for at in 1..=shape.pairs {
        let (a, b) = (at, shape.pairs + at);
        world.hosts.insert(host(a), hosted(a, A));
        world.hosts.insert(host(b), hosted(b, B));
        world.put(shard_record(a as u32, a, Some(b)));
        world.put(shard_record(b as u32, b, Some(a)));
    }
    let colors = (0..shape.local_a)
        .map(|_| A)
        .chain((0..shape.local_b).map(|_| B));
    for (number, color) in (2 * shape.pairs + 1..).zip(colors) {
        world.hosts.insert(host(number), hosted(number, color));
        world.put(local(number as u32, number, shape.reach));
    }
    world
}

#[derive(Debug, Clone, Copy, Default)]
struct Script {
    /// `(tick, host)`: an operator restarts `host` on `NEW` before `tick`.
    by_hand: Option<(usize, u64)>,
    /// After an admitted action on `held` completes, its shard enters `Hold::Held` and clears `serving`.
    held: Option<u64>,
    resumes: Option<u64>,
    early: Option<usize>,
    /// `takes` counts the ticks from an action's admission to its completion; zero reads as one.
    takes: usize,
}

#[derive(Debug, Default)]
struct Run {
    order: Vec<(u64, u32)>,
    reads: Vec<(State, Option<Reason>)>,
    decisions: Vec<(usize, Decision)>,
    done: Vec<usize>,
    flying: usize,
    unreleased: usize,
    /// `dark` records the peak number of pending actions after each tick's admissions.
    dark: usize,
    alarm: Option<usize>,
}

impl Run {
    fn restarted(&self) -> BTreeSet<u64> {
        self.order.iter().map(|&(host, _)| host).collect()
    }

    fn last(&self) -> (State, Option<Reason>) {
        *self.reads.last().unwrap()
    }
}

fn by_hand(world: &mut World, number: u64) {
    let owned: Vec<ShardRecord> = (world.records.values())
        .filter(|record| record.owner == host(number))
        .copied()
        .collect();
    for record in owned {
        world.complete(&Action {
            id: operation(0xEE),
            host: record.owner,
            shard: (record.shard, record.generation, record.attempts),
            volume: record.active,
            kind: ActionKind::Restart {
                release: 1,
                digest: NEW,
            },
            seen: None,
            admitted_us: world.now_us,
            retry: 0,
        });
    }
}

/// `wave` sends release 1 `Start` commands for A on tick 0 and B on the tick after A reports `Done`.
/// `script.early` can add an earlier B command. If the loop runs another iteration, `wave` completes the pending
/// actions before calling `tick`.
fn wave(world: &mut World, gate: &mut Gate, ticks: usize, step_us: u64, script: Script) -> Run {
    let mut run = Run::default();
    let mut pending: Vec<(usize, Action)> = Vec::new();
    let mut commands = vec![start(A, release(1, NEW))];
    let mut color = A;
    for at in 0..ticks {
        world.later(step_us);
        let due: Vec<Action> = (pending.iter())
            .filter(|&&(due, _)| due <= at)
            .map(|&(_, action)| action)
            .collect();
        pending.retain(|&(due, _)| due > at);
        for action in due {
            if script.resumes == Some(action.host.get()) {
                let status = ExitStatus::Resumed(Resume::Standby);
                world.entry(action.shard.0.get()).exit = exit(action.id, status);
                continue;
            }
            world.complete(&action);
            if script.held == Some(action.host.get()) {
                let entry = world.entry(action.shard.0.get());
                entry.hold = Some(Hold::Held);
                entry.serving = None;
            }
        }
        if let Some((_, number)) = script.by_hand.filter(|&(tick, _)| tick == at) {
            by_hand(world, number);
        }
        if script.early == Some(at) && color == A {
            commands.push(start(B, release(1, NEW)));
        }
        let outcome = tick(gate, world, std::mem::take(&mut commands));
        let decided = outcome.decisions.iter().map(|&decision| (at, decision));
        run.decisions.extend(decided);
        run.order.extend(admitted_pairs(&outcome));
        let due = at + script.takes.max(1);
        pending.extend(outcome.admitted.iter().map(|&action| (due, action)));
        run.dark = run.dark.max(pending.len());
        let observation = world.observation();
        run.flying = run.flying.max(gate.flight(&observation).hosts.len());
        run.unreleased = run.unreleased.max(gate.unreleased().count());
        if outcome.hold_alarm {
            run.alarm.get_or_insert(at);
        }
        run.reads.push((outcome.state, outcome.reason));
        if outcome.state == State::Done && color == A {
            run.done.push(at);
            color = B;
            commands.push(start(B, release(1, NEW)));
        } else if outcome.state == State::Done && run.done.len() == 1 {
            run.done.push(at);
        }
    }
    run
}

fn print(tag: &str, form: Form, shape: Shape, ticks: usize, run: &Run) {
    let Shape {
        pairs,
        local_a,
        local_b,
        reach,
    } = shape;
    let hosts = 2 * pairs + local_a + local_b;
    let locals = (run.restarted().iter())
        .filter(|&&number| number > 2 * pairs)
        .count();
    println!(
        "OUTSIDE_WAVE {tag} form={form:?} reach={reach:?} pairs={pairs} local_a={local_a} local_b={local_b} \
         hosts={hosts} ticks={ticks} admitted={} restarted={} locals_restarted={locals} last={:?} done={:?} \
         decisions={:?} flying={} unreleased={} dark={} alarm={:?} order={:?}",
        run.order.len(),
        run.restarted().len(),
        run.last(),
        run.done,
        run.decisions,
        run.flying,
        run.unreleased,
        run.dark,
        run.alarm,
        run.order,
    );
}

#[test]
fn outside_probe_a_wave_over_zones_with_single_reach_hosts() {
    if std::env::var_os("OUTSIDE_WAVE").is_none() {
        return;
    }
    let shapes = [
        (2, 0, 0),
        (2, 1, 0),
        (2, 0, 1),
        (2, 1, 1),
        (0, 1, 1),
        (0, 4, 4),
        (8, 1, 0),
        (8, 0, 1),
        (8, 8, 8),
        (32, 1, 0),
        (32, 32, 32),
        (0, 32, 32),
    ];
    for form in [Form::Present, Form::Stated] {
        for reach in [Reach::Instance, Reach::Attached] {
            for (pairs, local_a, local_b) in shapes {
                let shape = Shape {
                    pairs,
                    local_a,
                    local_b,
                    reach,
                };
                let ticks = 40 + 4 * (2 * pairs + local_a + local_b) as usize;
                let script = Script {
                    early: Some(ticks - 20),
                    ..Script::default()
                };
                let run = under(form, || {
                    wave(&mut zone(shape), &mut gate(), ticks, 20, script)
                });
                print("grid", form, shape, ticks, &run);
            }
        }
    }
}

fn small(pairs: u64, local_a: u64, local_b: u64) -> Shape {
    Shape {
        pairs,
        local_a,
        local_b,
        reach: Reach::Instance,
    }
}

#[test]
fn outside_probe_the_acts_beside_a_wave() {
    if std::env::var_os("OUTSIDE_WAVE").is_none() {
        return;
    }
    for form in [Form::Present, Form::Stated] {
        let shape = small(2, 1, 0);
        let script = Script {
            by_hand: Some((10, 5)),
            early: Some(40),
            ..Script::default()
        };
        let run = under(form, || wave(&mut zone(shape), &mut gate(), 60, 20, script));
        print("by-hand", form, shape, 60, &run);
        let shape = small(2, 2, 0);
        let script = Script {
            held: Some(5),
            ..Script::default()
        };
        let run = under(form, || wave(&mut zone(shape), &mut gate(), 60, 20, script));
        print("held", form, shape, 60, &run);
        let shape = small(2, 0, 0);
        let run = under(form, || {
            let mut world = zone(shape);
            world.put(local(9, 1, Reach::Instance));
            wave(&mut world, &mut gate(), 60, 20, Script::default())
        });
        print("mixed", form, shape, 60, &run);
        let run = under(form, || {
            let mut world = zone(shape);
            world.hosts.insert(host(9), hosted(9, Color(3)));
            world.put(local(9, 9, Reach::Instance));
            wave(&mut world, &mut gate(), 60, 20, Script::default())
        });
        print("third-color", form, shape, 60, &run);
    }
    let states = [
        ShardState::Protected,
        ShardState::Initial,
        ShardState::NoCandidate,
        ShardState::Closed,
        ShardState::OwnerUnknown,
        ShardState::VolumeImpaired,
        ShardState::LossUnconfirmed,
        ShardState::ReplacementExhausted,
    ];
    for form in [Form::Present, Form::Stated, Form::EveryState] {
        for state in states {
            let shape = small(0, 1, 0);
            let run = under(form, || {
                let mut world = zone(shape);
                world.states.insert(shard(1), (state, None));
                wave(&mut world, &mut gate(), 20, 20, Script::default())
            });
            println!(
                "OUTSIDE_WAVE state form={form:?} state={state:?} admitted={} last={:?}",
                run.order.len(),
                run.last(),
            );
        }
    }
    for (step_us, takes) in [(20, 1), (20, 4), (20, 16), (1, 1), (1, 4), (1, 16), (1, 64)] {
        for cap in [1, 2, 4, 8] {
            let shape = small(0, 16, 16);
            let run = under(Form::Stated, || {
                let script = Script {
                    takes,
                    ..Script::default()
                };
                let mut gate = super::rules::gate_with(cap, cap);
                wave(&mut zone(shape), &mut gate, 1_400, step_us, script)
            });
            println!(
                "OUTSIDE_WAVE caps step_us={step_us} takes={takes} cap={cap} admitted={} last={:?} done={:?} \
                 flying={} unreleased={} dark={}",
                run.order.len(),
                run.last(),
                run.done,
                run.flying,
                run.unreleased,
                run.dark,
            );
        }
    }
}

const HELD: (State, Option<Reason>) = (State::Held, Some(Reason::NoStandby));

fn digest_of(world: &World, number: u64) -> Option<[u8; 32]> {
    world.hosts[&host(number)].digest
}

#[test]
fn a_wave_restarts_no_host_that_owns_a_single_reach_shard_and_the_next_color_waits_on_it() {
    for reach in [Reach::Instance, Reach::Attached] {
        let shape = Shape {
            reach,
            ..small(2, 1, 0)
        };
        let script = Script {
            early: Some(40),
            ..Script::default()
        };
        let mut world = zone(shape);
        let run = under(Form::Present, || {
            wave(&mut world, &mut gate(), 300, 20, script)
        });
        assert_eq!(run.order, [(1, 1), (2, 2)], "{reach:?}");
        assert_eq!(run.last(), HELD, "{reach:?}");
        assert_eq!(run.done, Vec::<usize>::new(), "{reach:?}");
        let refused = (40, Decision::Refused(Reason::Order));
        assert_eq!(run.decisions, [(0, Decision::Accepted), refused]);
        assert_eq!(run.alarm, Some(252), "{reach:?}");
        let builds = [1, 2, 3, 4, 5].map(|number| digest_of(&world, number));
        let (new, old) = (Some(NEW), Some(OLD));
        assert_eq!(builds, [new, new, old, old, old], "{reach:?}");
    }
}

#[test]
fn a_single_reach_shard_in_the_last_color_leaves_the_release_held() {
    let run = under(Form::Present, || {
        wave(
            &mut zone(small(2, 0, 1)),
            &mut gate(),
            60,
            20,
            Script::default(),
        )
    });
    assert_eq!(run.order, [(1, 1), (2, 2), (3, 3), (4, 4)]);
    assert_eq!((run.done.as_slice(), run.last()), (&[2][..], HELD));
}

#[test]
fn a_host_that_owns_a_shard_of_each_reach_is_restarted_for_neither() {
    let run = under(Form::Present, || {
        let mut world = zone(small(2, 0, 0));
        world.put(local(9, 1, Reach::Instance));
        wave(&mut world, &mut gate(), 60, 20, Script::default())
    });
    assert_eq!((run.order.as_slice(), run.last()), (&[(2, 2)][..], HELD));
}

#[test]
fn a_restart_by_hand_of_a_single_reach_host_completes_no_member_and_halts_nothing() {
    let script = Script {
        by_hand: Some((10, 5)),
        ..Script::default()
    };
    let (mut world, mut gate) = (zone(small(2, 1, 0)), gate());
    let run = under(Form::Present, || {
        wave(&mut world, &mut gate, 60, 20, script)
    });
    assert_eq!(digest_of(&world, 5), Some(NEW));
    assert_eq!(world.records[&shard(5)].attempts, 3);
    assert_eq!(
        (run.order.as_slice(), run.last()),
        (&[(1, 1), (2, 2)][..], HELD)
    );
    assert_eq!((run.done.len(), gate.halt()), (0, None));
}

#[test]
fn a_color_that_the_release_omits_keeps_its_single_reach_host_out_of_the_wave() {
    let mut world = zone(small(2, 0, 0));
    world.hosts.insert(host(9), hosted(9, Color(3)));
    world.put(local(9, 9, Reach::Instance));
    let run = under(Form::Present, || {
        wave(&mut world, &mut gate(), 60, 20, Script::default())
    });
    assert_eq!(run.order, [(1, 1), (2, 2), (3, 3), (4, 4)]);
    assert_eq!(
        (run.done.as_slice(), run.last()),
        (&[2, 5][..], (State::Done, None))
    );
    assert_eq!(digest_of(&world, 9), Some(OLD));
}

#[test]
fn under_the_probe_rule_a_wave_restarts_each_single_reach_host_once_under_the_caps() {
    for reach in [Reach::Instance, Reach::Attached] {
        let shape = Shape {
            reach,
            ..small(2, 1, 1)
        };
        let mut world = zone(shape);
        let run = under(Form::Stated, || {
            wave(&mut world, &mut gate(), 60, 20, Script::default())
        });
        let order = [(1, 1), (2, 2), (5, 5), (3, 3), (4, 4), (6, 6)];
        assert_eq!(run.order, order, "{reach:?}");
        assert_eq!(
            (run.done.as_slice(), run.last()),
            (&[3, 7][..], (State::Done, None))
        );
        assert_eq!(
            (run.flying, run.unreleased, run.dark),
            (1, 1, 1),
            "{reach:?}"
        );
        assert!((1..=6).all(|number| digest_of(&world, number) == Some(NEW)));
    }
    let run = under(Form::Stated, || {
        wave(
            &mut zone(small(0, 4, 4)),
            &mut gate(),
            60,
            20,
            Script::default(),
        )
    });
    assert_eq!((run.order.len(), run.done.as_slice()), (8, &[4, 9][..]));
}

#[test]
fn under_the_probe_rule_a_held_start_halts_the_wave_at_its_host() {
    let script = Script {
        held: Some(5),
        ..Script::default()
    };
    let (mut world, mut gate) = (zone(small(2, 2, 0)), gate());
    let run = under(Form::Stated, || wave(&mut world, &mut gate, 60, 20, script));
    assert_eq!(run.order, [(1, 1), (2, 2), (5, 5)]);
    let halted = (State::Halted, Some(Reason::RestartRefused));
    assert_eq!(
        (run.last(), gate.halt()),
        (halted, Some(Reason::RestartRefused))
    );
    assert_eq!((run.dark, digest_of(&world, 6)), (1, Some(OLD)));
}

#[test]
fn the_probe_rule_passes_a_single_reach_record_of_a_protected_shard_alone() {
    let others = [
        ShardState::Initial,
        ShardState::NoCandidate,
        ShardState::Closed,
        ShardState::OwnerUnknown,
        ShardState::VolumeImpaired,
        ShardState::LossUnconfirmed,
        ShardState::ReplacementExhausted,
    ];
    for state in others {
        let run = under(Form::Stated, || {
            let mut world = zone(small(0, 1, 0));
            world.states.insert(shard(1), (state, None));
            wave(&mut world, &mut gate(), 20, 20, Script::default())
        });
        assert_eq!((run.order.len(), run.last()), (0, HELD), "{state:?}");
    }
    let run = under(Form::Stated, || {
        let mut world = zone(small(1, 0, 0));
        world.records.get_mut(&shard(1)).unwrap().standby = None;
        wave(&mut world, &mut gate(), 20, 20, Script::default())
    });
    assert_eq!((run.order.len(), run.last()), (0, HELD), "shared reach");
}

#[test]
fn under_the_probe_rule_a_host_restarted_by_hand_is_restarted_again() {
    let script = Script {
        by_hand: Some((0, 5)),
        ..Script::default()
    };
    let mut world = zone(small(2, 1, 0));
    let run = under(Form::Stated, || {
        wave(&mut world, &mut gate(), 60, 20, script)
    });
    assert!(run.order.contains(&(5, 5)), "{:?}", run.order);
    assert_eq!(
        (world.records[&shard(5)].attempts, run.last()),
        (4, (State::Done, None))
    );
}

#[test]
fn under_the_probe_rule_the_host_cap_bounds_the_single_reach_hosts_dark_at_once() {
    for (cap, done) in [(1, [256, 513]), (4, [82, 150])] {
        let script = Script {
            takes: 16,
            ..Script::default()
        };
        let run = under(Form::Stated, || {
            let mut gate = super::rules::gate_with(cap, cap);
            wave(&mut zone(small(0, 16, 16)), &mut gate, 600, 20, script)
        });
        assert_eq!(
            (run.done.as_slice(), run.dark),
            (&done[..], cap as usize),
            "{cap}"
        );
        assert_eq!(run.flying, cap as usize, "{cap}");
    }
}

#[test]
fn a_host_that_no_wave_restarts_holds_each_later_release_to_its_build_s_formats() {
    const NEWER: [u8; 32] = [0x2F; 32];
    let current = FormatSet::current();
    let mut rows = Family::ALL.map(|family| current.versions(family));
    rows[Family::VolumeRecord as usize] = Versions {
        reads: (2, 2),
        writes: (2, 2),
    };
    let early = FormatSet::new(rows).unwrap();
    let later = [(NEW, current), (NEWER, current)];
    let cases = [
        (None, Decision::Refused(Reason::Digest)),
        (Some(early), Decision::Refused(Reason::Incompatible)),
        (Some(current), Decision::Accepted),
    ];
    for (listed, decision) in cases {
        let mut world = zone(small(2, 0, 0));
        world.hosts.insert(host(9), hosted(9, Color(3)));
        world.put(local(9, 9, Reach::Instance));
        let mut gate = gate();
        let run = under(Form::Present, || {
            wave(&mut world, &mut gate, 20, 20, Script::default())
        });
        assert_eq!(run.last(), (State::Done, None));
        let formats = (listed.map(|set| (OLD, set)).into_iter())
            .chain(later)
            .collect();
        let next = Release {
            formats,
            ..release(2, NEWER)
        };
        world.later(20);
        let outcome = tick(&mut gate, &mut world, vec![start(A, next)]);
        assert_eq!(outcome.decisions, [decision], "{listed:?}");
    }
}

#[test]
fn under_the_probe_rule_an_owner_that_resumes_for_its_standby_halts_the_wave_at_its_retry() {
    let script = Script {
        resumes: Some(5),
        ..Script::default()
    };
    let (mut world, mut gate) = (zone(small(2, 2, 0)), gate());
    let run = under(Form::Stated, || wave(&mut world, &mut gate, 60, 20, script));
    assert_eq!(run.order, [(1, 1), (2, 2), (5, 5), (5, 5)]);
    let halted = (State::Halted, Some(Reason::ResumedTwice));
    assert_eq!(
        (run.last(), gate.halt()),
        (halted, Some(Reason::ResumedTwice))
    );
    assert_eq!(
        [5, 6].map(|number| digest_of(&world, number)),
        [Some(OLD); 2]
    );
}

fn complete_toward(world: &mut World, action: &Action) {
    world.complete(action);
    if let ActionKind::Restart { digest, .. } = action.kind {
        world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
    }
}

#[test]
fn under_the_probe_rule_a_rollback_restarts_each_host_but_the_one_whose_start_is_held() {
    let script = Script {
        held: Some(5),
        ..Script::default()
    };
    let (mut world, mut gate) = (zone(small(2, 2, 0)), gate());
    let (decisions, order, last) = under(Form::Stated, || {
        let run = wave(&mut world, &mut gate, 20, 20, script);
        assert_eq!(run.last(), (State::Halted, Some(Reason::RestartRefused)));
        let authorization = Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: OLD,
            until_us: u64::MAX,
        };
        let release = release(2, OLD);
        let held: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
        let refused = tick(
            &mut gate,
            &mut world,
            vec![rollback(release.clone(), authorization)],
        );
        assert_eq!(refused.decisions, [Decision::Refused(Reason::Busy)]);
        let abandon = held.iter().map(|&id| Command::Abandon { id });
        let mut commands: Vec<Command> =
            abandon.chain([rollback(release, authorization)]).collect();
        let (mut decisions, mut order) = (Vec::new(), Vec::new());
        let mut pending: Vec<Action> = Vec::new();
        let mut last = (State::Idle, None);
        for _ in 0..40 {
            world.later(20);
            for action in pending.drain(..) {
                complete_toward(&mut world, &action);
            }
            let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
            decisions.extend(outcome.decisions.iter().copied());
            order.extend(admitted_pairs(&outcome));
            pending.extend(outcome.admitted.iter().copied());
            last = (outcome.state, outcome.reason);
        }
        (decisions, order, last)
    });
    assert_eq!(decisions, [Decision::Accepted; 2]);
    assert_eq!(order, [(1, 1), (2, 2), (6, 6)]);
    assert_eq!(last, (State::Held, Some(Reason::OwnerNotServing)));
    let builds = [1, 2, 5, 6].map(|number| digest_of(&world, number));
    assert_eq!(builds, [Some(OLD), Some(OLD), Some(NEW), Some(OLD)]);
}

fn rollback(release: Release, authorization: Authorization) -> Command {
    Command::Rollback {
        authorization,
        release,
    }
}
