use super::complete::{crowd, removal, take_over};
use super::rules::{handoff, logged};
use super::*;
use crate::failover::records::VolumeState;
use crate::failover::report::Restart;
use crate::failover::sim::on_threads;

const SEEDS: u64 = 160;
const STEPS: usize = 28;
const LONG: u64 = 6_000;
const FIRST: &str = "the first gate";
const REOPENED: &str = "the gate of a reopen ahead of its first tick";
const UNREAD: &str = "the first gate, behind an open that presumes its halt";
const WAITING: &str = "the gate of a reopen in its rebuild wait, with the rows it holds unreleased";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Start {
        rollback: bool,
        later: bool,
        release: u64,
        near: bool,
    },
    Handoff {
        at: u32,
        copy: bool,
    },
    Resume,
    Copy(usize),
    Abandon(usize),
    Complete {
        row: usize,
        full: bool,
    },
    Cold(usize),
    Refuse(usize),
    Overtake(usize),
    InPlace(usize),
    Clear(u32),
    Take {
        at: u32,
        owner: u64,
    },
    Omit(u32),
    Silence {
        at: u32,
        standby: bool,
    },
    Retire(u32),
    Stale(u64),
    List,
    Alarm(bool),
    Hold(bool),
    Crowd(bool),
    Removed(u32),
    Cancelled(usize),
    Linger(bool),
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    crowded: bool,
    logged: usize,
    presumed: bool,
    late: bool,
}

struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn step(draw: &mut Draw, crowded: bool) -> Step {
    let at = 1 + draw.below(6) as u32;
    let row = draw.below(4) as usize;
    match draw.below(100) {
        0..=11 => Step::Start {
            rollback: draw.below(4) == 0,
            later: draw.below(3) == 0,
            release: 1 + draw.below(5) / 4,
            near: false,
        },
        12..=13 | 30..=31 => Step::Copy(row),
        14..=25 => Step::Handoff {
            at,
            copy: draw.below(5) == 0,
        },
        26..=29 => Step::Resume,
        32..=37 => Step::Abandon(row),
        38..=57 => Step::Complete {
            row,
            full: draw.below(4) != 0,
        },
        58..=59 => Step::Refuse(row),
        60..=61 => Step::Overtake(row),
        62..=68 => Step::InPlace(row),
        69..=72 => Step::Clear(at),
        73..=76 => Step::Take {
            at,
            owner: 1 + draw.below(4),
        },
        77..=79 => Step::Omit(at),
        80 => Step::Silence {
            at,
            standby: draw.below(2) == 0,
        },
        81 => Step::Retire(at),
        82 => Step::Stale(1 + draw.below(4)),
        83 => Step::List,
        84..=87 => Step::Alarm(draw.below(2) == 0),
        88..=93 if crowded => Step::Crowd(draw.below(3) != 0),
        94..=95 => Step::Removed(at),
        88..=89 => Step::Cold(row),
        90..=91 => Step::Cancelled(row),
        96 => Step::Linger(at.is_multiple_of(2)),
        97..=99 => Step::Hold(draw.below(2) == 0),
        _ => Step::Wait,
    }
}

type Timed = (Step, u64, Option<usize>);

