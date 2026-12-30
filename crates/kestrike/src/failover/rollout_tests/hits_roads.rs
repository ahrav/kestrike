use super::handed::rollback;
use super::*;
use crate::failover::report::Ended;

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const DARK: u64 = 5 * S;
const NAMED: u64 = 63 * S;
const DAY_S: f64 = 86_400.0;
const THIRD: [u8; 32] = [0x33; 32];
const FOURTH: [u8; 32] = [0x44; 32];
const FIFTH: [u8; 32] = [0x55; 32];
const NEVER: f64 = f64::INFINITY;

fn us(seconds: f64) -> u64 {
    (seconds * S as f64) as u64
}

#[derive(Clone, Copy, Debug)]
struct Traffic {
    gets: f64,
    share: f64,
    kept: f64,
    tau_s: f64,
    scan: f64,
    lost_at_s: f64,
    silent_loss: bool,
    no_missed: bool,
    anew_each_s: f64,
    anew_once_s: f64,
}

const SOUND: Traffic = Traffic {
    gets: 1_000.0,
    share: 0.9,
    kept: 1.0,
    tau_s: 1.0,
    scan: 0.0,
    lost_at_s: NEVER,
    silent_loss: false,
    no_missed: false,
    anew_each_s: 0.0,
    anew_once_s: NEVER,
};

impl Traffic {
    fn hit_s(&self, age_s: f64) -> f64 {
        let back = |t: f64| t - self.tau_s * (1.0 - (-t / self.tau_s).exp());
        let first = age_s.min(self.lost_at_s);
        let early = self.kept * first + (1.0 - self.kept) * back(first);
        let late = (age_s - self.lost_at_s).max(0.0);
        early + back(late)
    }

    fn between(&self, from_s: f64, to_s: f64) -> (u64, Option<u64>) {
        let span = to_s - from_s;
        let hit = self.hit_s(to_s) - self.hit_s(from_s);
        let served = (self.gets * self.share * hit).round();
        let lost = self.gets * self.share * (span - hit);
        let never = self.gets * (1.0 - self.share) * span + self.scan * self.gets * span;
        let missed = never + if self.silent_loss { 0.0 } else { lost };
        let missed = (!self.no_missed).then_some(missed.round() as u64);
        (served as u64, missed)
    }

