use super::*;
use crate::failover::report::Ended;

const TICK_US: u64 = 20;
const WINDOW_US: u64 = 3 * TICK_US;
const PROGRESS_US: u64 = 200 * TICK_US;
const HOLD_ALARM_US: u64 = 50 * TICK_US;
const BACK_TICKS: usize = 300;
const NOMINATED: usize = 7;
const REPAIR: usize = 10;
const ANSWERS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Label,
    Starting,
    Missing,
    Retiring,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Onset {
    Landing,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Stands,
    BackOnce,
    BackRecurs,
    Takeover,
    TakeoverKept,
    StandbyMoved,
    StandbyMovedOver,
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    hosts: u64,
    shape: Option<Shape>,
    onset: Onset,
    cap: u32,
    act: Act,
}

#[derive(Debug, Clone, Default)]
struct Read {
    forward_admitted: usize,
    forward_build: usize,
    forward_out: usize,
    forward_last: Option<(State, Option<Reason>)>,
    forward_ticks: usize,
    forward_done: usize,
    decisions: Vec<String>,
    accepted_at: Option<usize>,
    back_build: usize,
    back_clean: usize,
    first_build: Option<usize>,
    first_clean: Option<usize>,
    first_hosts: Vec<(usize, u64, bool)>,
    end_build: usize,
    end_out: usize,
    unserved: usize,
    back_last: Option<(State, Option<Reason>)>,
    alarm: Option<usize>,
    back_done: usize,
    done_at: Option<usize>,
    strikes: usize,
    mends: usize,
    takeovers: usize,
    moved: usize,
    answers: usize,
}

struct Run {
    plan: Plan,
    world: World,
    gate: Gate,
    out: BTreeMap<Shard, usize>,
    spared: BTreeSet<Shard>,
    faults: Vec<(usize, Shard)>,
    mends: Vec<(usize, Shard)>,
    takeovers: Vec<(usize, Shard)>,
    read: Read,
    onward: bool,
}

fn zone(hosts: u64) -> World {
    let mut world = World::new();
    let template = world.hosts[&host(1)].clone();
    world.hosts.clear();
    world.records.clear();
    world.entries.clear();
    world.states.clear();
    let half = hosts / 2;
    for number in 1..=hosts {
        let color = if number <= half { A } else { B };
        let hosted = Hosted {
            placement: placed(number as u32, color),
            ..template.clone()
        };
        world.hosts.insert(host(number), hosted);
    }
    for number in 1..=hosts {
        let standby = (number - 1 + half) % hosts + 1;
        world.put(shard_record(number as u32, number, Some(standby)));
    }
    world
}

fn starting(entry: &mut VolumeEntry) {
    entry.role = None;
    entry.tenure = None;
    entry.serving = None;
    entry.phase = Some(Phase::Starting);
    entry.ended = Some(Ended::Rerun);
    entry.served = None;
    entry.read_defects = None;
    entry.retention = None;
    entry.metadata = None;
    entry.hold = None;
    entry.checkpoint = None;
    entry.recovery.kind = None;
    entry.recovery.outcome = None;
}

fn due_now<T>(queue: &mut Vec<(usize, T)>, tick: usize) -> Vec<T> {
    let (now, later): (Vec<_>, Vec<_>) = std::mem::take(queue)
        .into_iter()
        .partition(|(at, _)| *at <= tick);
    *queue = later;
    now.into_iter().map(|(_, item)| item).collect()
}

fn pairs_of(world: &World, standby: Host) -> Vec<Shard> {
    (world.records.values())
        .filter(|record| record.standby == Some(standby) && record.owner != standby)
        .map(|record| record.shard)
        .collect()
}

fn on_build(world: &World, at: Host) -> bool {
    world.hosts[&at].digest == Some(NEW)
}

fn building(world: &World) -> usize {
    (world.hosts.keys())
        .filter(|at| on_build(world, **at))
        .count()
}