fn opening(seed: u64, crowded: bool) -> (usize, Vec<Timed>) {
    let handoff = |at: u32| Step::Handoff { at, copy: false };
    let complete = |row: usize| Step::Complete { row, full: true };
    let install = |rollback: bool| Step::Start {
        rollback,
        later: false,
        release: 1,
        near: false,
    };
    let renew = |rollback: bool| Step::Start {
        rollback,
        later: false,
        release: 1,
        near: true,
    };
    let take = |at: u32| Step::Take { at, owner: 4 };
    let silence = |standby: bool| Step::Silence { at: 5, standby };
    let even = |steps: Vec<Step>| steps.into_iter().map(|step| (step, 20, None)).collect();
    let (logged, mut steps): (usize, Vec<Timed>) = match seed % 8 {
        _ if crowded => (
            0,
            even(vec![
                handoff(1),
                Step::Alarm(true),
                Step::Crowd(true),
                complete(0),
                Step::Crowd(false),
                Step::Alarm(false),
                Step::Resume,
            ]),
        ),
        1 => (
            0,
            even(vec![
                handoff(1),
                Step::Alarm(true),
                Step::Alarm(false),
                Step::Omit(1),
                Step::List,
                complete(0),
                Step::Resume,
            ]),
        ),
        2 => (
            0,
            even(vec![
                install(false),
                Step::Alarm(true),
                take(2),
                Step::Alarm(false),
                Step::Resume,
            ]),
        ),
        3 => (0, even(vec![Step::Omit(5), silence(true), handoff(3)])),
        4 if late(seed) => (
            0,
            vec![
                (handoff(1), 40, None),
                (complete(0), 1, None),
                (Step::Resume, 1, None),
            ],
        ),
        4 => (
            0,
            even(vec![
                Step::Omit(5),
                Step::Retire(5),
                Step::Stale(4),
                silence(false),
                handoff(3),
            ]),
        ),
        5 => (
            2,
            vec![
                (Step::InPlace(2), 1, None),
                (Step::Wait, 20, None),
                (Step::Resume, 20, None),
                (handoff(6), 20, None),
                (install(false), 20, None),
                (Step::Wait, 20, None),
                (install(true), 1, None),
            ],
        ),
        6 => (
            0,
            even(vec![Step::Wait, Step::Omit(6), take(6), Step::List]),
        ),
        7 => (
            3,
            vec![
                (install(true), 1, None),
                (Step::Omit(6), 20, None),
                (complete(2), 120, None),
                (complete(1), 20, None),
                (complete(0), 20, None),
                (Step::List, 120, None),
                (handoff(5), 20, None),
            ],
        ),
        0 if seed % 16 == 8 => (
            0,
            even(vec![
                handoff(1),
                Step::Alarm(true),
                Step::Overtake(0),
                Step::Alarm(false),
                Step::Resume,
            ]),
        ),
        0 if seed.is_multiple_of(32) => (
            0,
            even(vec![
                install(false),
                renew(false),
                renew(true),
                Step::Alarm(true),
                Step::Alarm(false),
                Step::Copy(0),
                Step::Copy(2),
                Step::Resume,
                Step::Copy(2),
            ]),
        ),
        0 if seed % 32 == 16 => (
            0,
            vec![
                (handoff(1), 120, None),
                (Step::Abandon(0), 20, None),
                (Step::Cancelled(0), 20, None),
                (Step::Clear(1), 20, None),
            ],
        ),
        _ => return (seed as usize / 8 % 4, Vec::new()),
    };
    if crowded {
        steps[0].1 = 40;
        steps[1].2 = Some(0);
    } else if seed % 8 == 1 {
        steps[0].1 = 40;
        steps[4].2 = Some(0);
    }
    (logged, steps)
}

fn late(seed: u64) -> bool {
    seed % 16 == 4
}

fn history(seed: u64) -> (Shape, Vec<Timed>) {
    let mut draw = Draw(seed);
    let crowded = seed % 16 == 15;
    let (logged, mut timed) = opening(seed, crowded);
    let shape = Shape {
        crowded,
        logged,
        presumed: seed % 16 == 8,
        late: late(seed),
    };
    let steps = if crowded { STEPS / 3 } else { STEPS };
    let spans = [1, 20, 20, 120];
    let span = |draw: &mut Draw| match draw.below(64) {
        0..=3 => LONG,
        short => spans[short as usize % 4],
    };
    let left = |draw: &mut Draw| (draw.below(10) == 0).then(|| draw.below(3) as usize);
    while timed.len() < steps {
        let step = step(&mut draw, crowded);
        timed.push((step, span(&mut draw), left(&mut draw)));
    }
    (shape, timed)
}

type Answer = (
    TickOutcome,
    Vec<(ExitOperation, Result<(), Reason>)>,
    Option<Reason>,
);