    fn counts(&self, content_s: f64, tenure_s: f64) -> (u64, Option<u64>) {
        let mut from_s = 0.0_f64;
        if self.anew_each_s > 0.0 {
            from_s = (tenure_s / self.anew_each_s).floor() * self.anew_each_s;
        }
        if tenure_s >= self.anew_once_s {
            from_s = from_s.max(self.anew_once_s);
        }
        self.between(content_s - tenure_s + from_s, content_s)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Build {
    roll_at_s: Option<f64>,
    rolls_each_s: Option<f64>,
    faults_at_s: Option<f64>,
}

impl Build {
    fn end(&self, tenure_us: u64, rolled: u32) -> Option<(u64, Ended)> {
        let once = rolled == 0;
        if let Some(at_s) = self.faults_at_s.filter(|_| once) {
            return Some((tenure_us + us(at_s), Ended::Fault));
        }
        if let Some(at_s) = self.roll_at_s.filter(|_| once) {
            return Some((tenure_us + us(at_s), Ended::Rerun));
        }
        let each = self.rolls_each_s?;
        Some((tenure_us + us(each), Ended::Rerun))
    }
}

#[derive(Clone, Copy, Debug)]
enum Owner {
    Earlier,
    Down {
        until_us: u64,
        ended: Ended,
        content_us: Option<u64>,
        rolled: u32,
    },
    Up {
        content_us: u64,
        tenure_us: u64,
        named: bool,
        rolled: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Agents {
    WithOwner,
    Fixed,
}

#[derive(Clone, Copy, Debug)]
struct Row {
    action: Action,
    release: u64,
    ahead: Option<(u64, u64)>,
    sent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Read {
    admission: usize,
    host: u64,
    place: u64,
    lost: bool,
    tick: usize,
}

#[derive(Debug)]
struct Told {
    last: (State, Option<Reason>),
    tick: usize,
    hosts: usize,
    shards: usize,
    restarts: usize,
    read: Option<Read>,
}

type Spoil = fn(&mut Zone);

struct Zone {
    world: World,
    gate: Gate,
    cap: u32,
    per_host: u64,
    owners: BTreeMap<Shard, Owner>,
    old: BTreeMap<Shard, Traffic>,
    new: BTreeMap<Shard, Traffic>,
    earlier_s: BTreeMap<Shard, f64>,
    build: Build,
    built: BTreeMap<Shard, [u8; 32]>,
    toward: BTreeMap<Shard, [u8; 32]>,
    agents: Agents,
    also: Vec<([u8; 32], FormatSet)>,
    waiting: Vec<Action>,
    rows: Vec<Row>,
    installed: Option<(u64, [u8; 32], bool)>,
    read: Option<Read>,
    restarts: usize,
    ticks: usize,
    last: (State, Option<Reason>),
    spoil: Option<(usize, Spoil)>,
    said: Vec<String>,
    blind: BTreeSet<[u8; 32]>,
    loss_once: bool,
    log: Vec<Action>,
    owed_log: bool,
    colors: [Color; 2],
    damage: bool,
    rule: bool,
    reached: BTreeSet<Shard>,
    back_now: bool,
    kept_read: bool,
    held: Option<(u64, [u8; 32], bool)>,
    live: BTreeMap<Shard, Traffic>,
    sound: BTreeSet<[u8; 32]>,
    spared: BTreeSet<Shard>,
}

fn answered(entry: &VolumeEntry) -> Option<(u64, u64)> {
    let served = entry.served?;
    let gets = served + entry.missed?;
    (gets >= 1_000).then_some((served, gets))
}

fn lost_against(now: (u64, u64), ahead: (u64, u64)) -> bool {
    let here = u128::from(now.0) * u128::from(ahead.1);
    let then = u128::from(ahead.0) * u128::from(now.1);
    here < then.div_ceil(2)
}

impl Zone {
    fn new(
        hosts: u64,
        per_host: u64,
        cap: u32,
        traffic: impl Fn(u64) -> (Traffic, Traffic),
    ) -> Self {
        let mut world = World::new();
        let template = world.hosts[&host(1)].clone();
        world.hosts.clear();
        world.records.clear();
        world.entries.clear();
        world.states.clear();
        let half = hosts / 2;
        for number in 1..=hosts {
            let color = if number <= half { A } else { B };
            let placement = placed(number as u32, color);
            let hosted = Hosted {
                placement,
                ..template.clone()
            };
            world.hosts.insert(host(number), hosted);
        }
        let (mut old, mut new) = (BTreeMap::new(), BTreeMap::new());
        let mut earlier_s = BTreeMap::new();
        for number in 1..=hosts * per_host {
            let owner = (number - 1) / per_host + 1;
            let standby = (owner + half - 1) % hosts + 1;
            let mut record = shard_record(number as u32, owner, Some(standby));
            let generation = record.generation.get() as u32;
            record.checkpoint = Some(NamedCheckpoint {
                session: session_of(generation, record.attempts * 2),
                ..NamedCheckpoint::default()
            });
            world.put(record);
            let (before, behind) = traffic(number);
            old.insert(shard(number as u32), before);
            new.insert(shard(number as u32), behind);
            earlier_s.insert(shard(number as u32), DAY_S);
        }
        let owners = (world.records.keys())
            .map(|at| (*at, Owner::Earlier))
            .collect();
        let bounds = Bounds::new(cap, 1, TICK, 900 * S, 300 * S, 30 * S, 0, u64::MAX);
        let mut gate = Gate::new(bounds.unwrap());
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            world,
            gate,
            cap,
            per_host,
            owners,
            old,
            new,
            earlier_s,
            build: Build::default(),
            built: BTreeMap::new(),
            toward: BTreeMap::new(),
            agents: Agents::WithOwner,
            also: Vec::new(),
            waiting: Vec::new(),
            rows: Vec::new(),
            installed: None,
            read: None,
            restarts: 0,
            ticks: 0,
            last: (State::Idle, None),
            spoil: None,
            said: Vec::new(),
            blind: BTreeSet::new(),
            loss_once: false,
            log: Vec::new(),
            owed_log: true,
            colors: [A, B],
            damage: false,
            rule: rule_on(),
            reached: BTreeSet::new(),
            back_now: false,
            kept_read: false,
            held: None,
            live: BTreeMap::new(),
            sound: BTreeSet::new(),
            spared: BTreeSet::new(),
        }
    }
}

impl Zone {
    fn serves(&self, at: Shard) -> bool {
        !matches!(self.owners[&at], Owner::Down { .. })
    }

    fn turn(&mut self, at: Shard) -> bool {
        let now_us = self.world.now_us;
        let on_new = self.built.get(&at).is_some_and(|digest| *digest != OLD);
        let build = if on_new { self.build } else { Build::default() };
        let record = self.world.records.get_mut(&at).unwrap();
        let next = match self.owners[&at] {
            Owner::Earlier => return false,
            Owner::Down { until_us, .. } if until_us > now_us => return false,
            Owner::Down {
                until_us,
                ended,
                content_us,
                rolled,
            } => {
                record.attempts += 1;
                let entry = VolumeEntry {
                    ended: Some(ended),
                    ..serving_entry(record)
                };
                self.world.entries.insert(at, entry);
                self.world.unreported.retain(|shard| *shard != at);
                Owner::Up {
                    content_us: content_us.unwrap_or(until_us),
                    tenure_us: until_us,
                    named: false,
                    rolled,
                }
            }
            Owner::Up {
                content_us,
                tenure_us,
                named,
                rolled,
            } => {
                let named_us = if named { u64::MAX } else { tenure_us + NAMED };
                let (end_us, ended) =
                    (build.end(tenure_us, rolled)).unwrap_or((u64::MAX, Ended::Rerun));
                if named_us.min(end_us) > now_us {
                    return false;
                }
                if named_us <= end_us {
                    let generation = record.generation.get() as u32;
                    record.checkpoint = Some(NamedCheckpoint {
                        session: session_of(generation, record.attempts * 2),
                        ..NamedCheckpoint::default()
                    });
                    Owner::Up {
                        content_us,
                        tenure_us,
                        named: true,
                        rolled,
                    }
                } else {
                    self.world.unreported.push(at);
                    Owner::Down {
                        until_us: end_us + DARK,
                        ended,
                        content_us: Some(content_us),
                        rolled: rolled + 1,
                    }
                }
            }
        };
        self.owners.insert(at, next);
        true
    }

    fn count(&mut self) {
        let now_s = self.world.now_us as f64 / S as f64;
        for (at, owner) in &self.owners {
            let counts = match *owner {
                Owner::Earlier => {
                    let age_s = self.earlier_s[at] + now_s;
                    self.old[at].counts(age_s, age_s)
                }
                Owner::Down { .. } => continue,
                Owner::Up {
                    content_us,
                    tenure_us,
                    ..
                } => {
                    let on_new = self.built.get(at).is_some_and(|digest| *digest != OLD);
                    let traffic = match self.live.get(at) {
                        Some(live) => *live,
                        None if on_new => self.new[at],
                        None => self.old[at],
                    };
                    let age = |since_us: u64| now_s - since_us as f64 / S as f64;
                    traffic.counts(age(content_us), age(tenure_us))
                }
            };
            let entry = self.world.entries.get_mut(at).unwrap();
            (entry.served, entry.missed) = (Some(counts.0), counts.1);
        }
    }

    fn infer(&mut self) {
        let Some((release, target, false)) = self.installed else {
            return;
        };
        if self.read.is_some() || self.blind.contains(&target) {
            return;
        }
        let rows = self.rows.iter().enumerate();
        for (admission, row) in rows.filter(|(_, row)| row.release == release && row.sent) {
            let (at, generation, attempts) = row.action.shard;
            let record = self.world.records[&at];
            let entry = self.world.entries[&at];
            let agent = self.world.hosts[&row.action.host].digest;
            let first = record.owner == row.action.host
                && record.generation == generation
                && record.attempts == attempts + 1
                && agent == Some(target)
                && !self.world.unreported.contains(&at)
                && entry.retention.is_some();
            if let (true, Some(now), Some(ahead)) = (first, answered(&entry), row.ahead) {
                let number = u64::from(at.get());
                self.read = Some(Read {
                    admission,
                    host: row.action.host.get(),
                    place: (number - 1) % self.per_host + 1,
                    lost: lost_against(now, ahead),
                    tick: self.ticks,
                });
                return;
            }
        }
    }
}

impl Zone {
    fn deliver(&mut self) {
        let view = self.world.observation();
        let waiting = std::mem::take(&mut self.waiting);
        let read: Vec<(Action, Result<(), Reason>)> = (waiting.into_iter())
            .map(|action| (action, self.gate.deliverable(action.id, &view)))
            .collect();
        for (action, verdict) in read {
            match verdict {
                Ok(()) => {}
                Err(Reason::Unknown) => continue,
                Err(_) => {
                    self.waiting.push(action);
                    continue;
                }
            }
            let at = action.shard.0;
            let record = self.world.records[&at];
            if !self.serves(at) {
                self.waiting.push(action);
                continue;
            }
            self.gate.sent(action.id);
            let ActionKind::Restart { digest, .. } = action.kind else {
                continue;
            };
            for row in self
                .rows
                .iter_mut()
                .filter(|row| row.action.id == action.id)
            {
                row.sent = true;
            }
            self.toward.insert(at, digest);
            if self.rule && !self.back_now {
                self.reached.remove(&at);
            }
            if record.attempts != action.shard.2 || record.owner != action.host {
                continue;
            }
            self.restarts += 1;
            let again = self.loss_once && self.built.get(&at) == Some(&digest);
            if self.damage {
                let held = match (self.live.get(&at), self.owners[&at]) {
                    (Some(live), Owner::Up { content_us, .. }) => {
                        let age_s = (self.world.now_us - content_us) as f64 / S as f64;
                        1.0 - (1.0 - live.kept) * (-age_s / live.tau_s).exp()
                    }
                    _ => 1.0,
                };
                let lossy = self.new[&at];
                let spared = self.spared.contains(&at);
                let sound = digest == OLD || self.sound.contains(&digest) || spared;
                let live = Traffic {
                    kept: if sound { held } else { held.min(lossy.kept) },
                    tau_s: lossy.tau_s,
                    ..self.old[&at]
                };
                self.live.insert(at, live);
            }
            let carried = match self.owners[&at] {
                Owner::Up { content_us, .. } if again => Some(content_us),
                _ => None,
            };
            let down = Owner::Down {
                until_us: self.world.now_us + DARK,
                ended: Ended::Rerun,
                content_us: carried,
                rolled: 0,
            };
            self.owners.insert(at, down);
            self.world.unreported.push(at);
            self.built.insert(at, digest);
            if self.agents == Agents::WithOwner {
                self.world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
            }
        }
    }

    fn step(&mut self, commands: Vec<Command>) -> TickOutcome {
        self.ticks += 1;
        self.world.later(TICK);
        if let Some((_, spoil)) = self.spoil.filter(|(at, _)| *at == self.ticks) {
            spoil(self);
        }
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            while self.turn(at) {}
        }
        self.count();
        self.infer();
        let read = self.gate.tick(&self.world.observation(), commands);
        let release = |action: &Action| action.release().unwrap_or(0);
        for action in &read.admitted {
            let at = action.shard.0;
            let again = match action.kind {
                ActionKind::Restart { digest, .. } => self.toward.get(&at) == Some(&digest),
                _ => true,
            };
            let shown = !self.world.unreported.contains(&at);
            let passed = self.rule && !self.back_now && self.reached.contains(&at);
            let ahead = answered(&self.world.entries[&at]).filter(|_| shown && !again && !passed);
            let parent = (self.rows.iter().rev())
                .find(|row| row.action.shard == action.shard && action.retry > 0)
                .map(|row| row.ahead);
            self.rows.push(Row {
                action: *action,
                release: release(action),
                ahead: parent.unwrap_or(ahead),
                sent: false,
            });
        }
        self.deliver();
        for action in &read.admitted {
            self.log.retain(|held| held.shard.0 != action.shard.0);
            self.log.push(*action);
        }
        self.waiting.extend(&read.admitted);
        self.last = (read.state, read.reason);
        read
    }

    fn order(
        &mut self,
        id: u64,
        target: [u8; 32],
        color: Color,
        back: bool,
        resume: bool,
    ) -> Decision {
        let first = resume.then(resumption);
        let mut release = release(id, target);
        release.colors = self.colors.to_vec();
        release.formats.extend(self.also.iter().copied());
        let mut command = match back {
            true => rollback(color, release),
            false => start(color, release),
        };
        if let Command::Start { authorization, .. } | Command::Rollback { authorization, .. } =
            &mut command
        {
            authorization.until_us = u64::MAX;
        }
        let mut commands: Vec<Command> = first.into_iter().collect();
        commands.push(command);
        let halted_lost = self.last == (State::Halted, Some(Reason::HitsLost));
        let was_back = std::mem::replace(&mut self.back_now, back);
        let outcome = self.step(commands);
        let decision = *outcome.decisions.last().unwrap();
        self.kept_read |= resume && halted_lost && outcome.decisions[0] == Decision::Accepted;
        if decision == Decision::Accepted {
            if self.held.map(|(held, ..)| held) != Some(id) {
                let kept = self.kept_read || self.read.is_some_and(|read| !read.lost);
                if let (true, false, Some((_, left, false))) = (back, kept, self.held) {
                    let ran = self.toward.iter().filter(|(_, digest)| **digest == left);
                    self.reached.extend(ran.map(|(at, _)| *at));
                }
                self.kept_read = false;
                self.read = None;
                let gate = &self.gate;
                let open = |held: &Action| gate.unreleased().any(|open| open.id == held.id);
                self.log
                    .retain(|held| held.release() == Some(id) || open(held));
            }
            self.installed = Some((id, target, back));
            self.held = Some((id, target, back));
        } else {
            self.back_now = was_back;
            self.said
                .push(format!("t{} order {id} {decision:?}", self.ticks));
        }
        decision
    }
}

impl Zone {
    fn told(&self) -> Told {
        let on_new = |(_, digest): &(&Shard, &[u8; 32])| **digest != OLD;
        let shards = self.built.iter().filter(on_new).count();
        let hosts: BTreeSet<Host> = (self.built.iter())
            .filter(on_new)
            .map(|(at, _)| self.world.records[at].owner)
            .collect();
        Told {
            last: self.last,
            tick: self.ticks,
            hosts: hosts.len(),
            shards,
            restarts: self.restarts,
            read: self.read,
        }
    }

    fn idle(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step(Vec::new());
        }
    }

    fn resume(&mut self) -> Decision {
        let halted_lost = self.last == (State::Halted, Some(Reason::HitsLost));
        let decision = self.step(vec![resumption()]).decisions[0];
        self.kept_read |= halted_lost && decision == Decision::Accepted;
        decision
    }

    fn wave(
        &mut self,
        id: u64,
        target: [u8; 32],
        back: bool,
        ticks: usize,
        installed: bool,
    ) -> Told {
        if !installed && self.order(id, target, self.colors[0], back, false) != Decision::Accepted {
            return self.told();
        }
        let mut done = 0;
        for _ in 0..ticks {
            match (self.last.0, done) {
                (State::Halted, _) => break,
                (State::Done, 0) => {
                    if self.order(id, target, self.colors[1], back, false) != Decision::Accepted {
                        break;
                    }
                    done = 1;
                    continue;
                }
                (State::Done, _) => {
                    self.log.retain(|held| held.release() != Some(id));
                    self.installed = None;
                    break;
                }
                _ => {}
            }
            self.step(Vec::new());
        }
        self.told()
    }

    fn lost_gate(&mut self) {
        let unverified = self.gate.logged().len();
        let log = match self.owed_log {
            true => self.log.clone(),
            false => self.gate.logged(),
        };
        let names = log.len();
        self.blind = (log.iter())
            .filter_map(|action| match action.kind {
                ActionKind::Restart { digest, .. } => Some(digest),
                _ => None,
            })
            .collect();
        self.reached.clear();
        (self.held, self.kept_read) = (None, false);
        let bounds = Bounds::new(self.cap, 1, TICK, 900 * S, 300 * S, 30 * S, 0, u64::MAX);
        let mut gate = Gate::new(bounds.unwrap());
        gate.presume(Order::of(RUN_S, 0));
        let rebuilt = gate.rebuild(log, [], None, self.world.now_us);
        let line = format!(
            "t{} a new gate over a log of {names} rows, {unverified} of them unverified: {rebuilt:?}",
            self.ticks
        );
        self.said.push(line);
        self.gate = gate;
        self.toward.clear();
        for row in &mut self.rows {
            row.ahead = None;
        }
    }
}

fn asked(gets: f64, share: f64) -> Traffic {
    Traffic {
        gets,
        share,
        ..SOUND
    }
}

fn returning(kept: f64, tau_s: f64, gets: f64) -> Traffic {
    Traffic {
        gets,
        kept,
        tau_s,
        ..SOUND
    }
}

fn line(part: &str, name: &str, told: &Told) {
    let read = match told.read {
        Some(read) => format!(
            "admission {} host {} place {} {} t{}",
            read.admission + 1,
            read.host,
            read.place,
            if read.lost { "lost" } else { "kept" },
            read.tick
        ),
        None => "none".to_owned(),
    };
    println!(
        "ROW|{part}|{name}|{:?}|{:?}|t{}|hosts {}|shards {}|restarts {}|read {read}",
        told.last.0, told.last.1, told.tick, told.hosts, told.shards, told.restarts
    );
}

const PER: u64 = 4;

fn place(number: u64) -> u64 {
    (number - 1) % PER + 1
}

type Lossy = fn(f64) -> Traffic;
type Rate = fn(u64) -> f64;
type Bad = fn(u64) -> bool;

const BUILDS: [(&str, Lossy); 4] = [
    ("sound", |gets| asked(gets, 0.9)),
    ("loses all, back in 100 s", |gets| {
        returning(0.0, 100.0, gets)
    }),
    ("hits one GET in ten", |gets| asked(gets, 0.1)),
    ("keeps four in ten", |gets| returning(0.4, 100.0, gets)),
];

const RATES: [(&str, Rate); 7] = [
    ("1,000", |_| 1_000.0),
    ("100", |_| 100.0),
    ("30", |_| 30.0),
    ("10", |_| 10.0),
    ("the canary's first shard at 1", |number| {
        if number == 1 { 1.0 } else { 1_000.0 }
    }),
    ("the busy shard first", |number| {
        if place(number) == 1 { 1_000.0 } else { 10.0 }
    }),
    ("the busy shard last", |number| {
        if place(number) == PER { 1_000.0 } else { 10.0 }
    }),
];

#[test]
fn roads_s_rows() {
    for cap in [1, 3] {
        for (build, lossy) in BUILDS {
            for (rate, gets) in RATES {
                let traffic = |number| (asked(gets(number), 0.9), lossy(gets(number)));
                let mut zone = Zone::new(24, PER, cap, traffic);
                let told = zone.wave(1, NEW, false, 900, false);
                line("S", &format!("cap {cap}|{build}|{rate}"), &told);
            }
        }
    }
}

#[test]
fn roads_s_one_shard_a_host() {
    for (build, lossy) in BUILDS {
        for (rate, gets) in &RATES[..4] {
            let traffic = |number| (asked(gets(number), 0.9), lossy(gets(number)));
            let mut zone = Zone::new(24, 1, 1, traffic);
            let told = zone.wave(1, NEW, false, 900, false);
            line("S1", &format!("cap 1|{build}|{rate}"), &told);
        }
    }
}

fn drawn(seed: u64, number: u64) -> bool {
    let mut x = (seed << 32 | number).wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (x ^ (x >> 31)) & 1 == 1
}

fn part(name: &str, cap: u32, gets: Rate, affected: impl Fn(u64) -> bool) -> Told {
    let lossy = BUILDS[1].1;
    let traffic = |number| {
        let rate = gets(number);
        let behind = if affected(number) {
            lossy(rate)
        } else {
            asked(rate, 0.9)
        };
        (asked(rate, 0.9), behind)
    };
    let mut zone = Zone::new(24, PER, cap, traffic);
    let told = zone.wave(1, NEW, false, 900, false);
    if !name.is_empty() {
        line("SP", name, &told);
    }
    told
}

#[test]
fn roads_s_part_rows() {
    for cap in [1, 3] {
        for (rate, gets) in [RATES[0], RATES[3], RATES[5], RATES[6]] {
            let name = |what: &str| format!("cap {cap}|{what}|{rate}");
            part(&name("the first shard of each host"), cap, gets, |number| {
                place(number) == 1
            });
            part(&name("every shard but the first"), cap, gets, |number| {
                place(number) != 1
            });
            part(&name("the last shard of each host"), cap, gets, |number| {
                place(number) == PER
            });
        }
    }
}

#[test]
fn roads_s_part_seeds() {
    for (rate, gets) in [RATES[0], RATES[3]] {
        let mut ends: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for seed in 1..=200 {
            let told = part("", 1, gets, |number| drawn(seed, number));
            let lost = (1..=24 * PER).filter(|number| drawn(seed, *number)).count();
            let key = format!("{:?}|{:?}", told.last.0, told.last.1);
            let (waves, shards) = ends.entry(key).or_default();
            *waves += 1;
            *shards += if told.last.0 == State::Done { lost } else { 0 };
        }
        for (end, (waves, shards)) in ends {
            println!("ROW|SPS|{rate}|{end}|waves {waves} of 200|lossy shards carried {shards}");
        }
    }
}

const GRID: [f64; 4] = [1_000.0, 100.0, 30.0, 10.0];
const FOR_GOOD: f64 = 1e9;

fn one_in_ten(gets: f64) -> Traffic {
    asked(gets, 0.1)
}

fn zone_of(gets: f64, behind: Traffic) -> Zone {
    Zone::new(24, 1, 1, move |_| (asked(gets, 0.9), behind))
}

fn forth(part: &str, name: &str, mut zone: Zone) -> Zone {
    let told = zone.wave(1, NEW, false, 900, false);
    line(part, name, &told);
    zone
}

#[test]
fn roads_u_rolls() {
    for gets in GRID {
        for (kind, behind) in [("lossy", one_in_ten(gets)), ("sound", asked(gets, 0.9))] {
            for at_s in [2.0, 20.0, 200.0] {
                let mut zone = zone_of(gets, behind);
                zone.build.roll_at_s = Some(at_s);
                forth(
                    "U1",
                    &format!("{kind}|one roll {at_s} s behind each open|{gets}"),
                    zone,
                );
            }
            let mut zone = zone_of(gets, behind);
            zone.build.rolls_each_s = Some(70.0);
            forth("U2", &format!("{kind}|rolls each 70 s|{gets}"), zone);
            let mut zone = zone_of(gets, behind);
            zone.build.faults_at_s = Some(20.0);
            forth(
                "U3",
                &format!("{kind}|one end by a fault 20 s behind each open|{gets}"),
                zone,
            );
        }
    }
}

const DELAYS: [f64; 20] = [
    1.0, 2.0, 3.0, 4.0, 5.0, 8.0, 10.0, 15.0, 20.0, 30.0, 40.0, 50.0, 60.0, 90.0, 120.0, 180.0,
    240.0, 300.0, 400.0, 600.0,
];

#[test]
fn roads_u_late() {
    for gets in [1_000.0, 300.0, 100.0, 30.0, 10.0, 3.0] {
        for (kind, tau_s) in [("for good", FOR_GOOD), ("back in 100 s", 100.0)] {
            for lost_at_s in DELAYS {
                let behind = Traffic {
                    gets,
                    lost_at_s,
                    tau_s,
                    ..SOUND
                };
                let name = format!("lost {kind}|{lost_at_s} s behind each open|{gets}");
                forth("U4", &name, zone_of(gets, behind));
            }
        }
    }
}

#[test]
fn roads_u_counts() {
    for gets in GRID {
        for (kind, tau_s) in [("for good", FOR_GOOD), ("back in 100 s", 100.0)] {
            let silent = Traffic {
                gets,
                kept: 0.0,
                tau_s,
                silent_loss: true,
                ..SOUND
            };
            forth(
                "U5",
                &format!("loses all {kind}, each such miss moves no count|{gets}"),
                zone_of(gets, silent),
            );
        }
        let unsaid = Traffic {
            no_missed: true,
            ..one_in_ten(gets)
        };
        forth(
            "U6",
            &format!("one in ten, missed absent|{gets}"),
            zone_of(gets, unsaid),
        );
        for young_s in [10.0, 100.0, 1_000.0] {
            let mut zone = zone_of(gets, one_in_ten(gets));
            for age in zone.earlier_s.values_mut() {
                *age = young_s;
            }
            forth(
                "U7",
                &format!("one in ten, each tenure ahead {young_s} s old at the Start|{gets}"),
                zone,
            );
        }
        let each = Traffic {
            anew_each_s: 30.0,
            ..one_in_ten(gets)
        };
        forth(
            "H3",
            &format!("one in ten, counts anew each 30 s|{gets}"),
            zone_of(gets, each),
        );
        for (kind, anew_once_s) in [("anew once at 60 s", 60.0), ("never anew", NEVER)] {
            let once = Traffic {
                anew_once_s,
                ..returning(0.0, 100.0, gets)
            };
            forth(
                "H3",
                &format!("loses all, back in 100 s, counts {kind}|{gets}"),
                zone_of(gets, once),
            );
        }
    }
}

fn say(part: &str, name: &str, zone: &Zone) {
    line(part, name, &zone.told());
    for word in &zone.said {
        println!("SAID|{part}|{name}|{word}");
    }
}

fn agents_fixed(zone: &mut Zone, digest: [u8; 32]) {
    zone.agents = Agents::Fixed;
    for hosted in zone.world.hosts.values_mut() {
        hosted.digest = Some(digest);
    }
}

#[test]
fn roads_u_agents() {
    for gets in [1_000.0, 10.0] {
        let mut zone = zone_of(gets, one_in_ten(gets));
        agents_fixed(&mut zone, NEW);
        forth(
            "U8",
            &format!("one in ten, each agent on the target ahead|{gets}"),
            zone,
        );
        let mut zone = zone_of(gets, one_in_ten(gets));
        agents_fixed(&mut zone, OLD);
        forth("U8", &format!("one in ten, no agent moves|{gets}"), zone);
        let lossy = move |_: u64| (asked(gets, 0.9), one_in_ten(gets));
        let mut zone = Zone::new(24, PER, 1, lossy);
        agents_fixed(&mut zone, NEW);
        forth(
            "H2",
            &format!("four shards a host, one in ten, each agent ahead|{gets}"),
            zone,
        );
    }
    let mut zone = zone_of(10.0, one_in_ten(10.0));
    zone.spoil = Some((5, canary_agent_off));
    forth(
        "U8",
        "one in ten, the canary's agent off the target at tick 5|10",
        zone,
    );
}

#[test]
fn roads_u_quiet() {
    for hosts in [24, 96] {
        for gets in [3.0, 1.0, 0.3, 0.1] {
            let lossy = move |_: u64| (asked(gets, 0.9), one_in_ten(gets));
            let mut zone = Zone::new(hosts, 1, 1, lossy);
            let told = zone.wave(1, NEW, false, 2_000, false);
            line("U9", &format!("one in ten|{hosts} hosts|{gets}"), &told);
            if told.last.0 == State::Done {
                zone.idle(1_200);
                line(
                    "U10",
                    &format!("one in ten|{hosts} hosts, 1,200 ticks later|{gets}"),
                    &zone.told(),
                );
            }
        }
    }
}

fn person_reopens(zone: &mut Zone) {
    for _ in 0..3 {
        let decision = zone.resume();
        zone.said.push(format!(
            "t{} Resume {decision:?} then {:?}",
            zone.ticks, zone.last
        ));
        if decision == Decision::Accepted {
            break;
        }
    }
    zone.wave(1, NEW, false, 900, false);
}

#[test]
fn roads_u_batch() {
    for gets in [3.0, 1.0] {
        let mut zone = zone_of(gets, one_in_ten(gets));
        zone.spoil = Some((20, third_on_host_20));
        let zone = &mut forth(
            "U12",
            &format!("the wave to the third build at tick 20|{gets}"),
            zone,
        );
        let mut waited = 0;
        while zone.gate.unreleased().count() > 0 && waited < 12 {
            zone.idle(1);
            waited += 1;
        }
        zone.also.push((THIRD, FormatSet::current()));
        let batch = zone.order(3, NEW, A, false, true);
        zone.said.push(format!(
            "t{} the batch {batch:?} behind {waited} ticks",
            zone.ticks
        ));
        zone.wave(3, NEW, false, 900, batch == Decision::Accepted);
        say(
            "U12",
            &format!("the batch of a Resume and a Start of another id|{gets}"),
            zone,
        );
    }
}

#[test]
fn roads_u_behind_the_halt() {
    let lossy = || zone_of(1_000.0, one_in_ten(1_000.0));

    let zone = &mut forth("U13", "the wave", lossy());
    for id in 2..=4 {
        let decision = zone.order(id, NEW, A, false, false);
        zone.said
            .push(format!("t{} Start of id {id}: {decision:?}", zone.ticks));
        let told = zone.wave(id, NEW, false, 900, decision == Decision::Accepted);
        let line = format!(
            "t{} id {id}: {:?}, {} hosts on the build, read {:?}",
            told.tick, told.last, told.hosts, told.read
        );
        zone.said.push(line);
    }
    say("U13", "a Start of another id, three times", zone);

    let zone = &mut forth("U13", "the wave", lossy());
    let back = zone.wave(2, OLD, true, 900, false);
    zone.said.push(format!(
        "t{} the Rollback: {:?}, {} hosts on the build",
        back.tick, back.last, back.hosts
    ));
    zone.wave(3, NEW, false, 900, false);
    say("U13", "a Rollback, then a Start of a third id", zone);

    let zone = &mut forth("U13", "the wave", lossy());
    let decision = zone.resume();
    zone.said.push(format!(
        "t{} Resume {decision:?} then {:?}",
        zone.ticks, zone.last
    ));
    zone.wave(1, NEW, false, 900, true);
    say("U13", "a Resume", zone);

    let mut zone = zone_of(100.0, one_in_ten(100.0));
    zone.spoil = Some((3, third_on_host_20));
    let zone = &mut forth(
        "R3",
        "a third build on host 20 from tick 3, the canary lossy",
        zone,
    );
    zone.idle(3);
    zone.said.push(format!(
        "t{} three ticks on: {:?}, restarts {}",
        zone.ticks, zone.last, zone.restarts
    ));
    zone.world.hosts.get_mut(&host(20)).unwrap().digest = Some(OLD);
    for _ in 0..2 {
        let decision = zone.resume();
        let line = format!(
            "t{} Resume {decision:?} then {:?}, restarts {}",
            zone.ticks, zone.last, zone.restarts
        );
        zone.said.push(line);
        zone.idle(2);
        zone.said.push(format!(
            "t{} two ticks on: {:?}, restarts {}",
            zone.ticks, zone.last, zone.restarts
        ));
    }
    zone.wave(1, NEW, false, 900, true);
    say(
        "R3",
        "the third build gone, a Resume, and a second one",
        zone,
    );
}

fn third_on_host_20(zone: &mut Zone) {
    zone.world.hosts.get_mut(&host(20)).unwrap().digest = Some(THIRD);
}

fn canary_agent_off(zone: &mut Zone) {
    zone.world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD);
}

fn hold_on(zone: &mut Zone) {
    zone.world.inputs.operator = true;
}

#[test]
fn roads_s_quiet_rows() {
    for cap in [1, 3] {
        for gets in [3.0, 1.0] {
            let lossy = move |_: u64| (asked(gets, 0.9), one_in_ten(gets));
            let mut zone = Zone::new(24, PER, cap, lossy);
            let told = zone.wave(1, NEW, false, 2_000, false);
            line("S", &format!("cap {cap}|hits one GET in ten|{gets}"), &told);
        }
    }
}

fn attempts(zone: &Zone) -> Vec<u32> {
    (zone.world.records.values())
        .map(|record| record.attempts)
        .collect()
}

fn rise(from: &[u32], to: &[u32]) -> (u32, u32) {
    let rises = from.iter().zip(to).map(|(from, to)| to - from);
    (rises.clone().min().unwrap(), rises.max().unwrap())
}

#[test]
fn roads_u_attempts_read() {
    let builds = [
        ("one roll 2 s behind each open", Some(2.0), None),
        ("one roll 20 s behind each open", Some(20.0), None),
        ("one roll 200 s behind each open", Some(200.0), None),
        ("rolls each 70 s", None, Some(70.0)),
        ("rolls each 600 s", None, Some(600.0)),
        ("no roll", None, None),
    ];
    for (name, roll_at_s, rolls_each_s) in builds {
        let mut zone = zone_of(10.0, asked(10.0, 0.9));
        (zone.build.roll_at_s, zone.build.rolls_each_s) = (roll_at_s, rolls_each_s);
        let ahead = attempts(&zone);
        let told = zone.wave(1, NEW, false, 900, false);
        let done = attempts(&zone);
        zone.idle(90);
        let later = attempts(&zone);
        zone.idle(270);
        let hour = attempts(&zone);
        println!(
            "ROW|U1A|{name}|{:?}/{:?} t{}|rise over the wave {:?}|in 15 minutes behind Done {:?}|in an hour {:?}",
            told.last.0,
            told.last.1,
            told.tick,
            rise(&ahead, &done),
            rise(&done, &later),
            rise(&done, &hour)
        );
    }
}

#[test]
fn roads_r_fields() {
    let kinds = [
        ("sound", SOUND),
        (
            "a scan 0.9 times the traffic",
            Traffic { scan: 0.9, ..SOUND },
        ),
        (
            "a scan as large as the traffic",
            Traffic { scan: 1.0, ..SOUND },
        ),
        (
            "a scan 1.1 times the traffic",
            Traffic { scan: 1.1, ..SOUND },
        ),
        (
            "a scan three times the traffic",
            Traffic { scan: 3.0, ..SOUND },
        ),
        ("hits one GET in ten", one_in_ten(1_000.0)),
        ("loses all, back in 100 s", returning(0.0, 100.0, 1_000.0)),
        ("keeps four in ten", returning(0.4, 100.0, 1_000.0)),
    ];
    for (name, behind) in kinds {
        let mut zone = zone_of(1_000.0, behind);
        zone.order(1, NEW, A, false, false);
        zone.idle(2);
        let first = zone.world.entries[&shard(1)];
        let pair = zone.last;
        zone.idle(1);
        let second = zone.world.entries[&shard(1)];
        let served = |entry: &VolumeEntry| entry.served.unwrap();
        let missed = |entry: &VolumeEntry| entry.missed.unwrap();
        println!(
            "ROW|R1|{name}|{pair:?}|ahead {:?}|tick 3: served {} missed {}|tick 4: served {} missed {}|served a second {}|missed a second {}",
            zone.rows[0].ahead,
            served(&first),
            missed(&first),
            served(&second),
            missed(&second),
            (served(&second) - served(&first)) / 10,
            (missed(&second) - missed(&first)) / 10,
        );
    }
}

const LOST: (State, Option<Reason>) = (State::Halted, Some(Reason::HitsLost));

fn late(lost_at_s: f64) -> Told {
    let behind = Traffic {
        lost_at_s,
        tau_s: FOR_GOOD,
        ..SOUND
    };
    zone_of(1_000.0, behind).wave(1, NEW, false, 900, false)
}

#[test]
fn control_a_build_that_loses_the_kept_objects_two_seconds_behind_each_open_halts_at_its_canary() {
    let told = late(2.0);
    assert_eq!((told.last, told.hosts), (LOST, 1));
}

#[test]
fn a_build_that_loses_the_kept_objects_ten_seconds_behind_each_open_halts_the_wave() {
    let told = late(10.0);
    assert_eq!(told.last, LOST, "{} of 24 hosts run the build", told.hosts);
}

fn rolled(roll_at_s: Option<f64>) -> Told {
    let mut zone = zone_of(1_000.0, one_in_ten(1_000.0));
    zone.build.roll_at_s = roll_at_s;
    zone.wave(1, NEW, false, 900, false)
}

#[test]
fn control_a_lossy_build_whose_owners_do_not_roll_halts_at_its_canary() {
    let told = rolled(None);
    assert_eq!((told.last, told.hosts), (LOST, 1));
}

#[test]
fn a_lossy_build_whose_owners_roll_once_two_seconds_behind_each_open_halts_the_wave() {
    let told = rolled(Some(2.0));
    assert_eq!(told.last, LOST, "{} of 24 hosts run the build", told.hosts);
}

fn rise_behind_done(roll_at_s: Option<f64>, rolls_each_s: Option<f64>) -> u32 {
    let mut zone = zone_of(1_000.0, SOUND);
    (zone.build.roll_at_s, zone.build.rolls_each_s) = (roll_at_s, rolls_each_s);
    let told = zone.wave(1, NEW, false, 900, false);
    assert_eq!(told.last.0, State::Done);
    let done = attempts(&zone);
    zone.idle(90);
    rise(&done, &attempts(&zone)).1
}

#[test]
fn control_two_reads_of_attempts_15_minutes_apart_show_owners_that_roll_each_70_s() {
    assert!(rise_behind_done(None, Some(70.0)) >= 2);
}

#[test]
fn two_reads_of_attempts_15_minutes_apart_show_owners_that_rolled_once_behind_each_open() {
    let rise = rise_behind_done(Some(2.0), None);
    assert!(
        rise >= 2,
        "the largest rise of a shard's attempts is {rise}"
    );
}

#[test]
fn control_a_build_that_loses_the_canary_s_shard_alone_halts_at_its_canary() {
    let told = part("", 1, RATES[0].1, |number| number == 1);
    assert_eq!((told.last, told.shards), (LOST, 1));
}

#[test]
fn a_build_that_keeps_the_canary_s_shard_and_loses_every_other_halts_the_wave() {
    let told = part("", 1, RATES[0].1, |number| number != 1);
    assert_eq!(
        told.last, LOST,
        "{} of 96 shards run the build",
        told.shards
    );
}

#[test]
fn roads_r_wrong_acts() {
    let scan = Traffic { scan: 3.0, ..SOUND };
    let zone = &mut forth(
        "R2",
        "a scan three times the traffic on a sound build",
        zone_of(1_000.0, scan),
    );
    let back = zone.wave(2, OLD, true, 900, false);
    zone.said.push(format!(
        "t{} the Rollback: {:?}, restarts {}",
        back.tick, back.last, back.restarts
    ));
    say("R2", "a Rollback behind a scan", zone);
    let zone = &mut forth(
        "R2",
        "a scan three times the traffic on a sound build",
        zone_of(1_000.0, scan),
    );
    let decision = zone.resume();
    zone.said
        .push(format!("t{} Resume {decision:?}", zone.ticks));
    zone.wave(1, NEW, false, 900, true);
    say("R2", "a Resume behind a scan", zone);
}

const LOGS: [(&str, bool); 2] = [
    ("the controller's log", true),
    ("the gate's unverified rows alone", false),
];

#[test]
fn roads_u_lost_gate() {
    for (log, owed) in LOGS {
        let mut zone = zone_of(3.0, one_in_ten(3.0));
        zone.owed_log = owed;
        zone.spoil = Some((20, Zone::lost_gate));
        let zone = &mut forth(
            "U11",
            &format!("{log}|3 GETs: the wave to the gate's loss at tick 20"),
            zone,
        );
        person_reopens(zone);
        say(
            "U11",
            &format!("{log}|3 GETs: Resume and Start on the new gate"),
            zone,
        );

        for wait in [0, 60, 200] {
            let mut zone = zone_of(3.0, one_in_ten(3.0));
            zone.owed_log = owed;
            zone.spoil = Some((3, hold_on));
            zone.order(1, NEW, A, false, false);
            zone.idle(19);
            zone.lost_gate();
            zone.world.inputs.operator = false;
            zone.idle(wait);
            person_reopens(&mut zone);
            let name = format!(
                "{log}|3 GETs under the zone hold from tick 3, the gate lost at tick 20, the person acts {wait} ticks later"
            );
            say("U11", &name, &zone);
        }
    }
}

fn reopened(
    per_host: u64,
    gets: f64,
    behind: Traffic,
    wait: usize,
    (loss_once, owed): (bool, bool),
) -> Zone {
    let mut zone = Zone::new(24, per_host, 1, move |_| (asked(gets, 0.9), behind));
    (zone.loss_once, zone.owed_log) = (loss_once, owed);
    let halted = zone.wave(1, NEW, false, 900, false);
    let line = format!(
        "t{} the wave: {:?}, {} hosts, {} unreleased",
        halted.tick,
        halted.last,
        halted.hosts,
        zone.gate.unreleased().count()
    );
    zone.said.push(line);
    zone.idle(wait);
    zone.lost_gate();
    zone
}

#[test]
fn roads_f_reopened_rows() {
    let rows: [(&str, u64, f64, Traffic, bool); 7] = [
        ("one in ten", 1, 1_000.0, one_in_ten(1_000.0), false),
        (
            "one in ten, four shards a host",
            PER,
            1_000.0,
            one_in_ten(1_000.0),
            false,
        ),
        ("one in ten, 10 GETs", 1, 10.0, one_in_ten(10.0), false),
        (
            "loses all at each restart, back in 100 s",
            1,
            1_000.0,
            returning(0.0, 100.0, 1_000.0),
            false,
        ),
        (
            "loses all at its first load, back in 100 s",
            1,
            1_000.0,
            returning(0.0, 100.0, 1_000.0),
            true,
        ),
        (
            "keeps four in ten at its first load",
            1,
            1_000.0,
            returning(0.4, 100.0, 1_000.0),
            true,
        ),
        (
            "loses all for good, serves nothing",
            1,
            1_000.0,
            returning(0.0, FOR_GOOD, 1_000.0),
            false,
        ),
    ];
    for (log, owed) in LOGS {
        for (name, per_host, gets, behind, loss_once) in rows {
            for wait in [2, 60, 360] {
                let mut zone = reopened(per_host, gets, behind, wait, (loss_once, owed));
                person_reopens(&mut zone);
                say(
                    "F1",
                    &format!("{log}|{name}|Resume and Start {wait} ticks behind the halt"),
                    &zone,
                );
            }
            let mut zone = reopened(per_host, gets, behind, 60, (loss_once, owed));
            let resumed = zone.resume();
            let resumed = if resumed == Decision::Accepted {
                resumed
            } else {
                zone.resume()
            };
            zone.said
                .push(format!("t{} Resume {resumed:?}", zone.ticks));
            zone.wave(2, OLD, true, 900, false);
            say(
                "F1",
                &format!("{log}|{name}|Resume and Rollback 60 ticks behind the halt"),
                &zone,
            );
        }
    }
}

fn reopened_end(owed: bool) -> ((State, Option<Reason>), usize) {
    let mut zone = reopened(1, 1_000.0, one_in_ten(1_000.0), 2, (false, owed));
    person_reopens(&mut zone);
    let told = zone.told();
    (told.last, told.hosts)
}

#[test]
fn a_gate_opened_anew_behind_a_halt_for_lost_hits_over_the_controller_s_log_says_that_it_read_nothing()
 {
    assert_eq!(
        reopened_end(true),
        ((State::Done, Some(Reason::HitsUnread)), 24)
    );
}

#[test]
fn control_over_its_unverified_rows_alone_the_gate_opened_anew_reads_the_halted_release_as_kept() {
    assert_eq!(reopened_end(false), ((State::Done, None), 24));
}

fn host_of(number: u64) -> u64 {
    (number - 1) / PER + 1
}

const BUSY: [(&str, Rate); 4] = [
    (
        "every shard of the second color at 1,000, of the first at 10",
        |number| {
            if host_of(number) > 12 { 1_000.0 } else { 10.0 }
        },
    ),
    (
        "the first shard of host 13 at 1,000, every other at 10",
        |number| {
            if number == 12 * PER + 1 {
                1_000.0
            } else {
                10.0
            }
        },
    ),
    (
        "the last shard of host 13 at 1,000, every other at 10",
        |number| {
            if number == 13 * PER { 1_000.0 } else { 10.0 }
        },
    ),
    (
        "the shards of host 20 at 1,000, every other at 10",
        |number| {
            if host_of(number) == 20 { 1_000.0 } else { 10.0 }
        },
    ),
];

#[test]
fn roads_z_color_order() {
    for (build, lossy) in [BUILDS[3], BUILDS[2]] {
        for (rate, gets) in BUSY {
            for (order, colors) in [
                ("the first color first", [A, B]),
                ("the second color first", [B, A]),
            ] {
                let traffic = |number| (asked(gets(number), 0.9), lossy(gets(number)));
                let mut zone = Zone::new(24, PER, 1, traffic);
                zone.colors = colors;
                let told = zone.wave(1, NEW, false, 900, false);
                line("Z", &format!("{build}|{rate}|{order}"), &told);
            }
        }
    }
}

struct Tries {
    first: Told,
    back: Told,
    second: Told,
}

fn second_try(
    tau_s: f64,
    wait: usize,
    damage: bool,
    (digest, colors): ([u8; 32], [Color; 2]),
) -> Tries {
    let mut zone = zone_of(1_000.0, returning(0.4, tau_s, 1_000.0));
    zone.damage = damage;
    let first = zone.wave(1, NEW, false, 900, false);
    let back = zone.wave(2, OLD, true, 900, false);
    zone.idle(wait);
    zone.also.push((THIRD, FormatSet::current()));
    zone.colors = colors;
    let second = zone.wave(3, digest, false, 900, false);
    Tries {
        first,
        back,
        second,
    }
}

fn tried(name: &str, tries: &Tries) {
    let Tries {
        first,
        back,
        second,
    } = tries;
    println!(
        "ROW|T|{name}|first {:?} t{} hosts {}|back {:?} t{}|second {:?} t{} hosts {} read {:?}",
        first.last,
        first.tick,
        first.hosts,
        back.last,
        back.tick,
        second.last,
        second.tick,
        second.hosts,
        second.read
    );
}

const LEFT: [(&str, bool); 2] = [("as the build left it", true), ("whole", false)];

#[test]
fn roads_t_second_try() {
    for (back_in, tau_s) in [
        ("100 s", 100.0),
        ("1,000 s", 1_000.0),
        ("3,600 s", 3_600.0),
        ("never", FOR_GOOD),
    ] {
        for wait in [0, 60, 360, 1_080, 8_640] {
            for (baseline, damage) in LEFT {
                let tries = second_try(tau_s, wait, damage, (THIRD, [A, B]));
                let name = format!(
                    "another build, the same six in ten lost, back {back_in}|{wait} ticks behind the return|the canary's shard {baseline}"
                );
                tried(&name, &tries);
            }
        }
        for wait in [0, 360] {
            let tries = second_try(tau_s, wait, true, (NEW, [A, B]));
            tried(
                &format!(
                    "the same build again, back {back_in}|{wait} ticks behind the return|the canary's shard as the build left it"
                ),
                &tries,
            );
            let tries = second_try(tau_s, wait, true, (THIRD, [B, A]));
            tried(
                &format!(
                    "another build, the second color first, back {back_in}|{wait} ticks behind the return|the canary's shard as the build left it"
                ),
                &tries,
            );
        }
    }
}

#[test]
fn control_a_second_build_with_the_same_loss_halts_where_the_canary_s_shard_is_whole() {
    let tries = second_try(FOR_GOOD, 360, false, (THIRD, [A, B]));
    assert_eq!(
        (tries.first.last, tries.back.last),
        (LOST, (State::Done, None))
    );
    assert_eq!(tries.second.last, LOST);
    assert!(tries.second.hosts <= 2, "{} hosts", tries.second.hosts);
}

#[test]
fn control_a_second_build_with_the_same_loss_halts_where_the_other_color_goes_first() {
    let tries = second_try(FOR_GOOD, 360, true, (THIRD, [B, A]));
    assert_eq!((tries.second.last, tries.second.hosts), (LOST, 1));
}

#[test]
fn a_second_build_with_the_same_loss_halts_behind_the_return_from_the_first() {
    let tries = second_try(FOR_GOOD, 360, true, (THIRD, [A, B]));
    assert_eq!(
        (tries.first.last, tries.back.last),
        (LOST, (State::Done, None))
    );
    let hosts = tries.second.hosts;
    assert_eq!(
        tries.second.last, LOST,
        "{hosts} of 24 hosts run the second build"
    );
}

fn rule_on() -> bool {
    thread_local! {
        static PROBING: Cell<bool> = const { Cell::new(false) };
    }
    static RULE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if PROBING.get() {
        return false;
    }
    *RULE.get_or_init(|| {
        PROBING.set(true);
        let tries = second_try(FOR_GOOD, 0, true, (THIRD, [A, B]));
        PROBING.set(false);
        tries.second.last == LOST
    })
}

struct Chain {
    zone: Zone,
    ends: Vec<String>,
    last: (State, Option<Reason>),
}

impl Chain {
    fn new(per_host: u64, gets: f64, tau_s: f64) -> Self {
        let lossy = returning(0.4, tau_s, gets);
        let mut zone = Zone::new(24, per_host, 1, move |_| (asked(gets, 0.9), lossy));
        zone.damage = true;
        let current = FormatSet::current();
        zone.also
            .extend([THIRD, FOURTH, FIFTH].map(|digest| (digest, current)));
        let ends = Vec::new();
        let last = (State::Idle, None);
        Self { zone, ends, last }
    }

