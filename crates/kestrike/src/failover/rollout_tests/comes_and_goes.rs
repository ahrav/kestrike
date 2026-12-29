use super::*;
use crate::failover::report::Ended;

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const WINDOW: u64 = 10 * S;
const PROGRESS: u64 = 900 * S;
const HOLD_ALARM: u64 = 300 * S;
const RETRY: u64 = 30 * S;
const BACK_TICKS: usize = 300;
const ALARM_STOOD: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beat {
    Own,
    Off,
    Loose,
    Step,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strike {
    Sound,
    Stands,
    Beside { life: u64, dark: u64, beat: Beat },
    Rolls { every: u64 },
    Wave { life: u64, dark: u64 },
    Lone { every: u64 },
    Reruns,
    Chance { ends: u64, draw: u64 },
    Sick { every: u64 },
    WaveReruns { life: u64, dark: u64 },
    Stall { at: u64, every: u64, fault: bool },
    Earlier { life: u64, dark: u64 },
    Sickly { life: u64, dark: u64 },
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    hosts: u64,
    cap: u32,
    old: bool,
    per: u64,
    strike: Strike,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Up { opened_us: u64 },
    Down { until_us: u64 },
}

#[derive(Debug, Clone, Default)]
struct Read {
    forward_build: usize,
    forward_last: Option<(State, Option<Reason>)>,
    forward_ticks: usize,
    forward_done: usize,
    forward_alarm: Option<usize>,
    forward_halt: Option<Reason>,
    held_most: usize,
    ends: usize,
    ends_most: usize,
    struck: usize,
    dark_most: usize,
    dark_us: u64,
    forward_dark_us: u64,
    forward_dark: usize,
    decisions: Vec<String>,
    accepted_at: Option<usize>,
    back_build: usize,
    back_clean: usize,
    back_last_build: Option<usize>,
    back_last: Option<(State, Option<Reason>)>,
    back_alarm: Option<usize>,
    back_done: usize,
    done_at: Option<usize>,
    end_build: usize,
    end_dark: usize,
    answers: usize,
}

struct Run {
    plan: Plan,
    world: World,
    gate: Gate,
    origin_us: u64,
    owners: BTreeMap<Shard, Owner>,
    since: BTreeMap<Host, u64>,
    back_since: BTreeMap<Host, u64>,
    ends: BTreeMap<Shard, usize>,
    read: Read,
    lone: u64,
}

fn zone(hosts: u64, per: u64) -> World {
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
        for lap in 0..per {
            let (near, place) = ((number - 1) / half, (number - 1) % half);
            let standby = (1 - near) * half + (place + lap) % half + 1;
            let at = (lap * hosts + number) as u32;
            world.put(shard_record(at, number, Some(standby)));
        }
    }
    world
}

fn lasting(mut command: Command) -> Command {
    if let Command::Start { authorization, .. } | Command::Rollback { authorization, .. } =
        &mut command
    {
        authorization.until_us = u64::MAX;
    }
    command
}

fn due_now<T>(queue: &mut Vec<(usize, T)>, tick: usize) -> Vec<T> {
    let (now, later): (Vec<_>, Vec<_>) = std::mem::take(queue)
        .into_iter()
        .partition(|(at, _)| *at <= tick);
    *queue = later;
    now.into_iter().map(|(_, item)| item).collect()
}

fn on_build(world: &World, at: Host) -> bool {
    world.hosts[&at].digest == Some(NEW)
}

fn building(world: &World) -> usize {
    (world.hosts.keys())
        .filter(|at| on_build(world, **at))
        .count()
}

fn brief(decision: &Decision) -> String {
    match decision {
        Decision::Accepted => "Accepted".to_owned(),
        Decision::Admitted(_) => "Admitted".to_owned(),
        Decision::Refused(reason) => format!("Refused({reason:?})"),
    }
}