fn answer(
    gate: &mut Gate,
    observation: &Observation<'_>,
    commands: Vec<Command>,
    late: bool,
) -> Answer {
    let outcome = gate.tick(observation, commands);
    let unreleased: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
    let delivered: Vec<(ExitOperation, Result<(), Reason>)> = (unreleased.into_iter())
        .map(|id| (id, gate.deliverable(id, observation)))
        .collect();
    for (id, answer) in &delivered {
        let admitted = outcome.admitted.iter().any(|action| action.id == *id);
        if answer.is_ok() && !(late && admitted) {
            gate.sent(*id);
        }
    }
    (outcome, delivered, gate.halt())
}

struct Pair {
    born: usize,
    of: &'static str,
    kept: Gate,
    successor: Gate,
}

fn succeed(
    source: &Gate,
    bounds: Bounds,
    now_us: u64,
    log: Vec<Action>,
    unread: Option<Order>,
) -> Result<(Gate, Gate), RebuildError> {
    let moves: Vec<(Host, MoveId)> = (source.host_moves())
        .map(|moving| (moving.host, moving.id))
        .collect();
    let mut kept = source.clone().parted(now_us);
    let mut successor = Gate::new(bounds);
    if let Some(floor) = unread {
        kept.presume(floor);
        successor.presume(floor);
    }
    kept.rebuild(log.clone(), moves.clone(), None, now_us)?;
    successor.rebuild(log, moves, source.handover(), now_us)?;
    if unread.is_some() {
        kept.presume_sent();
    }
    Ok((kept, successor))
}

fn unreleased_ids(gate: &Gate) -> Vec<ExitOperation> {
    gate.unreleased().map(|row| row.id).collect()
}

fn logged_without(source: &Gate, left: Option<usize>) -> Vec<Action> {
    let mut log = source.logged();
    if let Some(row) = left.filter(|_| !log.is_empty()) {
        log.remove(row % log.len());
    }
    log
}

/// The caller pairs snapshots one tick apart in both orders. `skewed` expects the combined rebuild to report
/// `Conflict(row.id)` for the first conflicting row in `log`, or to succeed if all rows match. After a refusal
/// it expects an unchanged gate and a successful rebuild from `log` alone, and returns the pair that takes
/// `record` with an empty log.
fn skewed(
    record: &Gate,
    log: Vec<Action>,
    bounds: Bounds,
    now_us: u64,
) -> Result<Option<(Gate, Gate)>, String> {
    let ids = |gate: &Gate| -> Vec<ExitOperation> { gate.unreleased().map(|row| row.id).collect() };
    let held = |row: &Action| {
        let mut parted = record.clone().parted(now_us);
        let before = ids(&parted);
        parted.rebuild([*row], [], None, now_us).is_ok() && ids(&parted) == before
    };
    let foreign = log.iter().find(|row| !held(row)).map(|row| row.id);
    let mut gate = Gate::new(bounds);
    let untouched = format!("{gate:?}");
    let rebuilt = gate.rebuild(log.clone(), [], record.handover(), now_us);
    let expected = foreign.map_or(Ok(()), |id| Err(RebuildError::Conflict(id)));
    if rebuilt != expected {
        return Err(format!("the rebuild reads {rebuilt:?} for {expected:?}"));
    }
    if foreign.is_none() {
        return Ok(None);
    }
    if format!("{gate:?}") != untouched {
        return Err("the refused rebuild changed the gate".to_owned());
    }
    let mut alone = Gate::new(bounds);
    let by_log = alone.rebuild(log.clone(), [], None, now_us);
    let logged: Vec<ExitOperation> = log.iter().map(|row| row.id).collect();
    if (by_log, ids(&alone), alone.halt()) != (Ok(()), logged, None) {
        return Err(format!("the log alone reads {by_log:?}"));
    }
    let taken = succeed(record, bounds, now_us, Vec::new(), None);
    taken
        .map(Some)
        .map_err(|error| format!("the record alone reads {error:?}"))
}

fn reopened(
    source: &Gate,
    bounds: Bounds,
    now_us: u64,
    left: usize,
) -> Result<Option<Gate>, RebuildError> {
    let mut log = source.logged();
    if source.halt().is_none() || log.is_empty() {
        return Ok(None);
    }
    log.remove(left % log.len());
    let moves: Vec<(Host, MoveId)> = (source.host_moves())
        .map(|moving| (moving.host, moving.id))
        .collect();
    let mut gate = Gate::succeeding(bounds, source);
    gate.rebuild(log, moves, None, now_us)?;
    Ok(Some(gate))
}