    fn lossy(&self) -> usize {
        let zone = &self.zone;
        let lossy = |(at, digest): &(&Shard, &[u8; 32])| {
            **digest != OLD && !zone.sound.contains(*digest) && !zone.spared.contains(*at)
        };
        zone.built.iter().filter(lossy).count()
    }

    fn note(&mut self, what: &str, told: &Told) {
        let read = match told.read {
            Some(read) => format!(
                "read host {} place {} {} t{}",
                read.host,
                read.place,
                if read.lost { "lost" } else { "kept" },
                read.tick
            ),
            None => "read none".to_owned(),
        };
        let line = format!(
            "{what}: {:?}/{:?} t{} restarts {} shards on a lossy build {} {read}",
            told.last.0,
            told.last.1,
            told.tick,
            told.restarts,
            self.lossy()
        );
        self.ends.push(line);
        self.last = told.last;
    }

    fn forth(&mut self, what: &str, id: u64, digest: [u8; 32]) -> &mut Self {
        let told = self.zone.wave(id, digest, false, 900, false);
        self.note(what, &told);
        self
    }

    fn back(&mut self, what: &str, id: u64, digest: [u8; 32]) -> &mut Self {
        let told = self.zone.wave(id, digest, true, 900, false);
        self.note(what, &told);
        self
    }