impl Run {
    fn new(plan: Plan) -> Self {
        let bounds = Bounds::new(
            plan.cap,
            1,
            WINDOW,
            PROGRESS,
            HOLD_ALARM,
            RETRY,
            0,
            u64::MAX,
        )
        .unwrap();
        let mut gate = Gate::new(bounds);
        gate.rebuild([], [], None, 0).unwrap();
        let world = zone(plan.hosts, plan.per);
        let up = |at: &Shard| (*at, Owner::Up { opened_us: 0 });
        let owners = world.records.keys().map(up).collect();
        Self {
            plan,
            origin_us: world.now_us,
            world,
            gate,
            owners,
            since: BTreeMap::new(),
            back_since: BTreeMap::new(),
            ends: BTreeMap::new(),
            read: Read::default(),
            lone: 0,
        }
    }

    fn beside_since(&self, record: &ShardRecord) -> Option<u64> {
        let standby = record.standby.filter(|standby| *standby != record.owner)?;
        if self.plan.old && on_build(&self.world, record.owner) {
            return None;
        }
        self.since.get(&standby).copied()
    }

    fn end_us(&self, at: Shard, opened_us: u64) -> Option<u64> {
        let record = self.world.records[&at];
        match self.plan.strike {
            Strike::Sound | Strike::Lone { .. } | Strike::Chance { .. } | Strike::Sick { .. } => {
                None
            }
            Strike::Reruns => Some(opened_us + (300 + u64::from(at.get()) * 7 % 11 * 10) * S),
            Strike::Sickly { life, .. } => {
                if on_build(&self.world, record.owner) {
                    return None;
                }
                let first = u64::from(at.get()).wrapping_mul(2_654_435_761) % life;
                Some(match opened_us {
                    0 => self.origin_us + first,
                    opened_us => opened_us + life,
                })
            }
            Strike::Earlier { life, .. } => {
                let since = *self.back_since.get(&record.owner)?;
                Some(opened_us.max(since) + life)
            }
            Strike::Wave { life, .. } | Strike::WaveReruns { life, .. } => {
                let since = *self.since.get(&record.owner)?;
                Some(opened_us.max(since) + life)
            }
            Strike::Stall {
                at: tick, every, ..
            } => {
                let stall_us = self.origin_us + tick * TICK;
                let hit = u64::from(at.get()) % every == 0 && opened_us < stall_us;
                hit.then_some(stall_us)
            }
            Strike::Stands | Strike::Rolls { .. } => {
                let since = self.beside_since(&record)?;
                Some(opened_us.max(since) + TICK)
            }
            Strike::Beside {
                life,
                beat: Beat::Own,
                ..
            } => {
                let since = self.beside_since(&record)?;
                Some(opened_us.max(since) + life)
            }
            Strike::Beside {
                life,
                beat: Beat::Off,
                ..
            } => {
                let beside = record.standby.map_or(0, |standby| standby.get());
                let off = beside.wrapping_mul(2_654_435_761) % TICK;
                let since = self.beside_since(&record)? + off;
                Some(opened_us.max(since) + life)
            }
            Strike::Beside {
                life,
                beat: Beat::Loose,
                ..
            } => {
                let beside = record.standby.map_or(0, |standby| standby.get());
                let off = beside.wrapping_mul(2_654_435_761) % TICK;
                let since = self.beside_since(&record)? + off;
                let turn = self.ends.get(&at).copied().unwrap_or(0) as u64;
                let drawn = u64::from(at.get())
                    .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    .wrapping_add(turn.wrapping_mul(0xBF58_476D_1CE4_E5B9));
                let share = 75 + (drawn >> 33) % 51;
                Some(opened_us.max(since) + life * share / 100)
            }
            Strike::Beside {
                life,
                dark,
                beat: Beat::Step,
            } => {
                let from = opened_us.max(self.beside_since(&record)?);
                let period = life + dark;
                Some(from.saturating_sub(life).div_ceil(period) * period + life)
            }
        }
    }