struct Run {
    world: World,
    extra: Vec<Shard>,
    admitted: Vec<Action>,
    last: Option<Command>,
    ids: u8,
    ordered: Vec<Command>,
    floor: Order,
}

impl Run {
    fn next(&mut self) -> Order {
        self.floor = mint();
        self.floor
    }

    fn sent(&mut self, command: Command) -> Vec<Command> {
        self.ordered.push(command.clone());
        vec![command]
    }

    fn commands(&mut self, step: Step, gate: &Gate) -> Vec<Command> {
        let rows: Vec<Action> = gate.unreleased().copied().collect();
        let pick = |row: usize| (!rows.is_empty()).then(|| rows[row % rows.len()]);
        let world = &mut self.world;
        match step {
            Step::Start {
                rollback,
                later,
                release: id,
                near,
            } => {
                let color = if later { B } else { A };
                let life_us = if near { 60_000 } else { 100_000 };
                let authorization = Authorization {
                    wave: Wave { zone: ZONE, color },
                    target: NEW,
                    until_us: world.now_us + life_us,
                };
                let release = release(id, NEW);
                let order = self.next();
                return self.sent(match rollback {
                    true => Command::Rollback {
                        order,
                        release,
                        authorization,
                    },
                    false => Command::Start {
                        order,
                        release,
                        authorization,
                    },
                });
            }
            Step::Handoff { at, copy } => {
                self.ids = self.ids % 200 + 1;
                let fresh = handoff(world, at, self.ids);
                let command = self.last.clone().filter(|_| copy).unwrap_or(fresh);
                self.last = Some(command.clone());
                return vec![command];
            }
            Step::Resume => {
                let order = self.next();
                return self.sent(Command::Resume { order });
            }
            Step::Copy(row) => {
                let sent = &self.ordered;
                let copy = (!sent.is_empty()).then(|| sent[row % sent.len()].clone());
                return copy.into_iter().collect();
            }
            Step::Abandon(row) => {
                let known = &self.admitted;
                let id = (!known.is_empty()).then(|| known[row % known.len()].id);
                return id.map(|id| Command::Abandon { id }).into_iter().collect();
            }
            Step::Complete { row, full } => {
                if let Some(action) = pick(row) {
                    world.complete(&action);
                    if !full && action.release().is_some() {
                        world.records.get_mut(&action.shard.0).unwrap().checkpoint = None;
                    }
                }
            }
            Step::Cold(row) => {
                if let Some(action) = pick(row) {
                    world.complete(&action);
                    world.entry(action.shard.0.get()).retention = None;
                }
            }
            Step::Refuse(row) => {
                if let Some(action) = pick(row).filter(|action| action.release().is_none()) {
                    let refused = ExitStatus::Restarting(Restart::TransferRefused);
                    world.entry(action.shard.0.get()).exit = exit(action.id, refused);
                }
            }
            Step::Overtake(row) => {
                if let Some(action) = pick(row).filter(|action| action.release().is_none()) {
                    world.hosts.get_mut(&action.host).unwrap().schema = 10;
                    let overtaken = ExitStatus::Overtaken;
                    world.entry(action.shard.0.get()).exit = exit(action.id, overtaken);
                }
            }
            Step::InPlace(row) => {
                if let Some(action) = pick(row) {
                    world.entry(action.shard.0.get()).exit = exit(action.id, resumed());
                }
            }
            Step::Clear(at) => world.entry(at).exit = None,
            Step::Take { at, owner } => take_over(world, at, owner),
            Step::Omit(at) => world.omitted.push(shard(at)),
            Step::Silence { at, standby } => {
                world.unreported.push(shard(at));
                if standby {
                    world.unlisted.push(shard(at));
                }
            }
            Step::Retire(at) => world.entry(at).volume_state = Some(VolumeState::Retired),
            Step::Stale(number) => world.hosts.get_mut(&host(number)).unwrap().fresh = false,
            Step::List => world.omitted.clear(),
            Step::Alarm(raised) => world.inputs.store_alarm = raised,
            Step::Hold(raised) => world.inputs.operator = raised,
            Step::Crowd(omitted) => match omitted {
                true => world.omitted.clone_from(&self.extra),
                false => world.omitted.clear(),
            },
            Step::Removed(at) => return vec![removal(world, at)],
            Step::Cancelled(row) => {
                let known = &self.admitted;
                if let Some(action) = (!known.is_empty()).then(|| known[row % known.len()]) {
                    resumed_in_place(world, &action, cancel_identity(action.id));
                }
            }
            Step::Linger(waiting) => {
                let status = match waiting {
                    true => ExitStatus::Waiting,
                    false => ExitStatus::Withdrawn,
                };
                if let Some((_, left)) = world.departed.last_mut() {
                    left.exit = left.exit.map(|exit| Exit { status, ..exit });
                }
            }
            Step::Wait => {}
        }
        Vec::new()
    }
}