impl Run {
    fn new(plan: Plan) -> Self {
        let bounds = Bounds::new(
            plan.cap,
            1,
            WINDOW_US,
            PROGRESS_US,
            HOLD_ALARM_US,
            100,
            0,
            u64::MAX,
        )
        .unwrap();
        let mut gate = Gate::new(bounds);
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            plan,
            world: zone(plan.hosts),
            gate,
            out: BTreeMap::new(),
            spared: BTreeSet::new(),
            faults: Vec::new(),
            mends: Vec::new(),
            takeovers: Vec::new(),
            read: Read::default(),
            onward: false,
        }
    }

    fn strike(&mut self, at: Shard, now: usize) -> bool {
        let Some(shape) = self.plan.shape else {
            return false;
        };
        let record = self.world.records[&at];
        let beside = record.standby.filter(|standby| *standby != record.owner);
        let struck = beside.is_some_and(|standby| on_build(&self.world, standby));
        if !struck || self.out.contains_key(&at) || self.spared.contains(&at) {
            return false;
        }
        match shape {
            Shape::Label => {
                let entry = self.world.entries.get_mut(&at).unwrap();
                entry.withdrawal = Some(Withdrawal::Conflict);
                entry.serving = Some(Serving::Withdrawn);
            }
            Shape::Starting => starting(self.world.entries.get_mut(&at).unwrap()),
            Shape::Missing => self.world.unreported.push(at),
            Shape::Retiring => {
                starting(self.world.entries.get_mut(&at).unwrap());
                let row = (
                    ShardState::RetirementRequested,
                    Some(Blocker::RetirementRequested),
                );
                self.world.states.insert(at, row);
            }
        }
        self.out.insert(at, now);
        if matches!(self.plan.act, Act::Takeover | Act::TakeoverKept) {
            self.takeovers.push((now + NOMINATED, at));
        }
        true
    }

    fn mend(&mut self, at: Shard) -> bool {
        if self.out.remove(&at).is_none() {
            return false;
        }
        self.world.unreported.retain(|shard| *shard != at);
        let record = self.world.records.get_mut(&at).unwrap();
        record.attempts += 1;
        let record = *record;
        self.world.entries.insert(at, serving_entry(&record));
        self.world.states.insert(at, (ShardState::Protected, None));
        true
    }

    fn take_over(&mut self, at: Shard) -> bool {
        let record = self.world.records[&at];
        let taker = record.standby.filter(|standby| *standby != record.owner);
        let Some(taker) = taker.filter(|_| self.out.contains_key(&at)) else {
            return false;
        };
        self.out.remove(&at);
        self.world.unreported.retain(|shard| *shard != at);
        let mut taken = record;
        taken.owner = taker;
        taken.attempts += 1;
        taken.standby = (self.plan.act == Act::TakeoverKept).then_some(record.owner);
        self.world.put(taken);
        if taken.standby.is_none() {
            let row = (ShardState::NoCandidate, None);
            self.world.states.insert(at, row);
        }
        true
    }

    fn move_standby(&mut self, at: Shard) -> bool {
        let record = self.world.records[&at];
        let half = self.plan.hosts / 2;
        let free = |number: &u64| {
            let named = host(*number);
            !on_build(&self.world, named) && named != record.owner && record.standby != Some(named)
        };
        let (mut near, mut far) = (1..=half, half + 1..=self.plan.hosts);
        let found = match self.plan.act {
            Act::StandbyMovedOver => far.find(free).or_else(|| near.find(free)),
            _ => near.find(free).or_else(|| far.find(free)),
        };
        let Some(number) = found else {
            return false;
        };
        self.world.records.get_mut(&at).unwrap().standby = Some(host(number));
        true
    }

    fn events(&mut self, now: usize, backing: bool) {
        for at in due_now(&mut self.takeovers, now) {
            if self.take_over(at) {
                self.read.takeovers += 1;
            }
        }
        for at in due_now(&mut self.mends, now) {
            if !self.mend(at) {
                continue;
            }
            self.read.mends += 1;
            match self.plan.act {
                Act::BackOnce => {
                    self.spared.insert(at);
                }
                Act::BackRecurs => self.faults.push((now + 1, at)),
                _ => {}
            }
        }
        for at in due_now(&mut self.faults, now) {
            if !self.strike(at, now) {
                continue;
            }
            self.read.strikes += 1;
            if backing && self.plan.act == Act::BackRecurs {
                self.mends.push((now + REPAIR, at));
            }
        }
    }

    fn forward(&mut self) {
        let plan = self.plan;
        let mut commands = vec![start(A, release(1, NEW))];
        let mut landing: Vec<(usize, Action)> = Vec::new();
        let mut landed: Vec<Host> = Vec::new();
        let mut released: BTreeSet<Host> = BTreeSet::new();
        let (mut held, mut now) = (0, 0);
        while now < 12 * plan.hosts as usize + 400 {
            now += 1;
            self.world.later(TICK_US);
            for action in due_now(&mut landing, now) {
                self.world.complete(&action);
                landed.push(action.host);
                if plan.onset == Onset::Landing {
                    let pairs = pairs_of(&self.world, action.host);
                    self.faults
                        .extend(pairs.into_iter().map(|at| (now + 1, at)));
                }
            }
            self.events(now, false);
            let sent = std::mem::take(&mut commands);
            let outcome = tick(&mut self.gate, &mut self.world, sent);
            self.read.forward_admitted += outcome.admitted.len();
            landing.extend(outcome.admitted.iter().map(|action| (now + 1, *action)));
            self.read.forward_last = Some((outcome.state, outcome.reason));
            let unreleased: BTreeSet<Host> =
                self.gate.unreleased().map(|action| action.host).collect();
            let pending: BTreeSet<Host> = landing.iter().map(|(_, action)| action.host).collect();
            for at in &landed {
                if released.contains(at) || unreleased.contains(at) || pending.contains(at) {
                    continue;
                }
                released.insert(*at);
                if plan.onset == Onset::Release {
                    let pairs = pairs_of(&self.world, *at);
                    self.faults
                        .extend(pairs.into_iter().map(|at| (now + 1, at)));
                }
            }
            held = match outcome.state {
                State::Held => held + 1,
                _ => 0,
            };
            match outcome.state {
                State::Halted => break,
                State::Held if held >= 60 => break,
                State::Done if self.read.forward_done == 0 => {
                    self.read.forward_done = 1;
                    commands.push(start(B, release(1, NEW)));
                }
                State::Done => {
                    self.read.forward_done = 2;
                    break;
                }
                _ => {}
            }
        }
        self.read.forward_ticks = now;
        self.read.forward_build = building(&self.world);
        self.read.forward_out = self.out.len();
    }

    fn back(&mut self) {
        let plan = self.plan;
        let begin = self.read.forward_ticks;
        let onward = self.onward;
        let left = if onward { FIX } else { OLD };
        let rollback = move |color: Color| match onward {
            true => start(color, repair_release()),
            false => Command::Rollback {
                order: mint(),
                authorization: Authorization {
                    wave: Wave { zone: ZONE, color },
                    target: OLD,
                    until_us: 1_000_000_000,
                },
                release: release(2, OLD),
            },
        };
        let mut commands: Vec<Command> = Vec::new();
        if self.read.forward_last.map(|last| last.0) == Some(State::Halted) {
            let ids: Vec<ExitOperation> = self.gate.unreleased().map(|action| action.id).collect();
            commands.extend(ids.into_iter().map(|id| Command::Abandon { id }));
        }
        commands.push(rollback(A));
        if matches!(plan.act, Act::BackOnce | Act::BackRecurs) {
            let outs: Vec<Shard> = self.out.keys().copied().collect();
            let due = outs.into_iter().enumerate();
            self.mends
                .extend(due.map(|(place, at)| (begin + REPAIR + place, at)));
        }
        let mut landing: Vec<(usize, Action)> = Vec::new();
        let mut done = 0;
        let mut installed: Option<usize> = None;
        let mut answer: Option<usize> = None;
        for step in 1..=BACK_TICKS {
            let now = begin + step;
            self.world.later(TICK_US);
            for action in due_now(&mut landing, now) {
                self.world.complete(&action);
                self.world.hosts.get_mut(&action.host).unwrap().digest = Some(left);
            }
            let moves = matches!(plan.act, Act::StandbyMoved | Act::StandbyMovedOver);
            if moves && step == REPAIR {
                let outs: Vec<Shard> = self.out.keys().copied().collect();
                for at in outs {
                    if self.move_standby(at) {
                        self.read.moved += 1;
                    }
                }
            }
            self.events(now, true);
            if answer == Some(step) {
                answer = None;
                self.read.answers += 1;
                let ids: Vec<ExitOperation> =
                    self.gate.unreleased().map(|action| action.id).collect();
                commands.extend(ids.into_iter().map(|id| Command::Abandon { id }));
                commands.push(match self.read.accepted_at {
                    Some(_) => resumption(),
                    None => rollback(A),
                });
            }
            let sent = std::mem::take(&mut commands);
            let asked = !sent.is_empty();
            let rolls = (sent.iter())
                .any(|command| matches!(command, Command::Rollback { .. } | Command::Start { .. }));
            let outcome = tick(&mut self.gate, &mut self.world, sent);
            if asked {
                let said: Vec<String> = outcome.decisions.iter().map(brief).collect();
                self.read
                    .decisions
                    .push(format!("{step}:{}", said.join(",")));
                let accepted = outcome.decisions.last() == Some(&Decision::Accepted);
                if accepted && rolls {
                    self.read.accepted_at.get_or_insert(step);
                    installed = Some(step);
                } else if rolls && step < 6 && done == 0 {
                    if answered() > 0 {
                        let ids: Vec<ExitOperation> =
                            self.gate.unreleased().map(|action| action.id).collect();
                        commands.extend(ids.into_iter().map(|id| Command::Abandon { id }));
                    }
                    commands.push(rollback(A));
                }
            }
            let halted = outcome.state == State::Halted && answer.is_none();
            if halted && commands.is_empty() && self.read.answers < answered() {
                answer = Some(step + REPAIR);
            }
            for action in &outcome.admitted {
                let build = on_build(&self.world, action.host);
                let (count, first) = match build {
                    true => (&mut self.read.back_build, &mut self.read.first_build),
                    false => (&mut self.read.back_clean, &mut self.read.first_clean),
                };
                *count += 1;
                first.get_or_insert(step);
                if self.read.first_hosts.len() < 6 {
                    let row = (step, action.host.get(), build);
                    self.read.first_hosts.push(row);
                }
            }
            landing.extend(outcome.admitted.iter().map(|action| (now + 1, *action)));
            self.read.back_last = Some((outcome.state, outcome.reason));
            if outcome.hold_alarm {
                self.read.alarm.get_or_insert(step);
            }
            self.read.unserved += self.out.len();
            if outcome.state == State::Done && installed.is_some_and(|at| step > at) {
                installed = None;
                done += 1;
                if done == 1 {
                    commands.push(rollback(B));
                } else {
                    self.read.done_at = Some(step);
                    break;
                }
            }
        }
        self.read.back_done = done;
        self.read.end_build = building(&self.world);
        self.read.end_out = self.out.len();
    }
}