    fn print(&self, name: &str) {
        println!("ROW|V|{name}|{}", self.ends.join("|"));
    }
}

const BACKS: [(&str, f64); 2] = [("3,600 s", 3_600.0), ("never", FOR_GOOD)];

#[test]
fn roads_v_head() {
    println!(
        "ROW|HEAD|the gate passes over the shards of a release that a Rollback left unread or lost: {}",
        rule_on()
    );
}

#[test]
fn roads_v_zones() {
    for (back_in, tau_s) in BACKS {
        for (name, per_host, gets) in [
            ("one shard a host", 1, 1_000.0),
            ("four shards a host", PER, 1_000.0),
            ("one shard a host, 10 GETs", 1, 10.0),
            ("four shards a host, 10 GETs", PER, 10.0),
        ] {
            for (next, sound) in [("with the same loss", false), ("sound", true)] {
                let mut chain = Chain::new(per_host, gets, tau_s);
                if sound {
                    chain.zone.sound.insert(THIRD);
                }
                chain
                    .forth("first", 1, NEW)
                    .back("back", 2, OLD)
                    .forth("second", 3, THIRD);
                chain.print(&format!("{name}, back {back_in}, the next build {next}"));
            }
        }
    }
}

#[test]
fn roads_v_part() {
    let shapes: [(&str, Bad); 4] = [
        ("bad on every host but the first", |number| number != 1),
        ("bad on the second host alone", |number| number == 2),
        ("bad from the third host on", |number| number > 2),
        ("bad on the first host alone", |number| number == 1),
    ];
    for (back_in, tau_s) in BACKS {
        for (name, bad) in shapes {
            let mut chain = Chain::new(1, 1_000.0, tau_s);
            chain.forth("first", 1, NEW).back("back", 2, OLD);
            let spared = (1..=24)
                .filter(|number| !bad(*number))
                .map(|number| shard(number as u32));
            chain.zone.spared = spared.collect();
            chain.forth("second", 3, THIRD);
            chain.print(&format!("the second build {name}, back {back_in}"));
        }
    }
}

#[test]
fn roads_v_rollbacks() {
    for (back_in, tau_s) in BACKS {
        let mut chain = Chain::new(1, 1_000.0, tau_s);
        chain.forth("first", 1, NEW).back("back", 2, OLD).back(
            "back to the build, as a Rollback",
            3,
            NEW,
        );
        chain.print(&format!(
            "a Rollback toward the build behind the Rollback, back {back_in}"
        ));

        let mut chain = Chain::new(1, 1_000.0, tau_s);
        chain.forth("first", 1, NEW);
        let decision = chain.zone.order(2, OLD, A, true, false);
        chain.zone.idle(10);
        let told = chain.zone.told();
        chain.note(&format!("a Rollback {decision:?}, ten ticks on"), &told);
        chain
            .back("a second Rollback of another id", 3, OLD)
            .forth("second", 4, THIRD);
        chain.print(&format!(
            "a Rollback that a second Rollback leaves, then the same loss, back {back_in}"
        ));
    }
}

#[test]
fn roads_v_unread_zone() {
    for (back_in, tau_s) in BACKS {
        for (name, lossy_next) in [
            ("a sound release, then one with the same loss", false),
            (
                "one with the same loss, a Rollback, then two sound ones",
                true,
            ),
        ] {
            let mut chain = Chain::new(1, 1_000.0, tau_s);
            chain.zone.build.roll_at_s = Some(2.0);
            chain.forth("first, each owner rolls once", 1, NEW);
            chain.zone.build.roll_at_s = None;
            chain.back("back", 2, OLD);
            if lossy_next {
                chain.zone.sound.extend([FOURTH, FIFTH]);
                chain
                    .forth("lossy", 3, THIRD)
                    .back("back", 4, OLD)
                    .forth("sound", 5, FOURTH)
                    .forth("sound", 6, FIFTH);
            } else {
                chain.zone.sound.insert(THIRD);
                chain.forth("sound", 3, THIRD).forth("lossy", 4, FOURTH);
            }
            chain.print(&format!(
                "a wave that was never read over the whole zone, a Rollback, {name}, back {back_in}"
            ));
        }
    }
}

#[test]
fn roads_v_once() {
    for (back_in, tau_s) in BACKS {
        for wait in [0, 360, 8_640] {
            let mut chain = Chain::new(1, 1_000.0, tau_s);
            chain.zone.sound.insert(THIRD);
            chain
                .forth("first", 1, NEW)
                .back("back", 2, OLD)
                .forth("sound", 3, THIRD);
            chain.zone.idle(wait);
            chain.forth("with the same loss", 4, FOURTH);
            chain.print(&format!("a sound release behind the return, then the same loss {wait} ticks later, back {back_in}"));
        }
    }
}

#[test]
fn roads_v_forward_and_reopened() {
    for (back_in, tau_s) in BACKS {
        let mut chain = Chain::new(1, 1_000.0, tau_s);
        chain.forth("first", 1, NEW);
        let batch = chain.zone.order(2, THIRD, A, false, true);
        let told = chain
            .zone
            .wave(2, THIRD, false, 900, batch == Decision::Accepted);
        chain.note(
            &format!("the batch of a Resume and a Start of the next build {batch:?}"),
            &told,
        );
        chain.print(&format!(
            "the same loss sent forward over the halt, back {back_in}"
        ));

        for (order, colors) in [
            ("the first color first", [A, B]),
            ("the second color first", [B, A]),
        ] {
            let mut chain = Chain::new(1, 1_000.0, tau_s);
            chain.forth("first", 1, NEW).back("back", 2, OLD);
            chain.zone.lost_gate();
            for _ in 0..3 {
                if chain.zone.resume() == Decision::Accepted {
                    break;
                }
            }
            chain.zone.colors = colors;
            chain.forth("second, on the new gate", 3, THIRD);
            chain.print(&format!(
                "the gate opens anew behind the return, the same loss, {order}, back {back_in}"
            ));
        }
    }
}

fn behind_a_sound_release(colors: [Color; 2]) -> ((State, Option<Reason>), usize) {
    let mut chain = Chain::new(1, 1_000.0, FOR_GOOD);
    chain.zone.sound.insert(THIRD);
    chain
        .forth("first", 1, NEW)
        .back("back", 2, OLD)
        .forth("sound", 3, THIRD);
    assert_eq!(chain.last.0, State::Done);
    chain.zone.colors = colors;
    chain.forth("with the same loss", 4, FOURTH);
    (chain.last, chain.lossy())
}

#[test]
fn control_a_build_with_the_same_loss_halts_behind_a_sound_release_where_the_other_color_goes_first()
 {
    assert_eq!(behind_a_sound_release([B, A]), (LOST, 1));
}

#[test]
fn a_build_with_the_same_loss_halts_behind_a_sound_release_over_the_shard_that_the_first_build_thinned()
 {
    let (last, lossy) = behind_a_sound_release([A, B]);
    assert_eq!(last, LOST, "{lossy} of 24 hosts run the build");
}

impl Zone {
    fn hand_on(&mut self) {
        let bounds = Bounds::new(self.cap, 1, TICK, 900 * S, 300 * S, 30 * S, 0, u64::MAX);
        let mut gate = Gate::new(bounds.unwrap());
        let log = self.gate.logged();
        let rebuilt = gate.rebuild(log, [], self.gate.handover(), self.world.now_us);
        let line = format!("t{} a successor takes the record: {rebuilt:?}", self.ticks);
        self.said.push(line);
        self.gate = gate;
    }