#[derive(Default)]
struct Seen {
    latched: Vec<Reason>,
    reopens: usize,
}

fn run(shape: Shape, steps: &[Timed], seen: &mut Seen) -> Option<String> {
    let bounds = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 30, u64::MAX).unwrap();
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let extra = match shape.crowded {
        true => crowd(&mut world),
        false => Vec::new(),
    };
    let mut log: Vec<Action> = ([(71, 1), (72, 2), (73, 5)].iter())
        .take(shape.logged)
        .map(|&(id, at)| logged(&world, id, at))
        .collect();
    let second = log.split_off(log.len().min(2));
    let mut gate = Gate::new(bounds);
    if shape.presumed {
        gate.presume(Order::of(RUN_S, 0));
    }
    gate.rebuild(log, [], None, world.now_us).unwrap();
    gate.rebuild(second, [], None, world.now_us).unwrap();
    let mut run = Run {
        world,
        extra,
        admitted: Vec::new(),
        last: None,
        ids: 0,
        ordered: Vec::new(),
        floor: Order::of(RUN_S, 0),
    };
    let mut pairs: Vec<Pair> = Vec::new();
    for (at, &(step, span, left)) in steps.iter().enumerate() {
        run.world.later(span);
        let commands = run.commands(step, &gate);
        let observation = run.world.observation();
        let earlier = gate.clone();
        let (outcome, _, halt) = answer(&mut gate, &observation, commands.clone(), shape.late);
        (seen.latched).extend(halt.filter(|reason| !seen.latched.contains(reason)));
        run.admitted.extend(&outcome.admitted);
        for pair in &mut pairs {
            let kept = answer(&mut pair.kept, &observation, commands.clone(), shape.late);
            let successor = answer(
                &mut pair.successor,
                &observation,
                commands.clone(),
                shape.late,
            );
            if kept != successor {
                let (born, of) = (pair.born, pair.of);
                return Some(format!(
                    "the successor made of {of} behind step {born} answers step {at}, {step:?}, as\n\
                     {successor:?}\nand the gate it replaced as\n{kept:?}"
                ));
            }
        }
        let now_us = observation.now_us;
        for (record, log, order) in [(&earlier, &gate, "ahead of"), (&gate, &earlier, "behind")] {
            match skewed(record, log.logged(), bounds, now_us) {
                Ok(taken) => pairs.extend(taken.map(|(kept, successor)| Pair {
                    born: at,
                    of: "the record of a refused pair",
                    kept,
                    successor,
                })),
                Err(found) => {
                    return Some(format!(
                        "the record and the log one tick {order} it at step {at}: {found}"
                    ));
                }
            }
        }
        let ticked = (pairs.iter())
            .find(|pair| pair.born + 1 == at && pair.of == FIRST)
            .map(|pair| pair.successor.clone());
        let mut sources = vec![(FIRST, gate.clone(), left, None)];
        if at % 3 == 0 {
            sources.push((UNREAD, gate.clone(), None, Some(run.floor)));
        }
        sources.extend(ticked.map(|gate| ("a successor behind its first tick", gate, None, None)));
        match left.map(|left| reopened(&gate, bounds, now_us, left)) {
            Some(Ok(reopen)) => {
                seen.reopens += usize::from(reopen.is_some());
                let halted = reopen.is_some();
                sources.extend(reopen.map(|gate| (REOPENED, gate, None, None)));
                let waiting = halted.then(|| Gate::succeeding(bounds, &gate));
                sources.extend(waiting.map(|gate| (WAITING, gate, None, None)));
            }
            Some(Err(error)) => {
                return Some(format!(
                    "the first rebuild behind a reopen at step {at} is refused {error:?}"
                ));
            }
            None => {}
        }
        let mut unticked = None;
        for (of, source, left, unread) in sources {
            match succeed(
                &source,
                bounds,
                now_us,
                logged_without(&source, left),
                unread,
            ) {
                Ok((kept, successor)) => {
                    if of == WAITING && unreleased_ids(&successor) != unreleased_ids(&source) {
                        return Some(format!(
                            "the record of a reopen's rebuild wait behind step {at}, taken with the \
                             rows it holds unreleased, ends a row"
                        ));
                    }
                    unticked = unticked.or((of == FIRST).then(|| successor.clone()));
                    pairs.push(Pair {
                        born: at,
                        of,
                        kept,
                        successor,
                    });
                }
                Err(error) => {
                    return Some(format!(
                        "the record and the log of {of} behind step {at} are refused {error:?}"
                    ));
                }
            }
        }
        if let Some(source) = unticked {
            match succeed(&source, bounds, now_us, source.logged(), None) {
                Ok((kept, successor)) => pairs.push(Pair {
                    born: at,
                    of: "a successor ahead of its first tick",
                    kept,
                    successor,
                }),
                Err(error) => {
                    return Some(format!(
                        "the record of a successor made behind step {at} is refused {error:?}"
                    ));
                }
            }
        }
    }
    None
}