fn brief(decision: &Decision) -> String {
    match decision {
        Decision::Accepted => "Accepted".to_owned(),
        Decision::Admitted(_) => "Admitted".to_owned(),
        Decision::Refused(reason) => format!("Refused({reason:?})"),
    }
}

fn journey(plan: Plan) -> Read {
    let mut run = Run::new(plan);
    run.forward();
    run.back();
    run.read
}

fn named() -> String {
    std::env::var("WAY_BACK_GATE").unwrap_or_else(|_| "main".to_owned())
}

fn row(plan: Plan, read: &Read) {
    marked("WB", plan, read);
}

fn marked(mark: &str, plan: Plan, read: &Read) {
    let (forward, back) = (read.forward_last.unwrap(), read.back_last.unwrap());
    println!(
        "{mark}|{}|n={}|{:?}|{:?}|cap={}|{:?}|fwd={}/{}/{}/{:?}/{:?}/t={}/done={}|cmd={}|acc@{:?}|back={}/{}|first={:?}/{:?}|hosts={:?}|end={}/{}|unserved={}|{:?}/{:?}|alarm@{:?}|done={}@{:?}|strikes={}|mends={}|takeovers={}|moved={}|answers={}",
        named(),
        plan.hosts,
        plan.shape,
        plan.onset,
        plan.cap,
        plan.act,
        read.forward_admitted,
        read.forward_build,
        read.forward_out,
        forward.0,
        forward.1,
        read.forward_ticks,
        read.forward_done,
        read.decisions.join(";"),
        read.accepted_at,
        read.back_build,
        read.back_clean,
        read.first_build,
        read.first_clean,
        read.first_hosts,
        read.end_build,
        read.end_out,
        read.unserved,
        back.0,
        back.1,
        read.alarm,
        read.back_done,
        read.done_at,
        read.strikes,
        read.mends,
        read.takeovers,
        read.moved,
        read.answers,
    );
}