    fn takes_over(&mut self, number: u32) {
        let at = shard(number);
        let now_us = self.world.now_us;
        let record = self.world.records.get_mut(&at).unwrap();
        let (former, standby) = (record.owner, record.standby.unwrap());
        (record.owner, record.standby) = (standby, Some(former));
        record.attempts += 1;
        let mut entry = VolumeEntry {
            ended: Some(Ended::Takeover),
            ..serving_entry(record)
        };
        entry.recovery.kind = Some(RecoveryKind::Takeover);
        self.world.entries.insert(at, entry);
        let content_us = match self.owners[&at] {
            Owner::Up { content_us, .. } => content_us,
            _ => now_us,
        };
        let taken = Owner::Up {
            content_us,
            tenure_us: now_us,
            named: false,
            rolled: 0,
        };
        self.owners.insert(at, taken);
    }
}

impl Chain {
    fn through(&mut self, what: &str, id: u64, digest: [u8; 32]) -> &mut Self {
        let mut told = self.zone.wave(id, digest, false, 900, false);
        let mut resumes = 0;
        while told.last == (State::Halted, Some(Reason::Takeover)) && resumes < 3 {
            resumes += 1;
            let decision = self.zone.resume();
            let line = format!("t{} takeover, Resume {decision:?}", self.zone.ticks);
            self.zone.said.push(line);
            told = self.zone.wave(id, digest, false, 900, true);
        }
        self.note(&format!("{what}, behind {resumes} Resume"), &told);
        self
    }
}

#[test]
fn roads_w_handed_and_moved() {
    for (back_in, tau_s) in BACKS {
        let mut chain = Chain::new(1, 1_000.0, tau_s);
        chain.forth("first", 1, NEW).back("back", 2, OLD);
        chain.zone.hand_on();
        chain.forth("second", 3, THIRD);
        chain.print(&format!(
            "W|the record handed on behind the Rollback, then the same loss, back {back_in}"
        ));

        let mut chain = Chain::new(1, 1_000.0, tau_s);
        chain.forth("first", 1, NEW);
        chain.zone.hand_on();
        chain.back("back, on the successor", 2, OLD);
        chain.zone.hand_on();
        chain.forth("second, on its successor", 3, THIRD);
        chain.print(&format!("W|the record handed on at the halt and behind the Rollback, then the same loss, back {back_in}"));

        for per_host in [1, PER] {
            for (order, colors) in [
                ("the first color first", [A, B]),
                ("the second color first", [B, A]),
            ] {
                for (next, sound, handed) in [
                    ("the same loss", false, false),
                    ("the same loss, the record handed on", false, true),
                    ("a sound build", true, false),
                ] {
                    let mut chain = Chain::new(per_host, 1_000.0, tau_s);
                    if sound {
                        chain.zone.sound.insert(THIRD);
                    }
                    chain.forth("first", 1, NEW).back("back", 2, OLD);
                    chain.zone.takes_over(1);
                    chain.zone.idle(12);
                    let pair = chain.zone.last;
                    chain.ends.push(format!(
                        "the standby takes shard 1, twelve ticks on {pair:?}"
                    ));
                    if handed {
                        chain.zone.hand_on();
                    }
                    chain.zone.colors = colors;
                    chain.through("second", 3, THIRD);
                    let said = chain.zone.said.join("; ");
                    chain.ends.push(said);
                    chain.print(&format!("W|{per_host} shards a host, the canary's shard taken over behind the Rollback, {order}, then {next}, back {back_in}"));
                }
            }
        }
    }
}