    fn turn(&mut self, at: Shard) -> bool {
        let now_us = self.world.now_us;
        match self.owners[&at] {
            Owner::Up { opened_us } => {
                let due = self.end_us(at, opened_us);
                let Some(end_us) = due.filter(|end_us| *end_us <= now_us) else {
                    return false;
                };
                let until_us = match self.plan.strike {
                    Strike::Beside { dark, .. }
                    | Strike::Wave { dark, .. }
                    | Strike::WaveReruns { dark, .. } => end_us + dark,
                    Strike::Stall { .. } => end_us + 60 * S,
                    Strike::Earlier { dark, .. } | Strike::Sickly { dark, .. } => end_us + dark,
                    Strike::Rolls { every, .. } => end_us + every,
                    Strike::Reruns => end_us + TICK,
                    _ => u64::MAX,
                };
                self.world.unreported.push(at);
                self.owners.insert(at, Owner::Down { until_us });
                *self.ends.entry(at).or_default() += 1;
                if until_us != u64::MAX && !matches!(self.plan.strike, Strike::Rolls { .. }) {
                    self.read.dark_us += until_us - end_us;
                }
                true
            }
            Owner::Down { until_us } if until_us <= now_us => {
                let record = self.world.records.get_mut(&at).unwrap();
                record.attempts += 1;
                if let Strike::Rolls { every, .. } = self.plan.strike {
                    let until_us = until_us + every;
                    self.owners.insert(at, Owner::Down { until_us });
                    return true;
                }
                let own = matches!(
                    self.plan.strike,
                    Strike::Reruns
                        | Strike::Chance { .. }
                        | Strike::Sick { .. }
                        | Strike::WaveReruns { .. }
                        | Strike::Stall { .. }
                        | Strike::Earlier { .. }
                        | Strike::Sickly { .. }
                );
                if own {
                    let generation = record.generation.get() as u32;
                    record.checkpoint = Some(NamedCheckpoint {
                        session: session_of(generation, record.attempts * 2),
                        ..NamedCheckpoint::default()
                    });
                }
                let relabeled = std::env::var_os("CG_BESIDE_RERUN").is_some()
                    && matches!(self.plan.strike, Strike::Beside { .. });
                let ended = match self.plan.strike {
                    Strike::Reruns
                    | Strike::WaveReruns { .. }
                    | Strike::Stall { fault: false, .. } => Ended::Rerun,
                    _ if relabeled => Ended::Rerun,
                    _ => Ended::Fault,
                };
                let entry = VolumeEntry {
                    ended: Some(ended),
                    ..serving_entry(record)
                };
                self.world.entries.insert(at, entry);
                self.world.unreported.retain(|shard| *shard != at);
                self.owners.insert(
                    at,
                    Owner::Up {
                        opened_us: until_us,
                    },
                );
                true
            }
            Owner::Down { .. } => false,
        }
    }

    fn fell(&mut self, at: Shard, at_us: u64) {
        if matches!(self.owners[&at], Owner::Up { .. }) {
            let until_us = at_us + 5 * S;
            self.world.unreported.push(at);
            self.owners.insert(at, Owner::Down { until_us });
            *self.ends.entry(at).or_default() += 1;
        }
    }