const SHAPES: [Shape; 4] = [
    Shape::Label,
    Shape::Starting,
    Shape::Missing,
    Shape::Retiring,
];
const ACTS: [Act; 7] = [
    Act::Stands,
    Act::BackOnce,
    Act::BackRecurs,
    Act::Takeover,
    Act::TakeoverKept,
    Act::StandbyMoved,
    Act::StandbyMovedOver,
];

fn sound(hosts: u64, cap: u32) -> Plan {
    Plan {
        hosts,
        shape: None,
        onset: Onset::Landing,
        cap,
        act: Act::Stands,
    }
}

fn part_w(hosts: u64) {
    for cap in [1, 3] {
        let plan = sound(hosts, cap);
        row(plan, &journey(plan));
        for shape in SHAPES {
            for onset in [Onset::Landing, Onset::Release] {
                for act in ACTS {
                    let plan = Plan {
                        shape: Some(shape),
                        onset,
                        act,
                        ..plan
                    };
                    row(plan, &journey(plan));
                }
            }
        }
    }
}

#[test]
fn part_w_prints_each_way_back_of_8_hosts() {
    part_w(8);
}

#[test]
fn part_w_prints_each_way_back_of_24_hosts() {
    part_w(24);
}

#[test]
fn part_w_prints_each_way_back_of_96_hosts() {
    part_w(96);
}