fn shrunk(shape: Shape, steps: Vec<Timed>, found: String) -> (Vec<Timed>, String) {
    let (mut steps, mut found) = (steps, found);
    loop {
        let before = steps.len();
        for at in (0..steps.len()).rev() {
            let mut fewer = steps.clone();
            fewer.remove(at);
            if let Some(again) = run(shape, &fewer, &mut Seen::default()) {
                (steps, found) = (fewer, again);
            }
        }
        if steps.len() == before {
            return (steps, found);
        }
    }
}

/// `run` answers `pair.kept` and `pair.successor` from one `observation`, so a gate and its successor share one clock.
#[test]
fn a_successor_made_from_a_gate_s_record_behind_any_tick_answers_as_that_gate_from_then_on() {
    let _memory = crate::host::plan::tests::holding_mib(640);
    on_threads(SEEDS as usize, |seed| {
        let seed = seed as u64;
        let (shape, steps) = history(seed);
        let mut seen = Seen::default();
        if let Some(found) = run(shape, &steps, &mut seen) {
            let (steps, found) = shrunk(shape, steps, found);
            panic!(
                "seed {seed}, {shape:?}, shrunk to {} steps {steps:?}:\n{found}",
                steps.len()
            );
        }
        let scripted = shape.crowded || seed % 8 == 1;
        assert!(
            !scripted || seen.reopens > 0,
            "seed {seed}: the scripted halt has no reopen over it"
        );
    });
}

#[test]
fn a_gate_latches_the_reason_halted_only_where_its_open_presumed_the_halt() {
    let _memory = crate::host::plan::tests::holding_mib(640);
    let (mut presumed, mut read) = (Vec::new(), Vec::new());
    let runs = on_threads(SEEDS as usize, |seed| {
        let seed = seed as u64;
        let (shape, steps) = history(seed);
        let mut seen = Seen::default();
        assert_eq!(run(shape, &steps, &mut seen), None, "seed {seed}");
        (shape.presumed, seen.latched)
    });
    for (halted, reasons) in runs {
        let latched = match halted {
            true => &mut presumed,
            false => &mut read,
        };
        latched.extend(reasons);
    }
    assert!(presumed.contains(&Reason::Halted), "{presumed:?}");
    for reason in [Reason::StoreRegression, Reason::Takeover] {
        assert!(read.contains(&reason), "{reason:?}: {read:?}");
    }
    assert!(!read.contains(&Reason::Halted), "{read:?}");
}