    fn lone(&mut self) {
        let now_us = self.world.now_us;
        if let Strike::Chance { ends, draw } = self.plan.strike {
            let shards = self.plan.hosts * self.plan.per;
            for turn in self.lone..ends {
                let mut drawn = (draw * 1_000 + turn + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                drawn ^= drawn >> 29;
                drawn = drawn.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                drawn ^= drawn >> 32;
                let at_us = (1 + drawn % (self.plan.hosts + 2)) * TICK;
                if at_us <= now_us && at_us + TICK > now_us {
                    self.fell(shard(((drawn >> 16) % shards) as u32 + 1), at_us);
                }
            }
        }
        if let Strike::Sick { every } = self.plan.strike {
            while (self.lone + 1) * every <= now_us {
                self.lone += 1;
                let sick = host(self.plan.hosts / 2 + 1);
                let owned = |record: &&ShardRecord| record.owner == sick;
                let shards: Vec<Shard> = (self.world.records.values().filter(owned))
                    .map(|record| record.shard)
                    .collect();
                for at in shards {
                    self.fell(at, self.lone * every);
                }
            }
        }
        let Strike::Lone { every } = self.plan.strike else {
            return;
        };
        while (self.lone + 1) * every <= self.world.now_us {
            self.lone += 1;
            let drawn = self.lone.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
            let at = shard((drawn % self.plan.hosts) as u32 + 1);
            if matches!(self.owners[&at], Owner::Up { .. }) {
                let until_us = self.lone * every + 5 * S;
                self.world.unreported.push(at);
                self.owners.insert(at, Owner::Down { until_us });
                *self.ends.entry(at).or_default() += 1;
            }
        }
    }

    fn turn_all(&mut self) {
        self.lone();
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            while self.turn(at) {}
        }
        let down = |owner: &&Owner| matches!(owner, Owner::Down { .. });
        let dark = self.owners.values().filter(down).count();
        self.read.dark_most = self.read.dark_most.max(dark);
    }

    fn dark_now(&self) -> usize {
        let down = |owner: &&Owner| matches!(owner, Owner::Down { .. });
        self.owners.values().filter(down).count()
    }

    fn land(&mut self, action: &Action, digest: [u8; 32]) {
        let now_us = self.world.now_us;
        self.world.complete(action);
        self.world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
        if digest == NEW {
            self.since.insert(action.host, now_us);
        } else {
            self.since.remove(&action.host);
            self.back_since.insert(action.host, now_us);
        }
        let at = action.shard.0;
        if matches!(self.owners[&at], Owner::Up { .. }) {
            self.owners.insert(at, Owner::Up { opened_us: now_us });
        }
    }

    fn abandon_all(&self, commands: &mut Vec<Command>) {
        let ids: Vec<ExitOperation> = self.gate.unreleased().map(|action| action.id).collect();
        commands.extend(ids.into_iter().map(|id| Command::Abandon { id }));
    }

    fn forward(&mut self) {
        let plan = self.plan;
        let mut commands = vec![lasting(start(A, release(1, NEW)))];
        let mut landing: Vec<(usize, Action)> = Vec::new();
        let (mut alarmed, mut held, mut now) = (0, 0, 0);
        let mut second: Option<usize> = None;
        let limit = 40 * plan.hosts as usize + 600;
        while now < limit {
            now += 1;
            self.world.later(TICK);
            for action in due_now(&mut landing, now) {
                self.land(&action, NEW);
            }
            self.turn_all();
            let sent = std::mem::take(&mut commands);
            let asked = !sent.is_empty();
            let outcome = tick(&mut self.gate, &mut self.world, sent);
            if asked && now > 1 {
                let said: Vec<String> = outcome.decisions.iter().map(brief).collect();
                if self.read.decisions.len() < 8 {
                    self.read
                        .decisions
                        .push(format!("f{now}:{}", said.join(",")));
                }
                if outcome.decisions.last() == Some(&Decision::Accepted) {
                    second = Some(now);
                }
            }
            landing.extend(outcome.admitted.iter().map(|action| (now + 1, *action)));
            self.read.forward_last = Some((outcome.state, outcome.reason));
            alarmed = if outcome.hold_alarm { alarmed + 1 } else { 0 };
            if outcome.hold_alarm {
                self.read.forward_alarm.get_or_insert(now);
            }
            held = if outcome.state == State::Held {
                held + 1
            } else {
                0
            };
            self.read.held_most = self.read.held_most.max(held);
            match outcome.state {
                State::Halted => break,
                State::Done if second.is_none() => {
                    self.read.forward_done = 1;
                    commands.push(lasting(start(B, release(1, NEW))));
                }
                State::Done if second.is_some_and(|at| now > at) => {
                    self.read.forward_done = 2;
                    break;
                }
                _ => {}
            }
            if alarmed >= ALARM_STOOD {
                break;
            }
        }
        self.read.forward_ticks = now;
        self.read.forward_build = building(&self.world);
        self.read.forward_halt = self.gate.halt();
        self.read.forward_dark = self.dark_now();
        self.read.forward_dark_us = self.read.dark_us;
        self.read.ends = self.ends.values().sum();
        self.read.ends_most = self.ends.values().copied().max().unwrap_or(0);
        self.read.struck = self.ends.len();
    }