fn struck(hosts: u64, shape: Shape, act: Act) -> (Plan, Read) {
    let plan = Plan {
        shape: Some(shape),
        onset: Onset::Release,
        act,
        ..sound(hosts, 1)
    };
    (plan, journey(plan))
}

#[test]
fn control_a_rollback_behind_a_wave_with_no_fault_returns_every_host_and_reads_done() {
    for hosts in [8, 96] {
        let read = journey(sound(hosts, 1));
        assert_eq!(read.forward_done, 2, "premise: both colors read done");
        assert_eq!(
            read.forward_build, hosts as usize,
            "premise: every host runs the target"
        );
        assert_eq!(
            (read.end_build, read.back_done, read.end_out),
            (0, 2, 0),
            "{hosts} hosts: the way back ended {:?}",
            read.back_last
        );
    }
}

#[test]
fn control_once_each_owner_is_back_and_stays_the_rollback_returns_every_host() {
    for hosts in [8, 96] {
        for shape in [Shape::Starting, Shape::Missing] {
            let (_, read) = struck(hosts, shape, Act::BackOnce);
            assert!(read.forward_out > 0, "premise: the build took an owner out");
            assert_eq!(
                (read.end_build, read.back_done, read.end_out),
                (0, 2, 0),
                "{hosts} hosts, {shape:?}: the way back ended {:?}",
                read.back_last
            );
        }
    }
}

fn returns_a_host_of_the_build(shape: Shape) {
    for hosts in [8, 96] {
        let (_, read) = struck(hosts, shape, Act::Stands);
        assert!(
            read.forward_build > 0 && read.forward_out > 0,
            "premise: the build took an owner out"
        );
        assert!(
            read.accepted_at.is_some(),
            "premise: the gate accepted the rollback: {:?}",
            read.decisions
        );
        assert!(
            read.back_build > 0,
            "{hosts} hosts, {shape:?}: in {BACK_TICKS} ticks behind an accepted rollback the gate restarted none of the {} hosts that run the build the rollback leaves and {} hosts that never ran it; it ended {:?} with {} shards that no host serves",
            read.forward_build,
            read.back_clean,
            read.back_last.unwrap(),
            read.end_out,
        );
    }
}

#[test]
fn a_rollback_restarts_a_host_of_the_build_it_leaves_beside_an_owner_that_starts_again_without_end()
{
    returns_a_host_of_the_build(Shape::Starting);
}

#[test]
fn a_rollback_restarts_a_host_of_the_build_it_leaves_beside_an_owner_whose_host_seals_no_entry() {
    returns_a_host_of_the_build(Shape::Missing);
}

#[test]
fn a_rollback_restarts_a_host_of_the_build_it_leaves_beside_an_owner_whose_row_requests_its_retirement()
 {
    returns_a_host_of_the_build(Shape::Retiring);
}

fn answered() -> usize {
    match std::env::var_os("WAY_BACK_ANSWERS") {
        Some(_) => ANSWERS,
        None => 0,
    }
}

type Last = (State, Option<Reason>);

fn handed(plan: Plan) -> (Read, Vec<String>, Option<Last>) {
    let mut run = Run::new(plan);
    run.forward();
    let begin = run.read.forward_ticks;
    let moved = (run.world.hosts.keys().copied()).find(|at| on_build(&run.world, *at));
    let Some(record) = moved.and_then(|at| {
        let mut owned = run.world.records.values();
        owned.find(|record| record.owner == at).copied()
    }) else {
        return (run.read, Vec::new(), None);
    };
    let handoff = Command::Handoff {
        id: operation(0x77),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
    };
    run.world.later(TICK_US);
    run.events(begin + 1, true);
    let outcome = tick(&mut run.gate, &mut run.world, vec![handoff]);
    let said = outcome.decisions.iter().map(brief).collect();
    (run.read, said, Some((outcome.state, outcome.reason)))
}

#[test]
fn part_w_prints_the_handoff_of_a_shard_that_a_host_of_the_build_owns() {
    for hosts in [8, 96] {
        let shapes = [None].into_iter().chain(SHAPES.map(Some));
        for shape in shapes {
            let plan = Plan {
                shape,
                onset: Onset::Release,
                ..sound(hosts, 1)
            };
            let (read, said, last) = handed(plan);
            println!(
                "WH|{}|n={hosts}|{shape:?}|fwd={}/{}/{}|handoff={said:?}|{last:?}",
                named(),
                read.forward_admitted,
                read.forward_build,
                read.forward_out,
            );
        }
    }
}

const FIX: [u8; 32] = [0x2F; 32];

fn repair_release() -> Release {
    let current = FormatSet::current();
    Release {
        formats: vec![(OLD, current), (NEW, current), (FIX, current)],
        ..release(3, FIX)
    }
}

fn journey_on(plan: Plan) -> Read {
    let mut run = Run::new(plan);
    run.onward = true;
    run.forward();
    run.back();
    run.read
}

#[test]
fn part_w_prints_a_repair_release_in_the_place_of_the_rollback() {
    for hosts in [8, 96] {
        let plan = sound(hosts, 1);
        marked("WF", plan, &journey_on(plan));
        for shape in SHAPES {
            for act in [Act::Stands, Act::BackOnce] {
                let plan = Plan {
                    shape: Some(shape),
                    onset: Onset::Release,
                    act,
                    ..plan
                };
                marked("WF", plan, &journey_on(plan));
            }
        }
    }
}