    fn back(&mut self) {
        let begin = self.read.forward_ticks;
        let rollback = |color: Color| {
            lasting(Command::Rollback {
                order: mint(),
                authorization: Authorization {
                    wave: Wave { zone: ZONE, color },
                    target: OLD,
                    until_us: u64::MAX,
                },
                release: release(2, OLD),
            })
        };
        let mut commands: Vec<Command> = Vec::new();
        if self.read.forward_last.map(|last| last.0) == Some(State::Halted) {
            self.abandon_all(&mut commands);
        }
        commands.push(rollback(A));
        let mut landing: Vec<(usize, Action)> = Vec::new();
        let mut done = 0;
        let mut installed: Option<usize> = None;
        let answers = std::env::var_os("CG_ANSWER").is_some();
        let asked_ticks = std::env::var("CG_BACK_TICKS").ok();
        let ticks = asked_ticks.and_then(|ticks| ticks.parse().ok());
        let ticks: usize = ticks.unwrap_or(BACK_TICKS);
        let mut answer: Option<usize> = None;
        for step in 1..=ticks {
            let now = begin + step;
            self.world.later(TICK);
            for action in due_now(&mut landing, now) {
                self.land(&action, OLD);
            }
            self.turn_all();
            if answer == Some(step) {
                answer = None;
                self.read.answers += 1;
                self.abandon_all(&mut commands);
                commands.push(resumption());
            }
            let sent = std::mem::take(&mut commands);
            let asked = !sent.is_empty();
            let rolls = (sent.iter()).any(|command| matches!(command, Command::Rollback { .. }));
            let outcome = tick(&mut self.gate, &mut self.world, sent);
            if asked {
                let said: Vec<String> = outcome.decisions.iter().map(brief).collect();
                if self.read.decisions.len() < 16 {
                    self.read
                        .decisions
                        .push(format!("b{step}:{}", said.join(",")));
                }
                let accepted = outcome.decisions.last() == Some(&Decision::Accepted);
                if accepted && rolls {
                    self.read.accepted_at.get_or_insert(step);
                    installed = Some(step);
                } else if rolls && step < 6 && done == 0 {
                    self.abandon_all(&mut commands);
                    commands.push(rollback(A));
                } else if rolls && done == 1 && step < ticks - 1 {
                    commands.push(rollback(B));
                }
            }
            for action in &outcome.admitted {
                if on_build(&self.world, action.host) {
                    self.read.back_build += 1;
                    self.read.back_last_build = Some(step);
                } else {
                    self.read.back_clean += 1;
                }
            }
            landing.extend(outcome.admitted.iter().map(|action| (now + 1, *action)));
            self.read.back_last = Some((outcome.state, outcome.reason));
            if outcome.hold_alarm {
                self.read.back_alarm.get_or_insert(step);
            }
            if answers
                && outcome.state == State::Halted
                && answer.is_none()
                && commands.is_empty()
                && self.read.accepted_at.is_some()
            {
                answer = Some(step + 10);
            }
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
        self.read.end_dark = self.dark_now();
    }
}

fn journey(plan: Plan, back: bool) -> Read {
    let mut run = Run::new(plan);
    run.forward();
    if back {
        run.back();
    }
    run.read
}

fn named() -> String {
    std::env::var("CG_HEAD").unwrap_or_else(|_| "head".to_owned())
}

fn told(strike: Strike) -> String {
    match strike {
        Strike::Sound => "sound".to_owned(),
        Strike::Lone { every } => format!("lone/every={}", every / S),
        Strike::Reruns => "reruns".to_owned(),
        Strike::Chance { ends, draw } => format!("chance/ends={ends}/draw={draw}"),
        Strike::Sick { every } => format!("sick/every={}", every / S),
        Strike::WaveReruns { life, dark } => {
            format!("wave-reruns/life={}/dark={}", life / S, dark / S)
        }
        Strike::Earlier { life, dark } => format!("earlier/life={}/dark={}", life / S, dark / S),
        Strike::Sickly { life, dark } => format!("sickly/life={}/dark={}", life / S, dark / S),
        Strike::Stall { at, every, fault } => {
            let label = if fault { "fault" } else { "rerun" };
            format!("stall/at={at}/every={every}/{label}")
        }
        Strike::Stands => "stands".to_owned(),
        Strike::Beside { life, dark, beat } => {
            format!("beside/life={}/dark={}/{beat:?}", life / S, dark / S)
        }
        Strike::Rolls { every, .. } => format!("rolls/every={}", every / S),
        Strike::Wave { life, dark } => format!("wave/life={}/dark={}", life / S, dark / S),
    }
}

fn row(mark: &str, plan: Plan, read: &Read) {
    let forward = read.forward_last.unwrap();
    println!(
        "{mark}|{}|n={}x{}|cap={}|{}/{}|fwd={}/{:?}/{:?}/t={}/done={}/alarm@{:?}/halt={:?}/held={}|struck={}|ends={}/{}|dark={}/{}/{}s/{}s|cmd={}|acc@{:?}|back={}/{}/last@{:?}|{:?}|alarm@{:?}|done={}@{:?}|end={}/{}|answers={}",
        named(),
        plan.hosts,
        plan.per,
        plan.cap,
        told(plan.strike),
        if plan.old { "old" } else { "any" },
        read.forward_build,
        forward.0,
        forward.1,
        read.forward_ticks,
        read.forward_done,
        read.forward_alarm,
        read.forward_halt,
        read.held_most,
        read.struck,
        read.ends,
        read.ends_most,
        read.dark_most,
        read.forward_dark,
        read.forward_dark_us / S,
        read.dark_us / S,
        read.decisions.join(";"),
        read.accepted_at,
        read.back_build,
        read.back_clean,
        read.back_last_build,
        read.back_last,
        read.back_alarm,
        read.back_done,
        read.done_at,
        read.end_build,
        read.end_dark,
        read.answers,
    );
}

const LIVES: [u64; 4] = [12, 30, 100, 300];

fn shapes(darks: &[u64]) -> Vec<Strike> {
    let own = Strike::Wave {
        life: 30 * S,
        dark: 5 * S,
    };
    let mut all = vec![Strike::Sound, Strike::Stands, own];
    for beat in [Beat::Own, Beat::Step, Beat::Off, Beat::Loose] {
        for dark in darks {
            for life in LIVES {
                all.push(Strike::Beside {
                    life: life * S,
                    dark: dark * S,
                    beat,
                });
            }
        }
    }
    all
}

fn printed(mark: &str, sizes: &[u64], caps: &[u32], darks: &[u64], per: u64, back: bool) {
    for &hosts in sizes {
        for &cap in caps {
            for old in [false, true] {
                for strike in shapes(darks) {
                    let plan = Plan {
                        hosts,
                        cap,
                        old,
                        per,
                        strike,
                    };
                    row(mark, plan, &journey(plan, back));
                }
            }
        }
    }
}

#[test]
fn rows_the_lead_asked_first() {
    printed("CGL", &[24, 96], &[1], &[5, 60], 1, false);
}

#[test]
fn rows_of_the_fixed_list() {
    printed("CG", &[8, 24, 96], &[1, 3], &[5, 60, 600], 1, true);
}

#[test]
fn rows_of_a_sound_wave_beside_owners_that_end_for_reasons_of_their_own() {
    for hosts in [24, 96] {
        for every in [20, 30, 60, 120, 300, 600] {
            let strike = Strike::Lone { every: every * S };
            let plan = Plan {
                hosts,
                cap: 1,
                old: false,
                per: 1,
                strike,
            };
            row("CGS", plan, &journey(plan, false));
        }
    }
}

#[test]
fn rows_of_a_fault_that_stands_under_a_moving_attempt() {
    for hosts in [8, 24, 96] {
        for cap in [1, 3] {
            let strike = Strike::Rolls { every: 70 * S };
            let plan = Plan {
                hosts,
                cap,
                old: false,
                per: 1,
                strike,
            };
            row("CGR", plan, &journey(plan, true));
        }
    }
}

#[test]
fn rows_of_two_shards_a_host() {
    printed("CG2", &[96], &[1], &[5, 60], 2, false);
}

#[test]
fn rows_of_what_a_sound_wave_pays() {
    let sound = |hosts: u64, per: u64, strike: Strike| Plan {
        hosts,
        cap: 1,
        old: false,
        per,
        strike,
    };
    for hosts in [24, 96] {
        let plan = sound(hosts, 1, Strike::Reruns);
        row("CGP", plan, &journey(plan, false));
    }
    for per in [1, 2] {
        for hosts in [24, 96] {
            for every in [30, 300] {
                let plan = sound(hosts, per, Strike::Sick { every: every * S });
                row("CGP", plan, &journey(plan, false));
            }
        }
    }
    for ends in 1..=8 {
        for draw in 0..40 {
            let plan = sound(96, 1, Strike::Chance { ends, draw });
            row("CGC", plan, &journey(plan, false));
        }
    }
}

#[test]
fn rows_of_a_build_whose_own_owners_end_and_return() {
    for hosts in [24, 96] {
        for cap in [1, 3] {
            for dark in [5, 60] {
                for life in [30, 100, 300] {
                    let (life, dark) = (life * S, dark * S);
                    for strike in [
                        Strike::WaveReruns { life, dark },
                        Strike::Wave { life, dark },
                    ] {
                        let plan = Plan {
                            hosts,
                            cap,
                            old: false,
                            per: 1,
                            strike,
                        };
                        row("CGW", plan, &journey(plan, false));
                    }
                }
            }
        }
    }
}

#[test]
fn rows_of_a_zone_wide_stall() {
    for at in [3, 10, 25, 50, 75, 95] {
        for every in [1, 2, 10, 48] {
            for fault in [false, true] {
                let plan = Plan {
                    hosts: 96,
                    cap: 1,
                    old: false,
                    per: 1,
                    strike: Strike::Stall { at, every, fault },
                };
                row("CGZ", plan, &journey(plan, false));
            }
        }
    }
}

#[test]
fn rows_of_the_way_back() {
    for hosts in [24, 96] {
        for old in [false, true] {
            for life in LIVES {
                for (dark, beat) in [(5, Beat::Loose), (5, Beat::Step), (60, Beat::Step)] {
                    let strike = Strike::Beside {
                        life: life * S,
                        dark: dark * S,
                        beat,
                    };
                    let plan = Plan {
                        hosts,
                        cap: 1,
                        old,
                        per: 1,
                        strike,
                    };
                    row("CGB", plan, &journey(plan, true));
                }
            }
        }
    }
}

#[test]
fn rows_of_an_earlier_build_whose_own_owners_end() {
    for hosts in [8, 24, 96] {
        for cap in [1, 3] {
            for dark in [5, 60] {
                let strike = Strike::Earlier {
                    life: 30 * S,
                    dark: dark * S,
                };
                let plan = Plan {
                    hosts,
                    cap,
                    old: false,
                    per: 1,
                    strike,
                };
                row("CGE", plan, &journey(plan, true));
            }
        }
    }
}

#[test]
fn rows_of_a_fix_started_from_a_build_whose_own_owners_end() {
    for hosts in [24, 96] {
        for dark in [5, 60] {
            let strike = Strike::Sickly {
                life: 30 * S,
                dark: dark * S,
            };
            let plan = Plan {
                hosts,
                cap: 1,
                old: false,
                per: 1,
                strike,
            };
            row("CGF", plan, &journey(plan, false));
        }
    }
}
